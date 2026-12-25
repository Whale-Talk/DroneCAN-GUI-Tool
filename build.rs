//! 在编译时生成程序图标，窗口和 Windows 资源使用同一份像素数据。
use std::{env, fs, path::PathBuf};

fn pixel(x: f32, y: f32) -> [u8; 4] {
    if (x.abs() - 22.).max(0.).hypot((y.abs() - 22.).max(0.)) > 10. {
        return [0; 4];
    }
    let teal = [72, 223, 193, 255];
    let line = |ax: f32, ay: f32, bx: f32, by: f32| {
        let dx = bx - ax;
        let dy = by - ay;
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
        (x - ax - t * dx).hypot(y - ay - t * dy) < 2.
    };
    let s = x.signum();
    let t = y.signum();
    if line(0., 23. * t, 21. * s, 12. * t) || line(21. * s, 12. * t, 21. * s, 7. * t) {
        teal
    } else if line(22. * s, 0., 10. * s, 0.)
        || line(10. * s, 0., 4. * s, 8. * s)
        || line(-4., -8., 4., 8.)
    {
        [255; 4]
    } else {
        [17, 32, 49, 255]
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut image = Vec::new();
    for y in 0..64 {
        for x in 0..64 {
            image.extend(pixel(x as f32 - 31.5, y as f32 - 31.5));
        }
    }
    fs::write(dir.join("brand.rgba"), &image).unwrap();
    #[cfg(windows)]
    {
        // ICONDIR、ICONDIRENTRY 和带透明通道的 DIB。
        let mut icon = vec![0u8, 0, 1, 0, 1, 0, 64, 64, 0, 0, 1, 0, 32, 0];
        for n in [
            40u32 + 64 * 64 * 4 + 512,
            22,
            40,
            64,
            128,
            0x00200001,
            0,
            64 * 64 * 4,
            0,
            0,
            0,
            0,
        ] {
            icon.extend(n.to_le_bytes());
        }
        for row in image.as_chunks::<256>().0.iter().rev() {
            for p in row.as_chunks::<4>().0 {
                icon.extend([p[2], p[1], p[0], p[3]]);
            }
        }
        icon.extend([0; 512]);
        let path = dir.join("brand.ico");
        fs::write(&path, icon).unwrap();
        winresource::WindowsResource::new()
            .set("ProductName", "DroneCAN GUI Tool")
            .set("FileDescription", "DroneCAN GUI Tool - Rust")
            .set("OriginalFilename", "DroneCAN GUI Tool.exe")
            .set_icon(&path.to_string_lossy().replace('\\', "/"))
            .compile()
            .expect("Windows icon and version resources");
    }
}
