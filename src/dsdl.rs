//! DroneCAN v0 DSDL。标准定义编入程序，外部命名空间先完整解析、核对签名再整体替换。
//! 不执行 DSDL 中的表达式；常量只供查阅，不出现在序列化流和签名字段中。
use crate::wire::{Header, crc16};
use half::f16;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    sync::{Arc, OnceLock, RwLock},
};

type Result<T> = std::result::Result<T, String>;
type Sources = BTreeMap<String, String>;
type Key = (bool, u16);
#[derive(Clone, Debug)]
pub struct Info {
    pub name: String,
    pub id: Option<u16>,
    pub service: bool,
    pub source: Arc<str>,
    pub signature: u64,
    pub seed: u16,
}
impl Info {
    pub fn header(&self, response: bool) -> Option<Header> {
        Some(Header {
            kind: self.id?,
            dest: self.service.then_some(1),
            request: self.service && !response,
            source: 127,
            priority: 20,
        })
    }
}
#[derive(Clone, Debug)]
enum Atom {
    Void,
    Bool,
    Int,
    Uint,
    Float,
    Record(String),
}
#[derive(Clone, Debug)]
struct Field {
    name: String,
    atom: Atom,
    width: usize,
    array: Option<(bool, usize)>,
    trunc: bool,
    normalized: String,
}
#[derive(Clone, Default)]
struct Part {
    union: bool,
    fields: Vec<Field>,
}
#[derive(Clone)]
struct Schema {
    info: Info,
    parts: Vec<Part>,
    minimum: usize,
    override_sig: Option<u64>,
}
#[derive(Default)]
pub struct Registry {
    definitions: BTreeMap<String, Schema>,
    by_id: HashMap<Key, String>,
}
static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();
fn registry() -> &'static RwLock<Registry> {
    REGISTRY.get_or_init(|| RwLock::new(Registry::builtins().expect("内置 DSDL 必须通过签名测试")))
}
fn read() -> std::sync::RwLockReadGuard<'static, Registry> {
    registry().read().unwrap_or_else(|e| e.into_inner())
}
pub fn list() -> Vec<Info> {
    read()
        .definitions
        .values()
        .map(|s| s.info.clone())
        .collect()
}
pub fn info(h: Header) -> Option<Info> {
    read().schema(h).map(|s| s.info.clone())
}
pub fn seed(h: Header) -> Option<u16> {
    read().schema(h).map(|s| s.info.seed)
}
pub fn decode(h: Header, data: &[u8]) -> Result<Value> {
    read().decode(h, data, false)
}
pub fn encode(h: Header, value: &Value) -> Result<Vec<u8>> {
    read().encode(h, value, false)
}
pub fn transcode(h: Header, data: &[u8], to_fd: bool) -> Result<Vec<u8>> {
    let reg = read();
    let v = reg.decode(h, data, !to_fd)?;
    reg.encode(h, &v, to_fd)
}

fn walk(
    dir: &Path,
    prefix: &str,
    src: &mut Sources,
    depth: usize,
    bytes: &mut usize,
) -> Result<()> {
    if depth > 32 {
        return Err("DSDL 目录层级过深".into());
    }
    for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let ft = item.file_type().map_err(|e| e.to_string())?;
        let file = item.file_name().to_string_lossy().into_owned();
        if ft.is_symlink() || file.starts_with('.') {
            continue;
        }
        let key = format!("{prefix}{file}");
        if ft.is_dir() {
            walk(&item.path(), &format!("{key}/"), src, depth + 1, bytes)?;
        } else if ft.is_file() && (file.ends_with(".uavcan") || file.ends_with(".dsdl")) {
            *bytes += item.metadata().map_err(|e| e.to_string())?.len() as usize;
            if *bytes > 8_388_608 || src.len() >= 4096 {
                return Err("自定义类型库过大".into());
            }
            src.insert(
                key,
                fs::read_to_string(item.path()).map_err(|e| e.to_string())?,
            );
        }
    }
    Ok(())
}
pub fn load_dir(dir: Option<&Path>) -> Result<usize> {
    let mut reg = Registry::builtins()?;
    let mut count = 0;
    if let Some(dir) = dir {
        let mut src = BTreeMap::new();
        walk(dir, "", &mut src, 0, &mut 0)?;
        if src.is_empty() {
            return Err("目录中没有 .uavcan 或 .dsdl 文件".into());
        }
        let direct = src.keys().any(|s| !s.contains('/'));
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        for (k, v) in src {
            let path = if direct { format!("{name}/{k}") } else { k };
            reg.add(&path, &v)?;
            count += 1;
        }
        reg.resolve()?;
    }
    *registry().write().unwrap_or_else(|e| e.into_inner()) = reg;
    Ok(count)
}

