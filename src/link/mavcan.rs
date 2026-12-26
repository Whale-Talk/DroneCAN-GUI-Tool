//! MAVLink 2 的 CAN_FRAME / CANFD_FRAME 桥接。与 pydronecan 约定一致，
//! CAN 数据帧的总线号从 0 起，转发命令和筛选命令却从 1 起。
use super::{
    Arc, AtomicBool, Duration, Frame, Instant, Read, SerialPort, UdpSocket, Write, check_active, io,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    time::{SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const SYSTEM: u8 = 250;
const COMPONENT: u8 = 189; // MAV_COMP_ID_MAVCAN
const COMMAND_LONG: u32 = 76;
const COMMAND_ACK: u32 = 77;
const CAN_FRAME: u32 = 386;
const CANFD_FRAME: u32 = 387;
const CAN_FILTER_MODIFY: u32 = 388;
const MAV_CMD_CAN_FORWARD: u16 = 32000;
// 上游 local_node.setup_filtering() 按类型排序，1 同时是 Allocation 和 GetNodeInfo。
const LOW_BANDWIDTH: [u16; 14] = [0, 1, 1, 5, 10, 11, 40, 45, 48, 341, 342, 343, 3001, 16383];
const SIGN_EPOCH: u64 = 1_420_070_400;
const MAVLINK_MAX_PACKET: usize = 280;

#[derive(Clone, Debug)]
pub enum Endpoint {
    Serial { port: String, baud: u32 },
    UdpListen(String),
    UdpOut(String),
    TcpOut(String),
    TcpListen(String),
}

#[derive(Clone)]
pub struct Options {
    pub bus: u8,
    pub target: u8,
    pub filtered: bool,
    // 此结构不派生 Debug，禁用明文口令记录；断开时清零密钥。
    key: Option<Zeroizing<[u8; 32]>>,
}
impl Options {
    pub fn new(bus: u8, target: u8, filtered: bool, passphrase: &str) -> io::Result<Self> {
        if !(1..=2).contains(&bus) {
            return Err(io::Error::other("MAVCAN 总线号应为 1 或 2"));
        }
        if !passphrase.is_ascii() {
            return Err(io::Error::other("MAVLink 签名口令须为 ASCII"));
        }
        let key = if passphrase.is_empty() {
            None
        } else {
            Some(Zeroizing::new(Sha256::digest(passphrase.as_bytes()).into()))
        };
        Ok(Self {
            bus,
            target,
            filtered,
            key,
        })
    }
}

fn extra(id: u32) -> Option<u8> {
    Some(match id {
        0 => 50,
        1 => 124,
        30 => 39,
        COMMAND_LONG => 152,
        COMMAND_ACK => 143,
        CAN_FRAME => 132,
        CANFD_FRAME => 4,
        CAN_FILTER_MODIFY => 8,
        _ => return None,
    })
}
fn checksum(b: &[u8], extra: u8) -> u16 {
    b.iter().copied().chain([extra]).fold(0xffff, |crc, byte| {
        let mut tmp = byte ^ (crc as u8);
        tmp ^= tmp << 4;
        let t = tmp as u16;
        (crc >> 8) ^ (t << 8) ^ (t << 3) ^ (t >> 4)
    })
}

fn timestamp() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    now.as_secs().saturating_sub(SIGN_EPOCH) * 100_000 + now.subsec_micros() as u64 / 10
}

struct Signing {
    key: Zeroizing<[u8; 32]>,
    next: u64,
    streams: HashMap<(u8, u8, u8), u64>,
}
impl Signing {
    fn new(key: Zeroizing<[u8; 32]>) -> Self {
        Self {
            key,
            next: timestamp(),
            streams: HashMap::new(),
        }
    }
    fn mac(&self, bytes: &[u8]) -> [u8; 6] {
        let digest = Sha256::new()
            .chain_update(&self.key[..])
            .chain_update(bytes)
            .finalize();
        digest[..6].try_into().unwrap()
    }
    fn sign(&mut self, packet: &mut Vec<u8>, now: u64) {
        let ts = now.max(self.next);
        self.next = ts + 1;
        packet.push(0);
        packet.extend(&ts.to_le_bytes()[..6]);
        packet.extend(self.mac(packet));
    }
    fn verify(&mut self, packet: &[u8], sys: u8, comp: u8) -> bool {
        let tail = packet.len() - 13;
        let stream = (packet[tail], sys, comp);
        let mut bytes = [0; 8];
        bytes[..6].copy_from_slice(&packet[tail + 1..tail + 7]);
        let ts = u64::from_le_bytes(bytes);
        if self
            .streams
            .get(&stream)
            .map_or(ts + 6_000_000 < self.next, |&last| ts <= last)
        {
            return false;
        }
        if !bool::from(self.mac(&packet[..tail + 7]).ct_eq(&packet[tail + 7..])) {
            return false;
        }
        // 只接受已通过签名校验且时间戳单调增加的报文。
        self.streams.insert(stream, ts);
        self.next = self.next.max(ts + 1);
        true
    }
}

// 解码器只识别 MAVCAN 用到的消息，其他消息仍按声明的分包长度跳过。
struct Packet<'a> {
    sys: u8,
    comp: u8,
    id: u32,
    payload: &'a [u8],
    signed: bool,
}

