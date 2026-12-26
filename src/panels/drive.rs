//! 广播控制只允许由本地节点的显式授权进入。切页、失焦、超时或外部命令都会撤销授权。
use super::{Monitor, Row, bits, broadcast, half};
use half::f16;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Output {
    Esc,
    Actuator,
}
#[derive(Default, Clone, Copy)]
pub struct ActuatorChannel {
    pub enabled: bool,
    pub id: u8,
    pub position: f32,
}
pub struct ActuatorStatus {
    pub t: f64,
    pub position: f32,
    pub force: f32,
    pub speed: f32,
    pub pct: u8,
}
pub struct EscStatus {
    pub t: f64,
    pub errors: u32,
    pub voltage: f32,
    pub current: f32,
    pub temperature: f32,
    pub rpm: i32,
    pub pct: u8,
}
#[derive(Clone)]
pub struct Source {
    pub id: u8,
    pub time: f64,
    pub command: Vec<i16>,
}

pub struct Drive {
    pub esc: [i16; 20],
    pub count: usize,
    pub frequency: u16,
    pub safety: bool,
    pub arming: bool,
    pub also_hobbywing: bool,
    pub actuator: [ActuatorChannel; 20],
    pub slots: usize,
    pub interval: f64,
    pub esc_status: BTreeMap<(u8, u8), EscStatus>,
    pub actuator_status: BTreeMap<(u8, u8), ActuatorStatus>,
    pub external: Option<Source>,
    pub act_source: Option<(u8, f64)>,
    running: Option<Output>,
    owner: Option<u8>,
    next: f64,
    expires: f64,
    last: f64,
    pub notice: String,
}

impl Default for Drive {
    fn default() -> Self {
        Self {
            esc: [0; 20],
            count: 4,
            frequency: 10,
            safety: false,
            arming: false,
            also_hobbywing: false,
            actuator: std::array::from_fn(|i| ActuatorChannel {
                enabled: false,
                id: (i % 16) as u8,
                position: 0.,
            }),
            slots: 4,
            interval: 0.1,
            esc_status: BTreeMap::new(),
            actuator_status: BTreeMap::new(),
            external: None,
            act_source: None,
            running: None,
            owner: None,
            next: 0.,
            expires: 0.,
            last: 0.,
            notice: String::new(),
        }
    }
}

// DSDL 的 int14 以低八位、高六位逐段传输，尾数组不带长度。
fn pack_esc(values: &[i16]) -> Vec<u8> {
    let mut data = vec![0u8; (values.len() * 14).div_ceil(8)];
    let mut cursor = 0;
    for value in values {
        for (chunk, n) in [(*value as u16, 8), ((*value as u16) >> 8, 6)] {
            for i in (0..n).rev() {
                data[cursor / 8] |= (((chunk >> i) & 1) as u8) << (7 - cursor % 8);
                cursor += 1;
            }
        }
    }
    data
}

fn scale(pct: i16) -> i16 {
    let v = pct.clamp(-100, 100) as i32;
    (v * if v < 0 { 8192 } else { 8191 } / 100) as i16
}

impl Drive {
    pub fn values(&self) -> Vec<i16> {
        self.esc
            .iter()
            .take(self.count)
            .copied()
            .map(scale)
            .collect()
    }
    pub fn value(&self, index: usize) -> i16 {
        scale(self.esc[index])
    }
    pub fn act_values(&self) -> Vec<(u8, f32)> {
        self.actuator
            .iter()
            .take(self.slots)
            .filter(|a| a.enabled)
            .map(|a| (a.id, a.position))
            .collect()
    }
    pub fn active(&self) -> Option<Output> {
        self.running
    }
    pub fn time_left(&self, now: f64) -> f64 {
        (self.expires - now).max(0.)
    }
    pub fn locked_by(&self, kind: Output, t: f64) -> Option<u8> {
        let source = match kind {
            Output::Esc => self.external.as_ref().map(|s| (s.id, s.time)),
            Output::Actuator => self.act_source,
        };
        source.filter(|(_, last)| t - *last < 2.).map(|(id, _)| id)
    }

