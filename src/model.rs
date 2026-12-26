//! 仅在完整的传输校验通过后更新节点状态。离线回放和真实总线使用同一处理路径。
use crate::wire::{Assembler, Frame, Header, Transfer, hex};
use half::f16;
use std::collections::{BTreeMap, VecDeque};

#[derive(Default, Clone)]
pub struct Node {
    pub id: u8,
    pub name: String,
    pub software: String,
    pub hardware: String,
    pub uid: String,
    pub uptime: u32,
    pub health: u8,
    pub mode: u8,
    pub vendor: u16,
    pub last: f64,
    pub params: BTreeMap<String, Param>,
    attempts: u8,
    queried: f64,
}

impl Node {
    pub fn discovered(&self) -> bool {
        !self.name.is_empty() || self.attempts >= 10
    }

    pub fn online(&self, now: f64) -> bool {
        self.mode != 7 && now - self.last < 3.0
    }
    pub fn state(&self, now: f64) -> &'static str {
        if self.online(now) {
            ["正常", "警告", "错误", "严重"][self.health as usize]
        } else {
            "离线"
        }
    }
    pub fn mode_name(&self) -> &'static str {
        [
            "运行中",
            "初始化",
            "维护",
            "固件升级",
            "保留",
            "保留",
            "保留",
            "已关闭",
        ][self.mode as usize]
    }
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            "未获取名称"
        } else {
            &self.name
        }
    }
    fn status(&mut self, t: f64, b: &[u8]) {
        let uptime = u32::from_le_bytes(b[..4].try_into().unwrap());
        if uptime < self.uptime || !self.online(t) {
            *self = Self {
                id: self.id,
                ..Default::default()
            };
        }
        self.uptime = uptime;
        self.last = t;
        self.health = b[4] >> 6;
        self.mode = (b[4] >> 3) & 7;
        self.vendor = u16::from_le_bytes([b[5], b[6]]);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Int(i64),
    Float(f32),
    Bool(bool),
    Text(String),
}
impl Value {
    fn parse(b: &mut &[u8], numeric: bool) -> Option<Self> {
        let tag = take::<1>(b)?[0] & if numeric { 3 } else { 7 };
        Some(match tag {
            0 => Self::Empty,
            1 => Self::Int(i64::from_le_bytes(take(b)?)),
            2 => Self::Float(f32::from_le_bytes(take(b)?)),
            3 if !numeric => Self::Bool(take::<1>(b)?[0] != 0),
            4 if !numeric => {
                let n = take::<1>(b)?[0] as usize;
                if n > 128 {
                    return None;
                }
                let s = String::from_utf8_lossy(b.get(..n)?).into_owned();
                *b = &b[n..];
                Self::Text(s)
            }
            _ => return None,
        })
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Empty => "—",
            Self::Int(_) => "整数",
            Self::Float(_) => "浮点",
            Self::Bool(_) => "布尔",
            Self::Text(_) => "字符串",
        }
    }
}
impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "—"),
            Self::Int(v) => write!(f, "{v}"),
            Self::Float(v) => write!(f, "{v}"),
            Self::Bool(v) => write!(f, "{v}"),
            Self::Text(v) => write!(f, "{v}"),
        }
    }
}
fn take<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
    let v = b.get(..N)?.try_into().ok()?;
    *b = &b[N..];
    Some(v)
}

#[derive(Clone)]
pub struct Param {
    pub value: Value,
    pub default: Value,
    pub min: Value,
    pub max: Value,
}
pub(crate) fn param(mut b: &[u8]) -> Option<(String, Param)> {
    let p = Param {
        value: Value::parse(&mut b, false)?,
        default: Value::parse(&mut b, false)?,
        max: Value::parse(&mut b, true)?,
        min: Value::parse(&mut b, true)?,
    };
    if b.len() > 92 {
        return None;
    }
    Some((String::from_utf8_lossy(b).into_owned(), p))
}

#[derive(Clone, Debug)]
pub struct Row {
    pub t: f64,
    pub tx: bool,
    pub h: Header,
    pub tid: u8,
    pub summary: String,
    pub payload: Vec<u8>,
}

pub type Series = VecDeque<(f64, f32)>;
struct Fetch {
    id: u8,
    index: u16,
    retry: u8,
    tid: Option<u8>,
    next: f64,
}

