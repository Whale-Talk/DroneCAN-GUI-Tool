//! AM32 STARTUP_TUNE 参数在总线上是 128 字节二进制数据。
//! 文本输入遵循 RTTTL，仅转换用户或设备提供的参数，不合成声音。
use crate::wire::hex;
const NOTES: [&str; 12] = [
    "c", "c#", "d", "d#", "e", "f", "f#", "g", "g#", "a", "a#", "b",
];

fn frequency(note: i32) -> f64 {
    (261.63 * 2f64.powf(note as f64 / 12.) * 10.).round_ties_even() / 10.
}

pub fn encode(text: &str) -> Result<Vec<u8>, String> {
    let mut result = vec![0; 128];
    if text.is_empty() {
        return Ok(result);
    }
    if let Some(bytes) = text.strip_prefix("hex:") {
        let bytes = bytes
            .split_whitespace()
            .map(|s| u8::from_str_radix(s, 16).map_err(|_| "无效十六进制字节"))
            .collect::<Result<Vec<_>, _>>()?;
        if bytes.len() != 128 {
            return Err("AM32 原始数据需要 128 字节".into());
        }
        return Ok(bytes);
    }
    let mut sections = text.splitn(3, ':');
    let _name = sections.next();
    let defaults = sections.next().ok_or("请输入 RTTTL 文本")?;
    let notes = sections.next().ok_or("请输入 RTTTL 文本")?;
    let mut bpm = 63u16;
    let mut octave = 6;
    let mut duration = 4;
    for setting in defaults.split(',').map(str::trim).filter(|v| !v.is_empty()) {
        let (key, val) = setting.split_once('=').ok_or("RTTTL 默认值格式错误")?;
        let val = val.parse::<u16>().map_err(|_| "RTTTL 默认值应为正整数")?;
        match key {
            "b" | "bpm" if val > 0 => bpm = val,
            "o" if (1..=8).contains(&val) => octave = val as u8,
            "d" if val.is_power_of_two() && val <= 64 => duration = val as u8,
            _ => return Err(format!("无效 RTTTL 默认值 {setting}")),
        }
    }
    result[..2].copy_from_slice(&bpm.to_be_bytes());
    result[2] = octave;
    result[3] = duration;
    let mut cursor = 4;
    for token in notes.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let bad = || format!("无效或超出 AM32 音域的记号 {token}");
        let n = token.to_ascii_lowercase();
        let n = n.as_str();
        let head = n.trim_start_matches(|c: char| c.is_ascii_digit());
        let denominator = if head.len() == n.len() {
            duration
        } else {
            n[..n.len() - head.len()].parse::<u8>().map_err(|_| bad())?
        };
        if !denominator.is_power_of_two() || denominator > 64 {
            return Err(bad());
        }
        let mut chars = head.chars();
        let note = chars.next().ok_or_else(bad)?;
        let mut label = (if note == 'h' { 'b' } else { note }).to_string();
        let mut rest = chars.as_str();
        if let Some(tail) = rest.strip_prefix('#') {
            label.push('#');
            rest = tail;
        }
        let dots = rest.matches('.').count();
        if dots > 4 {
            return Err(bad());
        }
        let oct = rest.replace('.', "");
        let oct = if oct.is_empty() {
            octave
        } else {
            oct.parse::<u8>().map_err(|_| bad())?
        };
        if !(1..=8).contains(&oct) {
            return Err(bad());
        }
        let ms = 240000. / bpm as f64 / denominator as f64 * (2. - 2f64.powi(-(dots as i32)));
        let (mut pulses, period) = if label == "p" {
            (ms.round_ties_even() as usize, 0)
        } else {
            let index = NOTES.iter().position(|v| *v == label).ok_or_else(bad)? as i32;
            let freq = frequency((oct as i32 - 4) * 12 + index);
            let period = ((1e6 / freq - 399.3) / 24.72).round_ties_even();
            if !(1.0..=255.0).contains(&period) {
                return Err(bad());
            }
            ((ms * freq / 1000.).round_ties_even() as usize, period as u8)
        };
        if pulses == 0 {
            return Err(bad());
        }
        while pulses > 0 {
            if cursor + 2 > result.len() {
                return Err("AM32 数据超过 128 字节，未截断或写入".into());
            }
            let part = pulses.min(255);
            result[cursor] = part as u8;
            result[cursor + 1] = period;
            cursor += 2;
            pulses -= part;
        }
    }
    Ok(result)
}

pub fn decode(bytes: &[u8]) -> String {
    if bytes.iter().all(|&v| v == 0) {
        return String::new();
    }
    let fallback = || format!("hex:{}", hex(bytes));
    if bytes.len() < 4 || bytes.len() % 2 != 0 {
        return fallback();
    }
    let bpm = u16::from_be_bytes([bytes[0], bytes[1]]);
    let (octave, duration) = (bytes[2], bytes[3]);
    if bpm == 0 || !(1..=8).contains(&octave) || !duration.is_power_of_two() || duration > 64 {
        return fallback();
    }
    let mut values = Vec::new();
    let mut pulses = 0u32;
    let pairs = bytes[4..].as_chunks::<2>().0.iter().collect::<Vec<_>>();
    for (i, p) in pairs.iter().enumerate() {
        if p[0] == 0 {
            break;
        }
        pulses += p[0] as u32;
        if p[0] == 255
            && pairs
                .get(i + 1)
                .is_some_and(|next| next[0] > 0 && next[1] == p[1])
        {
            continue;
        }
        let (note, oct, ms) = if p[1] == 0 {
            ("p", octave, pulses as f64)
        } else {
            let freq = 1e6 / (p[1] as f64 * 24.72 + 399.3);
            let index = (12. * (freq / 261.63).log2()).round_ties_even() as i32;
            let oct = 4 + index.div_euclid(12);
            if !(1..=8).contains(&oct) {
                return fallback();
            }
            (
                NOTES[index.rem_euclid(12) as usize],
                oct as u8,
                1000. * pulses as f64 / frequency(index),
            )
        };
        pulses = 0;
        let mut best = (f64::INFINITY, 4u8, 0);
        for denom in [1u8, 2, 4, 8, 16, 32, 64] {
            for dots in 0..=4 {
                let candidate = 240000. / bpm as f64 / denom as f64 * (2. - 2f64.powi(-dots));
                if (candidate - ms).abs() < best.0 {
                    best = ((candidate - ms).abs(), denom, dots);
                }
            }
        }
        let prefix = if best.1 == duration {
            String::new()
        } else {
            best.1.to_string()
        };
        let suffix = if oct == octave {
            String::new()
        } else {
            oct.to_string()
        };
        values.push(format!(
            "{prefix}{note}{suffix}{}",
            ".".repeat(best.2 as usize)
        ));
    }
    let text = format!(
        "Melody:b={bpm},o={octave},d={duration}:{}",
        values.join(",")
    );
    // 仅在能够无损还原字节时展示为 RTTTL，否则保留十六进制原文供精确备份。
    let mut padded = bytes.to_vec();
    padded.resize(128, 0);
    if encode(&text).is_ok_and(|candidate| candidate == padded) {
        text
    } else {
        fallback()
    }
}
