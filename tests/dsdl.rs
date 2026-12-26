//! 参考向量来自 dronecan 1.0.27 的 Transfer.to_frames()。
//! 编译和运行本测试无需安装参考库。
use dronecan_gui_tool::{
    dsdl,
    wire::{Assembler, Header, hex},
};
type Vector = (String, u32, String, String, Vec<String>, Vec<String>);

#[test]
fn matches_classic_and_fd_reference_transfers() {
    let cases: Vec<Vector> = serde_json::from_str(include_str!("dsdl-vectors.json")).unwrap();
    assert_eq!(cases.len(), 310);
    let reg = dsdl::Registry::builtins().unwrap();
    for (idx, (name, id, c, f, cframes, fframes)) in cases.into_iter().enumerate() {
        let h = Header::from_id(id);
        assert_eq!(dsdl::info(h).unwrap().name, name);
        let raw = (0..c.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&c[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let value = if idx % 2 == 0 {
            serde_json::json!({})
        } else {
            reg.decode(h, &raw, false)
                .unwrap_or_else(|e| panic!("{name} {e}"))
        };
        let data = reg.encode(h, &value, false).unwrap();
        assert_eq!(hex(&data).replace(' ', "").to_lowercase(), c, "{name}");
        let fd = reg.encode(h, &value, true).unwrap();
        assert_eq!(hex(&fd).replace(' ', "").to_lowercase(), f, "{name}");
        for (fd, expected) in [(false, cframes), (true, fframes)] {
            let frames = h.try_frames(7, &data, fd).unwrap();
            assert_eq!(frames.len(), expected.len(), "{name}");
            let mut asm = Assembler::default();
            for (i, (actual, s)) in frames.iter().zip(expected).enumerate() {
                assert_eq!(actual.id, id);
                assert_eq!(
                    hex(&actual.data).replace(' ', "").to_lowercase(),
                    s,
                    "{name} {fd}"
                );
                let got = asm.feed(1., actual).unwrap();
                assert_eq!(got.is_some(), i + 1 == frames.len());
                if let Some(result) = got {
                    assert_eq!(result.payload, data, "{name}");
                }
            }
        }
    }
}

#[test]
fn load_custom_namespace_without_overwriting_library_on_failure() {
    let path = std::env::temp_dir().join(format!("dronecan-types-{}", std::process::id()));
    let ns = path.join("example");
    std::fs::create_dir_all(&ns).unwrap();
    let file = ns.join("42400.Custom.uavcan");
    std::fs::write(
        &file,
        "uint13 field\nint3 signed_value\nuint8[<=200] bytes\n",
    )
    .unwrap();
    assert_eq!(dsdl::load_dir(Some(&path)).unwrap(), 1);
    let h = Header::from_id(0x14000001 | (42400 << 8));
    let v = serde_json::json!({"field":513,"signed_value":-3,"bytes":[1,2,3,4,5,6,7,8]});
    let bytes = dsdl::encode(h, &v).unwrap();
    assert_eq!(dsdl::decode(h, &bytes).unwrap(), v);
    std::fs::write(&file, "MissingType broken\n").unwrap();
    assert!(dsdl::load_dir(Some(&path)).is_err());
    assert_eq!(dsdl::decode(h, &bytes).unwrap(), v);
    dsdl::load_dir(None).unwrap();
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(ns).unwrap();
    std::fs::remove_dir(path).unwrap();
}