#[derive(Default)]
pub struct Monitor {
    pub nodes: BTreeMap<u8, Node>,
    pub series: BTreeMap<String, Series>,
    pub rows: VecDeque<Row>,
    pub fd: bool,
    pub transfers: u64,
    // 节点短暂重启时仍保留最后一次非零身份，不能把旧设备的草稿带给同 ID 的新硬件。
    identities: BTreeMap<u8, [u8; 16]>,
    pub identity_change: Option<u8>,
    pub history_tx: VecDeque<bool>,
    pub history: VecDeque<(u64, Frame)>,
    pub received: u64,
    pub sent: u64,
    pub errors: u64,
    pub dropped: u64,
    pub rate: usize,
    pub now: f64,
    pub local: Option<u8>,
    pub notice: String,
    rx: Assembler,
    tx: Assembler,
    recent: VecDeque<f64>,
    tids: BTreeMap<(u16, u8), u8>,
    next_status: f64,
    fetch: Option<Fetch>,
    pub pending: Vec<Frame>,
}

impl Monitor {
    pub fn tick(&mut self, t: f64) {
        self.now = t;
        while self.recent.front().is_some_and(|v| *v <= t - 1.) {
            self.recent.pop_front();
        }
        self.rate = self.recent.len();
        let Some(local) = self.local else { return };
        if self.now >= self.next_status {
            let h = Header {
                source: local,
                dest: None,
                request: false,
                kind: 341,
                priority: 20,
            };
            self.queue(h, &self.heartbeat());
            self.next_status = t + 1.;
        }
        if let Some(mut f) = self.fetch.take() {
            if f.next <= t {
                if f.tid.is_some() {
                    f.retry += 1;
                    if f.retry > 5 {
                        self.notice = "参数读取超时，已停止".into();
                        return;
                    }
                    f.tid = None;
                    f.next = t + 0.1;
                } else {
                    // uint13 index 后跟 3 位空 Value 标签，按 DSDL 的位序对齐。
                    let data = [f.index as u8, ((f.index >> 8) as u8) << 3];
                    f.tid = Some(self.queue(Header::service(local, f.id, 11, true, 30), &data));
                    f.next = t + 1.;
                }
            }
            self.fetch = Some(f);
        }
    }

    fn heartbeat(&self) -> Vec<u8> {
        let mut p = (self.now.round() as u32).to_le_bytes().to_vec();
        p.extend([0; 3]);
        p
    }
    pub fn activate(&mut self, id: u8) -> bool {
        if self.local.is_some() || !(1..=127).contains(&id) || self.nodes.contains_key(&id) {
            return false;
        }
        self.local = Some(id);
        true
    }
    pub fn stop(&mut self) {
        self.local = None;
        self.pending.clear();
        self.fetch = None;
    }
    pub fn fetching(&self) -> bool {
        self.fetch.is_some()
    }
    pub fn fetch_params(&mut self, id: u8) {
        if self.local.is_some()
            && self.nodes.get(&id).is_some_and(|n| n.online(self.now))
            && self.fetch.is_none()
        {
            self.nodes.get_mut(&id).unwrap().params.clear();
            self.fetch = Some(Fetch {
                id,
                index: 0,
                retry: 0,
                tid: None,
                next: self.now,
            });
            self.notice = format!("正在读取节点 #{id} 的参数");
        }
    }
    pub fn queue(&mut self, h: Header, b: &[u8]) -> u8 {
        let next = self.tids.entry((h.kind, h.dest.unwrap_or(0))).or_default();
        let tid = *next;
        *next = (tid + 1) & 31;
        self.respond(h, tid, b);
        tid
    }

    pub fn respond(&mut self, h: Header, tid: u8, data: &[u8]) {
        match h.try_frames(tid, data, self.fd) {
            Ok(frames) => self.pending.extend(frames),
            Err(e) => {
                self.errors += 1;
                self.notice = e;
            }
        }
    }

