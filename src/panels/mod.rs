//! GUI Tool 1.2.28 的八个专用面板。被动数据和需要显式启动的功能分开管理。
mod drive;
mod hobbywing;
mod remote;
mod serial;
mod telemetry;

use crate::{
    model::{Monitor, Row},
    wire::Header,
};
pub use drive::{Drive, Output};
pub use hobbywing::{BAUDS, Hobbywing, RATES, Setting};
pub use remote::RemoteId;
pub use serial::Tunnel;
pub use telemetry::{CAN_NAMES, NET_NAMES, Navigation, Radio, Rate, Stats};

#[derive(Default)]
pub struct Panels {
    pub drive: Drive,
    pub hobby: Hobbywing,
    pub nav: Navigation,
    pub stats: Stats,
    pub rc: Radio,
    pub remote: RemoteId,
    pub serial: Tunnel,
}

impl Panels {
    pub fn observe(&mut self, m: &mut Monitor, row: &Row) {
        if row.tx || Some(row.h.source) == m.local {
            return;
        }
        match (row.h.dest, row.h.kind) {
            (None, 1010 | 1011 | 1030 | 1034 | 20100) => self.drive.receive(m, row),
            (None, 1062 | 1063 | 20005 | 20006) => self.nav.receive(row),
            (None, 342 | 343) => self.stats.receive(row),
            (None, 1140) => self.rc.receive(row),
            (None, 3001) => self.serial.receive(m, row),
            (None, 20013 | 20050..=20052) | (Some(_), 210..=215 | 242) => {
                self.hobby.receive(m, row)
            }
            (Some(_), 64) => self.remote.receive(m, row),
            _ => (),
        }
    }
    pub fn tick(&mut self, m: &mut Monitor) {
        self.drive.tick(m);
        self.hobby.tick(m);
        self.remote.tick(m);
        self.serial.tick(m);
    }

    /// 离开面板时停止主动任务；监视数据在同一总线会话中继续更新。
    pub fn leave(&mut self, m: &mut Monitor) {
        self.drive.stop(m);
        self.hobby.discovery = false;
        if self.serial.listening() {
            self.serial.stop(m);
        }
        self.remote.cancel();
    }
    pub fn repaint_ms(&self) -> Option<u64> {
        if let Some(ms) = self.drive.interval_ms() {
            return Some(ms.clamp(1, 16));
        }
        self.serial.listening().then_some(10)
    }
}

fn broadcast(m: &mut Monitor, kind: u16, data: &[u8]) {
    if let Some(source) = m.local {
        m.queue(
            Header {
                source,
                dest: None,
                kind,
                request: false,
                priority: 20,
            },
            data,
        );
    }
}

fn half(x: u16) -> f32 {
    half::f16::from_bits(x).to_f32()
}

/// 标量内部按低字节优先，标量最后一段可以少于八位。调用者先校验 DSDL 载荷长度。
fn bits(b: &[u8], mut offset: usize, mut width: usize) -> u32 {
    let mut out = 0;
    let mut shift = 0;
    while width > 0 {
        let n = width.min(8);
        let mut part = 0;
        for i in offset..offset + n {
            part = (part << 1) | u32::from(b[i / 8] >> (7 - i % 8) & 1);
        }
        out |= part << shift;
        shift += n;
        offset += n;
        width -= n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
    pub(super) fn row(kind: u16, payload: &str) -> Row {
        Row {
            h: Header {
                source: 51,
                dest: None,
                request: false,
                kind,
                priority: 20,
            },
            tx: false,
            t: 0.,
            tid: 0,
            summary: String::new(),
            payload: unhex(payload),
        }
    }
    #[test]
    fn panel_types_match_reference_crc_and_roundtrip_classic_and_fd() {
        for (kind, seed, data) in [
            (1030, 0xe4b8, "00800300003fcfff7c"),
            (1034, 0x1591, "83000000404e8045a85c79efdfbc"),
            (1010, 0x5e37, "01000036040000bc"),
            (1011, 0x9a63, "04003e00b8004262"),
            (20006, 0xf95d, "0000000000000080203aa18000401f001c005800"),
            (1140, 0x235d, "0300bc7e83dc5d07d240"),
            (3001, 0x7ca9, "0293f1008403991234"),
            (20100, 0xa311, "0003fdf0"),
            (
                343,
                0xe601,
                "0240e201002100000000000000000052aa0800000000000000",
            ),
            (
                342,
                0x5e98,
                "e8030000030057040000000000000000000000000000000000000800",
            ),
        ] {
            let r = row(kind, data);
            assert_eq!(crate::dsdl::seed(r.h), Some(seed), "DTID {kind}");
            for fd in [false, true] {
                let mut a = crate::wire::Assembler::default();
                let out =
                    r.h.try_frames(21, &r.payload, fd)
                        .unwrap()
                        .into_iter()
                        .find_map(|f| a.feed(0., &f).unwrap())
                        .unwrap();
                assert_eq!(out.payload, r.payload, "DTID {kind}, FD={fd}");
            }
        }
    }
    #[test]
    fn replay_remains_passive_and_transmitted_frames_are_not_input() {
        let mut p = Panels::default();
        let mut m = Monitor::default();
        let mut r = row(1030, "00800300003fcfff7c");
        r.tx = true;
        p.observe(&mut m, &r);
        assert!(p.drive.external.is_none());
        r.tx = false;
        p.observe(&mut m, &r);
        assert!(p.drive.external.is_some());
        p.hobby.discovery = true;
        p.tick(&mut m);
        p.leave(&mut m);
        assert!(m.pending.is_empty() && !p.hobby.discovery);
    }
}