// 与 v0 的 CRC-64-WE 签名算法一致；组合类型按定义顺序拼入子类型签名和当前值。
fn signature(previous: u64, bytes: &[u8]) -> u64 {
    let mut v = !previous;
    for b in bytes {
        v ^= (*b as u64) << 56;
        for _ in 0..8 {
            v = if v >> 63 != 0 {
                (v << 1) ^ 0x42f0e1eba9ea3693
            } else {
                v << 1
            };
        }
    }
    !v
}
fn ident(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
fn bitlen(v: usize) -> usize {
    (usize::BITS - v.max(1).leading_zeros()) as usize
}

fn parse_field(line: &str, ns: &str) -> Result<Field> {
    let mut tokens = line.split_whitespace();
    let mut ty = tokens.next().ok_or("无字段")?;
    let trunc = ty == "truncated";
    if trunc || ty == "saturated" {
        ty = tokens.next().ok_or("缺少类型")?;
    }
    let mut array = None;
    if let Some((base, suffix)) = ty.split_once('[') {
        let expr = suffix.strip_suffix(']').ok_or("数组定义错误")?;
        let size = expr
            .trim_start_matches('<')
            .trim_start_matches('=')
            .parse::<usize>()
            .map_err(|_| "数组长度错误")?;
        let size = size.saturating_sub(usize::from(
            expr.starts_with('<') && !expr.starts_with("<="),
        ));
        if !(1..=65535).contains(&size) {
            return Err("数组长度越界".into());
        }
        array = Some((expr.starts_with('<'), size));
        ty = base;
    }
    let num = |s: &str| s.parse::<usize>().map_err(|_| "位数无效");
    let (atom, width) = if let Some(n) = ty.strip_prefix("uint") {
        (Atom::Uint, num(n)?)
    } else if let Some(n) = ty.strip_prefix("int") {
        (Atom::Int, num(n)?)
    } else if let Some(n) = ty.strip_prefix("float") {
        (Atom::Float, num(n)?)
    } else if let Some(n) = ty.strip_prefix("void") {
        (Atom::Void, num(n)?)
    } else if ty == "bool" {
        (Atom::Bool, 1)
    } else {
        if !ty.split('.').all(ident) {
            return Err(format!("非法类型 {ty}"));
        }
        (
            Atom::Record(if ty.contains('.') {
                ty.into()
            } else {
                format!("{ns}.{ty}")
            }),
            0,
        )
    };
    let name = tokens.next().unwrap_or("");
    if tokens.next().is_some()
        || (!matches!(atom, Atom::Void) && !ident(name))
        || matches!(atom, Atom::Void) && (!name.is_empty() || array.is_some())
    {
        return Err(format!("无效字段 {line}"));
    }
    if !matches!(atom, Atom::Record(_))
        && (!(1..=64).contains(&width)
            || matches!(atom, Atom::Float) && !matches!(width, 16 | 32 | 64))
    {
        return Err(format!("非法位宽 {ty}"));
    }
    let mut normalized = match &atom {
        Atom::Record(n) => n.clone(),
        Atom::Void => ty.into(),
        _ => format!("{} {ty}", if trunc { "truncated" } else { "saturated" }),
    };
    if let Some((dynamic, n)) = array {
        normalized.push_str(&format!("[{}{n}]", if dynamic { "<=" } else { "" }));
    }
    if !name.is_empty() {
        normalized.push(' ');
        normalized.push_str(name);
    }
    Ok(Field {
        name: name.into(),
        atom,
        width,
        array,
        trunc,
        normalized,
    })
}

impl Registry {
    pub fn builtins() -> Result<Self> {
        let src: Sources =
            serde_json::from_str(include_str!("../assets/dsdl.json")).map_err(|e| e.to_string())?;
        let mut reg = Self::default();
        for (path, txt) in src {
            reg.add(&path, &txt)?;
        }
        reg.resolve()?;
        Ok(reg)
    }
    fn schema(&self, h: Header) -> Option<&Schema> {
        self.definitions
            .get(self.by_id.get(&(h.dest.is_some(), h.kind))?)
    }
    fn add(&mut self, path: &str, src: &str) -> Result<()> {
        let (ns, file) = path
            .rsplit_once('/')
            .ok_or("请选择包含命名空间的 DSDL 目录")?;
        let ns = ns.replace('/', ".");
        let mut parts = file.split('.').collect::<Vec<_>>();
        parts.pop();
        let id = if parts
            .first()
            .is_some_and(|s| s.bytes().all(|v| v.is_ascii_digit()))
        {
            Some(parts.remove(0).parse::<u16>().map_err(|_| "类型 ID 越界")?)
        } else {
            None
        };
        if !matches!(parts.len(), 1 | 3) || !ident(parts[0]) || !ns.split('.').all(ident) {
            return Err(format!("DSDL 名称无效 {path}"));
        }
        let name = format!("{ns}.{}", parts[0]);
        if self.definitions.contains_key(&name) {
            return Err(format!("重复定义 {name}"));
        }
        let mut parts = vec![Part::default()];
        let mut override_sig = None;
        for (i, raw) in src.trim_start_matches('\u{feff}').lines().enumerate() {
            let l = raw.split('#').next().unwrap().trim();
            if l.is_empty() {
                continue;
            }
            let p = parts.last_mut().unwrap();
            match l {
                "---" => {
                    if parts.len() != 1 {
                        return Err(format!("{name} 多个响应段"));
                    }
                    parts.push(Part::default());
                }
                "@union" => p.union = true,
                _ if l.starts_with("OVERRIDE_SIGNATURE ") => {
                    let sig = l
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .trim_start_matches("0x");
                    override_sig = Some(u64::from_str_radix(sig, 16).map_err(|_| "非法覆盖签名")?);
                }
                _ if l.replace("<=", "").contains('=') => continue,
                _ => {
                    let f = parse_field(l, &ns).map_err(|e| format!("{path}:{} {e}", i + 1))?;
                    if !f.name.is_empty() && p.fields.iter().any(|other| other.name == f.name) {
                        return Err(format!("{name} 重复字段 {}", f.name));
                    }
                    p.fields.push(f);
                }
            }
        }
        if parts
            .iter()
            .any(|p| p.union && (p.fields.len() < 2 || p.fields.iter().any(|f| f.name.is_empty())))
        {
            return Err(format!("不合法的联合类型 {name}"));
        }
        let service = parts.len() == 2;
        if let Some(id) = id {
            if service && id > 255 {
                return Err("服务 ID 超出 8 位".into());
            }
            if let Some(other) = self.by_id.insert((service, id), name.clone()) {
                return Err(format!("类型号冲突 {other} 和 {name}"));
            }
        }
        self.definitions.insert(
            name.clone(),
            Schema {
                info: Info {
                    name,
                    id,
                    service,
                    source: Arc::from(src),
                    signature: 0,
                    seed: 0,
                },
                parts,
                minimum: 0,
                override_sig,
            },
        );
        Ok(())
    }
    fn resolve(&mut self) -> Result<()> {
        let mut cache = HashMap::new();
        for k in self.definitions.keys() {
            self.measure(k, &mut cache, &mut Vec::new())?;
        }
        for (name, (sig, min)) in cache {
            let s = self.definitions.get_mut(&name).unwrap();
            s.minimum = min;
            s.info.signature = sig;
            s.info.seed = crc16(0xffff, &sig.to_le_bytes());
        }
        Ok(())
    }
    fn measure(
        &self,
        name: &str,
        cache: &mut HashMap<String, (u64, usize)>,
        stack: &mut Vec<String>,
    ) -> Result<(u64, usize)> {
        if let Some(&done) = cache.get(name) {
            return Ok(done);
        }
        if stack.len() > 32 || stack.iter().any(|k| k == name) {
            return Err(format!("DSDL 循环引用或嵌套过深 {name}"));
        }
        let s = self
            .definitions
            .get(name)
            .ok_or_else(|| format!("找不到复合类型 {name}"))?;
        if !stack.is_empty() && s.info.service {
            return Err("服务不能作为嵌套字段".into());
        }
        stack.push(name.into());
        let mut normalized = vec![name.to_owned()];
        let mut nested = Vec::new();
        let mut minimum = 0usize;
        for (idx, p) in s.parts.iter().enumerate() {
            if idx > 0 {
                normalized.push("---".into());
            }
            if p.union {
                normalized.push("@union".into());
            }
            let mut min = if p.union { usize::MAX } else { 0 };
            for f in &p.fields {
                normalized.push(f.normalized.clone());
                let width = match &f.atom {
                    Atom::Record(sub) => {
                        let (sig, len) = self.measure(sub, cache, stack)?;
                        nested.push(sig);
                        len
                    }
                    _ => f.width,
                };
                let len = match f.array {
                    Some((true, _)) => 0,
                    Some((false, n)) => width.saturating_mul(n),
                    _ => width,
                };
                min = if p.union {
                    min.min(len)
                } else {
                    min.saturating_add(len)
                };
            }
            if p.union {
                min = min.saturating_add(bitlen(p.fields.len() - 1));
            }
            minimum = minimum.saturating_add(min);
        }
        let mut sig = s
            .override_sig
            .unwrap_or_else(|| signature(0, normalized.join("\n").as_bytes()));
        for n in nested {
            let prev = sig;
            sig = signature(signature(sig, &n.to_le_bytes()), &prev.to_le_bytes());
        }
        stack.pop();
        cache.insert(name.into(), (sig, minimum));
        Ok((sig, minimum))
    }
    fn part(&self, h: Header) -> Result<&Part> {
        let s = self
            .schema(h)
            .ok_or_else(|| format!("未定义的类型 #{}", h.kind))?;
        Ok(&s.parts[usize::from(h.dest.is_some() && !h.request)])
    }
    pub fn decode(&self, h: Header, data: &[u8], fd: bool) -> Result<Value> {
        let mut stream = Codec {
            reg: self,
            bytes: data.to_vec(),
            read: true,
            pos: 0,
            budget: 65536,
        };
        let value = stream.record(self.part(h)?, &Value::Null, !fd)?;
        let remaining = stream.bytes.len() * 8 - stream.pos;
        if (!fd && remaining >= 8) || (fd && remaining > 127) {
            return Err(format!("多余的载荷 {remaining} bit"));
        }
        Ok(value)
    }
    pub fn encode(&self, h: Header, value: &Value, fd: bool) -> Result<Vec<u8>> {
        let mut stream = Codec {
            reg: self,
            bytes: Vec::new(),
            read: false,
            pos: 0,
            budget: 65536,
        };
        stream.record(self.part(h)?, value, !fd)?;
        Ok(stream.bytes)
    }
}

struct Codec<'a> {
    reg: &'a Registry,
    bytes: Vec<u8>,
    read: bool,
    pos: usize,
    budget: usize,
}
impl Codec<'_> {
    // 字段按低字节在前排列，字节内从最高位向最低位排布，非整字节字段最后一组只占剩余位。
    fn bits(&mut self, n: usize, mut v: u64) -> Result<u64> {
        if self.read && self.pos + n > self.bytes.len() * 8 {
            return Err("DSDL 载荷过短".into());
        }
        if self.pos + n > 65536 * 8 {
            return Err("超过传输长度限制".into());
        }
        let mut raw = if self.read { 0 } else { v };
        for i in (0..n).step_by(8) {
            let count = (n - i).min(8);
            for j in (0..count).rev() {
                let mask = 0x80 >> (self.pos % 8);
                if self.read {
                    if self.bytes[self.pos / 8] & mask != 0 {
                        raw |= 1u64 << (i + j);
                    }
                } else {
                    if self.pos / 8 == self.bytes.len() {
                        self.bytes.push(0);
                    }
                    if v & (1 << j) != 0 {
                        self.bytes[self.pos / 8] |= mask;
                    }
                }
                self.pos += 1;
            }
            v >>= 8;
        }
        Ok(raw)
    }
    fn record(&mut self, part: &Part, value: &Value, tao: bool) -> Result<Value> {
        let mut out = Map::new();
        if !self.read && !value.is_null() {
            let obj = value.as_object().ok_or("复合类型需要 JSON 对象")?;
            if let Some(k) = obj
                .keys()
                .find(|k| !part.fields.iter().any(|f| &f.name == *k))
            {
                return Err(format!("未知字段 {k}"));
            }
            if part.union && obj.len() > 1 {
                return Err("联合体只能选择一个字段".into());
            }
        }
        let tag = if part.union {
            let field = part
                .fields
                .iter()
                .position(|f| value.get(&f.name).is_some())
                .unwrap_or(0);
            let tag = self.bits(bitlen(part.fields.len() - 1), field as u64)? as usize;
            if tag >= part.fields.len() {
                return Err("非法联合标签".into());
            }
            Some(tag)
        } else {
            None
        };
        for (i, f) in part.fields.iter().enumerate() {
            if tag.is_some_and(|sel| sel != i) {
                continue;
            }
            let last = tao && (tag.is_some() || i + 1 == part.fields.len());
            let v = value.get(&f.name).unwrap_or(&Value::Null);
            let result = if let Some((dynamic, n)) = f.array {
                let min = if let Atom::Record(key) = &f.atom {
                    self.reg.definitions[key].minimum
                } else {
                    f.width
                };
                let tail = dynamic && last && min >= 8;
                let string = if matches!(f.atom, Atom::Uint) && f.width == 8 {
                    v.as_str().map(|s| s.as_bytes())
                } else {
                    None
                };
                if !self.read && !v.is_null() && !v.is_array() && string.is_none() {
                    return Err(format!("{} 需要数组", f.name));
                }
                let supplied = string.map_or_else(|| v.as_array().map_or(0, Vec::len), <[u8]>::len);
                if supplied > n {
                    return Err(format!("{} 超出数组容量", f.name));
                }
                let count = if !dynamic {
                    n
                } else if tail {
                    supplied
                } else if self.read {
                    self.bits(bitlen(n), 0)? as usize
                } else {
                    self.bits(bitlen(n), supplied as u64)?;
                    supplied
                };
                if count > n {
                    return Err("DSDL 数组长度越界".into());
                }
                let mut items = vec![];
                let mut index = 0;
                while if tail && self.read {
                    self.bytes.len() * 8 - self.pos >= 8
                } else {
                    index < count
                } {
                    if index >= n {
                        return Err("尾数组长度越界".into());
                    }
                    let byte;
                    let item = if let Some(bytes) = string {
                        byte = Value::from(*bytes.get(index).unwrap_or(&0));
                        &byte
                    } else {
                        v.get(index).unwrap_or(&Value::Null)
                    };
                    let result = self.atom(f, item, !tail && last && index + 1 == count)?;
                    if self.read {
                        items.push(result);
                    }
                    index += 1;
                }
                Value::Array(items)
            } else {
                self.atom(f, v, last)?
            };
            if self.read && !f.name.is_empty() {
                out.insert(f.name.clone(), result);
            }
        }
        Ok(Value::Object(out))
    }
    fn atom(&mut self, f: &Field, value: &Value, tao: bool) -> Result<Value> {
        self.budget = self.budget.checked_sub(1).ok_or("DSDL 数据项过多")?;
        if let Atom::Record(k) = &f.atom {
            return self.record(&self.reg.definitions[k].parts[0], value, tao);
        }
        let w = f.width;
        let raw = if self.read || value.is_null() {
            0
        } else {
            match f.atom {
                Atom::Bool => value
                    .as_bool()
                    .map(u64::from)
                    .or_else(|| value.as_u64().filter(|v| *v < 2))
                    .ok_or("无效布尔值")?,
                Atom::Float => {
                    let x = value
                        .as_f64()
                        .or_else(|| value.as_str()?.parse().ok())
                        .ok_or("无效浮点数")?;
                    let x = if !f.trunc && x.is_finite() {
                        let max = match w {
                            16 => 65504.,
                            32 => f32::MAX as f64,
                            _ => f64::MAX,
                        };
                        x.clamp(-max, max)
                    } else {
                        x
                    };
                    match w {
                        16 => f16::from_f64(x).to_bits() as u64,
                        32 => (x as f32).to_bits() as u64,
                        _ => x.to_bits(),
                    }
                }
                Atom::Int | Atom::Uint => {
                    let x = value
                        .as_i64()
                        .map(i128::from)
                        .or_else(|| value.as_u64().map(i128::from))
                        .or_else(|| value.as_bool().map(i128::from))
                        .ok_or_else(|| format!("{} 需要整数", f.name))?;
                    let signed = matches!(f.atom, Atom::Int);
                    let max = 1i128 << (w - usize::from(signed));
                    if f.trunc {
                        x as u64
                    } else {
                        x.clamp(if signed { -max } else { 0 }, max - 1) as u64
                    }
                }
                _ => 0,
            }
        };
        let v = self.bits(w, raw)?;
        if !self.read {
            return Ok(Value::Null);
        }
        Ok(match f.atom {
            Atom::Void => Value::Null,
            Atom::Bool => Value::Bool(v != 0),
            Atom::Int => Value::from(((v << (64 - w)) as i64) >> (64 - w)),
            Atom::Float => {
                let x = match w {
                    16 => f16::from_bits(v as u16).to_f64(),
                    32 => f32::from_bits(v as u32) as f64,
                    _ => f64::from_bits(v),
                };
                if x.is_finite() {
                    Value::from(x)
                } else {
                    Value::String(x.to_string())
                }
            }
            _ => Value::from(v),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_reference_signatures() {
        let reg = Registry::builtins().unwrap();
        assert_eq!(reg.definitions.len(), 147);
        for line in include_str!("../tests/signatures.tsv").lines() {
            let (name, signature) = line.split_once('\t').unwrap();
            assert_eq!(
                reg.definitions[name].info.signature,
                u64::from_str_radix(signature, 16).unwrap(),
                "{name}"
            );
        }
    }
    #[test]
    fn sample_reencoded_as_fd() {
        let mut classic = crate::wire::Assembler::default();
        let mut fd = crate::wire::Assembler::default();
        let mut count = 0;
        for (t, frame) in crate::capture::read(crate::capture::DEMO).unwrap() {
            let now = t as f64 / 1000000.;
            if let Some(tr) = classic.feed(now, &frame).unwrap() {
                let d = decode(tr.header, &tr.payload).unwrap();
                let encoded = encode(tr.header, &d).unwrap();
                assert_eq!(encoded, tr.payload, "{:?}", tr.header);
                for f in tr.header.try_frames(tr.tid, &tr.payload, true).unwrap() {
                    assert!(f.fd && f.valid());
                    if let Some(decoded) = fd.feed(now, &f).unwrap() {
                        assert_eq!(decoded.payload, tr.payload);
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 1756);
    }
}
