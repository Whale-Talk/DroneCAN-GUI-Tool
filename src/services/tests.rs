//! 参考字节由 pydronecan 1.0.27 的 Transfer 编码器独立生成。
//! 所有应答均由测试直接注入，从不打开硬件接口或绑定网络套接字。
use super::*;
use crate::{
    model::Param,
    wire::{Assembler, Transfer},
};
use std::path::Path;

fn example() -> Monitor {
    let mut m = Monitor::default();
    assert!(m.activate(127));
    m.push(
        0.,
        false,
        crate::wire::Frame::new(0x14015533, vec![0xeb, 0x0d, 0, 0, 0, 0, 0, 0xc0]),
    );
    m.nodes.get_mut(&51).unwrap().params.insert(
        "X".into(),
        Param {
            value: Value::Int(0),
            default: Value::Int(0),
            min: Value::Int(-100),
            max: Value::Int(100),
        },
    );
    m.pending.clear();
    m
}

fn take(m: &mut Monitor) -> Transfer {
    let mut a = Assembler::default();
    m.pending
        .drain(..)
        .find_map(|f| a.feed(m.now, &f).unwrap())
        .unwrap()
}

fn feed(s: &mut Services, m: &mut Monitor, h: Header, tid: u8, b: &[u8]) {
    let count = m.transfers;
    for f in h.frames(tid, b) {
        m.push(m.now, false, f);
    }
    assert_eq!(count + 1, m.transfers);
    let row = m.rows.pop_back().unwrap();
    s.observe(m, &row);
    m.rows.push_back(row);
}

fn response(s: &mut Services, m: &mut Monitor, r: &Transfer, b: &[u8]) {
    feed(
        s,
        m,
        Header::service(51, 127, r.header.kind as u8, false, 30),
        r.tid,
        b,
    );
}

#[test]
fn getset_values_match_reference() {
    for (v, wire) in [
        (Value::Int(-42), "0001d6ffffffffffffff58"),
        (Value::Float(12.25), "00020000444158"),
        (Value::Bool(true), "00030158"),
        (Value::Text("abc".into()), "00040361626358"),
    ] {
        let b = params::encode("X", Some(&v)).unwrap();
        assert_eq!(hex(&b).replace(' ', "").to_lowercase(), wire);
        let mut reply = b[1..b.len() - 1].to_vec();
        reply.extend([0, 0, 0, b'X']);
        assert_eq!(params::decoded(&reply).unwrap().1.value, v);
    }
}

#[test]
fn parameter_roundtrip_and_import_validation() {
    let mut m = example();
    let n = m.nodes.get_mut(&51).unwrap();
    for (name, v) in [
        ("BOOL", Value::Bool(true)),
        ("S", Value::Text("  value text ".into())),
        ("R", Value::Float(1.25)),
    ] {
        n.params.insert(
            name.into(),
            Param {
                value: v,
                default: Value::Empty,
                min: Value::Empty,
                max: Value::Empty,
            },
        );
    }
    let txt = params::export(n).unwrap();
    assert_eq!(params::import(n, &txt).unwrap().unchanged, 4);
    for invalid in [
        "X 102",
        "X -101",
        "X 1\nX 2",
        "BOOL maybe",
        "R inf",
        "R NaN",
        "X",
    ] {
        assert!(params::import(n, invalid).is_err())
    }
    let plan = params::import(n, "# comment\nX 90\nBOOL false\nUNKNOWN 1").unwrap();
    assert_eq!(plan.changes.len(), 2);
    assert_eq!(plan.ignored, ["UNKNOWN"]);
}

#[test]
fn startup_tune_is_binary_preserving() {
    let b = am32::encode("Test:b=120,d=4,o=5:8p").unwrap();
    assert_eq!(b.len(), 128);
    assert_eq!(&b[..6], &[0, 120, 5, 4, 250, 0]);
    let mut reply = vec![4, 128];
    reply.extend(&b);
    reply.extend([0, 0, 0]);
    reply.extend(b"STARTUP_TUNE");
    let (name, p) = params::decoded(&reply).unwrap();
    let encoded = params::encode(&name, Some(&p.value)).unwrap();
    assert_eq!(encoded[3..131], b);
    assert_eq!(
        am32::encode(&am32::decode(&[255; 128])).unwrap(),
        [255; 128]
    );
    assert!(am32::encode("invalid").is_err());
}

