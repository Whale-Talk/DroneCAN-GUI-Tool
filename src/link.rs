//! 硬件 I/O 在独立线程完成。断开时销毁本次通道，旧会话的帧不会进入下一次连接。
mod mavcan;
mod pcan;
mod slcan;
mod socketcan;
use crate::{capture, wire::Frame};
pub use mavcan::{Endpoint as MavEndpoint, Options as MavOptions};
pub use pcan::{available as available_pcan, channels as pcan_channels};
use serialport::SerialPort;
use socket2::{Domain, Socket, Type};
pub use socketcan::interfaces as socketcan_interfaces;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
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

const DLC_LENGTHS: [usize; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];
fn dlc(len: usize) -> u8 {
    DLC_LENGTHS.iter().position(|&n| len <= n).unwrap_or(15) as u8
}
pub fn slcan_line(frame: &Frame) -> String {
    let mark = match (frame.extended, frame.fd) {
        (true, false) => 'T',
        (true, true) => 'D',
        (false, false) => 't',
        (false, true) => 'd',
    };
    let width = if frame.extended { 8 } else { 3 };
    let mut out = format!("{mark}{:0width$X}{:X}", frame.id, dlc(frame.data.len()));
    for byte in &frame.data {
        out.push_str(&format!("{byte:02x}"));
    }
    out.push('\r');
    out
}

pub fn parse_slcan(line: &[u8]) -> Option<Frame> {
    let (extended, fd, n) = match *line.first()? {
        b'T' => (true, false, 8),
        b'D' => (true, true, 8),
        b'd' => (false, true, 3),
        b't' => (false, false, 3),
        _ => return None,
    };
    let s = std::str::from_utf8(&line[1..]).ok()?;
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) || s.len() <= n {
        return None;
    }
    let id = u32::from_str_radix(&s[..n], 16).ok()?;
    let dlc = usize::from_str_radix(&s[n..=n], 16).ok()?;
    let len = DLC_LENGTHS[dlc];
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

fn check_active(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Acquire) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "已取消连接"))
    } else {
        Ok(())
    }
}

