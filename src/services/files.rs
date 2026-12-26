//! 只提供原版 GetInfo / Read 服务。普通共享与升级镜像独立，远端路径永远不直接作为本机路径打开。
use super::image;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug)]
pub struct SharedPath {
    pub path: PathBuf,
    pub key: Option<String>,
    pub hits: u64,
    directory: bool,
}

fn key_for(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(windows)]
    let path = path
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .to_lowercase();
    image::short_key(&path)
}

/// 固件升级期间保持只读快照，即使磁盘上的原文件发生变化也不会给出混合镜像。
#[derive(Debug)]
pub struct Delivery {
    pub target: u8,
    pub name: String,
    pub key: String,
    data: Vec<u8>,
    pub reads: usize,
    pub furthest: usize,
    /// 升级中的身份与已有节点绑定。进入 bootloader 时可暂时收不到 UID。
    pub(super) uid: String,
    pub(super) accepted: bool,
    pub(super) last_activity: f64,
}

impl Delivery {
    #[cfg(test)]
    pub(super) fn test_image(target: u8) -> Self {
        Self {
            target,
            key: "testkey".to_owned(),
            name: "test.bin".to_owned(),
            data: vec![7; 512],
            reads: 0,
            furthest: 0,
            uid: String::new(),
            accepted: false,
            last_activity: 0.,
        }
    }
    pub fn open(target: u8, path: &Path) -> Result<Self, String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let data = image::load(&path)?;
        if data.is_empty() {
            return Err("固件为空".into());
        }
        Ok(Self {
            target,
            key: key_for(&path),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            data,
            reads: 0,
            furthest: 0,
            uid: String::new(),
            accepted: false,
            last_activity: 0.,
        })
    }
    pub fn size(&self) -> usize {
        self.data.len()
    }
}

struct Cache {
    path: PathBuf,
    modified: SystemTime,
    data: Vec<u8>,
}

#[derive(Default)]
pub struct FileServer {
    pub running: bool,
    pub paths: Vec<SharedPath>,
    pub delivery: Option<Delivery>,
    cache: Option<Cache>,
}

const NOT_FOUND: i16 = 2;
const IO: i16 = 5;
const DENIED: i16 = 13;
const INVALID: i16 = 22;
const TOO_LARGE: i16 = 27;
const CHUNK: usize = 256;

