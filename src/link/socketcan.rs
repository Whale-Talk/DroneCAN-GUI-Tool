//! Linux SocketCAN 使用已由系统设置好波特率与 MTU 的 can/vcan 接口。
//! can_frame 和 canfd_frame 的数据起点均为偏移 8，内核按传输长度判断帧类型。
#[cfg(any(test, target_os = "linux"))]
use super::{Frame, io};

pub fn interfaces() -> Vec<String> {
    let mut out = vec![];
    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
        for entry in entries.flatten() {
            // Linux ARPHRD_CAN = 280。不要把 canary0 之类的以太网卡当成 CAN。
            if std::fs::read_to_string(entry.path().join("type")).is_ok_and(|s| s.trim() == "280") {
                out.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

#[cfg(any(test, target_os = "linux"))]
fn bytes(f: &Frame) -> io::Result<Vec<u8>> {
    if !f.valid() {
        return Err(io::Error::other("无效 CAN 帧"));
    }
    let id = f.id | ((f.extended as u32) << 31);
    let mut buf = vec![0; if f.fd { 72 } else { 16 }];
    buf[..4].copy_from_slice(&id.to_ne_bytes());
    buf[4] = f.data.len() as u8;
    buf[5] = u8::from(f.fd); // CANFD_BRS
    buf[8..8 + f.data.len()].copy_from_slice(&f.data);
    Ok(buf)
}

#[cfg(any(test, target_os = "linux"))]
fn frame(buf: &[u8]) -> Option<Frame> {
    if !matches!(buf.len(), 16 | 72) {
        return None;
    }
    let id = u32::from_ne_bytes(buf[..4].try_into().ok()?);
    if id & 0x6000_0000 != 0 {
        return None;
    }
    let f = Frame {
        id: id & 0x1fff_ffff,
        extended: (id >> 31) != 0,
        fd: buf.len() == 72,
        data: buf.get(8..8 + buf[4] as usize)?.to_vec(),
    };
    f.valid().then_some(f)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        ffi::CString,
        mem,
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
        ptr,
    };

    pub(in crate::link) struct SocketCan(OwnedFd);
    impl SocketCan {
        pub fn open(name: String, require_fd: bool) -> io::Result<Self> {
            const CAN_RAW: i32 = 1;
            const SOL_CAN_RAW: i32 = 101;
            const CAN_RAW_FD_FRAMES: i32 = 5;
            let name = CString::new(name).map_err(io::Error::other)?;
            // SAFETY: name 在系统调用返回前有效且以 NUL 结尾。fd 成功后立即交给 OwnedFd。
            let idx = unsafe { libc::if_nametoindex(name.as_ptr()) };
            if idx == 0 {
                return Err(io::Error::last_os_error());
            }
            let raw =
                unsafe { libc::socket(libc::AF_CAN, libc::SOCK_RAW | libc::SOCK_CLOEXEC, CAN_RAW) };
            if raw < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            let one: libc::c_int = 1;
            // SAFETY: 传入正确大小的 c_int 和 sockaddr_can 结构。零初始化的 addr
            // 保留内核定义的 union 字段，并且仅绑定指定接口。
            let set = unsafe {
                libc::setsockopt(
                    raw,
                    SOL_CAN_RAW,
                    CAN_RAW_FD_FRAMES,
                    ptr::from_ref(&one).cast(),
                    mem::size_of_val(&one) as _,
                )
            };
            if set != 0 && require_fd {
                return Err(io::Error::last_os_error());
            }
            let mut addr: libc::sockaddr_can = unsafe { mem::zeroed() };
            addr.can_family = libc::AF_CAN as _;
            addr.can_ifindex = idx as _;
            if unsafe {
                libc::bind(
                    raw,
                    ptr::from_ref(&addr).cast(),
                    mem::size_of_val(&addr) as _,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(fd))
        }
        pub fn recv(&self, mut push: impl FnMut(Frame)) -> io::Result<()> {
            let mut b = [0; 72];
            for i in 0..256 {
                // SAFETY: 传入本地可写缓冲区，长度和系统调用返回的边界一致。
                let n = unsafe {
                    libc::recv(
                        self.0.as_raw_fd(),
                        b.as_mut_ptr().cast(),
                        b.len(),
                        libc::MSG_DONTWAIT,
                    )
                };
                if n < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::WouldBlock {
                        return Err(e);
                    }
                    if i == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    break;
                }
                if let Some(f) = frame(&b[..n as usize]) {
                    push(f)
                }
            }
            Ok(())
        }
        pub fn send(&self, f: &Frame) -> io::Result<()> {
            let b = bytes(f)?;
            // SAFETY: 发送缓冲区属于当前线程，send 不保留其引用。
            let n = unsafe {
                libc::send(
                    self.0.as_raw_fd(),
                    b.as_ptr().cast(),
                    b.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            if n as usize != b.len() {
                return Err(io::Error::other("SocketCAN 发送不完整"));
            }
            Ok(())
        }
    }
}
#[cfg(target_os = "linux")]
pub(super) use linux::SocketCan;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kernel_frames_match_linux_layout() {
        for fd in [true, false] {
            let f = Frame {
                id: 0x14015533,
                extended: true,
                fd,
                data: vec![0xef; if fd { 64 } else { 8 }],
            };
            let mut buf = bytes(&f).unwrap();
            assert_eq!(buf.len(), if fd { 72 } else { 16 });
            assert_eq!(buf[..4], 0x94015533u32.to_ne_bytes());
            assert_eq!(frame(&buf), Some(f));
            buf[4] = 65;
            assert!(frame(&buf).is_none());
        }
    }
}