fn packet(data: &[u8]) -> Option<Packet<'_>> {
    let v2 = data.first() == Some(&0xfd);
    let n = *data.get(1)? as usize;
    let header = if v2 { 10 } else { 6 };
    let end = header + n;
    let signed = v2 && *data.get(2)? == 1;
    if data.len() != end + 2 + if signed { 13 } else { 0 } || (v2 && data[2] > 1) {
        return None;
    }
    let (sys, comp, id) = if v2 {
        (
            data[5],
            data[6],
            u32::from_le_bytes([data[7], data[8], data[9], 0]),
        )
    } else if data[0] == 0xfe {
        (data[3], data[4], data[5] as u32)
    } else {
        return None;
    };
    if data[end..end + 2] != checksum(&data[1..end], extra(id)?).to_le_bytes() {
        return None;
    }
    Some(Packet {
        sys,
        comp,
        id,
        payload: &data[header..end],
        signed,
    })
}

#[derive(Default)]
struct Stream(Vec<u8>);
impl Stream {
    // 同时处理串口拆包、TCP 粘包以及一个 UDP 数据报内的多个帧。
    fn consume(&mut self, bytes: &[u8], mut process: impl FnMut(&[u8])) {
        self.0.extend_from_slice(bytes);
        let mut pos = 0;
        while self.0.len() - pos >= 3 {
            let b = &self.0[pos..];
            let size = match b[0] {
                0xfe => 8 + b[1] as usize,
                0xfd => 12 + b[1] as usize + if b[2] & 1 != 0 { 13 } else { 0 },
                _ => {
                    pos += 1;
                    continue;
                }
            };
            if b.len() < size {
                break;
            }
            if packet(&b[..size]).is_some() {
                process(&b[..size]);
                pos += size;
            } else {
                // 未知消息在长度有效时跳过，损坏的已知消息逐字节重同步。
                let id = if b[0] == 0xfe {
                    b[5] as u32
                } else {
                    u32::from_le_bytes([b[7], b[8], b[9], 0])
                };
                pos += if extra(id).is_some() { 1 } else { size };
            }
        }
        self.0.drain(..pos);
        debug_assert!(self.0.len() < MAVLINK_MAX_PACKET);
    }
}

