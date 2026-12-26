//! 连接窗口与适配器控制面板。连接配置和运行时应答分离，设备密码只在本次连接时使用。
use super::{App, Connection, INK, MUTED, RED};
use dronecan_gui_tool::link::{
    self, Backend, Config, Control, MavEndpoint, MavOptions, Reply, SPEEDS,
};
use eframe::egui::*;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Slcan,
    Auto,
    Multicast,
    MavSerial,
    UdpIn,
    UdpOut,
    TcpOut,
    TcpIn,
    Socket,
    Pcan,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Slcan => "SLCAN 串口",
            Self::Auto => "串口自动识别",
            Self::Multicast => "UDP 组播",
            Self::MavSerial => "MAVCAN 串口",
            Self::UdpIn => "MAVCAN UDP 监听",
            Self::UdpOut => "MAVCAN UDP 连接",
            Self::TcpOut => "MAVCAN TCP 连接",
            Self::TcpIn => "MAVCAN TCP 监听",
            Self::Socket => "SocketCAN",
            Self::Pcan => "PCAN-Basic",
        }
    }
    fn serial(self) -> bool {
        matches!(self, Self::Slcan | Self::Auto | Self::MavSerial)
    }
    fn mav(self) -> bool {
        matches!(
            self,
            Self::Auto | Self::MavSerial | Self::UdpIn | Self::UdpOut | Self::TcpIn | Self::TcpOut
        )
    }
}

pub(super) struct Adapters {
    kind: Kind,
    backend: Option<Backend>,
    port: String,
    ports: Vec<String>,
    baud: String,
    speed: usize,
    multicast: u8,
    interface: String,
    interfaces: Vec<String>,
    pcan: u16,
    channels: Vec<(u16, String)>,
    timing: String,
    bus: u8,
    target: u8,
    filtered: bool,
    applied: (u8, bool),
    changing: bool,
    key: Zeroizing<String>,
    env_key: bool,
    address: String,
    listen: String,
    pub(super) fd: bool,
    fd_capable: bool,
    status: String,
    cli: CliPanel,
}

impl Default for Adapters {
    fn default() -> Self {
        Self {
            kind: Kind::Slcan,
            backend: None,
            port: String::new(),
            ports: vec![],
            baud: "115200".into(),
            speed: 8,
            multicast: 0,
            interface: "can0".into(),
            interfaces: vec![],
            pcan: 0x51,
            channels: link::pcan_channels(),
            timing: concat!(
                "f_clock=80000000,nom_brp=4,nom_tseg1=15,nom_tseg2=4,nom_sjw=4,",
                "data_brp=2,data_tseg1=15,data_tseg2=4,data_sjw=4"
            )
            .into(),
            applied: (1, false),
            changing: false,
            bus: 1,
            target: 0,
            filtered: false,
            key: Zeroizing::new(String::new()),
            env_key: std::env::var_os("DRONECAN_SIGNING_KEY").is_some(),
            address: "127.0.0.1:5760".into(),
            listen: "0.0.0.0:14550".into(),
            fd: false,
            fd_capable: true,
            status: String::new(),
            cli: CliPanel::default(),
        }
    }
}

fn combo(ui: &mut Ui, id: &str, label: &str, value: &mut String, values: &[String], hint: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(
            TextEdit::singleline(value)
                .desired_width(180.)
                .hint_text(hint),
        );
        ComboBox::from_id_salt(id)
            .selected_text("从列表选择")
            .width(130.)
            .show_ui(ui, |ui| {
                if values.is_empty() {
                    ui.label("未检测到设备");
                }
                for p in values {
                    ui.selectable_value(value, p.clone(), p);
                }
            });
    });
}