fn command(
    port: &mut (impl Read + Write + ?Sized),
    cmd: &str,
    stop: &AtomicBool,
) -> io::Result<()> {
    check_active(stop)?;
    port.write_all(format!("{cmd}\r").as_bytes())?;
    port.flush()?;
    let start = Instant::now();
    let mut b = [0];
    while start.elapsed() < Duration::from_millis(500) {
        check_active(stop)?;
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
    AutoSerial {
        port: String,
        baud: u32,
        speed: usize,
        options: MavOptions,
    },
    MavCan {
        endpoint: MavEndpoint,
        options: MavOptions,
    },
    SocketCan {
        interface: String,
        fd: bool,
    },
    Pcan {
        handle: u16,
        speed: usize,
        fd_timing: Option<String>,
    },
}

pub enum Control {
    Cli(String),
    MavCan { bus: u8, filtered: bool },
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Slcan,
    Multicast,
    SocketCan,
    Pcan,
    MavCan,
}
pub enum Reply {
    Backend(Backend),
    Cli { query: String, lines: Vec<String> },
    Error(String),
}

enum Driver {
    Serial(slcan::Slcan),
    Udp(UdpSocket, UdpSocket, u16),
    MavCan(Box<mavcan::MavCan>),
    Pcan(pcan::Pcan),
    #[cfg(target_os = "linux")]
    SocketCan(socketcan::SocketCan),
}
impl Driver {
    fn open(cfg: Config, replies: Sender<Reply>, stop: &Arc<AtomicBool>) -> io::Result<Self> {
        check_active(stop)?;
        let open_serial = |port: String, baud: u32| {
            serialport::new(port, baud)
                .timeout(Duration::from_millis(10))
                .open()
                .map_err(io::Error::from)
        };
        match cfg {
            Config::Slcan { port, baud, speed } => Ok(Self::Serial(slcan::Slcan::open(
                open_serial(port, baud)?,
                speed,
                replies,
                stop,
            )?)),
            Config::AutoSerial {
                port,
                baud,
                speed,
                options,
            } => {
                let mut serial = open_serial(port, baud)?;
                if mavcan::detect(&mut *serial, stop)? {
                    Ok(Self::MavCan(Box::new(mavcan::MavCan::serial(
                        serial,
                        options,
                        stop.clone(),
                    )?)))
                } else {
                    Ok(Self::Serial(slcan::Slcan::open(
                        serial, speed, replies, stop,
                    )?))
                }
            }
            Config::MavCan { endpoint, options } => Ok(Self::MavCan(Box::new(
                mavcan::MavCan::open(endpoint, options, stop.clone())?,
            ))),
            Config::Pcan {
                handle,
                speed,
                fd_timing,
            } => Ok(Self::Pcan(pcan::Pcan::open(
                handle, speed, fd_timing, stop,
            )?)),
            #[cfg(target_os = "linux")]
            Config::SocketCan { interface, fd } => {
                Ok(Self::SocketCan(socketcan::SocketCan::open(interface, fd)?))
            }
            #[cfg(not(target_os = "linux"))]
            Config::SocketCan { .. } => Err(io::Error::other("SocketCAN 仅支持 Linux")),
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

    fn kind(&self) -> Backend {
        match self {
            Self::Serial(_) => Backend::Slcan,
            Self::Udp(..) => Backend::Multicast,
            Self::MavCan(_) => Backend::MavCan,
            Self::Pcan(_) => Backend::Pcan,
            #[cfg(target_os = "linux")]
            Self::SocketCan(_) => Backend::SocketCan,
        }
    }
    fn connected(&self) -> bool {
        !matches!(self,Self::MavCan(d) if !d.connected())
    }
    fn control(&mut self, cmd: Control) -> io::Result<()> {
        match (self, cmd) {
            (Self::Serial(p), Control::Cli(q)) => p.cli(q),
            (Self::MavCan(p), Control::MavCan { bus, filtered }) => p.update(bus, filtered),
            _ => Err(io::Error::other("当前接口不支持此操作")),
        }
    }
    fn recv(&mut self, mut push: impl FnMut(Frame)) -> io::Result<()> {
        match self {
            Self::Serial(p) => return p.recv(push),
            Self::MavCan(p) => return p.recv(push),
            Self::Pcan(p) => return p.recv(push),
            #[cfg(target_os = "linux")]
            Self::SocketCan(p) => return p.recv(push),
            Self::Udp(rx, _, own) => {
                let mut buf = [0; 2048];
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
        if !f.valid() {
            return Err(io::Error::other("拒绝发送不合法的 CAN 帧"));
        }
        match self {
            Self::Serial(p) => p.send(f),
            Self::MavCan(p) => p.send(f),
            Self::Pcan(p) => p.send(f),
            #[cfg(target_os = "linux")]
            Self::SocketCan(p) => p.send(f),
            Self::Udp(_, tx, _) => tx.send(&capture::datagram(f)).map(|_| ()),
        }
    }
}

pub enum Event {
    Ready,
    Stamped { at: Instant, tx: bool, frame: Frame },
    BusChanged { bus: u8, filtered: bool },
    Failed(String),
    Dropped(u64),
}
// 切换通知与普通帧必须共用 FIFO。若队列已满，保留切换通知与确认帧，
// 同时继续观察取消标志，避免界面退出时阻塞在满队列上。
fn required(sink: &mpsc::SyncSender<Event>, stop: &AtomicBool, mut event: Event) -> bool {
    while !stop.load(Ordering::Acquire) {
        match sink.try_send(event) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Disconnected(_)) => return false,
            Err(mpsc::TrySendError::Full(e)) => {
                event = e;
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
    false
}
fn publish_batch(
    sink: &mpsc::SyncSender<Event>,
    stop: &AtomicBool,
    lost: &mut u64,
    change: Option<(u8, bool)>,
    frames: &mut Vec<Event>,
) -> bool {
    if let Some((bus, filtered)) = change {
        if *lost != 0 && !required(sink, stop, Event::Dropped(std::mem::take(lost))) {
            return false;
        }
        if !required(sink, stop, Event::BusChanged { bus, filtered }) {
            return false;
        }
        for event in frames.drain(..) {
            if !required(sink, stop, event) {
                return false;
            }
        }
    } else {
        for event in frames.drain(..) {
            if sink.try_send(event).is_err() {
                *lost += 1;
            }
        }
    }
    true
}
struct FinalWrites {
    frames: Vec<Frame>,
    deadline: Instant,
    result: Sender<io::Result<()>>,
}
impl FinalWrites {
    fn complete(self, driver: &mut Driver) {
        let result = self.frames.iter().try_for_each(|frame| {
            if Instant::now() >= self.deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "停止帧发送超时"));
            }
            driver.send(frame)
        });
        let _ = self.result.send(result);
    }
}
pub struct Connection {
    pub started_at: Instant,
    pub events: Receiver<Event>,
    pub outgoing: Sender<Frame>,
    pub controls: Sender<Control>,
    pub replies: Receiver<Reply>,
    stop: Arc<AtomicBool>,
    finish: Sender<FinalWrites>,
}

impl Connection {
    pub fn open(cfg: Config) -> Self {
        let started_at = Instant::now();
        let (sink, events) = mpsc::sync_channel(16384);
        let (outgoing, commands) = mpsc::channel();
        let (controls, actions) = mpsc::channel();
        let (report, replies) = mpsc::channel();
        let (finish, final_writes) = mpsc::channel::<FinalWrites>();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        thread::spawn(move || {
            let worker = || -> io::Result<()> {
                let mut driver = Driver::open(cfg, report.clone(), &cancelled)?;
                check_active(&cancelled)?;
                let _ = report.send(Reply::Backend(driver.kind()));
                let mut ready = false;
                let mut lost = 0;
                let mut received = Vec::new();
                'session: while !cancelled.load(Ordering::Acquire) {
                    if !ready && driver.connected() {
                        if sink.send(Event::Ready).is_err() {
                            return Ok(());
                        }
                        ready = true;
                    }
                    for cmd in actions.try_iter().take(8) {
                        if cancelled.load(Ordering::Acquire) {
                            break 'session;
                        }
                        if let Err(e) = driver.control(cmd) {
                            let _ = report.send(Reply::Error(e.to_string()));
                        }
                    }
                    for f in commands.try_iter().take(256) {
                        if cancelled.load(Ordering::Acquire) {
                            break 'session;
                        }
                        if !ready {
                            return Err(io::Error::other("等待 MAVCAN 对端时禁止发送 CAN 帧"));
                        }
                        driver.send(&f)?;
                        if sink
                            .try_send(Event::Stamped {
                                at: Instant::now(),
                                tx: true,
                                frame: f,
                            })
                            .is_err()
                        {
                            lost += 1;
                        }
                    }
                    if cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    match driver.recv(|frame| {
                        received.push(Event::Stamped {
                            at: Instant::now(),
                            tx: false,
                            frame,
                        })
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
                    let mut change = None;
                    if let Driver::MavCan(d) = &mut driver
                        && let Some(reply) = d.update_reply.take()
                    {
                        match reply {
                            Ok(pair) => change = Some(pair),
                            Err(reason) => {
                                // 回滚时不允许试切总线上已读取的帧进入旧会话。
                                received.clear();
                                let _ = report.send(Reply::Error(reason));
                            }
                        }
                    }
                    if !publish_batch(&sink, &cancelled, &mut lost, change, &mut received) {
                        break;
                    }
                    if lost > 0 && sink.try_send(Event::Dropped(lost)).is_ok() {
                        lost = 0;
                    }
                }
                // 只有明确要求的停机帧进入最后一批，未发的普通帧随命令队列一起丢弃。
                drop(commands);
                drop(actions);
                if let Ok(final_writes) = final_writes.try_recv() {
                    final_writes.complete(&mut driver);
                }
                Ok(())
            };
            if let Err(e) = worker()
                && !cancelled.load(Ordering::Acquire)
            {
                let _ = sink.send(Event::Failed(e.to_string()));
            }
        });
        Self {
            started_at,
            events,
            outgoing,
            controls,
            replies,
            stop,
            finish,
        }
    }

    /// 取消原有发送队列并限时发送停机/释放帧。成功只代表驱动已接收，不代表对端已执行。
    pub fn finish(&self, frames: Vec<Frame>) -> io::Result<()> {
        if self.stop.load(Ordering::Acquire) {
            return Err(io::Error::other("连接已停止"));
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        let (result, ack) = mpsc::channel();
        self.finish
            .send(FinalWrites {
                frames,
                deadline,
                result,
            })
            .map_err(|_| io::Error::other("适配器连接已关闭"))?;
        self.stop.store(true, Ordering::Release);
        ack.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => {
                    io::Error::new(io::ErrorKind::TimedOut, "适配器停止超时，无法确认设备状态")
                }
                mpsc::RecvTimeoutError::Disconnected => {
                    io::Error::other("适配器连接中断，无法确认设备状态")
                }
            })?
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_fifo_preserves_old_boundary_and_first_new_frame() {
        let (tx, rx) = mpsc::sync_channel(1);
        let stamp = |id| Event::Stamped {
            at: Instant::now(),
            tx: false,
            frame: Frame::new(id, vec![0xc0]),
        };
        tx.send(stamp(1)).unwrap();
        let mut new_frames = vec![stamp(2)];
        let thread = thread::spawn(move || {
            let mut lost = 8;
            assert!(publish_batch(
                &tx,
                &AtomicBool::new(false),
                &mut lost,
                Some((2, false)),
                &mut new_frames
            ));
            assert_eq!(lost, 0);
        });
        let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let Event::Stamped {
            at: before, frame, ..
        } = next()
        else {
            panic!()
        };
        assert_eq!(frame.id, 1);
        assert!(matches!(next(), Event::Dropped(8)));
        assert!(matches!(
            next(),
            Event::BusChanged {
                bus: 2,
                filtered: false
            }
        ));
        let Event::Stamped {
            at: after, frame, ..
        } = next()
        else {
            panic!()
        };
        assert!(after >= before);
        assert_eq!(frame.id, 2);
        thread.join().unwrap();
    }

    #[test]
    fn cancelled_handshake_does_not_send_a_serial_command() {
        let mut mock = std::io::Cursor::new(vec![]);
        let stop = AtomicBool::new(true);
        assert_eq!(
            command(&mut mock, "S8", &stop).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(mock.get_ref().is_empty());
    }

    #[test]
    fn full_fifo_can_cancel_without_gui_drain() {
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(Event::Ready).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = stop.clone();
        let h = thread::spawn(move || {
            required(
                &tx,
                &worker,
                Event::BusChanged {
                    bus: 1,
                    filtered: false,
                },
            )
        });
        stop.store(true, Ordering::Release);
        assert!(!h.join().unwrap());
        assert!(matches!(rx.try_recv(), Ok(Event::Ready)));
        assert!(rx.try_recv().is_err());
    }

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

#[cfg(test)]
mod fd_tests {
    use super::*;
    #[test]
    fn slcan_dlc_round_trip_and_timestamps() {
        for fd in [false, true] {
            for extended in [false, true] {
                for n in DLC_LENGTHS {
                    if !fd && n > 8 {
                        continue;
                    }
                    let f = Frame {
                        id: if extended { 0x14015533 } else { 0x323 },
                        data: vec![0x7f; n],
                        extended,
                        fd,
                    };
                    let line = slcan_line(&f);
                    assert_eq!(parse_slcan(line.trim_end().as_bytes()), Some(f.clone()));
                    assert_eq!(
                        parse_slcan(format!("{}01AF", line.trim_end()).as_bytes()),
                        Some(f)
                    );
                }
            }
        }
    }
}
