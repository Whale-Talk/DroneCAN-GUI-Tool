//! 经典 CAN 上的 DroneCAN v0。传输的 CRC 初值来自对应 DSDL 签名。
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
        self.spec().map(|s| s.0.to_owned()).unwrap_or_else(|| {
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
        if data.len() <= 7 {
            let mut bytes = data.to_vec();
            bytes.push(0xc0 | (tid & 31));
            return vec![Frame::new(self.id(), bytes)];
        }
        let (_, seed) = self
            .spec()
            .expect("sending requires a known DSDL signature");
        let mut bytes = crc16(seed, data).to_le_bytes().to_vec();
        bytes.extend(data);
        let count = bytes.len().div_ceil(7);
        bytes
            .chunks(7)
            .enumerate()
            .map(|(i, p)| {
                let mut d = p.to_vec();
                d.push(
                    (tid & 31)
                        | ((i as u8 & 1) << 5)
                        | (u8::from(i == 0) << 7)
                        | (u8::from(i + 1 == count) << 6),
                );
                Frame::new(self.id(), d)
            })
            .collect()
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
        if !frame.extended || frame.fd || frame.data.is_empty() {
            return Ok(None);
        }
        let id = frame.id;
        let h = Header::from_id(id);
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
                    payload: data.to_vec(),
                    unchecked: false,
                }));
            }
            if data.len() != 7 {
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
            || (!end && data.len() != 7)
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
        if let Some((_, seed)) = h.spec()
            && crc16(seed, &payload) != u16::from_le_bytes([bytes[0], bytes[1]])
        {
            return Err("传输 CRC 校验失败");
        }
        Ok(Some(Transfer {
            header: h,
            tid,
            payload,
            unchecked: h.spec().is_none(),
        }))
    }
}

pub fn hex(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}