impl Adapters {
    fn can_bitrate(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("CAN 速率");
            ComboBox::from_id_salt("slcan_speed")
                .selected_text(format!("{} kbps", SPEEDS[self.speed] / 1000))
                .show_ui(ui, |ui| {
                    for (i, speed) in SPEEDS.iter().enumerate().rev() {
                        ui.selectable_value(&mut self.speed, i, format!("{} kbps", speed / 1000));
                    }
                });
        });
    }
    fn bus_options(&mut self, ui: &mut Ui, switch_bus: bool) {
        ui.horizontal(|ui| {
            ui.label("远端总线");
            ui.add_enabled_ui(switch_bus, |ui| {
                ui.selectable_value(&mut self.bus, 1, "CAN 1");
                ui.selectable_value(&mut self.bus, 2, "CAN 2");
            })
            .response
            .on_disabled_hover_text("切换总线前请先断开当前主动会话");
            ui.separator();
            ui.checkbox(&mut self.filtered, "低带宽过滤").on_hover_text(
                "只转发节点管理、文件、参数、调试、隧道和统计等类型。常规遥测可能被过滤。",
            );
        });
    }
    fn options(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("接口");
            ComboBox::from_id_salt("adapter_kind")
                .width(210.)
                .selected_text(self.kind.label())
                .show_ui(ui, |ui| {
                    for kind in [
                        Kind::Slcan,
                        Kind::Auto,
                        Kind::Multicast,
                        Kind::MavSerial,
                        Kind::UdpIn,
                        Kind::UdpOut,
                        Kind::TcpOut,
                        Kind::TcpIn,
                        Kind::Pcan,
                        Kind::Socket,
                    ] {
                        let supported = kind != Kind::Socket || cfg!(target_os = "linux");
                        ui.add_enabled_ui(supported, |ui| {
                            if ui
                                .selectable_value(&mut self.kind, kind, kind.label())
                                .changed()
                            {
                                self.status.clear();
                            }
                        })
                        .response
                        .on_disabled_hover_text("SocketCAN 仅在 Linux 上可用");
                    }
                });
            ui.checkbox(&mut self.fd, "发送 CAN FD");
        });
        if self.kind.serial() {
            combo(ui, "ports", "串口设备", &mut self.port, &self.ports, "COM3");
            ui.horizontal(|ui| {
                ui.label("串口波特率");
                ui.add(TextEdit::singleline(&mut self.baud).desired_width(110.));
                ComboBox::from_id_salt("baud_options")
                    .selected_text("常用值")
                    .show_ui(ui, |ui| {
                        for n in [9600, 115200, 460800, 921600, 1_000_000, 3_000_000] {
                            ui.selectable_value(&mut self.baud, n.to_string(), n.to_string());
                        }
                    });
            });
        }
        match self.kind {
            Kind::Slcan | Kind::Auto => {
                self.can_bitrate(ui);
                ui.colored_label(
                    MUTED,
                    if self.kind == Kind::Auto {
                        "先等待 MAVLink 报文 1.1 秒，未识别时按 SLCAN 初始化。"
                    } else {
                        "打开串口后按 SLCAN 标准设置适配器速率。"
                    },
                );
            }
            Kind::Multicast => {
                ui.horizontal(|ui| {
                    ui.label("逻辑总线");
                    ui.add(DragValue::new(&mut self.multicast).range(0..=255));
                    ui.monospace(format!("239.65.82.{}:57732", self.multicast));
                });
            }
            Kind::Socket => {
                combo(
                    ui,
                    "can_devices",
                    "Linux 接口",
                    &mut self.interface,
                    &self.interfaces,
                    "can0",
                );
                ui.colored_label(MUTED, "使用已由操作系统配置好速率和 MTU 的 CAN 接口。");
            }
            Kind::Pcan => {
                let current = self
                    .channels
                    .iter()
                    .find(|c| c.0 == self.pcan)
                    .map(|c| c.1.clone())
                    .unwrap_or_else(|| format!("0x{:04X}", self.pcan));
                ui.horizontal(|ui| {
                    ui.label("通道");
                    ComboBox::from_id_salt("pcan_devices")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (handle, name) in &self.channels {
                                ui.selectable_value(&mut self.pcan, *handle, name);
                            }
                        });
                    if ui.button("检测可用通道").clicked() {
                        match link::available_pcan() {
                            Ok(found) if !found.is_empty() => {
                                self.pcan = found[0].0;
                                self.status = format!("检测到 {} 个可用通道", found.len());
                                self.channels = found;
                            }
                            Ok(_) => self.status = "未检测到可用 PCAN 通道".into(),
                            Err(e) => self.status = e.to_string(),
                        }
                    }
                    if ui.button("全部通道").clicked() {
                        self.channels = link::pcan_channels();
                    }
                });
                if self.fd {
                    ui.label("PCAN FD 位定时（示例为仲裁段 1 Mbps，数据段 2 Mbps）");
                    ui.add(
                        TextEdit::multiline(&mut self.timing)
                            .desired_rows(3)
                            .desired_width(450.),
                    );
                } else {
                    self.can_bitrate(ui);
                }
                ui.colored_label(
                    MUTED,
                    "需要安装 PEAK 驱动和 PCAN-Basic。连接前请核对设备与速率。",
                );
            }
            Kind::UdpIn | Kind::TcpIn => {
                ui.horizontal(|ui| {
                    ui.label("本地监听地址");
                    ui.text_edit_singleline(&mut self.listen);
                });
            }
            Kind::UdpOut | Kind::TcpOut => {
                ui.horizontal(|ui| {
                    ui.label("对端地址");
                    ui.text_edit_singleline(&mut self.address);
                });
            }
            Kind::MavSerial => (),
        }
        if self.kind.mav() {
            ui.separator();
            self.bus_options(ui, true);
            ui.horizontal(|ui| {
                ui.label("MAVLink 目标系统");
                ui.add(DragValue::new(&mut self.target).range(0..=255));
                ui.colored_label(MUTED, "0 自动识别");
            });
            ui.horizontal(|ui| {
                ui.label("MAVLink 2 签名口令");
                ui.add_enabled(
                    !self.env_key,
                    TextEdit::singleline(&mut *self.key)
                        .password(true)
                        .desired_width(190.)
                        .hint_text("可选 · ASCII"),
                );
            });
            if std::env::var_os("DRONECAN_SIGNING_KEY").is_some() {
                ui.checkbox(&mut self.env_key, "使用环境变量 DRONECAN_SIGNING_KEY");
            }
            ui.colored_label(
                MUTED,
                "MAVCAN 每秒发送 CAN 转发请求。启用签名后只接受通过校验的对端。",
            );
        }
    }

    fn config(&self) -> Result<(Config, String), String> {
        let port = self.port.trim().to_string();
        let baud = self.baud.parse::<u32>().unwrap_or(0);
        if self.kind.serial() && (port.is_empty() || !(9600..=3_000_000).contains(&baud)) {
            return Err("请输入串口名称和 9600 至 3000000 之间的波特率".into());
        }
        let speed = self.speed;
        let cfg = match self.kind {
            Kind::Slcan => {
                return Ok((
                    Config::Slcan {
                        port: port.clone(),
                        baud,
                        speed,
                    },
                    format!("SLCAN  ·  {port}"),
                ));
            }
            Kind::Multicast => {
                return Ok((
                    Config::Multicast(self.multicast),
                    format!("mcast:{}", self.multicast),
                ));
            }
            Kind::Socket => {
                let name = self.interface.trim();
                if name.is_empty() {
                    return Err("请填写 SocketCAN 接口名".into());
                }
                return Ok((
                    Config::SocketCan {
                        interface: name.into(),
                        fd: self.fd,
                    },
                    name.into(),
                ));
            }
            Kind::Pcan => {
                if self.fd && self.timing.trim().is_empty() {
                    return Err("请填写 PCAN FD 位定时参数".into());
                }
                let desc = self
                    .channels
                    .iter()
                    .find(|c| c.0 == self.pcan)
                    .map(|c| c.1.clone())
                    .unwrap_or_else(|| format!("PCAN 0x{:X}", self.pcan));
                return Ok((
                    Config::Pcan {
                        handle: self.pcan,
                        speed,
                        fd_timing: self.fd.then(|| self.timing.trim().to_string()),
                    },
                    desc,
                ));
            }
            kind => {
                let secret = if self.env_key {
                    Zeroizing::new(
                        std::env::var("DRONECAN_SIGNING_KEY").map_err(|_| "签名环境变量不可用")?,
                    )
                } else {
                    self.key.clone()
                };
                let options = MavOptions::new(self.bus, self.target, self.filtered, &secret)
                    .map_err(|e| e.to_string())?;
                if kind == Kind::Auto {
                    return Ok((
                        Config::AutoSerial {
                            port: port.clone(),
                            baud,
                            speed,
                            options,
                        },
                        port,
                    ));
                }
                let endpoint = match kind {
                    Kind::MavSerial => MavEndpoint::Serial { port, baud },
                    Kind::UdpIn => MavEndpoint::UdpListen(self.listen.trim().into()),
                    Kind::UdpOut => MavEndpoint::UdpOut(self.address.trim().into()),
                    Kind::TcpIn => MavEndpoint::TcpListen(self.listen.trim().into()),
                    Kind::TcpOut => MavEndpoint::TcpOut(self.address.trim().into()),
                    _ => unreachable!(),
                };
                Config::MavCan { endpoint, options }
            }
        };
        Ok((cfg, format!("MAVCAN  ·  CAN {}", self.bus)))
    }
}