#[test]
fn write_requires_matching_ack_then_independent_readback() {
    let mut m = example();
    let mut s = Services::default();
    let change = params::import(&m.nodes[&51], "X -42").unwrap().changes;
    s.start(&mut m, 51, Action::Write(change)).unwrap();
    let r = take(&mut m);
    let b = [1, 214, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, b'X'];
    feed(
        &mut s,
        &mut m,
        Header::service(51, 126, 11, false, 30),
        r.tid,
        &b,
    );
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 11, false, 30),
        r.tid + 1,
        &b,
    );
    assert!(s.busy() && s.verified == 0 && m.pending.is_empty());
    response(&mut s, &mut m, &r, &b);
    assert_eq!(s.verified, 0);
    m.now = 0.11;
    s.tick(&mut m);
    let read = take(&mut m);
    assert_eq!(read.payload, [0, 0, b'X']);
    assert_ne!(read.tid, r.tid);
    response(&mut s, &mut m, &read, &b);
    assert_eq!(s.verified, 1);
    assert!(!s.busy() && !s.error);
    assert_eq!(m.nodes[&51].params["X"].value, Value::Int(-42));
}

#[test]
fn wrong_readback_stops_queue_without_persisting() {
    let mut m = example();
    let mut s = Services::default();
    let n = m.nodes.get_mut(&51).unwrap();
    n.params.insert("Y".into(), n.params["X"].clone());
    let values = params::import(n, "X 1\nY 2").unwrap().changes;
    s.start(&mut m, 51, Action::Write(values)).unwrap();
    let req = take(&mut m);
    let mut b = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, b'X'];
    response(&mut s, &mut m, &req, &b);
    m.now = 0.1;
    s.tick(&mut m);
    let check = take(&mut m);
    b[1] = 9;
    response(&mut s, &mut m, &check, &b);
    m.now += 1.;
    s.tick(&mut m);
    assert!(s.error && !s.busy() && s.verified == 0 && m.pending.is_empty());
}

#[test]
fn restart_store_erase_stats_and_timeouts() {
    let mut m = example();
    let mut s = Services::default();
    s.start(&mut m, 51, Action::Restart).unwrap();
    let req = take(&mut m);
    assert_eq!(req.payload, [0x1e, 0x1b, 0x55, 0xce, 0xac]);
    response(&mut s, &mut m, &req, &[128]);
    assert!(!s.busy() && !s.error);
    for (op, cmd) in [(Action::Save, 0), (Action::Erase, 1)] {
        s.start(&mut m, 51, op).unwrap();
        let r = take(&mut m);
        assert_eq!(r.payload, [cmd, 0, 0, 0, 0, 0, 0]);
        response(&mut s, &mut m, &r, &[0, 0, 0, 0, 0, 0, 128]);
        assert!(!s.error);
    }
    s.start(&mut m, 51, Action::Stats).unwrap();
    let r = take(&mut m);
    let mut b = vec![0; 36];
    b[0] = 2;
    b[6] = 0xd0;
    b[7] = 7;
    b[12] = 1;
    b[18] = 5;
    b[24] = 12;
    response(&mut s, &mut m, &r, &b);
    let stats = &s.stats[&51];
    assert_eq!(
        stats.total,
        Counts {
            tx: 2,
            rx: 2000,
            errors: 1
        }
    );
    assert_eq!(
        stats.buses,
        [Counts {
            tx: 5,
            rx: 12,
            errors: 0
        }]
    );
    s.start(&mut m, 51, Action::Restart).unwrap();
    m.pending.clear();
    m.now = 1.1;
    s.tick(&mut m);
    assert!(s.error && !s.busy() && m.pending.is_empty());
    m.stop();
    assert!(s.start(&mut m, 51, Action::Restart).is_err());
    assert!(Allocator::start(&m, Path::new(":memory:")).is_err());
}

