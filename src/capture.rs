//! pydronecan 的 filein/fileout 二进制日志和 mcast 数据报格式。
//! 两者都使用小端字段，但 CRC 覆盖的范围不同。
use crate::wire::{Frame, crc16};
use std::io::{self, ErrorKind, Write};

pub const DEMO: &[u8] = include_bytes!("../assets/demo.can");
const MAGIC: [u8; 2] = 0x2934_u16.to_le_bytes();
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;

fn body(f: &Frame) -> Vec<u8> {
    let mut b = (f.fd as u16).to_le_bytes().to_vec();
    b.extend((f.id | ((f.extended as u32) << 31)).to_le_bytes());
    b.extend(&f.data);
    b
}

fn decode(b: &[u8]) -> Option<Frame> {
    let id = u32::from_le_bytes(b.get(2..6)?.try_into().ok()?);
    if b[0] > 1 || b[1] != 0 || id & 0x6000_0000 != 0 {
        return None;
    }
    let f = Frame {
        id: id & 0x1fff_ffff,
        extended: id >> 31 != 0,
        fd: b[0] == 1,
        data: b[6..].to_vec(),
    };
    f.valid().then_some(f)
}

pub fn datagram(f: &Frame) -> Vec<u8> {
    let b = body(f);
    let mut pkt = MAGIC.to_vec();
    pkt.extend(crc16(0xffff, &b).to_le_bytes());
    pkt.extend(b);
    pkt
}

pub fn parse_datagram(b: &[u8]) -> Option<Frame> {
    if !(10..=74).contains(&b.len())
        || b[..2] != MAGIC
        || crc16(0xffff, &b[4..]).to_le_bytes() != b[2..4]
    {
        return None;
    }
    decode(&b[4..])
}

pub fn write_frame(out: &mut impl Write, us: u64, f: &Frame) -> io::Result<()> {
    if !f.valid() {
        return Err(io::Error::new(ErrorKind::InvalidData, "无效帧"));
    }
    out.write_all(&MAGIC)?;
    out.write_all(&us.to_le_bytes())?;
    out.write_all(&crc16(0xffff, &f.data).to_le_bytes())?;
    out.write_all(&(f.data.len() as u16).to_le_bytes())?;
    out.write_all(&body(f))
}

pub type Log = Vec<(u64, Frame)>;

pub fn read(mut bytes: &[u8]) -> Result<Log, String> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
        return Err("请选择非空且不超过 64 MiB 的 DroneCAN 日志".into());
    }
    let mut frames = Log::new();
    let mut first = None;
    let mut elapsed = 0;
    while !bytes.is_empty() {
        let fail = || format!("日志第 {} 帧格式或 CRC 错误", frames.len() + 1);
        if bytes.len() < 20 || bytes[..2] != MAGIC {
            return Err(fail());
        }
        let stamp = u64::from_le_bytes(bytes[2..10].try_into().unwrap());
        let len = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
        if len > 64
            || bytes.len() < 20 + len
            || crc16(0xffff, &bytes[20..20 + len]).to_le_bytes() != bytes[10..12]
        {
            return Err(fail());
        }
        let f = decode(&bytes[14..20 + len]).ok_or_else(fail)?;
        // 保留时间间隔。多个适配器的时间戳可能略有抖动，回放时不让时钟倒退。
        elapsed = elapsed.max(stamp.saturating_sub(*first.get_or_insert(stamp)));
        frames.push((elapsed, f));
        bytes = &bytes[20 + len..];
    }
    Ok(frames)
}
