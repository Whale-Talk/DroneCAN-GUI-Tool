//! TCP ↔ uavcan.tunnel.Targetted。单客户端、非阻塞 I/O，限制每次 tick 的发送工作量。
//! 默认仅监听本机，只有用户明确启用转发且有客户端连接时才访问 UART。
use super::{Monitor, Row, broadcast};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

const TUNNEL: u16 = 3001;
const LIMIT: usize = 65_536;
#[derive(Default)]
struct Ubx {
    bytes: Vec<u8>,
}
impl Ubx {
    fn frames(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.bytes.extend(data);
        let mut out = Vec::new();
        loop {
            let Some(i) = self.bytes.iter().position(|v| *v == 0xb5) else {
                self.bytes.clear();
                break;
            };
            self.bytes.drain(..i);
            if self.bytes.len() < 6 {
                break;
            }
            let size = u16::from_le_bytes([self.bytes[4], self.bytes[5]]) as usize;
            if self.bytes[1] != 0x62 || size > 4096 {
                self.bytes.remove(0);
                continue;
            }
            let end = 6 + size;
            if self.bytes.len() < end + 2 {
                break;
            }
            let mut a = 0_u8;
            let mut b = 0_u8;
            for &byte in &self.bytes[2..end] {
                a = a.wrapping_add(byte);
                b = b.wrapping_add(a);
            }
            if self.bytes[end..end + 2] != [a, b] {
                self.bytes.remove(0);
                continue;
            }
            out.push(self.bytes.drain(..end + 2).collect());
        }
        out
    }
    fn baud(frame: &[u8]) -> Option<u32> {
        if frame.len() != 28 || frame[2..4] != [6, 0] {
            return None;
        }
        let b = u32::from_le_bytes(frame[14..18].try_into().ok()?);
        (1..=0xff_ffff).contains(&b).then_some(b)
    }
    fn describe(frame: &[u8]) -> String {
        match &frame[2..4] {
            [6, 0] => format!(
                "CFG-PRT  串口 {}  波特率 {:?}",
                frame.get(6).unwrap_or(&0),
                Self::baud(frame).unwrap_or(0)
            ),
            [5, typ] if frame.len() == 10 => format!(
                "{}  {:02X}/{:02X}",
                if *typ == 1 { "ACK" } else { "NAK" },
                frame[6],
                frame[7]
            ),
            _ => format!("UBX {:02X}/{:02X}  {} B", frame[2], frame[3], frame.len()),
        }
    }
}

fn packet(node: u8, serial: i8, lock: bool, baud: u32, data: &[u8]) -> Vec<u8> {
    // 协议 2=GPS_GENERIC，随后为 uint7、int5、uint4 与 uint24。
    let mut b = vec![
        2,
        (node << 1) | u8::from(serial < 0),
        ((serial as u8 & 15) << 4) | u8::from(lock),
    ];
    b.extend(&baud.to_le_bytes()[..3]);
    b.extend(data);
    b
}

#[derive(Default)]
pub struct Tunnel {
    listener: Option<TcpListener>,
    client: Option<TcpStream>,
    pub peer: Option<SocketAddr>,
    pub target: u8,
    pub device: i8,
    pub lock: bool,
    pub baud: u32,
    pub ubx: bool,
    pub rx: u64,
    pub tx: u64,
    pub notice: String,
    pub trace: VecDeque<String>,
    last_send: f64,
    last_data: f64,
    next_write: f64,
    from_device: Ubx,
    from_client: Ubx,
    write_queue: VecDeque<u8>,
    pending: VecDeque<Vec<u8>>,
    queued: usize,
    active_local: Option<u8>,
    released: bool,
    eof: bool,
}
impl Tunnel {
    pub fn listening(&self) -> bool {
        self.listener.is_some()
    }
    pub fn bind(
        &mut self,
        m: &Monitor,
        target: u8,
        addr: SocketAddr,
        device: i8,
    ) -> Result<(), String> {
        if self.listening() {
            return Err("已在监听".into());
        }
        let local = m.local.ok_or("需要本地节点 ID")?;
        if !(1..=127).contains(&target) || target == local || !(-1..=15).contains(&device) {
            return Err("目标节点或 UART 编号无效".into());
        }
        let l = TcpListener::bind(addr).map_err(|e| format!("监听失败：{e}"))?;
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
        self.listener = Some(l);
        self.active_local = Some(local);
        self.target = target;
        self.device = device;
        self.last_data = m.now;
        self.rx = 0;
        self.tx = 0;
        self.trace.clear();
        self.notice = format!("正在监听 {addr}，目标 #{target}");
        Ok(())
    }

