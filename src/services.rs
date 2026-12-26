//! 节点管理服务。所有远端操作共用 Monitor 的传输 ID 和已校验的应答。
//! 写入仅从界面明确提交的变更集发起，按名称逐项写入并额外发起一次 GetSet 复读。
mod am32;
mod dna;
mod files;
mod image;
pub mod params;
#[cfg(test)]
mod tests;

use crate::model::{Monitor, Row, Value};
use crate::wire::{Header, hex};
pub use dna::Allocator;
pub use files::{Delivery, FileServer};
use params::Change;
use std::collections::{BTreeMap, VecDeque};

const DELIVERY_IDLE_SECONDS: f64 = 30.;

fn known_uid(uid: &str) -> bool {
    !uid.is_empty() && !uid.bytes().all(|b| b == b'0')
}

#[derive(Default)]
struct Identity {
    uid: String,
    last: Option<(f64, u32)>,
    generation: u64,
}

#[derive(Debug, Default)]
pub struct Details {
    pub uid: String,
    pub commit: Option<u32>,
    pub crc: Option<u64>,
    pub certificate: String,
}

impl Details {
    fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < 41 || b.len() <= 41 + b[40] as usize {
            return None;
        }
        Some(Self {
            uid: hex(&b[24..40]).replace(' ', ""),
            commit: (b[9] & 1 != 0).then(|| u32::from_le_bytes(b[10..14].try_into().unwrap())),
            crc: (b[9] & 2 != 0).then(|| u64::from_le_bytes(b[14..22].try_into().unwrap())),
            certificate: hex(&b[41..41 + b[40] as usize]),
        })
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Counts {
    pub tx: u64,
    pub rx: u64,
    pub errors: u64,
}

#[derive(Debug)]
pub struct Stats {
    pub time: f64,
    pub total: Counts,
    pub buses: Vec<Counts>,
}

impl Stats {
    fn parse(time: f64, b: &[u8]) -> Option<Self> {
        if !(18..=72).contains(&b.len()) || !b.len().is_multiple_of(18) {
            return None;
        }
        let u48 = |src: &[u8]| {
            let mut bytes = [0; 8];
            bytes[..6].copy_from_slice(src);
            u64::from_le_bytes(bytes)
        };
        let mut rows = b.as_chunks::<18>().0.iter().map(|r| Counts {
            tx: u48(&r[..6]),
            rx: u48(&r[6..12]),
            errors: u48(&r[12..]),
        });
        Some(Self {
            time,
            total: rows.next()?,
            buses: rows.collect(),
        })
    }
}

#[derive(Debug)]
pub enum Action {
    Restart,
    Stats,
    Info,
    Save,
    Erase,
    Read(String),
    Write(Vec<Change>),
    Upgrade(Delivery),
}

#[derive(Debug)]
enum Operation {
    Info,
    Stats,
    Restart,
    Save,
    Erase,
    Read(String),
    Write(Change),
    Verify(Change),
    Upgrade { attempt: u8, key: String },
}
impl Operation {
    fn service(&self) -> u8 {
        match self {
            Self::Info => 1,
            Self::Stats => 4,
            Self::Restart => 5,
            Self::Save | Self::Erase => 10,
            Self::Read(_) | Self::Write(_) | Self::Verify(_) => 11,
            Self::Upgrade { .. } => 40,
        }
    }

    fn payload(&self, local: u8) -> Result<Vec<u8>, String> {
        Ok(match self {
            Self::Info | Self::Stats => vec![],
            Self::Restart => vec![0x1e, 0x1b, 0x55, 0xce, 0xac],
            Self::Save => vec![0; 7],
            Self::Erase => vec![1, 0, 0, 0, 0, 0, 0],
            Self::Read(name) => params::encode(name, None)?,
            Self::Write(change) => params::encode(&change.name, Some(&change.to))?,
            Self::Verify(change) => params::encode(&change.name, None)?,
            Self::Upgrade { key, .. } => {
                let mut b = vec![local];
                b.extend(key.as_bytes());
                b
            }
        })
    }
}

#[derive(Debug)]
struct Request {
    operation: Operation,
    target: u8,
    uid: String,
    tid: Option<u8>,
    deadline: f64,
}

impl Request {
    // 如果确认后发生身份变化或排队超时，只撤销尚未交给适配器的本次服务请求。
    fn retract(&self, m: &mut Monitor) {
        let Some(tid) = self.tid else { return };
        let kind = u16::from(self.operation.service());
        m.pending.retain(|frame| {
            let h = Header::from_id(frame.id);
            !(frame.extended
                && Some(h.source) == m.local
                && h.request
                && h.dest == Some(self.target)
                && h.kind == kind
                && frame.data.last().is_some_and(|t| t & 31 == tid))
        });
    }
}

#[derive(Default)]
pub struct Services {
    pub details: BTreeMap<u8, Details>,
    pub stats: BTreeMap<u8, Stats>,
    pub allocator: Option<Allocator>,
    pub files: FileServer,
    pub status: String,
    pub error: bool,
    pub verified: usize,
    pub total: usize,
    pub last_read: Option<(u8, String, Value)>,
    // 显示设备实际返回的枚举顺序。只有与请求配对的响应才记录索引。
    index_queries: BTreeMap<(u8, u8, u8), (u16, f64)>,
    indexes: BTreeMap<u8, BTreeMap<String, u16>>,
    identities: BTreeMap<u8, Identity>,
    pending: Option<Request>,
    changes: VecDeque<Change>,
}

impl Services {
    pub fn generation(&self, id: u8) -> u64 {
        self.identities.get(&id).map_or(0, |i| i.generation)
    }