impl FileServer {
    pub fn add(&mut self, path: &Path) -> Result<(), String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        if !path.is_file() && !path.is_dir() {
            return Err("请指定文件或目录".into());
        }
        let directory = path.is_dir();
        let key = (!directory).then(|| key_for(&path));
        if self
            .paths
            .iter()
            .any(|p| p.path == path || key.is_some() && key == p.key)
        {
            return Err("该路径或短路径已在列表中".into());
        }
        self.paths.push(SharedPath {
            path,
            directory,
            key,
            hits: 0,
        });
        Ok(())
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.paths.len() {
            self.paths.remove(index);
            self.cache = None;
        }
        if self.paths.is_empty() {
            self.running = false;
        }
    }

    pub fn stop(&mut self) {
        self.running = false;
        self.cache = None;
        for p in &mut self.paths {
            p.hits = 0;
        }
    }

    fn resolve(&self, key: &str) -> Result<(usize, PathBuf), i16> {
        let path = Path::new(key);
        if key.is_empty()
            || key.len() > 200
            || key.contains(['\\', ':', '\0'])
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(DENIED);
        }
        for (i, p) in self.paths.iter().enumerate() {
            let candidate = if p.directory {
                p.path.join(path)
            } else if p.key.as_deref() == Some(key) || p.path.file_name() == Some(path.as_os_str())
            {
                p.path.clone()
            } else {
                continue;
            };
            // 排除上层目录、盘符、符号链接和 Windows 重解析点越出已授权路径的情况。
            if let Ok(real) = candidate.canonicalize()
                && real.starts_with(&p.path)
                && real.is_file()
            {
                return Ok((i, real));
            }
        }
        Err(NOT_FOUND)
    }

    fn chunk(&mut self, node: u8, key: &str, offset: Option<usize>) -> Result<(u64, Vec<u8>), i16> {
        if let Some(d) = self.delivery.as_mut()
            && d.key == key
        {
            if node != d.target {
                return Err(DENIED);
            }
            if let Some(off) = offset {
                let bytes = slice(&d.data, off);
                d.reads += 1;
                if off <= d.size() {
                    d.furthest = d.furthest.max(off + bytes.len());
                }
                return Ok((d.size() as u64, bytes));
            }
            return Ok((d.size() as u64, vec![]));
        }
        if !self.running {
            return Err(DENIED);
        }
        let (idx, path) = self.resolve(key)?;
        self.paths[idx].hits += 1;
        let ext = path
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "apj" | "px4" | "hex" | "amj") {
            let modified = path
                .metadata()
                .and_then(|meta| meta.modified())
                .map_err(|_| IO)?;
            if self
                .cache
                .as_ref()
                .is_none_or(|c| c.path != path || c.modified != modified)
            {
                let data = image::load(&path).map_err(|_| IO)?;
                self.cache = Some(Cache {
                    path,
                    modified,
                    data,
                });
            }
            let data = &self.cache.as_ref().ok_or(IO)?.data;
            return Ok((
                data.len() as u64,
                offset.map_or_else(Vec::new, |off| slice(data, off)),
            ));
        }
        let mut f = File::open(path).map_err(|_| IO)?;
        let size = f.metadata().map_err(|_| IO)?.len();
        if size >= 1u64 << 40 {
            return Err(TOO_LARGE);
        }
        let mut bytes = vec![];
        if let Some(off) = offset {
            f.seek(SeekFrom::Start(off as u64)).map_err(|_| IO)?;
            f.take(CHUNK as u64)
                .read_to_end(&mut bytes)
                .map_err(|_| IO)?;
        }
        Ok((size, bytes))
    }

    /// file.GetInfo 响应使用 uint40 size，file.Read 响应使用 int16 error 和尾数组。
    pub(super) fn answer(&mut self, node: u8, kind: u16, payload: &[u8]) -> Option<Vec<u8>> {
        if !self.running && self.delivery.is_none() {
            return None;
        }
        let (offset, key) = match kind {
            45 => (None, payload),
            48 if payload.len() >= 5 => {
                let mut b = [0; 8];
                b[..5].copy_from_slice(&payload[..5]);
                (
                    Some(usize::try_from(u64::from_le_bytes(b)).ok()?),
                    &payload[5..],
                )
            }
            _ => return None,
        };
        let key = std::str::from_utf8(key).map_err(|_| INVALID);
        let result = key.and_then(|s| self.chunk(node, s, offset));
        let (size, chunk, error) = match result {
            Ok((size, chunk)) => (size, chunk, 0_i16),
            Err(e) => (0, vec![], e),
        };
        let mut data = Vec::with_capacity(CHUNK + 2);
        if kind == 45 {
            data.extend(&size.to_le_bytes()[..5]);
        }
        data.extend(error.to_le_bytes());
        if kind == 45 {
            data.push(if error == 0 { 9 } else { 0 })
        } else {
            data.extend(chunk)
        }
        Some(data)
    }
}

fn slice(data: &[u8], off: usize) -> Vec<u8> {
    data.get(off..)
        .map_or_else(Vec::new, |tail| tail[..tail.len().min(CHUNK)].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serves_whitelisted_content_only_and_freezes_upgrade() {
        let dir = std::env::temp_dir().join(format!("dronecan-files-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("sample.bin");
        std::fs::write(&path, [8; 259]).unwrap();
        let mut f = FileServer::default();
        f.add(&dir).unwrap();
        assert!(f.answer(42, 45, b"sample.bin").is_none());
        f.running = true;
        assert_eq!(
            f.answer(42, 45, b"sample.bin").unwrap(),
            [3, 1, 0, 0, 0, 0, 0, 9]
        );
        let mut b = vec![0, 1, 0, 0, 0];
        b.extend(b"sample.bin");
        assert_eq!(f.answer(42, 48, &b).unwrap(), [0, 0, 8, 8, 8]);
        b[0] = 3;
        assert_eq!(f.answer(42, 48, &b).unwrap(), [0, 0]);
        for rel in [
            "../sample.bin",
            "C:/data",
            "/etc/passwd",
            "a\\..\\b",
            "demo:stream",
        ] {
            assert_eq!(f.answer(42, 45, rel.as_bytes()).unwrap()[5], 13);
        }
        f.stop();
        let d = Delivery::open(42, &path).unwrap();
        let mut req = vec![0; 5];
        req.extend(d.key.as_bytes());
        f.delivery = Some(d);
        std::fs::write(&path, [1]).unwrap();
        assert_eq!(f.answer(42, 48, &req).unwrap().len(), 258);
        assert_eq!(f.answer(41, 48, &req).unwrap(), [13, 0]);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