    fn disconnect(&mut self, m: &mut Monitor) {
        if self.client.is_some() && self.active_local == m.local && !self.released {
            broadcast(m, TUNNEL, &packet(self.target, self.device, false, 0, &[]));
        }
        self.client = None;
        self.peer = None;
        self.eof = false;
        self.queued = 0;
        self.pending.clear();
        self.write_queue.clear();
        self.from_device.bytes.clear();
        self.from_client.bytes.clear();
    }
    pub fn stop(&mut self, m: &mut Monitor) {
        self.disconnect(m);
        self.listener = None;
        self.active_local = None;
        self.notice = "转发已停止".into();
    }
    fn trace(&mut self, dir: &str, f: &[u8]) {
        if self.trace.len() >= 30 {
            self.trace.pop_front();
        }
        self.trace.push_back(format!("{dir}  {}", Ubx::describe(f)));
    }
    pub(super) fn receive(&mut self, m: &mut Monitor, r: &Row) {
        let b = &r.payload;
        if self.client.is_none()
            || r.h.source != self.target
            || !(6..=126).contains(&b.len())
            || Some(b[1] >> 1) != self.active_local
            || self.active_local != m.local
        {
            return;
        }
        let data = &b[6..];
        if self.write_queue.len() + data.len() > LIMIT {
            self.stop(m);
            self.notice = "TCP 客户端读取过慢，已断开".into();
            return;
        }
        self.write_queue.extend(data);
        if !data.is_empty() {
            self.last_data = r.t;
        }
        if self.ubx {
            for frame in self.from_device.frames(data) {
                self.trace("设备 → TCP", &frame);
            }
        }
    }

