//! 好盈专用服务使用其 DSDL 中的枚举值。频率 0 Hz 对应 RATE_0HZ = 9。
use super::{Header, Monitor, Row, broadcast};
use std::collections::BTreeMap;

pub const BAUDS: [u32; 6] = [1_000_000, 500_000, 250_000, 200_000, 100_000, 50_000];
pub const RATES: [u16; 9] = [500, 250, 200, 100, 50, 20, 10, 1, 0];
#[derive(Default)]
pub struct Esc {
    pub last: f64,
    pub rpm_at: Option<f64>,
    pub power_at: Option<f64>,
    pub temperatures_at: Option<f64>,
    pub throttle: Option<u8>,
    pub rpm: Option<u16>,
    pub pwm: Option<u16>,
    pub ccw: Option<bool>,
    pub analog: Option<bool>,
    pub temperature: Option<u8>,
    pub voltage: Option<f32>,
    pub current: Option<f32>,
    pub temperatures: Option<[u8; 3]>,
}
#[derive(Default)]
pub struct Hobbywing {
    pub units: BTreeMap<u8, Esc>,
    pub discovery: bool,
    next: f64,
    pending: Option<Change>,
    pub notice: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Throttle(u8),
    Node(u8),
    Baud(u32),
    CounterClockwise(bool),
    Pwm(bool),
    Rate(u16, u16),
}

impl Setting {
    pub fn label(self) -> String {
        match self {
            Self::Throttle(v) => format!("油门通道 {v}"),
            Self::Node(v) => format!("节点 ID {v}"),
            Self::Baud(v) => format!("CAN 波特率 {v}"),
            Self::CounterClockwise(b) => format!("方向 {}", if b { "CCW" } else { "CW" }),
            Self::Pwm(b) => format!("油门来源 {}", if b { "PWM" } else { "CAN" }),
            Self::Rate(id, hz) => format!("消息 {id} 的上报频率 {hz} Hz"),
        }
    }
    fn payload(self, node: u8, esc: &Esc) -> Result<(u8, Vec<u8>), &'static str> {
        Ok(match self {
            Self::Throttle(ch) if (1..=32).contains(&ch) => (210, vec![node, ch]),
            Self::Node(next) if (1..=127).contains(&next) => {
                let channel = esc
                    .throttle
                    .filter(|v| (1..=32).contains(v))
                    .ok_or("需先查询油门通道")?;
                (210, vec![next, channel])
            }
            Self::Baud(baud) => {
                let id = BAUDS.iter().position(|b| *b == baud).ok_or("无效波特率")?;
                (211, vec![id as u8])
            }
            Self::CounterClockwise(ccw) => (213, vec![u8::from(ccw)]),
            Self::Pwm(pwm) => (215, vec![u8::from(pwm)]),
            Self::Rate(kind, hz) if (20050..=20052).contains(&kind) => {
                let rate = RATES.iter().position(|v| *v == hz).ok_or("无效频率")? as u8 + 1;
                let [lo, hi] = kind.to_le_bytes();
                (214, vec![1, lo, hi, rate])
            }
            _ => return Err("设置值超出好盈协议范围"),
        })
    }
}

struct Change {
    header: Header,
    tid: u8,
    setting: Setting,
    deadline: f64,
    bytes: Vec<u8>,
}