impl App {
    pub(super) fn rescan(&mut self) {
        let a = &mut self.adapters;
        a.ports = serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.port_name)
            .collect();
        if a.port.is_empty()
            && let Some(p) = a.ports.first()
        {
            a.port = p.clone();
        }
        a.interfaces = link::socketcan_interfaces();
    }

    pub(super) fn dialog(&mut self, ctx: &Context) {
        let mut open = self.setup;
        Window::new("连接设置")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(480.);
                ui.spacing_mut().item_spacing = vec2(10., 12.);
                if self.link.is_some() {
                    self.connected_settings(ui);
                } else {
                    self.adapters.options(ui);
                    ui.separator();
                    ui.colored_label(
                        MUTED,
                        "默认匿名监听，不发送 DroneCAN 帧。连接后可在此设置本地 ID。",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("刷新设备").clicked() {
                            self.rescan()
                        }
                        if ui
                            .add(
                                Button::new(RichText::new("连接设备").color(Color32::WHITE))
                                    .fill(INK)
                                    .corner_radius(18),
                            )
                            .clicked()
                        {
                            match self.adapters.config() {
                                Ok((config, name)) => {
                                    self.reset();
                                    self.source = name;
                                    self.setup = false;
                                    let a = &mut self.adapters;
                                    a.backend = None;
                                    a.applied = (a.bus, a.filtered);
                                    a.changing = false;
                                    a.status.clear();
                                    a.key.zeroize();
                                    a.cli = CliPanel::default();
                                    a.fd_capable = a.kind != Kind::Pcan || a.fd;
                                    self.monitor.fd = a.fd;
                                    self.link = Some(Connection::open(config));
                                }
                                Err(e) => self.adapters.status = e,
                            }
                        }
                    });
                }
                if !self.adapters.status.is_empty() {
                    ui.label(&self.adapters.status);
                }
            });
        self.setup &= open;
        if !self.setup {
            self.adapters.key.zeroize();
        }
    }

    fn connected_settings(&mut self, ui: &mut Ui) {
        let waiting = if self.ready {
            "已连接"
        } else if self.adapters.backend == Some(Backend::MavCan) {
            "正在等待 MAVLink 对端"
        } else {
            "正在连接"
        };
        ui.label(format!("{}   {waiting}", self.source));
        if self.ready {
            if let Some(id) = self.monitor.local {
                ui.label(format!("本地节点 ID    {id}"));
            } else {
                ui.label("匿名监听中。设置本地 ID 后将广播心跳并查询节点信息。");
                ui.horizontal(|ui| {
                    ui.label("本地节点 ID");
                    ui.add(DragValue::new(&mut self.local).range(1..=127));
                    let used = self.monitor.nodes.contains_key(&self.local);
                    if ui
                        .add_enabled(!used && !self.adapters.changing, Button::new("应用"))
                        .clicked()
                    {
                        self.monitor.activate(self.local);
                        self.setup = false;
                    }
                    if used {
                        ui.colored_label(RED, "ID 已被占用");
                        if let Some(id) = (1..=127)
                            .rev()
                            .find(|id| !self.monitor.nodes.contains_key(id))
                            && ui.button(format!("改用 {id}")).clicked()
                        {
                            self.local = id;
                        }
                    }
                });
                ui.colored_label(MUTED, "请确认该 ID 未被其他设备占用。");
            }
            if ui
                .add_enabled(
                    self.adapters.fd_capable,
                    Checkbox::new(&mut self.adapters.fd, "发送 CAN FD"),
                )
                .on_disabled_hover_text("需断开并以 PCAN FD 位定时重新连接")
                .changed()
            {
                self.monitor.fd = self.adapters.fd;
            }
        }
        if self.adapters.backend == Some(Backend::MavCan) {
            let a = &mut self.adapters;
            let switch_bus = self.monitor.local.is_none();
            if !switch_bus {
                a.bus = a.applied.0;
            }
            ui.add_enabled_ui(!a.changing && self.ready, |ui| {
                a.bus_options(ui, switch_bus);
                if ui.button("应用总线与过滤设置").clicked()
                    && let Some(link) = &self.link
                {
                    match link.controls.send(Control::MavCan {
                        bus: a.bus,
                        filtered: a.filtered,
                    }) {
                        Ok(()) => {
                            a.changing = true;
                            a.status = "已请求转发，正在等待对端响应…".into();
                        }
                        Err(_) => a.status = "适配器已断开".into(),
                    }
                }
            });
            ui.colored_label(MUTED, "转发由对端 ACK 或实收帧确认。过滤消息没有独立回执。");
        }
        if self.adapters.backend == Some(Backend::Slcan)
            && self.ready
            && ui.button("打开适配器控制面板").clicked()
        {
            self.open_adapter_panel();
            self.setup = false;
        }
        if ui.button("断开连接").clicked() {
            self.end_session();
            self.source = "已断开".into();
            self.setup = false;
        }
    }

    pub(super) fn open_adapter_panel(&mut self) {
        let Some(link) = &self.link else {
            self.toast("请先连接支持 CLI 扩展的 SLCAN 适配器");
            return;
        };
        if !self.ready || self.adapters.backend != Some(Backend::Slcan) {
            self.toast("控制面板仅适用于支持 CLI 扩展的 SLCAN 适配器");
            return;
        }
        let cli = &mut self.adapters.cli;
        cli.visible = true;
        if !cli.pending {
            cli.send(link, "stat");
        }
    }

    pub(super) fn adapter_panel(&mut self, ctx: &Context) {
        let a = &mut self.adapters;
        let Some(link) = &self.link else {
            if a.backend.take().is_some() {
                a.cli = CliPanel::default();
                a.status.clear();
            }
            return;
        };
        for result in link.replies.try_iter() {
            match result {
                Reply::Backend(backend) => {
                    a.backend = Some(backend);
                    if a.kind == Kind::Auto {
                        self.source = format!(
                            "{}  ·  {}",
                            if backend == Backend::MavCan {
                                "MAVCAN"
                            } else {
                                "SLCAN"
                            },
                            a.port
                        );
                    }
                }
                Reply::Error(e) => {
                    if a.backend == Some(Backend::Slcan) {
                        a.cli.pending = false;
                        a.cli.reload = false;
                        a.cli.notice = e;
                    } else {
                        a.changing = false;
                        (a.bus, a.filtered) = a.applied;
                        a.status = e;
                    }
                }
                Reply::Cli { query, lines } => a.cli.receive(link, query, lines),
            }
        }
        if a.cli.visible {
            a.cli.show(ctx, link);
        }
    }
    // 与 Rx/Tx 共用一条 FIFO，先消化旧总线帧，再清理缓存，再接收新总线的首帧。
    pub(super) fn apply_bus_change(&mut self, bus: u8, filtered: bool) {
        let a = &mut self.adapters;
        let switched = bus != a.applied.0;
        a.changing = false;
        a.applied = (bus, filtered);
        self.source = format!("MAVCAN  ·  CAN {bus}");
        a.status = "已收到总线转发确认。过滤设置已发送，设备是否采用请核对报文。".into();
        if switched {
            self.clear_session_data();
        }
    }
}

