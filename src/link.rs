//! 硬件 I/O 在独立线程完成。断开时销毁本次通道，旧会话的帧不会进入下一次连接。
use crate::{capture, wire::Frame};
use serialport::SerialPort;
use socket2::{Domain, Socket, Type};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub const SPEEDS: [u32; 9] = [
    10000, 20000, 50000, 100000, 125000, 250000, 500000, 800000, 1000000,
];

pub fn slcan_line(frame: &Frame) -> String {
    let mut s = format!("T{:08X}{:X}", frame.id, frame.data.len());
    for b in &frame.data {
        s.push_str(&format!("{b:02x}"));
    }
    s.push('\r');
    s
}

pub fn parse_slcan(line: &[u8]) -> Option<Frame> {
    let (extended, fd, n) = match *line.first()? {
        b'T' => (true, false, 8),
        b'D' => (true, true, 8),
        b't' => (false, false, 3),
        _ => return None,
    };
    let s = std::str::from_utf8(&line[1..]).ok()?;
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) || s.len() <= n {
        return None;
    }
    let id = u32::from_str_radix(&s[..n], 16).ok()?;
    let dlc = usize::from_str_radix(&s[n..=n], 16).ok()?;
    let len = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64][dlc];
    let end = n + 1 + len * 2;
    if s.len() != end && s.len() != end + 4 {
        return None;
    }
    let data = (n + 1..end)
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect();
    let f = Frame {
        id,
        extended,
        fd,
        data,
    };
    f.valid().then_some(f)
}

fn command(port: &mut dyn SerialPort, cmd: &str) -> io::Result<()> {
    port.write_all(format!("{cmd}\r").as_bytes())?;
    port.flush()?;
    let start = Instant::now();
    let mut b = [0];
    while start.elapsed() < Duration::from_millis(500) {
        match port.read_exact(&mut b) {
            Ok(()) => match b[0] {
                13 => return Ok(()),
                7 => return Err(io::Error::other(format!("SLCAN 拒绝命令 {cmd}"))),
                _ => (),
            },
            Err(e) if e.kind() == io::ErrorKind::TimedOut => (),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("SLCAN {cmd} 等待应答超时"),
    ))
}

#[derive(Clone)]
pub enum Config {
    Slcan {
        port: String,
        baud: u32,
        speed: usize,
    },
    Multicast(u8),
}

enum Driver {
    Serial(Box<dyn SerialPort>, Vec<u8>),
    Udp(UdpSocket, UdpSocket, u16),
}

impl Driver {
    fn open(cfg: Config) -> io::Result<Self> {
        match cfg {
            Config::Slcan { port, baud, speed } => {
                let mut p = serialport::new(port, baud)
                    .timeout(Duration::from_millis(10))
                    .open()?;
                // 与上游相同的 LAWICEL 初始化顺序：重置解析器、关闭、设置速率、打开、清标志。
                for attempt in 0..4 {
                    let _ = command(&mut *p, "");
                    thread::sleep(Duration::from_millis(100));
                    p.clear(serialport::ClearBuffer::Input)?;
                    let _ = command(&mut *p, "C");
                    match command(&mut *p, &format!("S{speed}")).and_then(|_| command(&mut *p, "O"))
                    {
                        Ok(()) => break,
                        Err(e) if attempt == 3 => return Err(e),
                        Err(_) => continue,
                    }
                }
                let _ = command(&mut *p, "F");
                thread::sleep(Duration::from_millis(100));
                p.clear(serialport::ClearBuffer::Input)?;
                Ok(Self::Serial(p, Vec::new()))
            }
            Config::Multicast(bus) => {
                let group = Ipv4Addr::new(239, 65, 82, bus);
                let any = Ipv4Addr::UNSPECIFIED;
                let rx = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
                rx.set_reuse_address(true)?;
                rx.bind(&SocketAddrV4::new(if cfg!(windows) { any } else { group }, 57732).into())?;
                rx.join_multicast_v4(&group, &any)?;
                rx.set_read_timeout(Some(Duration::from_millis(10)))?;
                let tx = UdpSocket::bind((any, 0))?;
                tx.connect((group, 57732))?;
                let port = tx.local_addr()?.port();
                Ok(Self::Udp(rx.into(), tx, port))
            }
        }
    }

