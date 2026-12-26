//! 支持 BIN、Intel HEX 以及上游工具使用的 JSON 固件封装。
//! 先在本地完整解析，让无效镜像在发送升级请求前就失败。
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Crc, Decompress, FlushDecompress, Status};
use std::{fs::File, io::Read, path::Path};

const MAX_IMAGE: usize = 64 * 1024 * 1024;
const MAX_INPUT: usize = 4 * MAX_IMAGE;

fn read_bounded(reader: impl Read, max: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(format!("文件超出 {} MiB 限制", max / 1024 / 1024));
    }
    Ok(bytes)
}

// 流式解压仅在 zlib 明确报告 StreamEnd 时完成，不能把提前 EOF 当成合法镜像。
fn decompress(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut d = Decompress::new(true);
    let mut block = [0; 16384];
    let mut result = Vec::new();
    loop {
        let before = d.total_in() as usize;
        let status = d
            .decompress(&raw[before..], &mut block, FlushDecompress::None)
            .map_err(|e| e.to_string())?;
        let written = d.total_out() as usize - result.len();
        if result.len() + written > MAX_IMAGE {
            return Err("固件解压后超过 64 MiB".into());
        }
        result.extend_from_slice(&block[..written]);
        if status == Status::StreamEnd {
            if d.total_in() as usize != raw.len() {
                return Err("固件压缩流末尾有额外数据".into());
            }
            return Ok(result);
        }
        if written == 0 && d.total_in() as usize == before {
            return Err("固件压缩流不完整".into());
        }
    }
}

fn unpack(extension: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    if extension == "hex" {
        return intel_hex(data);
    }
    let json: serde_json::Value = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    let key = if extension == "amj" { "hex" } else { "image" };
    let content = json
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("固件缺少 {key} 字段"))?;
    let raw = STANDARD
        .decode(content.split_ascii_whitespace().collect::<String>())
        .map_err(|e| e.to_string())?;
    if key == "hex" {
        return intel_hex(&raw);
    }
    let bytes = decompress(&raw)?;
    if let Some(size) = json.get("image_size").and_then(|v| v.as_u64())
        && bytes.len() as u64 != size
    {
        return Err("解压长度与 image_size 不一致".into());
    }
    Ok(bytes)
}

pub fn load(path: &Path) -> Result<Vec<u8>, String> {
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("请选择普通文件".into());
    }
    if matches!(ext.as_str(), "hex" | "apj" | "amj" | "px4") {
        unpack(&ext, &read_bounded(file, MAX_INPUT)?)
    } else {
        read_bounded(file, MAX_IMAGE)
    }
}

/// 与原版 FileServer_PathKey 相同，使用路径 CRC32 小端值的 Base64 前七位。
pub fn short_key(path: &str) -> String {
    let mut crc = Crc::new();
    crc.update(path.as_bytes());
    STANDARD.encode(crc.sum().to_le_bytes())[..7].replace('/', "_")
}

// Intel HEX 可乱序，先验证所有记录和实际地址范围，再分配镜像缓冲区。
// 与 intelhex.hex2bin 一致，地址间空洞填充 0xff，移除起始地址前的空间。
fn intel_hex(input: &[u8]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(input).map_err(|_| "Intel HEX 应为 ASCII 文本")?;
    let mut base = 0_u64;
    let mut eof = false;
    let mut parts = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let err = || format!("Intel HEX 第 {} 行无效", i + 1);
        let s = line.strip_prefix(':').ok_or_else(err)?;
        if eof
            || !s.bytes().all(|b| b.is_ascii_hexdigit())
            || !(10..=520).contains(&s.len())
            || s.len() % 2 != 0
        {
            return Err(err());
        }
        let b: Vec<u8> = (0..s.len())
            .step_by(2)
            .map(|j| u8::from_str_radix(&s[j..j + 2], 16).map_err(|_| err()))
            .collect::<Result<_, _>>()?;
        if b.len() != b[0] as usize + 5 || b.iter().copied().fold(0u8, u8::wrapping_add) != 0 {
            return Err(err());
        }
        let address = u16::from_be_bytes([b[1], b[2]]) as u64;
        let payload = &b[4..b.len() - 1];
        match (b[3], address, payload) {
            (0, _, p) if !p.is_empty() => {
                let first = base + address;
                if first + p.len() as u64 > (1_u64 << 32) {
                    return Err(err());
                }
                parts.push((first, p.to_vec()));
            }
            (1, 0, []) => eof = true,
            (2, 0, [a, b]) => base = (u16::from_be_bytes([*a, *b]) as u64) << 4,
            (4, 0, [a, b]) => base = (u16::from_be_bytes([*a, *b]) as u64) << 16,
            (3 | 5, 0, [_, _, _, _]) => {}
            _ => return Err(err()),
        }
    }
    if !eof || parts.is_empty() {
        return Err("Intel HEX 缺少数据或结束记录".into());
    }
    parts.sort_unstable_by_key(|part| part.0);
    let start = parts[0].0;
    let mut image = Vec::new();
    for (addr, data) in parts {
        let offset = (addr - start) as usize;
        if offset < image.len() {
            return Err("Intel HEX 地址重叠".into());
        }
        if offset > MAX_IMAGE - data.len() {
            return Err("Intel HEX 地址跨度超过 64 MiB".into());
        }
        image.resize(offset, 255);
        image.extend(data);
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn hex_and_amj() {
        let data = b":020000040800F2\n:03000200010203F5\n:0100000004FB\n:00000001FF\n";
        assert_eq!(intel_hex(data).unwrap(), [4, 255, 1, 2, 3]);
        let json = serde_json::json!({"hex":STANDARD.encode(data)}).to_string();
        assert_eq!(unpack("amj", json.as_bytes()).unwrap(), [4, 255, 1, 2, 3]);
        assert!(intel_hex(b":0100000004FA\n:00000001FF").is_err());
        assert!(intel_hex(b":0100000004FB\n:0100000004FB\n:00000001FF").is_err());
        assert!(intel_hex(b":0100000004FB").is_err());
    }
    #[test]
    fn px4_and_apj_check_decompressed_size() {
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
        z.write_all(&[3, 1, 4]).unwrap();
        let mut json =
            serde_json::json!({"image":STANDARD.encode(z.finish().unwrap()),"image_size":3});
        for ext in ["px4", "apj"] {
            assert_eq!(unpack(ext, json.to_string().as_bytes()).unwrap(), [3, 1, 4]);
        }
        json["image_size"] = serde_json::json!(4);
        assert!(unpack("apj", json.to_string().as_bytes()).is_err());
    }
    #[test]
    fn reject_truncated_firmware_even_after_last_uncompressed_byte() {
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
        let bytes = vec![17; 32768];
        z.write_all(&bytes).unwrap();
        let mut raw = z.finish().unwrap();
        assert_eq!(decompress(&raw).unwrap(), bytes);
        raw.pop();
        assert!(decompress(&raw).is_err());
    }
}