#[test]
fn dynamic_id_three_stage_timeout_reuse_and_reservation() {
    let mut m = Monitor::default();
    m.activate(125);
    let addr = std::env::temp_dir().join(format!(
        "dronecan-allocation-test-{}.sqlite",
        std::process::id()
    ));
    assert!(!addr.exists());
    let mut s = Services {
        allocator: Some(Allocator::start(&m, &addr).unwrap()),
        ..Default::default()
    };
    let h = Header {
        kind: 1,
        dest: None,
        source: 0,
        request: false,
        priority: 20,
    };
    let uid = b"0123456789ABCDEF";
    let part = |phase: usize| {
        let mut b = vec![u8::from(phase == 0)];
        b.extend(&uid[phase * 6..(phase * 6 + 6).min(16)]);
        b
    };
    feed(&mut s, &mut m, h, 0, &part(0));
    m.pending.clear();
    m.now = 0.55;
    feed(&mut s, &mut m, h, 1, &part(1));
    assert!(m.pending.is_empty());
    for _ in 0..2 {
        for i in 0..3 {
            m.now += 0.05;
            feed(&mut s, &mut m, h, i as u8, &part(i));
            let result = take(&mut m);
            assert_eq!(result.payload[0], if i == 2 { 124 << 1 } else { 0 });
            assert_eq!(result.payload[1..], uid[..(i * 6 + 6).min(16)]);
        }
        s.allocator = None;
        s.allocator = Some(Allocator::start(&m, &addr).unwrap());
    }
    s.allocator = None;
    std::fs::remove_file(addr).unwrap();
}

#[test]
fn firmware_handshake_then_read_uses_target_and_original_tid() {
    let mut m = example();
    let mut s = Services::default();
    assert_eq!(image::short_key("image.bin"), "R01OIQ=");
    let path = std::env::temp_dir().join(format!(
        "dronecan-handshake-test-{}.bin",
        std::process::id()
    ));
    assert!(!path.exists());
    std::fs::write(&path, [7; 42]).unwrap();
    let delivery = Delivery::open(51, &path).unwrap();
    std::fs::remove_file(path).unwrap();
    let key = delivery.key.as_bytes().to_vec();
    s.start(&mut m, 51, Action::Upgrade(delivery)).unwrap();
    let req = take(&mut m);
    assert_eq!(req.header.kind, 40);
    assert_eq!(req.payload[0], 127);
    assert_eq!(&req.payload[1..], key);
    response(&mut s, &mut m, &req, &[0]);
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 45, true, 25),
        7,
        &key,
    );
    let info = take(&mut m);
    assert_eq!(info.tid, 7);
    assert_eq!(info.header.priority, 25);
    assert_eq!(info.payload, [42, 0, 0, 0, 0, 0, 0, 9]);
    let mut payload = vec![0; 5];
    payload.extend(key);
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 48, true, 18),
        2,
        &payload,
    );
    let data = take(&mut m);
    assert_eq!(data.tid, 2);
    assert_eq!(data.header.dest, Some(51));
    assert_eq!(data.payload[2..], [7; 42]);
}