impl Hobbywing {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn apply(&mut self, m: &mut Monitor, id: u8, setting: Setting) -> Result<(), &'static str> {
        let source = m.local.ok_or("请先应用本地节点 ID")?;
        if self.busy() {
            return Err("上一个请求仍在等待回复");
        }
        if source == id || !(1..=127).contains(&id) {
            return Err("目标节点无效");
        }
        if let Setting::Node(next) = setting
            && (next == source || m.nodes.contains_key(&next) || self.units.contains_key(&next))
        {
            return Err("新节点 ID 已在使用");
        }
        let esc = self.units.get(&id).ok_or("未检测到该好盈电调")?;
        if m.now - esc.last > 5. {
            return Err("电调数据已超时，请先重新发现");
        }
        let (service, bytes) = setting.payload(id, esc)?;
        let header = Header::service(source, id, service, true, 20);
        let tid = m.queue(header, &bytes);
        self.pending = Some(Change {
            header,
            tid,
            setting,
            deadline: m.now + 2.,
            bytes,
        });
        self.notice = format!("已请求 #{} 设置{}，等待回复", id, setting.label());
        Ok(())
    }
    pub fn query(&mut self, m: &mut Monitor) {
        let Some(source) = m.local else { return };
        broadcast(m, 20013, &[0]);
        for (&dst, unit) in &self.units {
            if dst != source && dst != 0 && m.now - unit.last <= 5. {
                m.queue(Header::service(source, dst, 242, true, 20), &[0]);
            }
        }
        self.next = m.now + 0.5;
    }
    pub(super) fn tick(&mut self, m: &mut Monitor) {
        if m.local.is_none() {
            self.discovery = false;
        }
        if self.discovery && m.now >= self.next {
            self.query(m);
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.deadline <= m.now || Some(p.header.source) != m.local)
        {
            self.notice = "未收到设置回复，请重新查询设备确认。".into();
            self.pending = None;
        }
    }
    pub(super) fn receive(&mut self, m: &Monitor, r: &Row) {
        let b = &r.payload;
        let h = r.h;
        let id = h.source;
        if id == 0 {
            return;
        }
        match (h.dest, h.kind, b.len()) {
            (None, 20013, 2) => {
                let unit = self.units.entry(id).or_default();
                unit.throttle = Some(b[1]);
                unit.last = r.t;
            }
            (None, 20050, 6) => {
                let unit = self.units.entry(id).or_default();
                unit.rpm_at = Some(r.t);
                unit.rpm = Some(u16::from_le_bytes([b[0], b[1]]));
                unit.pwm = Some(u16::from_le_bytes([b[2], b[3]]));
                unit.ccw = Some(b[5] & 64 != 0);
                unit.last = r.t;
            }
            (None, 20051, 5) => {
                let unit = self.units.entry(id).or_default();
                unit.power_at = Some(r.t);
                unit.voltage = Some(i16::from_le_bytes([b[0], b[1]]) as f32 * 0.1);
                unit.current = Some(i16::from_le_bytes([b[2], b[3]]) as f32 * 0.1);
                unit.temperature = Some(b[4]);
                unit.last = r.t;
            }
            (None, 20052, 3) => {
                let unit = self.units.entry(id).or_default();
                unit.temperatures_at = Some(r.t);
                unit.temperatures = Some([b[0], b[1], b[2]]);
                unit.last = r.t;
            }
            (Some(_), 242, 7) if !h.request => {
                let unit = self.units.entry(id).or_default();
                unit.ccw = Some(b[0] & 128 != 0);
                unit.analog = Some(b[0] & 64 != 0);
                let ch = b[0] & 63;
                if ch != 0 {
                    unit.throttle = Some(ch);
                }
                unit.last = r.t;
            }
            (Some(dst), _, _) if !h.request && m.local == Some(dst) => {
                let Some(req) = self.pending.as_ref() else {
                    return;
                };
                if req.header.source != dst
                    || req.header.kind != h.kind
                    || req.tid != r.tid
                    || (req.header.dest != Some(id) && req.setting != Setting::Node(id))
                    || r.t >= req.deadline
                {
                    return;
                }
                let matched = if h.kind == 211 {
                    b.is_empty()
                } else {
                    *b == req.bytes
                };
                self.notice = format!(
                    "节点 #{} · {} · {}",
                    id,
                    req.setting.label(),
                    if matched {
                        "收到设备确认"
                    } else {
                        "回复与请求不符，请重新查询"
                    }
                );
                self.pending = None;
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::{row, unhex};
    #[test]
    fn one_status_stream_does_not_refresh_another() {
        let mut hw = Hobbywing::default();
        let m = Monitor::default();
        let mut rpm = row(20050, "340000000000");
        rpm.t = 1.;
        hw.receive(&m, &rpm);
        let mut power = row(20051, "0000000000");
        power.t = 9.;
        hw.receive(&m, &power);
        assert_eq!(hw.units[&51].rpm_at, Some(1.));
        assert_eq!(hw.units[&51].power_at, Some(9.));
        assert_eq!(hw.units[&51].temperatures_at, None);
    }
    #[test]
    fn all_settings_match_vendor_dsdl() {
        let e = Esc {
            throttle: Some(4),
            ..Default::default()
        };
        assert_eq!(
            Setting::Rate(20052, 10).payload(5, &e).unwrap(),
            (214, unhex("01544e07"))
        );
        assert_eq!(
            Setting::Rate(20051, 0).payload(5, &e).unwrap(),
            (214, unhex("01534e09"))
        );
        assert_eq!(
            Setting::Node(25).payload(5, &e).unwrap(),
            (210, vec![25, 4])
        );
        assert_eq!(
            Setting::Throttle(6).payload(5, &e).unwrap(),
            (210, vec![5, 6])
        );
        assert_eq!(
            Setting::Baud(500000).payload(5, &e).unwrap(),
            (211, vec![1])
        );
        assert_eq!(
            Setting::CounterClockwise(true).payload(5, &e).unwrap(),
            (213, vec![1])
        );
        assert_eq!(Setting::Pwm(false).payload(5, &e).unwrap(), (215, vec![0]));
    }
    #[test]
    fn accept_only_matching_change_reply() {
        let mut hw = Hobbywing::default();
        let mut m = Monitor::default();
        let mut status = row(242, "d8000000000000");
        status.h = Header::service(51, 127, 242, false, 20);
        hw.receive(&m, &status);
        assert_eq!(hw.units[&51].throttle, Some(24));
        assert!(hw.apply(&mut m, 51, Setting::Throttle(12)).is_err());
        m.activate(127);
        hw.apply(&mut m, 51, Setting::Throttle(12)).unwrap();
        let mut reply = row(210, "330c");
        reply.h = Header::service(51, 126, 210, false, 20);
        hw.receive(&m, &reply);
        assert!(hw.busy());
        reply.h.dest = Some(127);
        hw.receive(&m, &reply);
        assert!(!hw.busy());
        assert!(hw.notice.contains("设备确认"));
    }
}