    /// 主循环和观察器均可调用。旧身份上的确认、变更、索引以及镜像不能移交给另一台设备。
    pub fn identity_changed(&mut self, id: u8) {
        self.invalidate(id, false);
        let identity = self.identities.entry(id).or_default();
        identity.uid.clear();
        identity.last = None;
    }

    fn invalidate(&mut self, id: u8, bootloader_possible: bool) {
        let identity = self.identities.entry(id).or_default();
        identity.generation = identity.generation.wrapping_add(1);
        self.details.remove(&id);
        self.stats.remove(&id);
        self.indexes.remove(&id);
        self.index_queries.retain(|(_, target, _), _| *target != id);
        if self
            .last_read
            .as_ref()
            .is_some_and(|(target, ..)| *target == id)
        {
            self.last_read = None;
        }
        let has_image = self.files.delivery.as_ref().is_some_and(|d| d.target == id);
        if has_image && !bootloader_possible {
            self.files.delivery = None;
            self.status = format!("#{id} 设备身份变化，已撤销固件供应");
            self.error = true;
        }
        if self.pending.as_ref().is_some_and(|r| r.target == id) {
            if has_image && bootloader_possible && self.waiting_upgrade(id) {
                // 无响应重启并不表示升级成功。允许引导程序在限定时间内继续取文件，不重发升级。
                self.pending = None;
                if let Some(d) = &mut self.files.delivery {
                    d.accepted = true;
                }
                self.status = format!("#{id} 已重启，等待引导程序读取镜像");
            } else {
                self.fail(format!("#{id} 重启或设备身份变化，已停止后续请求"));
            }
        }
    }

    fn track_node(&mut self, m: &mut Monitor, id: u8, t: f64) {
        let Some(n) = m.nodes.get(&id) else { return };
        let uid = &n.uid;
        let identity = self.identities.entry(id).or_default();
        let different = known_uid(uid) && known_uid(&identity.uid) && identity.uid != *uid;
        let restarted = identity
            .last
            .is_some_and(|(last, uptime)| t - last >= 3. || n.uptime < uptime);
        if known_uid(uid) {
            identity.uid = uid.clone();
        }
        identity.last = Some((t, n.uptime));
        if different || restarted {
            if let Some(req) = self.pending.as_ref().filter(|r| r.target == id) {
                req.retract(m);
            }
            self.invalidate(id, !different);
        }
    }

    fn guard_image(&mut self, m: &mut Monitor) {
        let Some(d) = &self.files.delivery else {
            return;
        };
        let target = d.target;
        let changed = m
            .nodes
            .get(&target)
            .is_some_and(|n| known_uid(&n.uid) && known_uid(&d.uid) && n.uid != d.uid);
        if changed {
            if let Some(req) = self.pending.as_ref().filter(|r| r.target == target) {
                req.retract(m);
            }
            self.identity_changed(target);
        } else if d.accepted && m.now - d.last_activity >= DELIVERY_IDLE_SECONDS {
            self.files.delivery = None;
            self.status = format!("#{target} 已有 30 秒未读取固件，已关闭供应");
        }
    }

    pub fn param_index(&self, id: u8, name: &str) -> Option<u16> {
        self.indexes.get(&id)?.get(name).copied()
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn end_delivery(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|r| matches!(r.operation, Operation::Upgrade { .. }))
        {
            self.cancel();
        }
        self.files.delivery = None;
    }
    pub fn cancel(&mut self) {
        if self.files.delivery.as_ref().is_some_and(|d| !d.accepted) {
            self.files.delivery = None;
        }
        self.pending = None;
        self.changes.clear();
        self.status = "已取消待发送操作，已发出的请求无法撤回".into();
        self.error = false;
    }