    fn recv(&mut self, mut push: impl FnMut(Frame)) -> io::Result<()> {
        let mut buf = [0; 2048];
        match self {
            Self::Serial(p, line) => {
                let count = p.read(&mut buf)?;
                for &v in &buf[..count] {
                    if v == 13 || v == 7 {
                        if let Some(f) = parse_slcan(line) {
                            push(f)
                        }
                        line.clear()
                    } else if v != 10 && line.len() < 200 {
                        line.push(v)
                    }
                }
            }
            Self::Udp(rx, _, own) => {
                let (n, addr) = rx.recv_from(&mut buf)?;
                if addr.port() != *own
                    && let Some(f) = capture::parse_datagram(&buf[..n])
                {
                    push(f)
                }
            }
        }
        Ok(())
    }
    fn send(&mut self, f: &Frame) -> io::Result<()> {
        match self {
            Self::Serial(p, _) => p.write_all(slcan_line(f).as_bytes()),
            Self::Udp(_, tx, _) => tx.send(&capture::datagram(f)).map(|_| ()),
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        if let Self::Serial(p, _) = self {
            let _ = p.write_all(b"C\r".repeat(10).as_slice());
        }
    }
}

pub enum Event {
    Ready,
    Rx(Frame),
    Tx(Frame),
    Failed(String),
    Dropped(u64),
}
pub struct Connection {
    pub events: Receiver<Event>,
    pub outgoing: Sender<Frame>,
}

impl Connection {
    pub fn open(cfg: Config) -> Self {
        let (sink, events) = mpsc::sync_channel(16384);
        let (outgoing, commands) = mpsc::channel();
        thread::spawn(move || {
            let worker = || -> io::Result<()> {
                let mut driver = Driver::open(cfg)?;
                if sink.send(Event::Ready).is_err() {
                    return Ok(());
                }
                let mut lost = 0;
                loop {
                    loop {
                        match commands.try_recv() {
                            Ok(f) => {
                                driver.send(&f)?;
                                if sink.try_send(Event::Tx(f)).is_err() {
                                    lost += 1;
                                }
                            }
                            Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                            Err(mpsc::TryRecvError::Empty) => break,
                        }
                    }
                    match driver.recv(|f| {
                        if sink.try_send(Event::Rx(f)).is_err() {
                            lost += 1
                        }
                    }) {
                        Err(e)
                            if !matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                            ) =>
                        {
                            return Err(e);
                        }
                        _ => (),
                    }
                    if lost > 0 && sink.try_send(Event::Dropped(lost)).is_ok() {
                        lost = 0;
                    }
                }
            };
            if let Err(e) = worker() {
                let _ = sink.send(Event::Failed(e.to_string()));
            }
        });
        Self { events, outgoing }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udp_driver_loopback_matches_pydronecan() {
        // 仅使用本机回环端口。数据报取自参考实现的 mcast 格式。
        let socket = || {
            let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            s
        };
        let rx = socket();
        let peer = socket();
        let tx = socket();
        tx.connect(peer.local_addr().unwrap()).unwrap();
        let own = tx.local_addr().unwrap().port();
        let address = rx.local_addr().unwrap();
        let mut d = Driver::Udp(rx, tx, own);
        let packet = [
            0x34, 0x29, 0xd5, 0xe7, 0, 0, 0x33, 0x55, 1, 0x94, 0xeb, 0x0d, 0, 0, 0, 0, 0, 0xc0,
        ];
        peer.send_to(&packet, address).unwrap();
        let mut frame = None;
        d.recv(|f| frame = Some(f)).unwrap();
        let f = frame.unwrap();
        assert_eq!(f.id, 0x14015533);
        d.send(&f).unwrap();
        let mut b = [0; 64];
        let n = peer.recv(&mut b).unwrap();
        assert_eq!(packet, &b[..n]);
    }
}