pub(super) fn detect(port: &mut (impl Read + ?Sized), stop: &AtomicBool) -> io::Result<bool> {
    let start = Instant::now();
    let mut stream = Stream::default();
    let mut buf = [0; 1024];
    while start.elapsed() < Duration::from_millis(1100) {
        check_active(stop)?;
        match port.read(&mut buf) {
            Ok(n) => {
                let mut found = false;
                stream.consume(&buf[..n], |b| {
                    if let Some(p) = packet(b)
                        && matches!(p.id, 0 | 1 | 30 | CAN_FRAME | CANFD_FRAME)
                    {
                        found = true
                    }
                });
                if found {
                    return Ok(true);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => (),
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

struct Codec {
    bus: u8,
    target: u8,
    sequence: u8,
    filtered: Option<bool>,
    signing: Option<Signing>,
    forward_ack: Option<u8>,
}
impl Codec {
    fn new(opts: Options) -> Self {
        Self {
            bus: opts.bus,
            target: opts.target,
            sequence: 0,
            filtered: opts.filtered.then_some(true),
            signing: opts.key.map(Signing::new),
            forward_ack: None,
        }
    }
    fn encode(&mut self, id: u32, mut body: Vec<u8>) -> Vec<u8> {
        while body.len() > 1 && body.last() == Some(&0) {
            body.pop();
        }
        let mut out = vec![
            0xfd,
            body.len() as u8,
            self.signing.is_some() as u8,
            0,
            self.sequence,
            SYSTEM,
            COMPONENT,
        ];
        self.sequence = self.sequence.wrapping_add(1);
        out.extend(&id.to_le_bytes()[..3]);
        out.extend(&body);
        out.extend(checksum(&out[1..], extra(id).unwrap()).to_le_bytes());
        if let Some(sign) = &mut self.signing {
            sign.sign(&mut out, timestamp());
        }
        out
    }

    fn forward(&mut self) -> Vec<u8> {
        let mut body = vec![0; 33];
        body[..4].copy_from_slice(&(self.bus as f32).to_le_bytes());
        body[28..30].copy_from_slice(&MAV_CMD_CAN_FORWARD.to_le_bytes());
        body[30] = self.target;
        self.encode(COMMAND_LONG, body)
    }

    fn filter(&mut self) -> Option<Vec<u8>> {
        let enabled = self.filtered?;
        let mut body = vec![0; 37];
        if enabled {
            for (pair, id) in body[..32]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(LOW_BANDWIDTH)
            {
                pair.copy_from_slice(&id.to_le_bytes());
            }
            body[36] = LOW_BANDWIDTH.len() as u8;
        }
        body[32] = self.target;
        body[34] = self.bus;
        body[35] = 0; // CAN_FILTER_REPLACE
        Some(self.encode(CAN_FILTER_MODIFY, body))
    }

    fn frame(&mut self, f: &Frame) -> Vec<u8> {
        let id = f.id | ((f.extended as u32) << 31);
        let mut body = id.to_le_bytes().to_vec();
        body.extend([self.target, 0, self.bus - 1, f.data.len() as u8]);
        body.extend(&f.data);
        self.encode(if f.fd { CANFD_FRAME } else { CAN_FRAME }, body)
    }

    // 外层 Option 表示“是否确认了合法的 MAVLink 对端”，内层是本次可供界面消费的 CAN 帧。
    fn decode(&mut self, bytes: &[u8]) -> Option<Option<Frame>> {
        let p = packet(bytes)?;
        if (self.target > 0 && self.target != p.sys)
            || p.sys == 0
            || (p.sys == SYSTEM && p.comp == COMPONENT)
        {
            return None;
        }
        if let Some(signing) = &mut self.signing
            && (!p.signed || !signing.verify(bytes, p.sys, p.comp))
        {
            return None;
        }
        if matches!(p.id, 0 | 1 | 30) {
            return Some(None);
        }
        if p.id == COMMAND_ACK {
            // COMMAND_ACK 可省略尾部的零。只接受属于本工具的转发命令结果。
            if p.payload.len() < 2
                || p.payload[..2] != MAV_CMD_CAN_FORWARD.to_le_bytes()
                || p.payload.get(8).is_some_and(|&v| v != 0 && v != SYSTEM)
                || p.payload.get(9).is_some_and(|&v| v != 0 && v != COMPONENT)
            {
                return None;
            }
            let result = p.payload.get(2).copied().unwrap_or(0);
            if result != 5 {
                self.forward_ack = Some(result);
            }
            if result == 0 && self.target == 0 {
                self.target = p.sys;
            }
            return Some(None);
        }
        if !matches!(p.id, CAN_FRAME | CANFD_FRAME) {
            return None;
        }
        // MAVLink 2 发送方会截断末尾的零字节，包括 data 数组内部。
        let fd = p.id == CANFD_FRAME;
        if p.payload.len() > if fd { 72 } else { 16 } {
            return None;
        }
        let mut body = [0; 72];
        body[..p.payload.len()].copy_from_slice(p.payload);
        let id = u32::from_le_bytes(body[..4].try_into().ok()?);
        let len = body[7] as usize;
        if body[6] != self.bus - 1 || len > if fd { 64 } else { 8 } || id & 0x6000_0000 != 0 {
            return None;
        }
        let f = Frame {
            id: id & 0x1fff_ffff,
            extended: id >> 31 != 0,
            data: body[8..8 + len].to_vec(),
            fd,
        };
        if !f.valid() {
            return None;
        }
        if self.target == 0 {
            self.target = p.sys;
        }
        self.forward_ack = Some(0);
        Some(Some(f))
    }
}

enum Transport {
    Serial(Box<dyn SerialPort>),
    Udp(UdpSocket, Option<SocketAddr>),
    Tcp(TcpStream),
    TcpServer(TcpListener, Option<TcpStream>),
}

fn address(s: &str) -> io::Result<SocketAddr> {
    s.to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::other("找不到指定的 MAVCAN 主机"))
}

fn tcp(socket: TcpStream) -> io::Result<TcpStream> {
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(5)))?;
    socket.set_write_timeout(Some(Duration::from_millis(100)))?;
    Ok(socket)
}

impl Transport {
    fn open(ep: Endpoint) -> io::Result<Self> {
        Ok(match ep {
            Endpoint::Serial { port, baud } => Self::Serial(
                serialport::new(port, baud)
                    .timeout(Duration::from_millis(10))
                    .open()?,
            ),
            Endpoint::UdpListen(url) => {
                let sock = UdpSocket::bind(address(&url)?)?;
                sock.set_read_timeout(Some(Duration::from_millis(5)))?;
                Self::Udp(sock, None)
            }
            Endpoint::UdpOut(url) => {
                let peer = address(&url)?;
                let sock = UdpSocket::bind(if peer.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                })?;
                sock.connect(peer)?;
                sock.set_read_timeout(Some(Duration::from_millis(5)))?;
                Self::Udp(sock, Some(peer))
            }
            Endpoint::TcpOut(url) => Self::Tcp(tcp(TcpStream::connect_timeout(
                &address(&url)?,
                Duration::from_secs(3),
            )?)?),
            Endpoint::TcpListen(url) => {
                let listener = TcpListener::bind(address(&url)?)?;
                listener.set_nonblocking(true)?;
                Self::TcpServer(listener, None)
            }
        })
    }
    fn connected(&self) -> bool {
        !matches!(self, Self::Udp(_, None) | Self::TcpServer(_, None))
    }
    fn send(&mut self, b: &[u8]) -> io::Result<()> {
        match self {
            Self::Serial(s) => s.write_all(b),
            Self::Udp(s, Some(peer)) => s.send_to(b, *peer).map(|_| ()),
            Self::Tcp(s) | Self::TcpServer(_, Some(s)) => s.write_all(b),
            _ => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "MAVCAN 正在等待对端",
            )),
        }
    }
}