    fn fail(&mut self, message: impl Into<String>) {
        if self.files.delivery.as_ref().is_some_and(|d| !d.accepted) {
            self.files.delivery = None;
        }
        self.status = message.into();
        self.error = true;
        self.pending = None;
        self.changes.clear();
    }

    pub fn start(&mut self, m: &mut Monitor, target: u8, action: Action) -> Result<(), String> {
        if self.busy() || m.fetching() {
            return Err("请等待当前请求结束".into());
        }
        let local = m.local.ok_or("请先设置本地节点 ID")?;
        if target == local || !(1..=127).contains(&target) {
            return Err("请选择远端节点".into());
        }
        let node = m
            .nodes
            .get(&target)
            .filter(|n| n.online(m.now))
            .ok_or("目标节点不在线")?;
        let uid = node.uid.clone();
        self.changes.clear();
        self.verified = 0;
        self.total = 0;
        self.last_read = None;
        let operation = match action {
            Action::Info => Operation::Info,
            Action::Stats => Operation::Stats,
            Action::Save => Operation::Save,
            Action::Erase => Operation::Erase,
            Action::Restart => Operation::Restart,
            Action::Read(name) => Operation::Read(name),
            Action::Write(changes) => {
                for c in &changes {
                    let p = node
                        .params
                        .get(&c.name)
                        .ok_or_else(|| format!("找不到参数 {}", c.name))?;
                    if p.value != c.from {
                        return Err(format!("{} 的设备值已经改变，请重新确认", c.name));
                    }
                    let validated = params::validate(&c.name, p, &c.to.to_string())?;
                    if validated != c.to {
                        return Err(format!("{} 类型不匹配", c.name));
                    }
                }
                self.total = changes.len();
                self.changes = changes.into();
                Operation::Write(self.changes.pop_front().ok_or("没有待写入的参数")?)
            }
            Action::Upgrade(mut delivery) => {
                if target != delivery.target {
                    return Err("固件目标与所选节点不符".into());
                }
                if self.files.delivery.is_some() {
                    return Err("请先结束上一次固件供应".into());
                }
                let key = delivery.key.clone();
                delivery.uid = if known_uid(&uid) {
                    uid.clone()
                } else {
                    self.identities
                        .get(&target)
                        .map(|v| v.uid.clone())
                        .unwrap_or_default()
                };
                delivery.last_activity = m.now;
                self.files.delivery = Some(delivery);
                Operation::Upgrade { attempt: 1, key }
            }
        };
        operation.payload(local)?;
        self.pending = Some(Request {
            operation,
            target,
            uid,
            tid: None,
            deadline: m.now,
        });
        self.error = false;
        self.tick(m);
        if self.error {
            Err(self.status.clone())
        } else {
            Ok(())
        }
    }

    pub fn tick(&mut self, m: &mut Monitor) {
        let Some(local) = m.local else {
            if self.busy() {
                self.fail("主动模式已结束，后续请求已取消")
            }
            self.allocator = None;
            self.files.running = false;
            self.files.delivery = None;
            return;
        };
        self.guard_image(m);
        let Some(mut req) = self.pending.take() else {
            return;
        };
        let target = req.target;
        if m.nodes
            .get(&target)
            .is_some_and(|n| known_uid(&req.uid) && known_uid(&n.uid) && n.uid != req.uid)
        {
            req.retract(m);
            self.fail(format!("#{target} 设备身份变化，已停止发送"));
            return;
        }
        if m.now < req.deadline {
            self.pending = Some(req);
            return;
        }
        if req.tid.is_some() {
            req.retract(m);
            if let Operation::Upgrade { attempt, key } = req.operation
                && attempt < 4
            {
                req.operation = Operation::Upgrade {
                    attempt: attempt + 1,
                    key,
                };
                req.tid = None;
                req.deadline = m.now + 2.;
                self.status = format!("#{target} 升级请求超时，2 秒后重试");
                self.pending = Some(req);
            } else {
                self.fail(format!(
                    "#{target} 请求超时，已停止后续操作，请重新读取设备状态"
                ));
            }
            return;
        }
        let Some(node) = m
            .nodes
            .get(&target)
            .filter(|n| n.online(m.now) && n.uid == req.uid)
        else {
            self.fail(format!("#{target} 已离线或设备身份变化，停止发送"));
            return;
        };
        if let Operation::Write(c) = &req.operation
            && node.params.get(&c.name).is_none_or(|p| p.value != c.from)
        {
            self.fail(format!("{} 已改变，停止批量写入", c.name));
            return;
        }
        let payload = match req.operation.payload(local) {
            Ok(b) => b,
            Err(e) => {
                self.fail(e);
                return;
            }
        };
        let header = Header::service(local, target, req.operation.service(), true, 30);
        let queued = m.pending.len();
        let id = m.queue(header, &payload);
        if m.pending.len() == queued {
            self.fail(format!("#{target} 请求编码失败"));
            return;
        }
        req.tid = Some(id);
        req.deadline = m.now
            + if matches!(req.operation, Operation::Save | Operation::Erase) {
                5.
            } else {
                1.
            };
        self.status = match &req.operation {
            Operation::Write(c) => format!(
                "#{target} 写入 {}，第 {} / {} 项",
                c.name,
                self.verified + 1,
                self.total
            ),
            Operation::Verify(c) => format!("#{target} 正在复读 {}", c.name),
            Operation::Upgrade { attempt, .. } => {
                format!("#{target} 已请求升级，第 {attempt} / 4 次")
            }
            _ => format!("等待 #{target} 的 {} 响应", header.name()),
        };
        self.pending = Some(req);
    }

