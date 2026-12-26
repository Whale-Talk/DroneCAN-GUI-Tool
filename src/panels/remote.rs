//! RemoteID SecureCommand：先请求会话密钥，再签名发送用户输入的配置。
//! 协议兼容 Monocypher 的 EdDSA-BLAKE2b，两次请求都从同一份签名种子派生。
use super::{Header, Monitor, Row};
use base64::{Engine, engine::general_purpose::STANDARD};
use blake2::{Blake2b512, Digest};
use ed25519_dalek::{
    VerifyingKey,
    hazmat::{ExpandedSecretKey, raw_sign},
};
use std::{io::Read, path::Path};
use zeroize::Zeroizing;

const GET_SESSION: u32 = 1;
const SET_CONFIG: u32 = 6;
const SERVICE: u8 = 64;

fn load_key(path: &Path) -> Result<ExpandedSecretKey, String> {
    let mut contents = Zeroizing::new(String::new());
    std::fs::File::open(path)
        .and_then(|file| file.take(4097).read_to_string(&mut contents))
        .map_err(|err| format!("读取私钥失败：{err}"))?;
    if contents.len() > 4096 {
        return Err("私钥文件过长".into());
    }
    let b64 = contents
        .trim()
        .strip_prefix("PRIVATE_KEYV1:")
        .ok_or("需要 PRIVATE_KEYV1 格式的密钥")?;
    let seed = Zeroizing::new(
        STANDARD
            .decode(b64.trim())
            .map_err(|_| "私钥不是有效 Base64")?,
    );
    if seed.len() != 32 {
        return Err("签名种子必须是 32 字节".into());
    }
    Ok(expand(&seed))
}
fn expand(seed: &[u8]) -> ExpandedSecretKey {
    let digest = Zeroizing::new(<[u8; 64]>::from(Blake2b512::digest(seed)));
    ExpandedSecretKey::from_bytes(&digest)
}

fn payload(key: &ExpandedSecretKey, seq: u32, op: u32, cmd: &[u8], session: &[u8]) -> Vec<u8> {
    let mut signed = Zeroizing::new(Vec::with_capacity(8 + cmd.len() + session.len()));
    signed.extend(seq.to_le_bytes());
    signed.extend(op.to_le_bytes());
    signed.extend(cmd);
    signed.extend(session);
    let signature = raw_sign::<Blake2b512>(key, &signed, &VerifyingKey::from(key));
    let mut p = Vec::with_capacity(73 + cmd.len());
    p.extend(seq.to_le_bytes());
    p.extend(op.to_le_bytes());
    p.push(64);
    p.extend(cmd);
    p.extend(signature.to_bytes());
    p
}