pub(super) struct MavCan {
    io: Transport,
    stream: Stream,
    codec: Codec,
    last: Option<Instant>,
    buf: Box<[u8]>,
    confirmed: bool,
    pending: Option<(u8, Option<bool>, Instant)>,
    pub(super) update_reply: Option<Result<(u8, bool), String>>,
    stop: Arc<AtomicBool>,
}
impl MavCan {
    pub fn open(ep: Endpoint, options: Options, stop: Arc<AtomicBool>) -> io::Result<Self> {
        check_active(&stop)?;
        Self::new(Transport::open(ep)?, options, stop)
    }
    pub fn serial(
        port: Box<dyn SerialPort>,
        options: Options,
        stop: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        Self::new(Transport::Serial(port), options, stop)
    }
    fn new(io: Transport, opts: Options, stop: Arc<AtomicBool>) -> io::Result<Self> {
        check_active(&stop)?;
        let mut this = Self {
            io,
            stream: Stream::default(),
            codec: Codec::new(opts),
            last: None,
            confirmed: false,
            pending: None,
            update_reply: None,
            stop,
            buf: vec![0; 65536].into_boxed_slice(),
        };
        this.poll_forward()?;
        Ok(this)
    }
    pub fn update(&mut self, bus: u8, filtered: bool) -> io::Result<()> {
        if !(1..=2).contains(&bus) {
            return Err(io::Error::other("MAVCAN 总线号错误"));
        }
        if !self.confirmed || self.pending.is_some() {
            return Err(io::Error::other("请等待上一次 CAN 转发请求回复"));
        }
        self.pending = Some((self.codec.bus, self.codec.filtered, Instant::now()));
        self.codec.forward_ack = None;
        self.codec.bus = bus;
        self.codec.filtered = Some(filtered);
        self.last = None;
        if let Err(e) = self.poll_forward() {
            self.restore();
            return Err(e);
        }
        Ok(())
    }
    fn restore(&mut self) {
        if let Some((old_bus, old_filter, _)) = self.pending.take() {
            self.codec.bus = old_bus;
            self.codec.filtered = old_filter;
            self.last = None;
        }
    }
    fn feedback(&mut self) -> io::Result<()> {
        if check_active(&self.stop).is_err() {
            return Ok(());
        }
        let expired = self
            .pending
            .as_ref()
            .is_some_and(|(_, _, sent)| sent.elapsed() > Duration::from_secs(3));
        match self.codec.forward_ack.take() {
            Some(0) if !expired => {
                self.confirmed = true;
                if self.pending.is_some() {
                    if let Some(pkt) = self.codec.filter() {
                        self.io.send(&pkt)?;
                    }
                    self.pending = None;
                    self.update_reply =
                        Some(Ok((self.codec.bus, self.codec.filtered.unwrap_or(false))));
                }
            }
            None if !expired => (),
            code => {
                let why = if expired {
                    "转发命令超时".to_string()
                } else {
                    format!("对端拒绝转发，MAV_RESULT={}", code.unwrap())
                };
                if self.pending.is_none() {
                    return Err(io::Error::other(why));
                }
                self.restore();
                self.update_reply = Some(Err(format!("{why}，已恢复先前配置并重新请求")));
            }
        }
        Ok(())
    }
    fn poll_forward(&mut self) -> io::Result<()> {
        if super::check_active(&self.stop).is_err() {
            return Ok(());
        }
        self.feedback()?;
        if self.io.connected()
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.io.send(&self.codec.forward())?;
            if self.pending.is_none()
                && let Some(pkt) = self.codec.filter()
            {
                self.io.send(&pkt)?
            }
            self.last = Some(Instant::now());
        }
        Ok(())
    }
    pub fn send(&mut self, f: &Frame) -> io::Result<()> {
        self.io.send(&self.codec.frame(f))
    }
    pub fn connected(&self) -> bool {
        self.io.connected() && self.confirmed
    }
    pub fn recv(&mut self, mut push: impl FnMut(Frame)) -> io::Result<()> {
        self.poll_forward()?;
        let n = match &mut self.io {
            Transport::Serial(p) => p.read(&mut self.buf[..2048])?,
            Transport::Udp(sock, peer) => {
                let (n, addr) = sock.recv_from(&mut self.buf)?;
                if peer.is_some_and(|p| p != addr) {
                    return Ok(());
                }
                self.stream.0.clear();
                self.stream.consume(&self.buf[..n], |bytes| {
                    if let Some(frame) = self.codec.decode(bytes) {
                        *peer = Some(addr);
                        if let Some(f) = frame {
                            push(f)
                        }
                    }
                });
                return self.poll_forward();
            }
            Transport::Tcp(s) | Transport::TcpServer(_, Some(s)) => {
                let n = s.read(&mut self.buf)?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "MAVCAN TCP 对端已断开",
                    ));
                }
                n
            }
            Transport::TcpServer(listener, stream) => {
                match listener.accept() {
                    Ok((socket, _)) => *stream = Some(tcp(socket)?),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => return Err(e),
                }
                return self.poll_forward();
            }
        };
        self.stream.consume(&self.buf[..n], |bytes| {
            if let Some(Some(f)) = self.codec.decode(bytes) {
                push(f)
            }
        });
        self.feedback()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TX_FORWARD: &str =
        "fd1f000000fabd4c00000000803f000000000000000000000000000000000000000000000000007d01e977";
    const TX_FILTER: &str = "fd25000000fabd84010000000100010005000a000b0028002d003000550156015701b90bff3f00000000010001000e3664";
    const TX_CAN: &str = "fd10000000fabd8201003355019401000008eb0d0000000000c0a032";
    const TX_FD: &str = "fd14000000fabd830100335501940100010c000102030405060708090a0b362f";
    const RX_CAN: &str = "fd10000000010182010033550194fabd0008eb0d0000000000c01d33";
    const RX_FD: &str = "fd14000000010183010033550194fabd010c000102030405060708090a0bf99f";
    const HEARTBEAT_V1: &str = "fe0900010100000000000203000403d014";
    const HEARTBEAT_V2: &str = "fd0900000001010000000000000002030004034ad7";
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
    fn options() -> Options {
        Options::new(1, 1, true, "").unwrap()
    }
    fn status() -> Frame {
        Frame::new(0x14015533, hex("eb0d0000000000c0"))
    }

    #[test]
    fn matches_pymavlink_ardupilotmega_vectors() {
        let mut c = Codec::new(options());
        assert_eq!(c.forward(), hex(TX_FORWARD));
        c.sequence = 0;
        assert_eq!(c.filter().unwrap(), hex(TX_FILTER));
        c.sequence = 0;
        assert_eq!(c.frame(&status()), hex(TX_CAN));
        assert_eq!(c.decode(&hex(RX_CAN)), Some(Some(status())));
        assert!(c.decode(&hex(RX_FD)).is_none());
        c.bus = 2;
        c.sequence = 0;
        let f = Frame {
            id: 0x14015533,
            data: (0..12).collect(),
            extended: true,
            fd: true,
        };
        assert_eq!(c.frame(&f), hex(TX_FD));
        assert_eq!(c.decode(&hex(RX_FD)), Some(Some(f)));
        c.bus = 1;
        c.target = 0;
        let actual = c
            .decode(&hex("fd0a000000010182010033550194fabd0008eb0dee5e"))
            .unwrap()
            .unwrap();
        assert_eq!(actual.data, [235, 13, 0, 0, 0, 0, 0, 0]);
        assert_eq!(c.target, 1);
    }

    #[test]
    fn signing_interoperability_and_replay_rejection() {
        let mut c = Codec::new(Options::new(1, 1, false, "sample").unwrap());
        let s = c.signing.as_mut().unwrap();
        s.next = 12_345_678;
        let mut pkt = hex("fd10010000fabd8201003355019401000008eb0d0000000000c0db36");
        s.sign(&mut pkt, 12_345_678);
        assert_eq!(
            pkt,
            hex(
                "fd10010000fabd8201003355019401000008eb0d0000000000c0db36004e61bc000000c41e75ef57b6"
            )
        );
        let signed = hex(
            "fd10010000010182010033550194fabd0008eb0d0000000000c06637004e61bc0000003a38bbf1a0fe",
        );
        let mut damaged = signed.clone();
        *damaged.last_mut().unwrap() ^= 1;
        assert!(c.decode(&damaged).is_none());
        assert!(c.decode(&hex(RX_CAN)).is_none());
        assert_eq!(c.decode(&signed), Some(Some(status())));
        assert!(c.decode(&signed).is_none());
    }

    #[test]
    fn fragmented_stream_and_crc_error() {
        let mut input = vec![0, 2, 3, 7];
        input.extend(hex(HEARTBEAT_V1));
        let mut damaged = hex(RX_CAN);
        damaged[13] ^= 1;
        input.extend(damaged);
        input.extend(hex(HEARTBEAT_V2));
        input.extend(hex(RX_CAN));
        let mut stream = Stream::default();
        let mut ids = vec![];
        for bytes in input.chunks(3) {
            stream.consume(bytes, |msg| ids.push(packet(msg).unwrap().id));
        }
        assert_eq!(ids, [0, 0, 386]);
    }

    #[test]
    fn localhost_udp_and_bus_filter_control() {
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut driver = MavCan::open(
            Endpoint::UdpOut(peer.local_addr().unwrap().to_string()),
            options(),
            Arc::default(),
        )
        .unwrap();
        let mut buf = [0; 300];
        let (n, addr) = peer.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], hex(TX_FORWARD));
        let n = peer.recv(&mut buf).unwrap();
        assert_eq!(packet(&buf[..n]).unwrap().id, CAN_FILTER_MODIFY);
        peer.send_to(&hex(RX_CAN), addr).unwrap();
        let mut frames = vec![];
        driver.recv(|f| frames.push(f)).unwrap();
        assert_eq!(frames, [status()]);
        driver.update(2, false).unwrap();
        let n = peer.recv(&mut buf).unwrap();
        assert_eq!(
            &packet(&buf[..n]).unwrap().payload[..4],
            &2f32.to_le_bytes()
        );
        assert!(driver.update_reply.is_none());
        peer.send_to(&hex("fd0a00000001014d0000007d000000000000fabdc855"), addr)
            .unwrap();
        driver.recv(|_| {}).unwrap();
        assert!(matches!(driver.update_reply, Some(Ok((2, false)))));
        let n = peer.recv(&mut buf).unwrap();
        let msg = packet(&buf[..n]).unwrap();
        assert_eq!(msg.id, CAN_FILTER_MODIFY);
        assert_eq!(msg.payload.len(), 35); // REPLACE 数量为零，末尾零字节省略
        assert_eq!(msg.payload[34], 2);
    }

    #[test]
    fn remote_rejection_and_timeout_restore_previous_bus() {
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let opts = Options::new(1, 1, false, "").unwrap();
        let mut driver = MavCan::open(
            Endpoint::UdpOut(peer.local_addr().unwrap().to_string()),
            opts,
            Arc::default(),
        )
        .unwrap();
        let mut buf = [0; 300];
        let (_, addr) = peer.recv_from(&mut buf).unwrap();
        assert!(!driver.connected());
        peer.send_to(&hex("fd0a00000001014d0000007d000000000000fabdc855"), addr)
            .unwrap();
        driver.recv(|_| {}).unwrap();
        assert!(driver.connected());
        driver.update(2, true).unwrap();
        peer.send_to(&hex("fd0a00000001014d0000007d020000000000fabd32ce"), addr)
            .unwrap();
        driver.recv(|_| {}).unwrap();
        assert!(matches!(driver.update_reply.take(), Some(Err(_))));
        assert_eq!(driver.codec.bus, 1);
        assert_eq!(driver.codec.filtered, None);
        driver.update(2, true).unwrap();
        driver.pending.as_mut().unwrap().2 = Instant::now() - Duration::from_secs(4);
        driver.poll_forward().unwrap();
        assert!(matches!(driver.update_reply.take(), Some(Err(_))));
        assert_eq!(driver.codec.bus, 1);
    }
    #[test]
    fn finish_sends_only_explicit_final_frames_then_closes() {
        use super::super::{Config, Connection, Event};
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let link = Connection::open(Config::MavCan {
            endpoint: Endpoint::UdpOut(peer.local_addr().unwrap().to_string()),
            options: Options::new(1, 1, false, "").unwrap(),
        });
        let mut buf = [0; 300];
        let (_, addr) = peer.recv_from(&mut buf).unwrap();
        peer.send_to(&hex("fd0a00000001014d0000007d000000000000fabdc855"), addr)
            .unwrap();
        assert!(matches!(
            link.events.recv_timeout(Duration::from_secs(2)),
            Ok(Event::Ready)
        ));
        link.finish(vec![status()]).unwrap();
        assert!(link.outgoing.send(status()).is_err());
        let n = peer.recv(&mut buf).unwrap();
        assert_eq!(packet(&buf[..n]).unwrap().id, CAN_FRAME);
        assert_eq!(&packet(&buf[..n]).unwrap().payload[8..], status().data);
    }

    #[test]
    fn cancelled_probe_skips_slcan_fallback_and_mavcan_enable() {
        let stop = Arc::new(AtomicBool::new(true));
        let mut serial = std::io::Cursor::new(hex(HEARTBEAT_V2));
        assert_eq!(
            detect(&mut serial, &stop).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(serial.position(), 0);
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_nonblocking(true).unwrap();
        let io = Transport::Udp(
            UdpSocket::bind("127.0.0.1:0").unwrap(),
            Some(peer.local_addr().unwrap()),
        );
        assert!(MavCan::new(io, options(), stop).is_err());
        assert_eq!(
            peer.recv(&mut [0; 300]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }
    #[test]
    fn first_receive_on_new_bus_follows_the_boundary() {
        use super::super::{Config, Connection, Control, Event};
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let link = Connection::open(Config::MavCan {
            endpoint: Endpoint::UdpOut(peer.local_addr().unwrap().to_string()),
            options: Options::new(1, 1, false, "").unwrap(),
        });
        let mut b = [0; 300];
        let (_, addr) = peer.recv_from(&mut b).unwrap();
        let next = || link.events.recv_timeout(Duration::from_secs(2)).unwrap();
        peer.send_to(&hex("fd0a00000001014d0000007d000000000000fabdc855"), addr)
            .unwrap();
        assert!(matches!(next(), Event::Ready));
        peer.send_to(&hex(RX_CAN), addr).unwrap();
        let Event::Stamped {
            at: old,
            frame,
            tx: false,
        } = next()
        else {
            panic!()
        };
        assert_eq!(frame, status());
        link.controls
            .send(Control::MavCan {
                bus: 2,
                filtered: false,
            })
            .unwrap();
        let (n, _) = peer.recv_from(&mut b).unwrap();
        assert_eq!(packet(&b[..n]).unwrap().payload[..4], 2f32.to_le_bytes());
        peer.send_to(&hex(RX_FD), addr).unwrap();
        assert!(matches!(
            next(),
            Event::BusChanged {
                bus: 2,
                filtered: false
            }
        ));
        let Event::Stamped {
            at: new,
            frame,
            tx: false,
        } = next()
        else {
            panic!()
        };
        assert!(frame.fd);
        assert!(old >= link.started_at && new > old);
    }
    #[test]
    fn localhost_tcp_forward_and_can() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let opts = Options::new(1, 1, false, "").unwrap();
        let mut driver = MavCan::open(
            Endpoint::TcpOut(server.local_addr().unwrap().to_string()),
            opts,
            Arc::default(),
        )
        .unwrap();
        let (mut peer, _) = server.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut b = vec![0; hex(TX_FORWARD).len()];
        peer.read_exact(&mut b).unwrap();
        assert_eq!(b, hex(TX_FORWARD));
        peer.write_all(&hex(RX_CAN)).unwrap();
        let mut received = vec![];
        let deadline = Instant::now() + Duration::from_secs(1);
        while received.is_empty() && Instant::now() < deadline {
            match driver.recv(|f| received.push(f)) {
                Ok(()) => (),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) => {}
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(received, [status()]);
    }
}
