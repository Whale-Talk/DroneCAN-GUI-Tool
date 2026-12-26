//! 经典 CAN 与 CAN FD 上的 DroneCAN v0。传输的 CRC 初值来自对应 DSDL 签名。
//! 未知类型可以查看原始载荷，但不能将其当作校验通过的已知类型解码。
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub id: u32,
    pub data: Vec<u8>,
    pub extended: bool,
    pub fd: bool,
}

impl Frame {
    pub fn new(id: u32, data: Vec<u8>) -> Self {
        Self {
            id,
            data,
            extended: true,
            fd: false,
        }
    }

    pub fn valid(&self) -> bool {
        self.id <= if self.extended { 0x1fff_ffff } else { 0x7ff }
            && (self.data.len() <= 8
                || (self.fd && matches!(self.data.len(), 12 | 16 | 20 | 24 | 32 | 48 | 64)))
    }
}

pub fn crc16(init: u16, data: &[u8]) -> u16 {
    let mut crc = init;
    for b in data {
        crc ^= (*b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub source: u8,
    pub dest: Option<u8>,
    pub request: bool,
    pub kind: u16,
    pub priority: u8,
}

impl Header {
    pub fn from_id(id: u32) -> Self {
        let source = (id & 127) as u8;
        let service = id & 128 != 0;
        let kind = if service {
            (id >> 16) & 255
        } else if source == 0 {
            id >> 8 & 3
        } else {
            id >> 8 & 0xffff
        };
        Self {
            source,
            dest: service.then_some((id >> 8 & 127) as u8),
            request: service && id & 0x8000 != 0,
            kind: kind as u16,
            priority: (id >> 24) as u8,
        }
    }

    pub fn service(source: u8, dest: u8, kind: u8, request: bool, priority: u8) -> Self {
        Self {
            source,
            dest: Some(dest),
            kind: kind as u16,
            request,
            priority,
        }
    }

    pub fn id(self) -> u32 {
        let base = ((self.priority as u32) << 24) | self.source as u32;
        match self.dest {
            Some(d) => {
                base | 128
                    | ((d as u32) << 8)
                    | ((self.request as u32) << 15)
                    | ((self.kind as u32) << 16)
            }
            None => base | ((self.kind as u32) << 8),
        }
    }

    // 由 DroneCAN DSDL 生成的名称及传输 CRC 初始值，服务和消息 ID 空间独立。
    fn spec(self) -> Option<(&'static str, u16)> {
        Some(match (self.dest.is_some(), self.kind) {
            (true, 1) => ("GetNodeInfo", 0xd9a7),
            (true, 4) => ("GetTransportStats", 0x4d73),
            (true, 5) => ("RestartNode", 0x1f7f),
            (true, 10) => ("param.ExecuteOpcode", 0xd7d4),
            (true, 11) => ("param.GetSet", 0xfb10),
            (true, 40) => ("file.BeginFirmwareUpdate", 0x729e),
            (true, 48) => ("file.Read", 0x2f12),
            (false, 1) => ("dynamic_node_id.Allocation", 0xf258),
            (false, 4) => ("GlobalTimeSync", 0x7908),
            (false, 341) => ("NodeStatus", 0xbe5f),
            (false, 1000) => ("ahrs.Solution", 0x2055),
            (false, 1003) => ("ahrs.RawIMU", 0x4e3e),
            (false, 1010) => ("actuator.ArrayCommand", 0x5e37),
            (false, 1011) => ("actuator.Status", 0x9a63),
            (false, 1020) => ("air_data.TrueAirspeed", 0x472d),
            (false, 1021) => ("air_data.IndicatedAirspeed", 0x02cf),
            (false, 1028) => ("air_data.StaticPressure", 0xebf4),
            (false, 1029) => ("air_data.StaticTemperature", 0x17a4),
            (false, 1030) => ("esc.RawCommand", 0xe4b8),
            (false, 1031) => ("esc.RPMCommand", 0xf8b4),
            (false, 1034) => ("esc.Status", 0x1591),
            (false, 1036) => ("esc.StatusExtended", 0xe786),
            (false, 1060) => ("gnss.Fix", 0x9510),
            (false, 1061) => ("gnss.Auxiliary", 0x24ae),
            (false, 1062) => ("gnss.RTCMStream", 0x897e),
            (false, 1063) => ("gnss.Fix2", 0xc798),
            (false, 1091) => ("power.CircuitStatus", 0x2cb7),
            (false, 1092) => ("power.BatteryInfo", 0xf674),
            (false, 16370) => ("debug.KeyValue", 0xdd34),
            (false, 16383) => ("debug.LogMessage", 0x4570),
            _ => return None,
        })
    }

    pub fn name(self) -> String {
        self.spec()
            .map(|s| s.0.to_owned())
            .or_else(|| crate::dsdl::info(self).map(|i| i.name))
            .unwrap_or_else(|| {
                format!(
                    "{} #{}",
                    if self.dest.is_some() {
                        "Service"
                    } else {
                        "Message"
                    },
                    self.kind
                )
            })
    }

    pub fn frames(self, tid: u8, data: &[u8]) -> Vec<Frame> {
        self.try_frames(tid, data, false)
            .expect("合法的经典 CAN 传输")
    }

    /// 调用者提供经典 CAN 的尾数组优化载荷。FD 在计算 CRC 前关闭 TAO 并补齐最后一帧的 DLC。
    pub fn try_frames(self, tid: u8, data: &[u8], fd: bool) -> Result<Vec<Frame>, String> {
        if self.priority > 31
            || self.source > 127
            || self
                .dest
                .is_some_and(|d| d == 0 || d > 127 || self.source == 0 || self.kind > 255)
            || (self.source == 0 && (self.kind > 3 || data.len() > 7))
            || data.len() > 4096
        {
            return Err("非法 DroneCAN 标识符或长度".into());
        }
        let mut bytes = if fd {
            crate::dsdl::transcode(self, data, true)?
        } else {
            data.to_vec()
        };
        let capacity = if fd { 63 } else { 7 };
        let multi = bytes.len() > capacity;
        if fd {
            let remain = (bytes.len() + usize::from(multi) * 2) % capacity;
            // 正好填满 63 个数据字节时无需额外帧。
            if remain != 0 {
                let need = remain + 1;
                let rounded = [8usize, 12, 16, 20, 24, 32, 48, 64]
                    .into_iter()
                    .find(|n| *n >= need)
                    .unwrap();
                if need > 8 {
                    bytes.resize(bytes.len() + rounded - need, 0);
                }
            }
        }
        if multi {
            let seed = crate::dsdl::seed(self).ok_or("未知类型的多帧传输需要 DSDL")?;
            let crc = crc16(seed, &bytes);
            bytes.splice(..0, crc.to_le_bytes());
        }
        let count = bytes.len().div_ceil(capacity).max(1);
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let mut d = bytes[i * capacity..((i + 1) * capacity).min(bytes.len())].to_vec();
            d.push(
                (tid & 31)
                    | ((i as u8 & 1) << 5)
                    | (u8::from(i == 0) << 7)
                    | (u8::from(i + 1 == count) << 6),
            );
            frames.push(Frame {
                id: self.id(),
                data: d,
                extended: true,
                fd,
            });
        }
        Ok(frames)
    }
}

struct Part {
    time: f64,
    bytes: Vec<u8>,
    next: u8,
}

#[derive(Default)]
pub struct Assembler {
    parts: HashMap<u32, Part>,
}

#[derive(Debug)]
pub struct Transfer {
    pub header: Header,
    pub tid: u8,
    pub payload: Vec<u8>,
    pub unchecked: bool,
}

impl Assembler {
    // 按 CAN ID 分离并发传输。队列有上限，断续、超时、翻转位或 CRC 异常时丢弃整条传输。
    pub fn feed(&mut self, t: f64, frame: &Frame) -> Result<Option<Transfer>, &'static str> {
        if !frame.valid() {
            return Err("非法 CAN 帧");
        }
        if !frame.extended || frame.data.is_empty() {
            return Ok(None);
        }
        let id = frame.id | (u32::from(frame.fd) << 31);
        let capacity = if frame.fd { 63 } else { 7 };
        let h = Header::from_id(frame.id);
        let (&tail, data) = frame.data.split_last().unwrap();
        let tid = tail & 31;
        let start = tail & 128 != 0;
        let end = tail & 64 != 0;
        if start {
            self.parts.remove(&id);
            if tail & 32 != 0 || h.dest == Some(0) || (h.source == 0 && (!end || h.dest.is_some()))
            {
                return Err("无效起始帧");
            }
            if end {
                return Ok(Some(Transfer {
                    header: h,
                    tid,
                    payload: normalize(h, data, frame.fd)?,
                    unchecked: false,
                }));
            }
            if data.len() != capacity {
                return Err("起始帧长度异常");
            }
            if self.parts.len() >= 512 {
                self.parts.retain(|_, p| t - p.time < 2.0);
            }
            if self.parts.len() >= 512 {
                return Err("并发传输过多");
            }
            self.parts.insert(
                id,
                Part {
                    time: t,
                    bytes: data.to_vec(),
                    next: tid | 32,
                },
            );
            return Ok(None);
        }
        let Some(mut part) = self.parts.remove(&id) else {
            return Err("缺少起始帧");
        };
        if t - part.time > 2.0
            || tail & 63 != part.next
            || data.is_empty()
            || (!end && data.len() != capacity)
            || part.bytes.len() > 4096
        {
            return Err("传输顺序或长度异常");
        }
        part.bytes.extend(data);
        if !end {
            part.next ^= 32;
            part.time = t;
            self.parts.insert(id, part);
            return Ok(None);
        }
        let bytes = part.bytes;
        let payload = bytes[2..].to_vec();
        let signature = crate::dsdl::seed(h);
        if let Some(seed) = signature
            && crc16(seed, &payload) != u16::from_le_bytes([bytes[0], bytes[1]])
        {
            return Err("传输 CRC 校验失败");
        }
        Ok(Some(Transfer {
            header: h,
            tid,
            payload: normalize(h, &payload, frame.fd)?,
            unchecked: signature.is_none(),
        }))
    }
}

pub fn hex(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize(header: Header, data: &[u8], fd: bool) -> Result<Vec<u8>, &'static str> {
    if fd && crate::dsdl::seed(header).is_some() {
        crate::dsdl::transcode(header, data, false).map_err(|_| "CAN FD 载荷格式错误")
    } else {
        Ok(data.to_vec())
    }
}