    pub fn push(&mut self, t: f64, tx: bool, frame: Frame) {
        self.identity_change = None;
        if tx {
            self.sent += 1
        } else {
            self.received += 1;
            self.recent.push_back(t)
        }
        if self.history.len() == 60_000 {
            self.history.pop_front();
            self.history_tx.pop_front();
        }
        self.history_tx.push_back(tx);
        let output = if tx { &mut self.tx } else { &mut self.rx }.feed(t, &frame);
        self.history
            .push_back(((t * 1_000_000.).round() as u64, frame));
        match output {
            Ok(Some(tr)) => {
                self.transfers = self.transfers.wrapping_add(1);
                let h = tr.header;
                if !tx && self.local == Some(h.source) {
                    self.stop();
                    self.notice = "本地节点 ID 冲突，已停止主动发送".into();
                }
                let summary = if tr.unchecked {
                    "未知类型，CRC 未核验".into()
                } else {
                    self.decode(t, tx, &tr)
                        .unwrap_or_else(|| format!("{} B", tr.payload.len()))
                };
                if self.rows.len() == 4096 {
                    self.rows.pop_front();
                }
                self.rows.push_back(Row {
                    t,
                    tx,
                    h,
                    tid: tr.tid,
                    summary,
                    payload: tr.payload,
                });
            }
            Err(_) => self.errors += 1,
            _ => (),
        }
    }

    fn sample(&mut self, t: f64, id: u8, key: &str, v: f32) {
        if !v.is_finite() {
            return;
        }
        let name = format!("#{id}  {key}");
        if self.series.len() >= 128 && !self.series.contains_key(&name) {
            return;
        }
        let s = self.series.entry(name).or_default();
        if s.len() >= 3600 {
            s.pop_front();
        }
        s.push_back((t, v));
    }

