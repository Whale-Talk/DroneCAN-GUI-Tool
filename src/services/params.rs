//! 节点参数的类型检查、.parm 互操作以及 GetSet 线格式。
//! 先完整验证文件、生成变更列表，任何格式错误都不会触发写请求。
use super::am32;
use crate::model::{Node, Param, Value, param};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub name: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Debug, Default)]
pub struct Import {
    pub changes: Vec<Change>,
    pub ignored: Vec<String>,
    pub unchanged: usize,
}

fn text_bytes<'a>(name: &str, payload: &'a [u8]) -> Option<&'a [u8]> {
    if name != "STARTUP_TUNE" || payload.first()? & 7 != 4 {
        return None;
    }
    let count = *payload.get(1)? as usize;
    payload.get(2..2 + count)
}

pub(super) fn decoded(payload: &[u8]) -> Option<(String, Param)> {
    let (name, mut p) = param(payload)?;
    if let Some(raw) = text_bytes(&name, payload) {
        p.value = Value::Text(am32::decode(raw));
        if let Some(default) = text_bytes(&name, payload.get(2 + raw.len()..)?) {
            p.default = Value::Text(am32::decode(default));
        }
    }
    Some((name, p))
}

pub fn validate(name: &str, p: &Param, value: &str) -> Result<Value, String> {
    let err = || format!("{name} 的值无效，范围 {} 至 {}", p.min, p.max);
    let v = match p.value {
        Value::Empty => return Err(format!("{name} 未返回参数类型")),
        Value::Int(_) => {
            let n = value.trim().parse::<i64>().map_err(|_| err())?;
            if matches!(p.min,Value::Int(min) if n<min) || matches!(p.max,Value::Int(max) if n>max)
            {
                return Err(err());
            }
            Value::Int(n)
        }
        Value::Float(_) => {
            let n = value.trim().parse::<f32>().map_err(|_| err())?;
            if !n.is_finite()
                || matches!(p.min,Value::Float(min) if n<min)
                || matches!(p.max,Value::Float(max) if n>max)
            {
                return Err(err());
            }
            Value::Float(n)
        }
        Value::Bool(_) => Value::Bool(match value.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "t" | "y" | "yes" => true,
            "false" | "0" | "f" | "n" | "no" => false,
            _ => return Err(format!("{name} 需要布尔值 True 或 False")),
        }),
        Value::Text(_) => Value::Text(value.to_string()),
    };
    encode(name, Some(&v))?;
    Ok(v)
}

pub fn export(node: &Node) -> Result<String, String> {
    if node.params.is_empty() {
        return Err("请先读取参数".into());
    }
    let mut out = String::new();
    for (key, param) in &node.params {
        if matches!(param.value, Value::Empty) {
            continue;
        }
        if key.contains(char::is_whitespace) || key.starts_with(['#', ';']) {
            return Err(format!("参数名 {key} 不适合 .parm 格式"));
        }
        let value = match &param.value {
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Text(v) if v.contains(['\r', '\n']) => {
                return Err(format!("参数 {key} 包含换行，无法无损导出 .parm"));
            }
            v => v.to_string(),
        };
        out.push_str(&format!("{key} {value}\n"));
    }
    Ok(out)
}

pub fn import(node: &Node, content: &str) -> Result<Import, String> {
    let mut seen = BTreeSet::new();
    let mut plan = Import::default();
    for (i, line) in content.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        let Some((name, raw)) = line.split_once(char::is_whitespace) else {
            return Err(format!("参数文件第 {} 行缺少值", i + 1));
        };
        if !seen.insert(name) {
            return Err(format!("重复的参数 {name}"));
        }
        let Some(p) = node.params.get(name) else {
            plan.ignored.push(name.into());
            continue;
        };
        let v = validate(name, p, raw).map_err(|e| format!("第 {} 行，{e}", i + 1))?;
        if v == p.value {
            plan.unchanged += 1;
            continue;
        }
        plan.changes.push(Change {
            name: name.into(),
            from: p.value.clone(),
            to: v,
        });
    }
    if seen.is_empty() {
        return Err("文件没有可读取的参数".into());
    }
    Ok(plan)
}

pub(super) fn encode(name: &str, value: Option<&Value>) -> Result<Vec<u8>, String> {
    if name.is_empty() || name.len() > 92 || name.contains('\0') {
        return Err("参数名须为 1 至 92 字节".into());
    }
    // uint13 index 为零，Value 的三位标签正好填满第二字节。name 使用尾数组优化。
    let mut b = vec![0u8];
    match value {
        None => b.push(0),
        Some(Value::Int(n)) => {
            b.push(1);
            b.extend(n.to_le_bytes());
        }
        Some(Value::Float(n)) if n.is_finite() => {
            b.push(2);
            b.extend(n.to_le_bytes());
        }
        Some(Value::Bool(v)) => b.extend([3, u8::from(*v)]),
        Some(Value::Text(s)) => {
            let raw = if name == "STARTUP_TUNE" {
                am32::encode(s)?
            } else {
                s.as_bytes().to_vec()
            };
            if raw.len() > 128 {
                return Err(format!("{name} 字符串超过 128 字节"));
            }
            b.extend([4, raw.len() as u8]);
            b.extend(raw);
        }
        _ => return Err("不支持的参数值".into()),
    }
    b.extend(name.as_bytes());
    Ok(b)
}

pub(super) fn equal(name: &str, a: &Value, b: &Value) -> bool {
    if name == "STARTUP_TUNE" {
        return matches!((encode(name,Some(a)),encode(name,Some(b))),(Ok(x),Ok(y)) if x==y);
    }
    a == b
}