#[test]
fn fd_services_match_reference_frames() {
    let header = Header::service(127, 51, 11, true, 30);
    let body = params::encode("X", Some(&Value::Int(-42))).unwrap();
    let frames = header.try_frames(0, &body, true).unwrap();
    assert_eq!(
        hex(&frames[0].data).replace(' ', "").to_lowercase(),
        "0001d6ffffffffffffff02b0000000c0"
    );
    let req = Header::service(127, 51, 40, true, 30);
    let body = Operation::Upgrade {
        attempt: 1,
        key: "R01OIQ=".into(),
    }
    .payload(127)
    .unwrap();
    assert_eq!(
        hex(&req.try_frames(0, &body, true).unwrap()[0].data)
            .replace(' ', "")
            .to_lowercase(),
        "7f075230314f49513d0000c0"
    );
    let reply = Header::service(127, 51, 48, false, 30);
    let payload = [0u8, 0].into_iter().chain(0..=255).collect::<Vec<_>>();
    let fs = reply.try_frames(0, &payload, true).unwrap();
    assert_eq!(
        fs.iter().map(|f| f.data.len()).collect::<Vec<_>>(),
        [64, 64, 64, 64, 12]
    );
    assert_eq!(&fs[0].data[..2], &[0x3e, 0x5b]);
    let mut a = Assembler::default();
    let complete = fs.iter().find_map(|f| a.feed(0., f).unwrap()).unwrap();
    assert_eq!(complete.payload, payload);
}

#[test]
fn wrong_destination_and_passive_playback_never_serve_files() {
    let mut m = Monitor::default();
    let mut s = Services::default();
    s.files.running = true;
    let h = Header::service(51, 127, 45, true, 10);
    let b = b"no-such-file";
    feed(&mut s, &mut m, h, 7, b);
    assert!(m.pending.is_empty());
    m.activate(126);
    feed(&mut s, &mut m, h, 8, b);
    assert!(m.pending.is_empty());
    m.stop();
    s.tick(&mut m);
    assert!(!s.files.running && s.files.delivery.is_none());
}

#[test]
fn metadata_and_stats_ignore_truncated_payloads() {
    let mut payload = vec![0; 41];
    payload[9] = 3;
    payload[10..14].copy_from_slice(&0xdeadbeefu32.to_le_bytes());
    payload[14..22].copy_from_slice(&0x0123456789abcdefu64.to_le_bytes());
    payload[40] = 3;
    payload.extend([0xaa, 0xbb, 0xcc]);
    payload.extend(b"org.test");
    for i in 0..=44 {
        assert!(Details::parse(&payload[..i]).is_none());
    }
    let d = Details::parse(&payload).unwrap();
    assert_eq!(d.commit, Some(0xdeadbeef));
    assert_eq!(d.crc, Some(0x0123456789abcdef));
    assert_eq!(d.certificate, "AA BB CC");
    for i in [0, 1, 17, 19, 73] {
        assert!(Stats::parse(0., &vec![0; i]).is_none());
    }
}

#[test]
fn enumerated_indexes_require_matching_tid_and_destination() {
    let mut m = example();
    let mut s = Services::default();
    let h = Header::service(127, 51, 11, true, 30);
    let query = Row {
        t: 0.,
        tx: true,
        h,
        tid: 7,
        summary: String::new(),
        payload: vec![1, 8],
    };
    s.observe(&mut m, &query);
    let b = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, b'X'];
    feed(
        &mut s,
        &mut m,
        Header::service(51, 126, 11, false, 30),
        7,
        &b,
    );
    assert_eq!(s.param_index(51, "X"), None);
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 11, false, 30),
        7,
        &b,
    );
    assert_eq!(s.param_index(51, "X"), Some(257));
}

fn announce(s: &mut Services, m: &mut Monitor, uid: u8, uptime: u32) {
    let mut payload = vec![0; 41];
    payload[..4].copy_from_slice(&uptime.to_le_bytes());
    payload[24..40].fill(uid);
    payload.extend(b"test.node");
    feed(s, m, Header::service(51, 127, 1, false, 30), 1, &payload);
}

#[test]
fn expiration_cannot_leave_a_stale_unsent_write() {
    let mut m = example();
    let mut s = Services::default();
    let plan = params::import(&m.nodes[&51], "X -42").unwrap();
    s.start(&mut m, 51, Action::Write(plan.changes)).unwrap();
    assert!(!m.pending.is_empty());
    m.now = 1.1;
    s.tick(&mut m);
    assert!(!s.busy() && s.error && m.pending.is_empty());
}