    pub(super) fn tick(&mut self, m: &mut Monitor) {
        if !self.listening() {
            return;
        }
        if m.local.is_none() || self.active_local != m.local || m.now - self.last_data > 120. {
            self.stop(m);
            self.notice = "转发会话已结束或空闲超过 120 秒".into();
            return;
        }
        if let Err(e) = self.pump(m) {
            self.disconnect(m);
            self.notice = format!("客户端断开，继续监听 · {e}");
        }
    }
    fn pump(&mut self, m: &mut Monitor) -> io::Result<()> {
        if self.client.is_none() {
            match self.listener.as_ref().unwrap().accept() {
                Ok((socket, addr)) => {
                    socket.set_nonblocking(true)?;
                    socket.set_nodelay(true)?;
                    self.client = Some(socket);
                    self.peer = Some(addr);
                    self.last_data = m.now;
                    self.last_send = -1.;
                    self.next_write = m.now;
                    self.rx = 0;
                    self.tx = 0;
                    self.released = true;
                    self.notice = format!("连接 {addr} → 节点 #{}", self.target);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        for _ in 0..8 {
            if self.write_queue.is_empty() {
                break;
            }
            let (bytes, _) = self.write_queue.as_slices();
            match self.client.as_mut().unwrap().write(bytes) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => {
                    self.rx += n as u64;
                    self.write_queue.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        if !self.ubx {
            self.from_client.bytes.clear();
            self.from_device.bytes.clear();
        }
        for _ in 0..8 {
            if self.eof || self.queued >= LIMIT - 8192 {
                break;
            }
            let mut data = [0u8; 120];
            match self.client.as_mut().unwrap().read(&mut data) {
                // 同一轮可能先读到完整配置，再收到 FIN。必须先转发已收字节。
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(n) => {
                    self.last_data = m.now;
                    if self.ubx {
                        for frame in self.from_client.frames(&data[..n]) {
                            self.queued += frame.len();
                            self.pending.push_back(frame);
                        }
                    } else {
                        self.queued += n;
                        self.pending.push_back(data[..n].to_vec());
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        for _ in 0..8 {
            if m.now < self.next_write {
                break;
            }
            let Some(bytes) = self.pending.pop_front() else {
                break;
            };
            self.queued -= bytes.len();
            if self.ubx && self.baud > 0 {
                self.next_write = m.now + bytes.len() as f64 * 10. / self.baud as f64;
            }
            for chunk in bytes.chunks(120) {
                broadcast(
                    m,
                    TUNNEL,
                    &packet(self.target, self.device, self.lock, self.baud, chunk),
                );
            }
            if self.ubx && bytes.len() >= 8 && bytes[..2] == [0xb5, 0x62] {
                self.trace("TCP → 设备", &bytes);
                // 必须先按旧波特率送完整条 CFG-PRT，再同步后续串口速率。
                if let Some(rate) = Ubx::baud(&bytes) {
                    self.baud = rate;
                }
            }
            self.tx += bytes.len() as u64;
            self.last_send = m.now;
            self.released = !self.lock;
        }
        if self.eof && self.pending.is_empty() {
            self.disconnect(m);
            self.notice = "客户端已断开，继续监听。".into();
            return Ok(());
        }
        if m.now - self.last_send >= 0.5 || self.released == self.lock {
            broadcast(
                m,
                TUNNEL,
                &packet(self.target, self.device, self.lock, self.baud, &[]),
            );
            self.last_send = m.now;
            self.released = !self.lock;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::{row, unhex};
    use std::{net::Ipv4Addr, time::Duration};
    #[test]
    fn serial_header_and_ubx_validation() {
        assert_eq!(
            packet(73, -1, true, 230400, &[0x99, 0x12, 0x34]),
            unhex("0293f1008403991234")
        );
        let mut ubx = Ubx::default();
        let ack = unhex("b5620501020006000e37");
        assert!(ubx.frames(&[0x02, 0xb5, 0x01, 0xb5]).is_empty());
        assert_eq!(ubx.frames(&ack[1..]), std::slice::from_ref(&ack));
        let mut bad = ack.clone();
        bad[8] = 0;
        assert_eq!(ubx.frames(&[bad, ack.clone()].concat()), [ack]);
    }
    #[test]
    fn tcp_fin_does_not_discard_last_packet() {
        let mut m = Monitor::default();
        m.activate(127);
        let mut tube = Tunnel::default();
        tube.bind(&m, 51, SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), -1)
            .unwrap();
        let addr = tube.listener.as_ref().unwrap().local_addr().unwrap();
        let mut peer = TcpStream::connect(addr).unwrap();
        peer.write_all(b"Z").unwrap();
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        for _ in 0..100 {
            tube.tick(&mut m);
            if tube.tx > 0 && tube.peer.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(tube.tx, 1);
        assert!(tube.listening() && tube.peer.is_none());
        assert!(m.pending.iter().any(|f| f.data.get(6) == Some(&b'Z')));
    }
    #[test]
    fn local_tcp_round_trip_without_can_hardware() {
        let mut m = Monitor::default();
        m.activate(127);
        let mut t = Tunnel::default();
        t.bind(&m, 51, SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), -1)
            .unwrap();
        let mut client =
            TcpStream::connect(t.listener.as_ref().unwrap().local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client.write_all(b"A").unwrap();
        for _ in 0..100 {
            t.tick(&mut m);
            if t.tx == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(t.tx, 1);
        let mut reply = row(3001, "");
        reply.payload = packet(127, -1, false, 0, b"AB");
        t.receive(&mut m, &reply);
        t.tick(&mut m);
        let mut received = [0; 2];
        client.read_exact(&mut received).unwrap();
        assert_eq!(&received, b"AB");
        m.now = 125.;
        t.tick(&mut m);
        assert!(!t.listening());
    }
}
