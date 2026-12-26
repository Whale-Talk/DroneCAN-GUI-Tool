//! 仅消费已经完成重组和 CRC 检查的 DroneCAN 消息，不以 GUI 文本反推状态。
use super::{Row, bits, half};
use std::collections::BTreeMap;

#[derive(Default, Debug, Clone)]
pub struct Rate {
    pub last: f64,
    pub samples: u64,
    period: f64,
}
impl Rate {
    fn note(&mut self, t: f64) {
        let dt = t - self.last;
        if self.samples > 0 && dt > 0. {
            self.period = if self.period <= 0. || dt > 5. {
                dt
            } else {
                0.9 * self.period + 0.1 * dt
            };
        }
        self.samples += 1;
        self.last = t;
    }
    pub fn hz(&self, now: f64) -> Option<f64> {
        if now - self.last > 5. {
            Some(0.)
        } else if self.period > 0. {
            Some(1. / self.period)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub struct Fix {
    pub rate: Rate,
    pub sats: u8,
    pub status: u8,
    pub mode: u8,
    pub submode: u8,
}
impl Fix {
    pub fn label(&self) -> String {
        match (self.status, self.mode, self.submode) {
            (0, _, _) => "无定位 (0)",
            (1, _, _) => "仅时间 (1)",
            (2, _, _) => "2D (2)",
            (3, 0, _) => "3D (3)",
            (3, 1, 1) => "3D SBAS (4)",
            (3, 1, _) => "3D DGPS",
            (3, 2, 0) => "RTK Float (5)",
            (3, 2, 1) => "RTK Fixed (6)",
            (3, 3, _) => "3D PPP",
            _ => return format!("{}/{}/{}", self.status, self.mode, self.submode),
        }
        .into()
    }
}

#[derive(Default)]
pub struct Heading {
    pub rate: Rate,
    pub angle: f32,
    pub accuracy: Option<f32>,
    pub distance: f32,
    pub down: f32,
}

#[derive(Default)]
struct Decoder {
    data: Vec<u8>,
}

// RTCM v3 CRC-24Q，初值 0。只在头、长度和校验同时有效时计数。
fn crc24q(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for byte in data {
        crc ^= u32::from(*byte) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x1000000 != 0 {
                crc ^= 0x1864cfb
            }
        }
    }
    crc
}

impl Decoder {
    fn feed(&mut self, chunk: &[u8], mut receive: impl FnMut(u16, usize)) -> u32 {
        self.data.extend_from_slice(chunk);
        let mut bad = 0;
        while let Some(i) = self.data.iter().position(|b| *b == 0xd3) {
            self.data.drain(..i);
            if self.data.len() < 3 {
                return bad;
            }
            let size = usize::from(u16::from_be_bytes([self.data[1], self.data[2]]));
            if !(2..=1023).contains(&size) {
                self.data.remove(0);
                continue;
            }
            let end = size + 3;
            if self.data.len() < end + 3 {
                return bad;
            }
            if crc24q(&self.data[..end]).to_be_bytes()[1..] != self.data[end..end + 3] {
                bad += 1;
                self.data.remove(0);
                continue;
            }
            let id = u16::from_be_bytes([self.data[3], self.data[4]]) >> 4;
            receive(id, end + 3);
            self.data.drain(..end + 3);
        }
        self.data.clear();
        bad
    }
}
#[derive(Default)]
pub struct Navigation {
    pub fixes: BTreeMap<u8, Fix>,
    pub headings: BTreeMap<u8, Heading>,
    // 不同节点或不同用途的分片绝不能拼接到同一条 RTCM 流中。
    streams: BTreeMap<(u8, bool), Decoder>,
    pub rtcm: BTreeMap<(u8, bool, u16, usize), Rate>,
    pub bad_crc: u64,
}
impl Navigation {
    pub(super) fn receive(&mut self, r: &Row) {
        let id = r.h.source;
        let b = &r.payload;
        match r.h.kind {
            1063 if b.len() >= 48 => {
                let f = self.fixes.entry(id).or_default();
                f.sats = b[45] >> 2;
                f.status = b[45] & 3;
                f.mode = b[46] >> 4;
                f.submode = bits(b, 372, 6) as u8;
                f.rate.note(r.t);
            }
            20006 if b.len() == 20 => {
                let h = self.headings.entry(id).or_default();
                h.angle = f32::from_bits(bits(b, 57, 32));
                h.accuracy = (b[7] & 128 != 0).then(|| f32::from_bits(bits(b, 89, 32)));
                h.distance = half(bits(b, 121, 16) as u16);
                h.down = half(bits(b, 137, 16) as u16);
                h.rate.note(r.t);
            }
            20005 | 1062 => {
                let moving = r.h.kind == 20005;
                let bytes = if moving {
                    &b[..]
                } else if let Some((&proto, rest)) = b.split_first() {
                    if proto != 3 && proto != 0 {
                        return;
                    }
                    rest
                } else {
                    return;
                };
                if bytes.len() > if moving { 300 } else { 128 } {
                    return;
                }
                let stream = self.streams.entry((id, moving)).or_default();
                self.bad_crc += u64::from(stream.feed(bytes, |packet, size| {
                    if self.rtcm.len() >= 2048 {
                        self.rtcm.retain(|_, rate| r.t - rate.last <= 5.);
                    }
                    let key = (id, moving, packet, size);
                    if self.rtcm.len() < 2048 || self.rtcm.contains_key(&key) {
                        self.rtcm.entry(key).or_default().note(r.t);
                    }
                }));
            }
            _ => (),
        }
    }
}

pub const NET_NAMES: [&str; 12] = [
    "TX 帧",
    "TX 错误",
    "RX 帧",
    "内存不足",
    "内部错误",
    "丢失起始",
    "翻转位",
    "短帧",
    "CRC",
    "地址不符",
    "不需要",
    "传输 ID 异常",
];
pub const CAN_NAMES: [&str; 10] = [
    "发送请求",
    "拒绝",
    "发送溢出",
    "成功",
    "超时",
    "中止",
    "接收帧",
    "接收溢出",
    "接收错误",
    "Bus-off",
];

pub struct Counts<const N: usize> {
    pub last: f64,
    current: [u32; N],
    base: [u32; N],
    widths: [usize; N],
}
impl<const N: usize> Counts<N> {
    fn read(&mut self, t: f64, b: &[u8]) {
        let mut i = 0;
        for (width, value) in self.widths.iter().zip(&mut self.current) {
            let mut raw = [0; 4];
            raw[..*width].copy_from_slice(&b[i..i + width]);
            *value = u32::from_le_bytes(raw);
            i += width;
        }
        self.last = t;
    }
    pub fn values(&self) -> [u32; N] {
        std::array::from_fn(|i| {
            let val = self.current[i].wrapping_sub(self.base[i]);
            if self.widths[i] == 2 {
                val & 65535
            } else {
                val
            }
        })
    }
}

#[derive(Default)]
pub struct Stats {
    pub network: BTreeMap<u8, Counts<12>>,
    pub can: BTreeMap<(u8, u8), Counts<10>>,
}
impl Stats {
    pub fn clear(&mut self) {
        for c in self.network.values_mut() {
            c.base = c.current
        }
        for c in self.can.values_mut() {
            c.base = c.current
        }
    }
    pub(super) fn receive(&mut self, r: &Row) {
        let b = &r.payload;
        let id = r.h.source;
        match r.h.kind {
            342 if b.len() == 28 => self
                .network
                .entry(id)
                .or_insert(Counts {
                    last: 0.,
                    current: [0; 12],
                    base: [0; 12],
                    widths: [4, 2, 4, 2, 2, 2, 2, 2, 2, 2, 2, 2],
                })
                .read(r.t, b),
            343 if b.len() == 25 => self
                .can
                .entry((id, b[0]))
                .or_insert(Counts {
                    last: 0.,
                    current: [0; 10],
                    base: [0; 10],
                    widths: [4, 2, 2, 2, 2, 2, 4, 2, 2, 2],
                })
                .read(r.t, &b[1..]),
            _ => (),
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Channel {
    pub value: u16,
    pub low: u16,
    pub high: u16,
}
#[derive(Default)]
pub struct Receiver {
    pub channels: [Option<Channel>; 32],
    pub last: f64,
    pub status: u16,
    pub quality: u8,
    pub count: usize,
}
#[derive(Default)]
pub struct Radio {
    pub inputs: BTreeMap<(u8, u8), Receiver>,
}
impl Radio {
    pub(super) fn receive(&mut self, r: &Row) {
        let b = &r.payload;
        if !(4..=52).contains(&b.len()) {
            return;
        }
        let size = b.len() * 8 - 28;
        let count = size / 12;
        if size % 12 > 7 || count > 32 {
            return;
        }
        let key = (r.h.source, b[3] >> 4);
        let rx = self.inputs.entry(key).or_default();
        rx.last = r.t;
        rx.status = u16::from_le_bytes([b[0], b[1]]);
        rx.quality = b[2];
        rx.count = count;
        for (i, ch) in rx.channels.iter_mut().enumerate() {
            if i < count {
                let value = bits(b, 28 + 12 * i, 12) as u16;
                let c = ch.get_or_insert(Channel {
                    value,
                    low: value,
                    high: value,
                });
                c.value = value;
                c.low = c.low.min(value);
                c.high = c.high.max(value);
            } else {
                *ch = None;
            }
        }
    }
    pub fn reset_extremes(&mut self) {
        for rx in self.inputs.values_mut() {
            for c in rx.channels.iter_mut().flatten() {
                c.low = c.value;
                c.high = c.value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::row;
    #[test]
    fn rtcm_crc_and_separate_streams() {
        assert_eq!(crc24q(b"123456789"), 0xcde703);
        let mut msg = vec![0xd3, 0, 2, 0x3e, 0xd0];
        msg.extend(&crc24q(&msg).to_be_bytes()[1..]);
        let mut n = Navigation::default();
        let mut part = row(20005, "");
        part.payload = msg[..4].to_vec();
        n.receive(&part);
        part.h.source = 22;
        part.payload = msg[4..].to_vec();
        n.receive(&part);
        assert!(n.rtcm.is_empty());
        part.h.source = 51;
        n.receive(&part);
        assert_eq!(n.rtcm[&(51, true, 1005, 8)].samples, 1);
        let mut wrong = msg.clone();
        wrong[7] ^= 1;
        part.h.kind = 1062;
        part.payload = [vec![3], wrong, msg.clone(), msg].concat();
        n.receive(&part);
        assert_eq!(n.rtcm[&(51, false, 1005, 8)].samples, 2);
        assert_eq!(n.bad_crc, 1);
    }
    #[test]
    fn reference_headings_and_rc_bits() {
        let mut n = Navigation::default();
        n.receive(&row(20006, "0000000000000080203aa18000401f001c005800"));
        let h = &n.headings[&51];
        assert_eq!(
            (h.angle, h.accuracy, h.distance, h.down),
            (245.25, Some(0.25), 0.5, -0.125)
        );
        let mut rc = Radio::default();
        rc.receive(&row(1140, "0300bc7e83dc5d07d240"));
        let r = &rc.inputs[&(51, 7)];
        assert_eq!((r.status, r.quality, r.count), (3, 188, 4));
        assert_eq!(
            r.channels
                .iter()
                .flatten()
                .map(|ch| ch.value)
                .collect::<Vec<_>>(),
            vec![1000, 1500, 2000, 1234]
        );
    }
    #[test]
    fn stats_follow_each_interface_and_clear_locally() {
        let mut stats = Stats::default();
        stats.receive(&row(
            343,
            "0240e201002100000000000000000052aa0800000000000000",
        ));
        stats.receive(&row(
            342,
            "e8030000030057040000000000000000000000000000000000000800",
        ));
        assert_eq!(stats.can[&(51, 2)].values()[6], 567890);
        assert_eq!(
            stats.network[&51].values(),
            [1000, 3, 1111, 0, 0, 0, 0, 0, 0, 0, 0, 8]
        );
        stats.clear();
        assert_eq!(stats.can[&(51, 2)].values(), [0; 10]);
        assert_eq!(stats.network[&51].values(), [0; 12]);
    }
}