#[test]
fn identity_change_and_reboot_end_parameter_confirmation_and_pending_writes() {
    let mut m = example();
    let mut s = Services::default();
    announce(&mut s, &mut m, 1, 4000);
    let plan = params::import(&m.nodes[&51], "X -42").unwrap();
    s.start(&mut m, 51, Action::Write(plan.changes)).unwrap();
    announce(&mut s, &mut m, 2, 4001);
    assert!(m.nodes[&51].params.is_empty() && m.pending.is_empty() && !s.busy());
    assert!(s.error && s.generation(51) > 0);
    let generation = s.generation(51);
    s.start(&mut m, 51, Action::Restart).unwrap();
    let mut status = vec![0; 7];
    status[0] = 1;
    feed(&mut s, &mut m, Header::from_id(0x14015533), 0, &status);
    assert!(s.generation(51) > generation && s.error && !s.busy());
    assert!(!m.pending.iter().any(|f| Header::from_id(f.id).kind == 5));
}

#[test]
fn firmware_cancellation_rejection_and_timeout_unpublish_image() {
    let mut m = example();
    let mut s = Services::default();
    s.start(&mut m, 51, Action::Upgrade(Delivery::test_image(51)))
        .unwrap();
    let _sent = take(&mut m);
    s.cancel();
    assert!(s.files.delivery.is_none());
    s.start(&mut m, 51, Action::Upgrade(Delivery::test_image(51)))
        .unwrap();
    let req = take(&mut m);
    response(&mut s, &mut m, &req, &[1]);
    assert!(s.files.delivery.is_none() && !s.busy() && s.error);
    s.start(&mut m, 51, Action::Upgrade(Delivery::test_image(51)))
        .unwrap();
    for t in [1., 3., 4., 6., 7., 9., 10.] {
        m.pending.clear();
        m.now = t;
        m.nodes.get_mut(&51).unwrap().last = t;
        s.tick(&mut m);
    }
    assert!(s.files.delivery.is_none() && !s.busy() && s.error);
}

#[test]
fn accepted_firmware_survives_bootloader_but_not_a_different_device() {
    let mut m = example();
    let mut s = Services::default();
    announce(&mut s, &mut m, 1, 4000);
    s.start(&mut m, 51, Action::Upgrade(Delivery::test_image(51)))
        .unwrap();
    let req = take(&mut m);
    response(&mut s, &mut m, &req, &[0]);
    m.now = 1.;
    feed(
        &mut s,
        &mut m,
        Header::from_id(0x14015533),
        0,
        &[0, 0, 0, 0, 24, 0, 0],
    );
    m.pending.clear();
    assert!(s.files.delivery.is_some());
    let mut payload = vec![0; 5];
    payload.extend(b"testkey");
    m.now = 6.;
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 48, true, 18),
        2,
        &payload,
    );
    assert_eq!(take(&mut m).payload[2..], [7; 256]);
    m.now = 20.;
    announce(&mut s, &mut m, 0, 3);
    assert!(s.files.delivery.is_some());
    announce(&mut s, &mut m, 2, 4);
    assert!(s.files.delivery.is_none());
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 48, true, 18),
        3,
        &payload,
    );
    assert!(m.pending.is_empty());
}

#[test]
fn idle_delivery_expires_but_each_valid_read_extends_the_window() {
    let mut m = example();
    let mut s = Services::default();
    s.start(&mut m, 51, Action::Upgrade(Delivery::test_image(51)))
        .unwrap();
    let req = take(&mut m);
    response(&mut s, &mut m, &req, &[0]);
    let mut payload = vec![0; 5];
    payload.extend(b"testkey");
    m.now = 25.;
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 48, true, 18),
        2,
        &payload,
    );
    m.pending.clear();
    m.now = 51.;
    s.tick(&mut m);
    assert!(s.files.delivery.is_some());
    m.now = 56.;
    feed(
        &mut s,
        &mut m,
        Header::service(51, 127, 48, true, 18),
        3,
        &payload,
    );
    assert!(s.files.delivery.is_none() && m.pending.is_empty());
}