    pub fn observe(&mut self, m: &mut Monitor, row: &Row) {
        if let Some(target) = row.h.dest
            && row.h.kind == 11
            && row.h.request
        {
            let request = (row.h.source, target, row.tid);
            self.index_queries.remove(&request);
            if let [lo, hi] = row.payload.as_slice()
                && hi & 7 == 0
            {
                let index = *lo as u16 | ((*hi as u16 >> 3) << 8);
                if self.index_queries.len() >= 512 {
                    self.index_queries.retain(|_, (_, t)| row.t - *t < 2.);
                }
                if self.index_queries.len() < 512 {
                    self.index_queries.insert(request, (index, row.t));
                }
            }
            return;
        }
        if row.tx {
            return;
        }
        let h = row.h;
        let src = h.source;
        let b = &row.payload;
        match (h.dest, h.kind, h.request) {
            (Some(_), 1, false) => {
                if let Some(info) = Details::parse(b) {
                    self.track_node(m, src, row.t);
                    if let Some(d) = self.files.delivery.as_mut()
                        && d.target == src
                        && !known_uid(&d.uid)
                        && known_uid(&info.uid)
                    {
                        d.uid = info.uid.clone();
                    }
                    self.details.insert(src, info);
                }
            }
            (Some(_), 4, false) => {
                if let Some(stats) = Stats::parse(row.t, b) {
                    self.stats.insert(src, stats);
                }
            }
            (Some(dst), 11, false) => {
                let matched = self.index_queries.remove(&(dst, src, row.tid));
                if let Some((name, p)) = params::decoded(b)
                    && let Some(n) = m.nodes.get_mut(&src)
                {
                    if let Some((index, t)) = matched
                        && (0.0..2.0).contains(&(row.t - t))
                    {
                        let map = self.indexes.entry(src).or_default();
                        if index == 0 {
                            map.clear();
                        }
                        if !name.is_empty() && map.len() < 8192 {
                            map.insert(name.clone(), index);
                        }
                    }
                    if name == "STARTUP_TUNE" {
                        n.params.insert(name, p);
                    }
                }
            }
            (None, 341, _) if b.len() == 7 => {
                self.track_node(m, src, row.t);
                if m.nodes.get(&src).is_none_or(|n| n.uid.is_empty()) {
                    self.details.remove(&src);
                }
                if b[4] >> 3 & 7 == 3 && b[4] >> 6 < 2 && self.waiting_upgrade(src) {
                    if let Some(d) = self.files.delivery.as_mut() {
                        d.accepted = true;
                        d.last_activity = row.t;
                    }
                    self.pending = None;
                    self.status = format!("#{src} 已进入软件更新模式，等待设备读取文件");
                }
            }
            _ => {}
        }
        let Some(local) = m.local else { return };
        if self
            .files
            .delivery
            .as_ref()
            .is_some_and(|d| d.target == src)
        {
            self.guard_image(m);
        }
        if let Some(allocator) = &mut self.allocator
            && let Err(e) = allocator.observe(m, row, local)
        {
            self.allocator = None;
            m.notice = format!("已停止动态 ID 分配。{e}");
        }
        if h.dest != Some(local) {
            return;
        }
        if h.request {
            let before = self.files.delivery.as_ref().map_or(0, |d| d.reads);
            if matches!(h.kind, 45 | 48)
                && let Some(response) = self.files.answer(src, h.kind, b)
            {
                if let Some(d) = self.files.delivery.as_mut()
                    && d.reads > before
                {
                    d.accepted = true;
                    d.last_activity = row.t;
                    if self.waiting_upgrade(src) {
                        self.pending = None;
                        self.status = format!("#{src} 正在读取固件");
                    }
                }
                m.respond(
                    Header::service(local, src, h.kind as u8, false, h.priority),
                    row.tid,
                    &response,
                );
            }
            return;
        }
        if !self.pending.as_ref().is_some_and(|req| {
            req.target == src
                && req.tid == Some(row.tid)
                && req.operation.service() as u16 == h.kind
        }) {
            return;
        }
        let req = self.pending.take().unwrap();
        if let Err(e) = self.handle_response(m, row, req) {
            self.fail(e)
        }
    }

