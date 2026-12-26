//! PEAK PCAN-Basic。仅在用户主动选择此接口时查找本机已安装的官方运行库。
use super::{DLC_LENGTHS, Frame, SPEEDS, dlc, io};
use libloading::Library;
use std::{
    ffi::{CString, c_char, c_void},
    ptr,
};

const RTR: u8 = 1;
const EXTENDED: u8 = 2;
const FD: u8 = 4;
const BRS: u8 = 8;
const STATUS: u8 = 0x80;
const ERROR: u8 = 0x40;
const QUEUE_EMPTY: u32 = 0x20;
const CHANNEL_CONDITION: u8 = 0x0d;
const BITRATES: [u16; 9] = [
    0x672f, 0x532f, 0x472f, 0x432f, 0x031c, 0x011c, 0x001c, 0x0016, 0x0014,
];

#[repr(C)]
struct Message {
    id: u32,
    flags: u8,
    dlc: u8,
    data: [u8; 64],
}
impl Message {
    fn from_frame(f: &Frame) -> io::Result<Self> {
        if !f.valid() {
            return Err(io::Error::other("无效 CAN 帧"));
        }
        let mut msg = Self {
            id: f.id,
            flags: if f.extended { EXTENDED } else { 0 },
            dlc: dlc(f.data.len()),
            data: [0; 64],
        };
        if f.fd {
            msg.flags |= FD | BRS;
        }
        msg.data[..f.data.len()].copy_from_slice(&f.data);
        Ok(msg)
    }
    fn frame(&self) -> Option<Frame> {
        if self.flags & (RTR | STATUS | ERROR) != 0 {
            return None;
        }
        let n = *DLC_LENGTHS.get(self.dlc as usize)?;
        let f = Frame {
            id: self.id,
            data: self.data[..n].to_vec(),
            extended: self.flags & EXTENDED != 0,
            fd: self.flags & FD != 0,
        };
        f.valid().then_some(f)
    }
}

// TPCANMsg 和 TPCANMsgFD 的 ID、MSGTYPE、LEN/DLC、DATA 首地址一致，
// 旧接口只访问前 8 个数据字节。调用时传入完整的 FD 缓冲区。
type Read = unsafe extern "system" fn(u16, *mut Message, *mut c_void) -> u32;
type Write = unsafe extern "system" fn(u16, *const Message) -> u32;
type Init = unsafe extern "system" fn(u16, u16, u8, u32, u16) -> u32;
type InitFd = unsafe extern "system" fn(u16, *const c_char) -> u32;
type Exit = unsafe extern "system" fn(u16) -> u32;
type GetValue = unsafe extern "system" fn(u16, u8, *mut c_void, u32) -> u32;

fn library() -> io::Result<Library> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WinLibrary};
        // SAFETY: 限制为系统目录，避免工作目录或 PATH 中同名 DLL。
        unsafe { WinLibrary::load_with_flags("PCANBasic.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map(Into::into)
            .map_err(|e| {
                io::Error::other(format!(
                    "无法加载系统 PCANBasic.dll，请安装 PEAK 驱动和 PCAN-Basic：{e}"
                ))
            })
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: 只加载系统库目录中的 PCAN-Basic，不执行用户输入的路径。
        for path in [
            "/usr/lib/libpcanbasic.so",
            "/usr/lib/x86_64-linux-gnu/libpcanbasic.so",
            "/usr/local/lib/libpcanbasic.so",
            "/usr/lib64/libpcanbasic.so",
        ] {
            if let Ok(lib) = unsafe { Library::new(path) } {
                return Ok(lib);
            }
        }
        Err(io::Error::other("未安装 PCAN-Basic，也可使用 SocketCAN"))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(io::Error::other("当前系统不支持 PCAN-Basic"))
    }
}
fn check(op: &str, code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "PCAN {op}失败，状态码 0x{code:08X}"
        )))
    }
}

pub fn channels() -> Vec<(u16, String)> {
    let mut out = vec![];
    for (kind, family) in [("USB", 5u16), ("PCI", 4), ("LAN", 8)] {
        for number in 1..=16 {
            let handle = if family != 8 && number <= 8 {
                (family << 4) + number
            } else {
                (family << 8) + number
            };
            out.push((handle, format!("PCAN_{kind}BUS{number}")));
        }
    }
    out
}
pub fn available() -> io::Result<Vec<(u16, String)>> {
    let lib = library()?;
    // SAFETY: 采用 PCANBasic.h 的 CAN_GetValue 声明；动态库在所有调用返回前保持有效。
    let get = unsafe { lib.get::<GetValue>(b"CAN_GetValue\0") }.map_err(io::Error::other)?;
    Ok(channels()
        .into_iter()
        .filter(|(ch, _)| {
            let mut state = 0u32;
            // SAFETY: CHANNEL_CONDITION 返回一个 DWORD，缓冲区长度恰好为 4。
            let status =
                unsafe { get(*ch, CHANNEL_CONDITION, ptr::from_mut(&mut state).cast(), 4) };
            status == 0 && state == 1
        })
        .collect())
}