    fn decode(&mut self, t: f64, tx: bool, tr: &Transfer) -> Option<String> {
        let h = tr.header;
        let id = h.source;
        let b = tr.payload.as_slice();
        let half = |i: usize| f16::from_le_bytes([b[i], b[i + 1]]).to_f32();
        match (h.dest, h.kind, h.request) {
            (None, 341, false) if b.len() == 7 && !tx => {
                let n = self.nodes.entry(id).or_insert_with(|| Node {
                    id,
                    ..Default::default()
                });
                n.status(t, b);
                let description =
                    format!("{}  ·  {}  ·  {} s", n.state(t), n.mode_name(), n.uptime);
                if let Some(local) = self.local
                    && n.online(t)
                    && n.name.is_empty()
                    && n.attempts < 10
                    && (n.attempts == 0 || t - n.queried > 0.5)
                {
                    n.attempts += 1;
                    n.queried = t;
                    self.queue(Header::service(local, id, 1, true, 30), &[]);
                }
                Some(description)
            }
            (Some(dst), 1, true) if Some(dst) == self.local && !tx && b.is_empty() => {
                let mut info = self.heartbeat();
                info.extend([0, 1]);
                info.resize(41, 0);
                info.extend(b"org.dronecan.gui_tool");
                self.respond(
                    Header::service(dst, id, 1, false, h.priority),
                    tr.tid,
                    &info,
                );
                Some("查询本地节点信息".into())
            }
            (Some(_), 1, false) if !tx && b.len() >= 41 => {
                let name = b.get(41 + b[40] as usize..)?;
                if name.is_empty() || name.len() > 80 {
                    return None;
                }
                let uid: [u8; 16] = b[24..40].try_into().ok()?;
                if uid != [0; 16]
                    && self
                        .identities
                        .insert(id, uid)
                        .is_some_and(|previous| previous != uid)
                {
                    self.identity_change = Some(id);
                    self.nodes.remove(&id);
                    if self.fetch.as_ref().is_some_and(|q| q.id == id) {
                        self.fetch = None;
                    }
                    let prefix = format!("#{id}  ");
                    self.series.retain(|key, _| !key.starts_with(&prefix));
                    self.pending
                        .retain(|frame| Header::from_id(frame.id).dest != Some(id));
                    self.notice = format!("节点 #{id} 的硬件 UID 发生变化，旧参数与操作已撤销");
                }
                let n = self.nodes.entry(id).or_insert_with(|| Node {
                    id,
                    ..Default::default()
                });
                n.status(t, b);
                n.name = String::from_utf8_lossy(name).into_owned();
                n.software = format!("{}.{}", b[7], b[8]);
                n.hardware = format!("{}.{}", b[22], b[23]);
                n.uid = hex(&b[24..40]).replace(' ', "");
                Some(n.name.clone())
            }
            (Some(dst), 11, false) if !tx => {
                let (key, p) = param(b)?;
                if self.local == Some(dst)
                    && let Some(f) = &mut self.fetch
                    && f.id == id
                    && f.tid == Some(tr.tid)
                {
                    if key.is_empty() || f.index >= 8191 {
                        self.notice = format!("读取完成，共 {} 项参数", f.index);
                        self.fetch = None;
                    } else {
                        f.index += 1;
                        f.tid = None;
                        f.retry = 0;
                        f.next = t + 0.1;
                    }
                }
                if key.is_empty() {
                    return Some("参数列表结束".into());
                }
                let s = format!("{key} = {}", p.value);
                if let Some(n) = self.nodes.get_mut(&id)
                    && (n.params.len() < 8192 || n.params.contains_key(&key))
                {
                    n.params.insert(key, p);
                }
                Some(s)
            }
            (None, 1034, _) if b.len() == 14 => {
                let (v, a, c) = (half(4), half(6), half(8) - 273.15);
                let rpm = signed(bits(b, 80, 18), 18);
                let index = bits(b, 105, 5);
                let power = bits(b, 98, 7);
                for (k, value) in [
                    ("转速 · rpm", rpm as f32),
                    ("电压 · V", v),
                    ("电流 · A", a),
                    ("温度 · °C", c),
                    ("功率 · %", power as f32),
                ] {
                    self.sample(t, id, &format!("ESC {index}  {k}"), value);
                }
                Some(format!(
                    "ESC {index}  ·  {rpm} rpm  ·  {v:.2} V  ·  {a:.2} A  ·  {c:.1} °C"
                ))
            }
            (None, 1063, _) if b.len() >= 48 => {
                let lon = signed(bits(b, 136, 37), 37) as f64 / 1e8;
                let lat = signed(bits(b, 173, 37), 37) as f64 / 1e8;
                let alt = signed(bits(b, 237, 27), 27) as f32 / 1000.;
                let sats = b[45] >> 2;
                let fix = match (b[45] & 3, b[46] >> 4, bits(b, 372, 6)) {
                    (3, 2, 1) => "RTK Fixed",
                    (3, 2, 0) => "RTK Float",
                    (3, _, _) => "3D",
                    (2, _, _) => "2D",
                    _ => "无定位",
                };
                self.sample(t, id, "GNSS 卫星数", sats as f32);
                self.sample(t, id, "海拔 · m", alt);
                Some(format!(
                    "{fix}  ·  {sats} 星  ·  {lat:.6}, {lon:.6}  ·  {alt:.1} m"
                ))
            }
            (None, 1092, _) if b.len() >= 23 => {
                let (v, a, soc) = (half(2), half(4), bits(b, 130, 7));
                self.sample(t, id, "电池电压 · V", v);
                self.sample(t, id, "电池电流 · A", a);
                self.sample(t, id, "电池电量 · %", soc as f32);
                Some(format!("{v:.2} V  ·  {a:.2} A  ·  {soc}%"))
            }
            (None, 1020 | 1021, _) if b.len() == 4 => {
                let v = half(0);
                self.sample(t, id, "空速 · m/s", v);
                Some(format!("{v:.2} m/s"))
            }
            (None, 16370, _) if b.len() >= 4 => {
                let key = String::from_utf8_lossy(&b[4..]);
                let value = f32::from_le_bytes(b[..4].try_into().ok()?);
                self.sample(t, id, &key, value);
                Some(format!("{key} = {value}"))
            }
            (None, 16383, _) if !b.is_empty() => {
                let n = 1 + (b[0] & 31) as usize;
                let level = ["DEBUG", "INFO", "WARN", "ERROR"].get((b[0] >> 5) as usize)?;
                Some(format!(
                    "{level}  {}  ·  {}",
                    String::from_utf8_lossy(b.get(1..n)?),
                    String::from_utf8_lossy(b.get(n..)?)
                ))
            }
            _ => None,
        }
    }
}

// DSDL 中非整字节字段按低字节在前排列，每个字节内部从最高位读取。
fn bits(b: &[u8], mut start: usize, mut width: usize) -> u64 {
    let mut out = 0;
    let mut shift = 0;
    while width > 0 {
        let n = width.min(8);
        let mut v = 0u64;
        for i in start..start + n {
            v = (v << 1) | ((b[i / 8] >> (7 - i % 8)) & 1) as u64;
        }
        out |= v << shift;
        shift += n;
        start += n;
        width -= n;
    }
    out
}
fn signed(v: u64, width: u32) -> i64 {
    ((v << (64 - width)) as i64) >> (64 - width)
}