    fn waiting_upgrade(&self, src: u8) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|r| r.target == src && matches!(r.operation, Operation::Upgrade { .. }))
    }

    fn handle_response(&mut self, m: &mut Monitor, row: &Row, req: Request) -> Result<(), String> {
        let src = req.target;
        let b = &row.payload;
        let mut next = None;
        let is_write = matches!(&req.operation, Operation::Write(_));
        self.status = match req.operation {
            Operation::Info => {
                Details::parse(b).ok_or("无效节点信息")?;
                format!("已更新 #{src} 节点信息")
            }
            Operation::Stats => {
                Stats::parse(row.t, b).ok_or("无效传输统计响应")?;
                format!("已更新 #{src} 的传输统计")
            }
            Operation::Restart => {
                if b.len() != 1 || b[0] & 128 == 0 {
                    return Err(format!("#{src} 未接受重启请求"));
                }
                format!("#{src} 已接受重启请求")
            }
            Operation::Save | Operation::Erase => {
                if b.len() != 7 || b[6] & 128 == 0 {
                    return Err(format!("#{src} 持久化操作失败，返回 {}", hex(b)));
                }
                if matches!(req.operation, Operation::Erase) {
                    self.indexes.remove(&src);
                    if let Some(node) = m.nodes.get_mut(&src) {
                        node.params.clear()
                    }
                    format!("#{src} 已清空持久化配置，请重新读取参数")
                } else {
                    format!("#{src} 已确认保存配置")
                }
            }
            Operation::Read(name) => {
                let (key, p) = params::decoded(b).ok_or("参数响应无效")?;
                if name != key || p.value == Value::Empty {
                    return Err(format!("#{src} 未返回参数 {name}"));
                }
                self.last_read = Some((src, key, p.value));
                format!("已刷新 #{src} 的参数 {name}")
            }
            Operation::Write(c) | Operation::Verify(c) => {
                let (name, p) = params::decoded(b).ok_or("参数响应无效，已停止后续操作")?;
                if name != c.name || !params::equal(&name, &p.value, &c.to) {
                    return Err(format!(
                        "#{src} 的 {} 返回值与预期不一致，已停止后续写入",
                        c.name
                    ));
                }
                if self.verified >= self.total {
                    return Err("参数事务已结束".into());
                }
                if is_write {
                    next = Some(Operation::Verify(c));
                    format!("设备已应答 {name}，等待独立复读")
                } else {
                    self.verified += 1;
                    self.last_read = Some((src, name, p.value));
                    next = self.changes.pop_front().map(Operation::Write);
                    format!(
                        "#{src} 已复读确认 {} / {} 项，未执行持久化保存",
                        self.verified, self.total
                    )
                }
            }
            Operation::Upgrade { .. } => match b.first() {
                Some(0 | 2) => {
                    if let Some(d) = self.files.delivery.as_mut() {
                        d.accepted = true;
                        d.last_activity = row.t;
                    }
                    if b[0] == 0 {
                        format!("#{src} 已接受升级请求，等待固件读取")
                    } else {
                        format!("#{src} 已在更新中，请观察固件读取进度")
                    }
                }
                Some(code) => {
                    self.files.delivery = None;
                    return Err(format!(
                        "#{src} 拒绝更新，错误 {code} {}",
                        String::from_utf8_lossy(&b[1..])
                    ));
                }
                None => return Err("无效固件更新响应".into()),
            },
        };
        if let Some(operation) = next {
            self.pending = Some(Request {
                target: src,
                uid: req.uid,
                operation,
                tid: None,
                deadline: row.t + 0.1,
            });
        }
        Ok(())
    }
}