pub(super) struct Pcan {
    _library: Library,
    handle: u16,
    read: Read,
    write: Write,
    uninit: Exit,
    fd: bool,
}
impl Pcan {
    pub fn open(
        handle: u16,
        speed: usize,
        fd_timing: Option<String>,
        stop: &super::AtomicBool,
    ) -> io::Result<Self> {
        if !channels().iter().any(|(h, _)| *h == handle) || speed >= SPEEDS.len() {
            return Err(io::Error::other("无效 PCAN 通道或速率"));
        }
        let lib = library()?;
        let fd = fd_timing.is_some();
        // SAFETY: 函数指针 ABI 和 PCANBasic.h 一致，lib 与指针存储在同一对象中。
        let (read, write, uninit) = unsafe {
            (
                *lib.get::<Read>(if fd { b"CAN_ReadFD\0" } else { b"CAN_Read\0" })
                    .map_err(io::Error::other)?,
                *lib.get::<Write>(if fd { b"CAN_WriteFD\0" } else { b"CAN_Write\0" })
                    .map_err(io::Error::other)?,
                *lib.get::<Exit>(b"CAN_Uninitialize\0")
                    .map_err(io::Error::other)?,
            )
        };
        super::check_active(stop)?;
        let code = if let Some(timing) = fd_timing {
            let s = CString::new(timing).map_err(io::Error::other)?;
            // SAFETY: NUL 字符结尾的时序字符串在调用期间有效。
            unsafe {
                lib.get::<InitFd>(b"CAN_InitializeFD\0")
                    .map_err(io::Error::other)?(handle, s.as_ptr())
            }
        } else {
            // SAFETY: USB、PCI、LAN 为 PnP 设备，后三个实参不使用。
            unsafe {
                lib.get::<Init>(b"CAN_Initialize\0")
                    .map_err(io::Error::other)?(handle, BITRATES[speed], 0, 0, 0)
            }
        };
        if code == 0x02000000 {
            // SAFETY: PCAN_ERROR_CAUTION 表示已打开但波特率与请求值不同，立即释放。
            unsafe {
                uninit(handle);
            }
        }
        check("初始化", code)?;
        Ok(Self {
            _library: lib,
            handle,
            read,
            write,
            uninit,
            fd,
        })
    }
    pub fn send(&self, f: &Frame) -> io::Result<()> {
        if f.fd && !self.fd {
            return Err(io::Error::other("PCAN 通道未按 FD 时序打开"));
        }
        let msg = Message::from_frame(f)?;
        // SAFETY: 设备同步复制数据，不在函数返回后持有指针。
        check("发送", unsafe { (self.write)(self.handle, &msg) })
    }
    pub fn recv(&self, mut push: impl FnMut(Frame)) -> io::Result<()> {
        for i in 0..256 {
            let mut msg = Message {
                id: 0,
                flags: 0,
                dlc: 0,
                data: [0; 64],
            };
            // SAFETY: 缓冲区覆盖 TPCANMsg 和 TPCANMsgFD，允许省略可选的时间戳参数。
            let code = unsafe { (self.read)(self.handle, &mut msg, ptr::null_mut()) };
            if code == QUEUE_EMPTY {
                if i == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                break;
            }
            check("接收", code)?;
            if let Some(f) = msg.frame() {
                push(f)
            }
        }
        Ok(())
    }
}
impl Drop for Pcan {
    fn drop(&mut self) {
        // SAFETY: 本对象独占该通道，析构时动态库尚未卸载。
        unsafe {
            (self.uninit)(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcan_abi_and_conversion() {
        assert_eq!(std::mem::size_of::<Message>(), 72);
        assert_eq!(std::mem::offset_of!(Message, data), 6);
        let fd = Frame {
            id: 0x1abc,
            data: vec![0xa5; 48],
            extended: true,
            fd: true,
        };
        let mut m = Message::from_frame(&fd).unwrap();
        assert_eq!((m.flags, m.dlc), (14, 14));
        assert_eq!(m.frame(), Some(fd));
        m.flags = STATUS;
        assert!(m.frame().is_none());
        let f = Frame {
            id: 0x200,
            data: vec![1, 2, 3],
            extended: false,
            fd: false,
        };
        assert_eq!(Message::from_frame(&f).unwrap().frame(), Some(f));
        for (h, n) in [
            (0x51, "PCAN_USBBUS1"),
            (0x509, "PCAN_USBBUS9"),
            (0x801, "PCAN_LANBUS1"),
        ] {
            assert!(channels().contains(&(h, n.to_string())));
        }
    }
}