#[derive(Default)]
pub struct RemoteId {
    pending: Option<Pending>,
    pub notice: String,
}
struct Pending {
    tid: u8,
    node: u8,
    local: u8,
    seq: u32,
    op: u32,
    expires: f64,
    signing: Option<(ExpandedSecretKey, Zeroizing<String>)>,
}
impl RemoteId {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn request(
        &mut self,
        m: &mut Monitor,
        node: u8,
        path: &Path,
        command: &str,
    ) -> Result<(), String> {
        let local = m.local.ok_or("请先应用本地节点 ID")?;
        if self.busy() {
            return Err("上一次请求尚未结束".into());
        }
        if !(1..=127).contains(&node) || node == local {
            return Err("目标节点无效".into());
        }
        if command.trim().is_empty() || command.len() > 156 {
            return Err("配置命令应为 1 到 156 个 UTF-8 字节".into());
        }
        let key = load_key(path)?;
        let seq = getrandom::u32().map_err(|_| "无法生成会话序号")?;
        let p = payload(&key, seq, GET_SESSION, &[], &[]);
        let tid = m.queue(Header::service(local, node, SERVICE, true, 20), &p);
        self.pending = Some(Pending {
            tid,
            node,
            local,
            seq,
            op: GET_SESSION,
            expires: m.now + 5.,
            signing: Some((key, Zeroizing::new(command.to_string()))),
        });
        self.notice = "已请求 RemoteID 会话密钥".into();
        Ok(())
    }
    pub fn cancel(&mut self) {
        if self.pending.take().is_some() {
            self.notice = "已停止等待。已发送的请求无法撤回。".into();
        }
    }
    pub(super) fn tick(&mut self, m: &Monitor) {
        if let Some(p) = &self.pending
            && (m.now >= p.expires || m.local != Some(p.local))
        {
            self.notice = if m.local != Some(p.local) {
                "节点会话已结束"
            } else if p.op == GET_SESSION {
                "会话密钥请求超时"
            } else {
                "配置请求超时，请核实设备状态"
            }
            .into();
            self.pending = None;
        }
    }
    pub(super) fn receive(&mut self, m: &mut Monitor, r: &Row) {
        let Some(p) = &self.pending else { return };
        let h = r.h;
        let b = &r.payload;
        if h.kind != u16::from(SERVICE)
            || h.request
            || h.dest != Some(p.local)
            || m.local != Some(p.local)
            || r.t >= p.expires
            || h.source != p.node
            || r.tid != p.tid
            || !(9..=229).contains(&b.len())
            || b[..4] != p.seq.to_le_bytes()
            || b[4..8] != p.op.to_le_bytes()
        {
            return;
        }
        let mut p = self.pending.take().unwrap();
        if b[8] != 0 {
            let why = match b[8] {
                1 => "暂时拒绝",
                2 => "拒绝",
                3 => "不支持",
                4 => "失败",
                _ => "未知结果",
            };
            self.notice = format!("RemoteID 节点 #{}：{why} ({})", p.node, b[8]);
        } else if let Some((key, cmd)) = p.signing.take() {
            if b.len() == 9 {
                self.notice = "节点未返回会话密钥，停止配置".into();
                return;
            }
            p.seq = p.seq.wrapping_add(1);
            p.op = SET_CONFIG;
            let req = payload(&key, p.seq, p.op, cmd.as_bytes(), &b[9..]);
            p.tid = m.queue(Header::service(p.local, p.node, SERVICE, true, 20), &req);
            p.expires = r.t + 5.;
            self.pending = Some(p);
            self.notice = "已发送已签名的配置命令，等待节点回复".into();
        } else {
            self.notice = format!("RemoteID 节点 #{} 已接受配置", p.node);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::{row, unhex};

    #[test]
    fn monocypher_signatures_and_response_matching() {
        // 固定测试种子 00..1f，签名对照由 pymonocypher 4.0.3.7 产生。
        let key = expand(&(0..32u8).collect::<Vec<_>>());
        let session: Vec<_> = (0..8u8).collect();
        let session_request = payload(&key, 42, GET_SESSION, &[], &[]);
        assert_eq!(
            &session_request[9..],
            unhex(
                "e3da07554f23b52a29472296d927893f863a605109e67b6735079c3c6121116c64ca1eb99b24df96f18b40b3986097f345a52285f1f1d21c1a6370c4445c6603"
            )
        );
        let config_request = payload(&key, 43, SET_CONFIG, b"HELLO", &session);
        assert_eq!(
            &config_request[14..],
            unhex(
                "3922592f1b2f228b865695023edc992f472aae3d1341e6195bb2e7a8af1cc3d564f0538387ea65d5fd8d51d05f0958d46b1017d7b03731bc33dbf0773bde6b0c"
            )
        );
        let mut m = Monitor::default();
        m.activate(127);
        let mut rid = RemoteId {
            notice: String::new(),
            pending: Some(Pending {
                tid: 7,
                node: 51,
                local: 127,
                seq: 42,
                op: GET_SESSION,
                expires: 5.,
                signing: Some((key, Zeroizing::new("HELLO".into()))),
            }),
        };
        let mut r = row(64, "2a00000001000000000001020304050607");
        r.h = Header::service(51, 127, 64, false, 20);
        rid.receive(&mut m, &r);
        assert!(m.pending.is_empty());
        r.tid = 7;
        rid.receive(&mut m, &r);
        let mut a = crate::wire::Assembler::default();
        let tr = m
            .pending
            .iter()
            .find_map(|f| a.feed(0., f).unwrap())
            .unwrap();
        assert_eq!(tr.payload, config_request);
        r.tid = tr.tid;
        r.payload = unhex("2b0000000600000000");
        rid.receive(&mut m, &r);
        assert!(!rid.busy());
        assert!(rid.notice.contains("已接受"));
    }
}