#[derive(Clone)]
struct Setting {
    name: String,
    value: String,
    default: String,
    range: Option<(f64, f64)>,
    integer: bool,
}
impl Setting {
    fn parse(line: &str) -> Option<Self> {
        let (key, raw) = line.split_once('=')?;
        let name = key.trim().to_string();
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
        {
            return None;
        }
        let value = raw.trim().split([' ', '[', '(']).next()?.to_string();
        let v = value.parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        let range = if let Some((_, limits)) = raw.split_once('[') {
            let (lo, hi) = limits.split_once(']')?.0.split_once(',')?;
            let lo = lo.trim().parse::<f64>().ok()?;
            let hi = hi.trim().parse::<f64>().ok()?;
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return None;
            }
            Some((lo, hi))
        } else {
            None
        };
        let default = raw
            .split_once('(')
            .and_then(|(_, s)| s.split_once(')'))
            .map_or(String::new(), |(v, _)| v.trim().to_string());
        let integer = value.parse::<i64>().is_ok();
        Some(Self {
            name,
            value,
            range,
            default,
            integer,
        })
    }
    fn set_command(&self) -> Result<String, String> {
        let text = self.value.trim();
        if self.integer && text.parse::<i64>().is_err() {
            return Err("该参数需要整数".into());
        }
        let v = text.parse::<f64>().map_err(|_| "请输入有效数值")?;
        if !v.is_finite() || self.range.is_some_and(|(lo, hi)| !(lo..=hi).contains(&v)) {
            return Err("参数值超出范围".into());
        }
        Ok(format!("cfg set {} {text}", self.name))
    }
}