    pub fn check(&self, kind: Output) -> Result<(), &'static str> {
        match kind {
            Output::Esc => {
                if !(4..=20).contains(&self.count) || !(1..=500).contains(&self.frequency) {
                    return Err("电调通道或频率超出范围");
                }
                if self.also_hobbywing && self.count > 8 {
                    return Err("好盈 RawCommand 最多允许 8 通道");
                }
            }
            Output::Actuator => {
                let values = self.act_values();
                if !(4..=20).contains(&self.slots) || !(0.01..=9.9).contains(&self.interval) {
                    return Err("执行器通道或间隔超出范围");
                }
                if !(1..=15).contains(&values.len()) {
                    return Err("每条 ArrayCommand 需启用 1 到 15 个通道");
                }
                let mut ids = [false; 16];
                for (id, value) in values {
                    if id >= 16 || !(-1.0..=1.0).contains(&value) {
                        return Err("无效的执行器 ID 或位置");
                    }
                    if ids[id as usize] {
                        return Err("同一 ID 不能重复启用");
                    }
                    ids[id as usize] = true;
                }
            }
        }
        Ok(())
    }

    pub fn start(&mut self, kind: Output, m: &Monitor) -> Result<(), &'static str> {
        if m.local.is_none() {
            return Err("请先连接设备并设置本地节点 ID");
        }
        if self.running.is_some() {
            return Err("已有广播任务，请先停止");
        }
        if self.locked_by(kind, m.now).is_some() {
            return Err("检测到外部控制，禁止同时发送");
        }
        self.check(kind)?;
        self.running = Some(kind);
        self.owner = m.local;
        self.expires = m.now + 15.;
        self.last = m.now;
        self.next = m.now;
        self.notice = "正在广播，15 秒后自动归零。".into();
        Ok(())
    }
    pub fn extend(&mut self, now: f64) {
        if self.running.is_some() && now < self.expires {
            self.expires = now + 15.;
        }
    }

    pub fn zero(&mut self) {
        self.esc.fill(0);
        for channel in &mut self.actuator {
            channel.position = 0.;
        }
        self.next = 0.;
    }
    /// “暂停”只保留待编辑的本地设定值，先发末尾零指令并撤销本次广播授权。
    /// 恢复时仍要求在界面再次确认，不能沿用 Safety / Armed 开关。
    pub fn pause(&mut self, m: &mut Monitor) {
        if self.running.is_none() {
            return;
        }
        let esc = self.esc;
        let act = self.actuator;
        self.stop(m);
        self.esc = esc;
        self.actuator = act;
        self.notice = "已暂停并保留本地给定，恢复广播前需重新确认。".into();
    }
    pub fn stop(&mut self, m: &mut Monitor) {
        self.zero();
        if let Some(kind) = self.running.take() {
            if m.local.is_some() && m.local == self.owner && self.locked_by(kind, m.now).is_none() {
                self.send(m, kind, true);
            }
            self.notice = "已停止广播并清零本地给定，设备状态请以反馈为准。".into();
        }
        self.owner = None;
        self.arming = false;
        self.safety = false;
    }
    pub(crate) fn interval_ms(&self) -> Option<u64> {
        self.running.map(|kind| match kind {
            Output::Esc => 1000 / u64::from(self.frequency.max(1)),
            Output::Actuator => (self.interval * 1000.) as u64,
        })
    }
    pub(super) fn tick(&mut self, m: &mut Monitor) {
        let Some(kind) = self.running else { return };
        if m.local.is_none()
            || m.local != self.owner
            || m.now < self.last
            || m.now >= self.expires
            || m.now - self.last > 0.75
            || self.locked_by(kind, m.now).is_some()
            || self.check(kind).is_err()
        {
            self.stop(m);
            return;
        }
        self.last = m.now;
        if m.now >= self.next {
            self.send(m, kind, false);
            let period = if kind == Output::Esc {
                1. / self.frequency as f64
            } else {
                self.interval
            };
            // 保留周期相位，跳过阻塞期间的发送机会，切勿在一帧里补发多组旧命令。
            self.next = if self.next > 0. && self.next + period > m.now {
                self.next + period
            } else {
                m.now + period
            };
        }
    }
    fn send(&self, m: &mut Monitor, kind: Output, stopping: bool) {
        match kind {
            Output::Esc => {
                let enable = if stopping { 0 } else { 255 };
                if self.safety {
                    broadcast(m, 20000, &[enable]);
                }
                if self.arming {
                    broadcast(m, 1100, &[enable]);
                }
                let data = pack_esc(&self.values());
                broadcast(m, 1030, &data);
                if self.also_hobbywing && self.count <= 8 {
                    broadcast(m, 20100, &data);
                }
            }
            Output::Actuator => {
                let mut data = Vec::new();
                for (id, value) in self.act_values().into_iter().take(15) {
                    data.extend([id, 0]);
                    data.extend(f16::from_f32(value).to_le_bytes());
                }
                if !data.is_empty() {
                    broadcast(m, 1010, &data);
                }
            }
        }
    }
    pub(super) fn receive(&mut self, m: &mut Monitor, r: &Row) {
        let b = &r.payload;
        let id = r.h.source;
        match r.h.kind {
            1034 if b.len() == 14 => {
                let rpm = ((bits(b, 80, 18) << 14) as i32) >> 14;
                self.esc_status.insert(
                    (id, bits(b, 105, 5) as u8),
                    EscStatus {
                        t: r.t,
                        errors: u32::from_le_bytes(b[..4].try_into().unwrap()),
                        voltage: half(u16::from_le_bytes([b[4], b[5]])),
                        current: half(u16::from_le_bytes([b[6], b[7]])),
                        temperature: half(u16::from_le_bytes([b[8], b[9]])) - 273.15,
                        rpm,
                        pct: bits(b, 98, 7) as u8,
                    },
                );
            }
            1011 if b.len() == 8 => {
                self.actuator_status.insert(
                    (id, b[0]),
                    ActuatorStatus {
                        t: r.t,
                        position: half(u16::from_le_bytes([b[1], b[2]])),
                        force: half(u16::from_le_bytes([b[3], b[4]])),
                        speed: half(u16::from_le_bytes([b[5], b[6]])),
                        pct: b[7] & 127,
                    },
                );
            }
            1030 | 20100 | 1010 => {
                let output = if r.h.kind == 1010 {
                    self.act_source = Some((id, r.t));
                    Output::Actuator
                } else {
                    let channels = (b.len() * 8 / 14).min(20);
                    let command = (0..channels)
                        .map(|i| ((bits(b, i * 14, 14) << 18) as i32 >> 18) as i16)
                        .collect();
                    self.external = Some(Source {
                        id,
                        time: r.t,
                        command,
                    });
                    Output::Esc
                };
                if self.running == Some(output) {
                    // 已有外部控制器，立即释放总线，不能再插入零帧干扰其控制。
                    self.running = None;
                    self.stop(m);
                    self.notice = format!("节点 #{id} 正在控制，已切换到监视模式。");
                }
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
    fn reference_esc_actuator_encoding() {
        let cmd = [-100, -50, 0, 50, 100].map(scale);
        assert_eq!(cmd, [-8192, -4096, 0, 4095, 8191]);
        assert_eq!(pack_esc(&cmd), unhex("00800300003fcfff7c"));
        let mut d = Drive::default();
        let mut m = Monitor::default();
        d.receive(&mut m, &row(1034, "83000000404e8045a85c79efdfbc"));
        let s = &d.esc_status[&(51, 15)];
        assert_eq!((s.rpm, s.errors, s.pct), (-4231, 131, 63));
        d.receive(&mut m, &row(1011, "04003e00b8004262"));
        assert_eq!(d.actuator_status[&(51, 4)].position, 1.5);
        d.actuator[1].enabled = true;
        d.actuator[1].position = 0.375;
        d.actuator[2] = ActuatorChannel {
            enabled: true,
            id: 4,
            position: -1.,
        };
        m.activate(90);
        d.start(Output::Actuator, &m).unwrap();
        d.tick(&mut m);
        let mut a = crate::wire::Assembler::default();
        let tr = m
            .pending
            .iter()
            .find_map(|f| a.feed(0., f).unwrap())
            .unwrap();
        assert_eq!(tr.payload, unhex("01000036040000bc"));
    }
    #[test]
    fn drive_cannot_rearm_or_replay_across_node_sessions() {
        let mut d = Drive {
            arming: true,
            safety: true,
            also_hobbywing: true,
            ..Default::default()
        };
        let mut m = Monitor::default();
        m.activate(127);
        d.esc[2] = 5;
        d.start(Output::Esc, &m).unwrap();
        assert!(d.start(Output::Esc, &m).is_err());
        d.tick(&mut m);
        assert_eq!(m.pending.len(), 4);
        assert_eq!(m.pending[0].data[0], 255);
        assert_eq!(m.pending[1].data[0], 255);
        m.pending.clear();
        for t in [0., 0.001, 0.05, 0.099] {
            m.now = t;
            d.tick(&mut m);
        }
        assert!(m.pending.is_empty());
        m.now = 0.65;
        d.tick(&mut m);
        d.tick(&mut m);
        assert_eq!(m.pending.len(), 4);
        m.pending.clear();
        d.stop(&mut m);
        d.stop(&mut m);
        assert_eq!(m.pending.len(), 4);
        for f in &m.pending {
            assert!(f.data[..f.data.len() - 1].iter().all(|v| *v == 0));
        }
        assert!(!d.safety && !d.arming);
        m.pending.clear();
        d.start(Output::Esc, &m).unwrap();
        m.stop();
        m.activate(126);
        d.tick(&mut m);
        assert!(d.active().is_none() && m.pending.is_empty());
    }
    #[test]
    fn pause_keeps_setpoints_but_cancels_publication_and_flags() {
        let mut d = Drive {
            arming: true,
            safety: true,
            ..Default::default()
        };
        let mut m = Monitor::default();
        m.activate(60);
        d.esc[0] = 42;
        d.start(Output::Esc, &m).unwrap();
        d.tick(&mut m);
        m.pending.clear();
        d.pause(&mut m);
        assert_eq!(d.esc[0], 42);
        assert!(d.active().is_none() && !d.safety && !d.arming);
        assert_eq!(m.pending.last().unwrap().data[..7], [0; 7]);
        m.pending.clear();
        m.now = 0.3;
        d.tick(&mut m);
        assert!(m.pending.is_empty());
    }
    #[test]
    fn actuator_duplicate_ids_and_limits_are_rejected() {
        let mut d = Drive {
            slots: 20,
            ..Default::default()
        };
        d.actuator[0].enabled = true;
        d.actuator[16].enabled = true;
        assert!(d.check(Output::Actuator).is_err());
        for ch in &mut d.actuator {
            ch.enabled = true;
        }
        assert!(d.check(Output::Actuator).is_err());
        d.slots = 15;
        assert!(d.check(Output::Actuator).is_ok());
        d.actuator[0].position = f32::NAN;
        assert!(d.check(Output::Actuator).is_err());
    }
    #[test]
    fn timeout_zero_and_external_interlock() {
        let mut d = Drive::default();
        let mut m = Monitor::default();
        assert!(d.start(Output::Esc, &m).is_err());
        m.activate(90);
        d.esc[0] = 10;
        d.start(Output::Esc, &m).unwrap();
        d.tick(&mut m);
        m.now = 16.;
        d.tick(&mut m);
        assert!(d.active().is_none());
        assert_eq!(m.pending.last().unwrap().data[..7], [0; 7]);
        d.start(Output::Esc, &m).unwrap();
        let mut r = row(1030, "00800300003fcfff7c");
        r.t = 16.;
        let len = m.pending.len();
        d.receive(&mut m, &r);
        d.tick(&mut m);
        assert_eq!(m.pending.len(), len);
        assert!(d.start(Output::Esc, &m).is_err());
        assert_eq!(d.external.unwrap().command, [-8192, -4096, 0, 4095, 8191]);
    }
}
