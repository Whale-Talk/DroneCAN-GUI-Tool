//! 集中式动态 ID 分配。数据库 schema 与 pydronecan AllocationTable 一致。
//! 以已确认的 16 字节硬件 UID 为键复用 ID，永不将本地 ID 或在线 ID 分配给另一节点。
use crate::model::{Monitor, Node, Row};
use crate::wire::Header;
use rusqlite::{Connection, params};
use std::{collections::BTreeMap, path::Path};

pub type UniqueId = [u8; 16];

pub struct Allocator {
    db: Connection,
    pub entries: BTreeMap<u8, Option<UniqueId>>,
    query: Vec<u8>,
    last: f64,
    pub status: String,
}

fn uid(node: &Node) -> Option<UniqueId> {
    let mut bytes = [0; 16];
    if node.uid.len() != 32 || !node.uid.is_ascii() {
        return None;
    }
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&node.uid[i * 2..i * 2 + 2], 16).ok()?;
    }
    (bytes != [0; 16]).then_some(bytes)
}

impl Allocator {
    pub fn start(m: &Monitor, path: &Path) -> Result<Self, String> {
        let local = m.local.ok_or("请先设置本地节点 ID")?;
        let db = if path.as_os_str().is_empty() || path == Path::new(":memory:") {
            Connection::open_in_memory()
        } else {
            Connection::open(path)
        }
        .map_err(|e| e.to_string())?;
        db.busy_timeout(std::time::Duration::from_millis(80))
            .map_err(|e| e.to_string())?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS allocation (
            node_id INTEGER NOT NULL UNIQUE,
            unique_id BLOB,
            ts TIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            PRIMARY KEY(node_id));",
        )
        .map_err(|e| e.to_string())?;
        let mut entries = BTreeMap::new();
        {
            let mut q = db
                .prepare("SELECT node_id, unique_id FROM allocation ORDER BY ts DESC")
                .map_err(|e| e.to_string())?;
            let rows = q
                .query_map([], |row| {
                    Ok((row.get::<_, u8>(0)?, row.get::<_, Option<UniqueId>>(1)?))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (id, key) = row.map_err(|e| e.to_string())?;
                if !(1..=127).contains(&id) {
                    return Err("数据库包含无效节点 ID".into());
                }
                entries.insert(id, key);
            }
        }
        let mut a = Self {
            db,
            entries,
            query: vec![],
            last: 0.,
            status: "等待分配请求".into(),
        };
        a.record(local, None)?;
        for n in m.nodes.values().filter(|n| n.online(m.now)) {
            a.reserve(n)?;
        }
        Ok(a)
    }

    fn record(&mut self, id: u8, key: Option<UniqueId>) -> Result<(), String> {
        if self.entries.get(&id) == Some(&key) {
            return Ok(());
        }
        self.db
            .execute(
                "INSERT OR REPLACE INTO allocation (node_id,unique_id) VALUES (?1,?2)",
                params![id, key.as_ref().map(|k| k.as_slice())],
            )
            .map_err(|e| e.to_string())?;
        self.entries.insert(id, key);
        Ok(())
    }

    fn reserve(&mut self, n: &Node) -> Result<(), String> {
        let key = uid(n);
        if key.is_none() && self.entries.contains_key(&n.id) {
            return Ok(());
        }
        self.record(n.id, key)
    }

    fn allocate(&mut self, m: &Monitor, preferred: u8, key: UniqueId) -> Result<u8, String> {
        if key == [0; 16] {
            return Err("请求未携带有效硬件 UID".into());
        }
        let known=self.db.query_row(
            "SELECT node_id FROM allocation WHERE unique_id=?1 AND node_id BETWEEN 1 AND 125 ORDER BY ts DESC LIMIT 1",
            params![&key[..]],|row|row.get::<_,u8>(0));
        match known {
            Ok(id) => {
                if Some(id) == m.local
                    || m.nodes
                        .get(&id)
                        .is_some_and(|n| n.online(m.now) && uid(n) != Some(key))
                {
                    return Err("分配表与在线设备冲突，未发放 ID".into());
                }
                return Ok(id);
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(e.to_string()),
        }
        let start = if preferred == 0 {
            125
        } else {
            preferred.min(125)
        };
        let id = (start..=125)
            .chain((1..start).rev())
            .find(|id| {
                Some(*id) != m.local
                    && !self.entries.contains_key(id)
                    && !m.nodes.get(id).is_some_and(|n| n.online(m.now))
            })
            .ok_or("已无可分配的 ID")?;
        // 持久化成功后才发送授权，避免进程重启后分配表丢失。
        self.record(id, Some(key))?;
        Ok(id)
    }

    pub(super) fn observe(&mut self, m: &mut Monitor, row: &Row, local: u8) -> Result<(), String> {
        let h = row.h;
        if (h.kind == 341 && h.dest.is_none() || h.kind == 1 && h.dest.is_some() && !h.request)
            && let Some(n) = m.nodes.get(&h.source)
        {
            self.reserve(n)?;
        }
        if h.kind != 1 || h.dest.is_some() {
            return Ok(());
        }
        if h.source != 0 {
            self.query.clear();
            return Err(format!("检测到其他分配器 #{}，已停止本地服务", h.source));
        }
        if m.nodes.values().any(|n| n.online(row.t) && !n.discovered()) {
            self.query.clear();
            self.status = "等待在线节点发现完成".into();
            return Ok(());
        }
        if row.t - self.last > 0.5 || row.t < self.last {
            self.query.clear();
        }
        let Some((&header, part)) = row.payload.split_first() else {
            return Ok(());
        };
        let first = header & 1 != 0;
        if first {
            self.query.clear();
        }
        // 经典 CAN 三阶段 6 + 6 + 4 字节；CAN FD 可在首个请求中提交完整 UID。
        if !matches!(
            (first, self.query.len(), part.len()),
            (true, 0, 6 | 16) | (false, 6, 6) | (false, 12, 4)
        ) {
            self.query.clear();
            return Ok(());
        }
        self.query.extend_from_slice(part);
        self.last = row.t;
        let mut response = vec![0];
        response.extend(&self.query);
        if self.query.len() == 16 {
            let key: UniqueId = std::mem::take(&mut self.query).try_into().unwrap();
            let id = self.allocate(m, header >> 1, key)?;
            response[0] = id << 1;
            self.status = format!("最近分配的节点 ID 为 {id}");
        } else {
            self.status = format!("已收到 {} / 16 字节 UID", self.query.len());
        }
        m.queue(
            Header {
                source: local,
                dest: None,
                kind: 1,
                request: false,
                priority: 20,
            },
            &response,
        );
        Ok(())
    }
}