#[derive(Default)]
struct CliPanel {
    visible: bool,
    tab: usize,
    pending: bool,
    dirty: bool,
    reload: bool,
    interval: f32,
    last: Option<Instant>,
    notice: String,
    state: Vec<String>,
    settings: Vec<Setting>,
    draft: Option<Setting>,
    manual: String,
    output: String,
    history: Vec<String>,
    confirm: Option<String>,
    close_prompt: bool,
}

impl CliPanel {
    fn send(&mut self, link: &Connection, cmd: &str) {
        if self.pending {
            return;
        }
        match link.controls.send(Control::Cli(cmd.into())) {
            Ok(()) => {
                self.pending = true;
                self.notice = "等待适配器响应…".into();
                self.last = Some(Instant::now());
            }
            Err(_) => self.notice = "接口已断开".into(),
        }
    }
    fn receive(&mut self, link: &Connection, query: String, lines: Vec<String>) {
        self.pending = false;
        self.notice = "已收到响应".into();
        self.output = lines.join(
            "
",
        );
        match query.as_str() {
            "stat" => self.state = lines,
            "cfg list" => {
                self.settings = lines
                    .iter()
                    .filter_map(|line| Setting::parse(line))
                    .collect();
                let skipped = lines.len() - self.settings.len();
                if skipped > 0 {
                    self.notice = format!("{skipped} 行未解析，请在命令行查看原始响应");
                }
            }
            "cfg save" | "cfg erase" if lines.is_empty() => {
                self.dirty = false;
                self.notice = if query == "cfg save" {
                    "已保存配置".into()
                } else {
                    "已擦除配置".into()
                };
                if query == "cfg erase" {
                    self.send(link, "cfg list");
                }
            }
            q if q.starts_with("cfg set ") && lines.is_empty() => {
                self.dirty = true;
                self.draft = None;
                self.send(link, "cfg list");
            }
            q if q.starts_with("cfg set ") || q == "cfg save" || q == "cfg erase" => {
                self.notice = format!("操作未确认，设备返回 {}", lines.join(" "));
            }
            _ => (),
        }
    }
    fn state_ui(&mut self, ui: &mut Ui, link: &Connection) {
        if self.interval == 0. {
            self.interval = 1.;
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.pending, Button::new("刷新状态"))
                .clicked()
            {
                self.send(link, "stat");
            }
            ui.checkbox(&mut self.reload, "定时刷新");
            ui.add(
                DragValue::new(&mut self.interval)
                    .range(0.5..=10.)
                    .speed(0.1)
                    .suffix(" 秒"),
            );
        });
        if self.reload
            && !self.pending
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_secs_f32(self.interval))
        {
            self.send(link, "stat");
        }
        ScrollArea::vertical().max_height(300.).show(ui, |ui| {
            Grid::new("cli_state").striped(true).show(ui, |ui| {
                for line in &self.state {
                    let (name, value) = line.split_once(':').unwrap_or((line, ""));
                    ui.monospace(name.trim());
                    ui.monospace(value.trim());
                    ui.end_row();
                }
            });
        });
    }
    fn config_ui(&mut self, ui: &mut Ui, link: &Connection) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.pending, Button::new("读取配置"))
                .clicked()
            {
                self.send(link, "cfg list");
            }
            for (label, cmd) in [("保存至设备", "cfg save"), ("擦除设备配置", "cfg erase")]
            {
                if ui.add_enabled(!self.pending, Button::new(label)).clicked() {
                    self.confirm = Some(cmd.into());
                }
            }
            if self.dirty {
                ui.colored_label(RED, "有未保存更改");
            }
        });
        ScrollArea::both().max_height(240.).show(ui, |ui| {
            Grid::new("cli_cfg").striped(true).show(ui, |ui| {
                for label in ["参数名", "当前值", "默认值", "范围", ""] {
                    ui.strong(label);
                }
                ui.end_row();
                for s in &self.settings {
                    ui.monospace(&s.name);
                    ui.label(&s.value);
                    ui.label(&s.default);
                    ui.label(
                        s.range
                            .map_or_else(|| "—".to_string(), |(a, b)| format!("{a} ～ {b}")),
                    );
                    if ui.small_button("编辑").clicked() {
                        self.draft = Some(s.clone());
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(draft) = &mut self.draft {
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.monospace(&draft.name);
                if draft.integer && draft.range == Some((0., 1.)) {
                    let mut value = draft.value == "1";
                    if ui.checkbox(&mut value, "启用").changed() {
                        draft.value = u8::from(value).to_string();
                    }
                } else {
                    ui.add(TextEdit::singleline(&mut draft.value).desired_width(118.));
                }
                if ui.add_enabled(!self.pending, Button::new("写入")).clicked() {
                    match draft.set_command() {
                        Ok(cmd) => self.confirm = Some(cmd),
                        Err(e) => self.notice = e,
                    }
                }
                cancel = ui.button("取消").clicked();
            });
            if cancel {
                self.draft = None;
            }
        }
    }
    fn manual_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let field = ui.add(
                TextEdit::singleline(&mut self.manual)
                    .hint_text("适配器 CLI 命令")
                    .desired_width(290.),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ComboBox::from_id_salt("cli_history")
                .selected_text("历史")
                .width(75.)
                .show_ui(ui, |ui| {
                    for cmd in self.history.iter().rev() {
                        ui.selectable_value(&mut self.manual, cmd.clone(), cmd);
                    }
                });
            if (ui.add_enabled(!self.pending, Button::new("执行")).clicked() || enter)
                && !self.pending
                && !self.manual.trim().is_empty()
            {
                self.confirm = Some(self.manual.trim().into());
            }
        });
        ui.colored_label(
            MUTED,
            "命令只发送给当前 SLCAN 适配器，按该设备的 CLI 规范执行。",
        );
        ScrollArea::both().max_height(300.).show(ui, |ui| {
            ui.monospace(&self.output);
        });
    }
    fn show(&mut self, ctx: &Context, link: &Connection) {
        let mut visible = true;
        let mut close = false;
        Window::new("SLCAN 适配器控制面板")
            .open(&mut visible)
            .resizable(true)
            .default_width(545.)
            .show(ctx, |ui| {
                ui.set_min_width(490.);
                ui.horizontal(|ui| {
                    for (i, name) in ["运行状态", "适配器配置", "命令行"].iter().enumerate()
                    {
                        if ui.selectable_value(&mut self.tab, i, *name).changed() {
                            self.confirm = None;
                            if i == 1 && self.settings.is_empty() && !self.pending {
                                self.send(link, "cfg list");
                            }
                        }
                    }
                });
                ui.separator();
                ui.add_enabled_ui(
                    self.confirm.is_none() && !self.close_prompt,
                    |ui| match self.tab {
                        0 => self.state_ui(ui, link),
                        1 => self.config_ui(ui, link),
                        _ => self.manual_ui(ui),
                    },
                );
                if let Some(cmd) = self.confirm.clone() {
                    ui.separator();
                    ui.colored_label(RED, format!("确认向适配器发送「{cmd}」？"));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.pending, Button::new("确认发送"))
                            .clicked()
                        {
                            if self.tab == 2 {
                                self.history.retain(|s| s != &cmd);
                                self.history.push(cmd.clone());
                                if self.history.len() > 50 {
                                    self.history.remove(0);
                                }
                            }
                            self.confirm = None;
                            self.send(link, &cmd);
                        }
                        if ui.button("取消").clicked() {
                            self.confirm = None;
                        }
                    });
                }
                if self.close_prompt {
                    ui.label("配置尚未持久化。关闭面板不会自动保存到设备。");
                    ui.horizontal(|ui| {
                        if ui.button("返回配置").clicked() {
                            self.tab = 1;
                            self.close_prompt = false;
                        }
                        close = ui.button("仍然关闭").clicked();
                    });
                }
                ui.separator();
                ui.label(&self.notice);
            });
        if !visible && self.dirty {
            self.close_prompt = true;
        }
        if close || (!visible && !self.dirty) {
            self.visible = false;
            self.reload = false;
            self.close_prompt = false;
            self.confirm = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapter_cli_validates_fields() {
        let mut p = Setting::parse("uart.baudrate = 115200 [2400, 3000000] (115200)").unwrap();
        assert_eq!(p.set_command().unwrap(), "cfg set uart.baudrate 115200");
        assert_eq!(p.range, Some((2400., 3_000_000.)));
        p.value = "1".into();
        assert!(p.set_command().is_err());
        p.value = "1234
cfg erase"
            .into();
        assert!(p.set_command().is_err());
        assert!(Setting::parse("x = nan").is_none());
        assert!(Setting::parse("y = 0.5 (1.0)").is_some());
    }
    #[test]
    fn connection_form_only_constructs_settings() {
        let mut a = Adapters {
            env_key: false,
            ..Default::default()
        };
        assert!(a.config().is_err());
        a.port = "COM5".into();
        for kind in [
            Kind::Slcan,
            Kind::Auto,
            Kind::Multicast,
            Kind::MavSerial,
            Kind::UdpIn,
            Kind::UdpOut,
            Kind::TcpOut,
            Kind::TcpIn,
            Kind::Socket,
            Kind::Pcan,
        ] {
            a.kind = kind;
            assert!(a.config().is_ok());
        }
        a.kind = Kind::MavSerial;
        a.key.push('中');
        assert!(a.config().is_err());
    }
}
