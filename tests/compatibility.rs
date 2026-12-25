//! 参考数据用 pydronecan 1.0.27 生成，测试本身完全使用 Rust。
use dronecan_gui_tool::{
    capture::{self, DEMO},
    link::{parse_slcan, slcan_line},
    model::{Monitor, Value},
    wire::{Assembler, Frame, Header, crc16},
};

fn status() -> Frame {
    Frame::new(0x14015533, vec![0xeb, 0x0d, 0, 0, 0, 0, 0, 0xc0])
}

#[test]
fn classic_status_matches_original() {
    let mut m = Monitor::default();
    m.push(0., false, status());
    let n = &m.nodes[&51];
    assert_eq!((n.uptime, n.mode, n.health), (3563, 0, 0));
    assert!(n.online(2.999));
    assert!(!n.online(3.));
    assert!(m.pending.is_empty());
    let mut off = status();
    off.data[4] = 0x38;
    m.push(1., false, off);
    assert!(!m.nodes[&51].online(1.));
}

#[test]
fn slcan_uses_lawicel_and_optional_timestamp() {
    assert_eq!(slcan_line(&status()), "T140155338eb0d0000000000c0\r");
    assert_eq!(
        parse_slcan(b"T140155338EB0D0000000000C0A531").unwrap(),
        status()
    );
    for s in [
        "T140155339EB0D0000000000C0",
        "t9000",
        "T14015533F",
        "T14015533X",
        "T14015533é",
        "TFFFFFFFF0",
    ] {
        assert!(parse_slcan(s.as_bytes()).is_none(), "{s}");
    }
}

#[test]
fn file_roundtrip_matches_original_bytes() {
    let frames = capture::read(DEMO).unwrap();
    assert!(frames.len() > 5000);
    let mut bytes = vec![];
    for (t, f) in frames {
        capture::write_frame(&mut bytes, t + 1_000_000_000, &f).unwrap();
    }
    assert_eq!(bytes.len(), DEMO.len());
    assert!(bytes == DEMO);
}

#[test]
fn corrupt_or_incomplete_log_is_rejected() {
    let mut b = DEMO[..28].to_vec();
    assert!(capture::read(&b).is_ok());
    b[22] ^= 1;
    assert!(capture::read(&b).is_err());
    for size in 0..28 {
        assert!(capture::read(&DEMO[..size]).is_err())
    }
}

#[test]
fn six_nodes_and_telemetry_from_python_capture() {
    let mut m = Monitor::default();
    for (us, f) in capture::read(DEMO).unwrap() {
        if us != 0 {
            break;
        }
        m.push(0., false, f);
    }
    m.tick(0.);
    assert_eq!(m.errors, 0);
    assert_eq!(m.nodes.len(), 6);
    assert_eq!(m.nodes[&51].name, "org.demo.esc.left");
    assert_eq!(m.nodes[&51].software, "3.2");
    assert_eq!(m.nodes[&51].hardware, "1.1");
    assert_eq!(m.nodes[&83].state(0.), "警告");
    assert_eq!(m.nodes[&51].params["TEMP_LIMIT"].value, Value::Float(85.5));
    assert_eq!(m.nodes[&51].params["RPM_MAX"].value, Value::Int(14000));
    assert_eq!(m.series["#51  ESC 0  转速 · rpm"][0].1, 5930.);
    assert_eq!(m.series["#72  电池电量 · %"][0].1, 82.);
    assert!(m.rows.iter().any(|r| {
        r.summary
            .contains("RTK Fixed  ·  23 星  ·  39.000000, 116.000000  ·  45.6 m")
    }));
    assert!(m.rows.iter().any(|r| r.summary.contains("WARN  Pitot")));
    assert!(m.pending.is_empty());
}

#[test]
fn slcan_esc_multiframe_is_identical_in_both_directions() {
    let frames = esc();
    let mut a = Assembler::default();
    let transfer = frames.iter().find_map(|f| a.feed(0., f).unwrap()).unwrap();
    assert_eq!(transfer.header.kind, 1034);
    assert_eq!(transfer.header.frames(0, &transfer.payload), frames);
}

fn esc() -> Vec<Frame> {
    [
        "T14040A338669c000000000080",
        "T14040A3384e6a47f55c2a1720",
        "T14040A333188040",
    ]
    .iter()
    .map(|s| parse_slcan(s.as_bytes()).unwrap())
    .collect()
}

#[test]
fn rejects_bad_crc_toggle_timeout_and_wrong_tid() {
    for i in 0..4 {
        let mut frames = esc();
        match i {
            0 => frames[0].data[0] ^= 1,
            1 => frames[1].data[7] ^= 32,
            2 => frames[1].data[7] ^= 1,
            _ => (),
        }
        let mut a = Assembler::default();
        assert!(a.feed(0., &frames[0]).unwrap().is_none());
        let time = if i == 3 { 2.1 } else { 0.1 };
        assert!(a.feed(time, &frames[1]).is_err() || a.feed(time, &frames[2]).is_err());
    }
}

#[test]
fn multicast_crc_includes_flags_and_can_id() {
    assert_eq!(crc16(0xffff, b"123456789"), 0x29b1);
    let mut packet = capture::datagram(&status());
    assert_eq!(&packet[4..10], &[0, 0, 0x33, 0x55, 1, 0x94]);
    assert_eq!(capture::parse_datagram(&packet), Some(status()));
    packet[9] ^= 1;
    assert_eq!(capture::parse_datagram(&packet), None);
}

#[test]
fn request_id_and_payload_match_python() {
    let mut m = Monitor::default();
    assert!(m.activate(127));
    m.push(0., false, status());
    assert_eq!(m.pending[0], Frame::new(0x1e01b3ff, vec![0xc0]));
    m.fetch_params(51);
    m.tick(0.);
    assert!(
        m.pending
            .contains(&Frame::new(0x1e0bb3ff, vec![0, 0, 0xc0]))
    );
    // 不接受其他请求者的结束响应。
    m.push(
        0.01,
        false,
        Header::service(51, 126, 11, false, 30)
            .frames(0, &[0; 4])
            .remove(0),
    );
    assert!(m.fetching());
    m.push(
        0.02,
        false,
        Header::service(51, 127, 11, false, 30)
            .frames(0, &[0; 4])
            .remove(0),
    );
    assert!(!m.fetching());
}

#[test]
fn explicit_activation_and_conflict_handling() {
    let mut m = Monitor::default();
    m.push(0., false, status());
    m.tick(0.);
    assert!(!m.activate(0));
    assert!(!m.activate(51));
    assert!(m.activate(42));
    m.tick(1.);
    assert!(!m.pending.is_empty());
    let mut collision = status();
    collision.id = 0x1401552a;
    m.push(1.5, false, collision);
    m.tick(2.);
    assert!(m.local.is_none() && m.pending.is_empty());
}

#[test]
fn full_replay_is_passive_and_bounded() {
    let mut m = Monitor::default();
    for (us, f) in capture::read(DEMO).unwrap() {
        let t = us as f64 / 1e6;
        m.push(t, false, f);
        m.tick(t);
    }
    assert_eq!(m.errors, 0);
    assert_eq!(m.sent, 0);
    assert!(m.pending.is_empty());
    assert!(m.rows.len() <= 4096 && m.history.len() <= 60000);
}
