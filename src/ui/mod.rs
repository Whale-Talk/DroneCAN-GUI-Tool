mod style;
mod views;
use dronecan_gui_tool::{
    capture::{self, Log},
    link::{Config, Connection, Event as BusEvent, SPEEDS},
    model::Monitor,
};
use eframe::egui::*;
use egui_phosphor::regular as ico;
use std::{
    io::{BufWriter, Write},
    time::{Duration, Instant},
};
use style::*;

const PAGES: [(&str, &str); 5] = [
    (ico::GRAPH, "节点监视"),
    (ico::WAVEFORM, "总线报文"),
    (ico::CHART_LINE, "实时曲线"),
    (ico::SLIDERS_HORIZONTAL, "节点参数"),
    (ico::TERMINAL_WINDOW, "调试日志"),
];

#[derive(Default)]
struct Replay {
    frames: Log,
    index: usize,
    demo: bool,
    paused: bool,
    offset: f64,
    elapsed: f64,
}

pub struct App {
    monitor: Monitor,
    replay: Replay,
    link: Option<Connection>,
    ready: bool,
    source: String,
    last: Instant,
    page: usize,
    selected: u8,
    filter: String,
    search: String,
    signal: String,
    frozen: Option<Vec<crate::ui::views::DisplayRow>>,
    node_filter: Option<u8>,
    setup: bool,
    serial: bool,
    ports: Vec<String>,
    port: String,
    baud: String,
    speed: usize,
    bus: u8,
    local: u8,
    note: String,
    until: Instant,
    #[cfg(feature = "preview")]
    count: u32,
}

impl App {
    pub fn new(ctx: &Context) -> Self {
        install(ctx);
        let mut app = Self {
            monitor: Monitor::default(),
            replay: Replay::default(),
            link: None,
            ready: false,
            source: String::new(),
            last: Instant::now(),
            page: 0,
            selected: 51,
            filter: String::new(),
            search: String::new(),
            signal: String::new(),
            frozen: None,
            node_filter: None,
            setup: false,
            serial: true,
            ports: vec![],
            port: String::new(),
            baud: "115200".into(),
            speed: 8,
            bus: 0,
            local: 127,
            note: String::new(),
            until: Instant::now(),
            #[cfg(feature = "preview")]
            count: 0,
        };
        app.demo();
        app
    }
    fn demo(&mut self) {
        self.load(
            capture::read(capture::DEMO).unwrap(),
            "示例总线".into(),
            true,
        );
        self.selected = 51;
        self.advance(15.);
    }
    fn load(&mut self, frames: Log, source: String, demo: bool) {
        self.reset();
        self.source = source;
        self.replay = Replay {
            frames,
            demo,
            ..Default::default()
        };
    }
    fn reset(&mut self) {
        self.link = None;
        self.ready = false;
        self.replay = Replay::default();
        self.monitor = Monitor::default();
        self.selected = 0;
        self.search.clear();
        self.filter.clear();
        self.signal.clear();
        self.node_filter = None;
        self.frozen = None;
        self.last = Instant::now();
        self.page = 0;
    }
    fn toast(&mut self, msg: impl Into<String>) {
        self.note = msg.into();
        self.until = Instant::now() + Duration::from_secs(5);
    }

    fn open_file(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("DroneCAN", &["can", "log", "bin"])
            .add_filter("全部文件", &["*"])
            .pick_file()
        {
            let result = std::fs::metadata(&path)
                .map_err(|e| e.to_string())
                .and_then(|m| {
                    if m.len() > capture::MAX_BYTES {
                        return Err("回放上限为 64 MiB".into());
                    }
                    capture::read(&std::fs::read(&path).map_err(|e| e.to_string())?)
                });
            match result {
                Ok(frames) => self.load(
                    frames,
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    false,
                ),
                Err(e) => self.toast(e),
            }
        }
    }
    fn export(&mut self) {
        if self.monitor.history.is_empty() {
            self.toast("当前没有可导出的帧");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("dronecan.can")
            .add_filter("DroneCAN", &["can"])
            .save_file()
        {
            let write = || -> std::io::Result<()> {
                let mut out = BufWriter::new(std::fs::File::create(path)?);
                for (t, f) in &self.monitor.history {
                    capture::write_frame(&mut out, *t, f)?;
                }
                out.flush()
            };
            match write() {
                Ok(_) => self.toast(format!("已导出最近 {} 帧", self.monitor.history.len())),
                Err(e) => self.toast(e.to_string()),
            }
        }
    }
    fn advance(&mut self, delta: f64) {
        let m = &mut self.monitor;
        if let Some(link) = &self.link {
            let now = m.now + delta;
            let mut error = None;
            for event in link.events.try_iter().take(8192) {
                match event {
                    BusEvent::Ready => self.ready = true,
                    BusEvent::Rx(f) => m.push(now, false, f),
                    BusEvent::Tx(f) => m.push(now, true, f),
                    BusEvent::Dropped(n) => m.dropped += n,
                    BusEvent::Failed(e) => error = Some(e),
                }
            }
            m.tick(now);
            for f in m.pending.drain(..) {
                let _ = link.outgoing.send(f);
            }
            if let Some(e) = error {
                m.stop();
                self.link = None;
                self.ready = false;
                self.source = "连接失败".into();
                m.notice = e;
            }
        } else {
            let r = &mut self.replay;
            if !r.paused && !r.frames.is_empty() {
                r.elapsed += delta;
                for _ in 0..16384 {
                    let Some((ts, f)) = r.frames.get(r.index) else {
                        if r.demo {
                            r.offset += 30.05;
                            r.index = 0;
                            continue;
                        }
                        r.paused = true;
                        r.elapsed = m.now;
                        break;
                    };
                    let t = r.offset + *ts as f64 / 1e6;
                    if t > r.elapsed {
                        break;
                    }
                    m.push(t, false, f.clone());
                    m.now = t;
                    r.index += 1;
                }
                let now = if let Some((ts, _)) = r.frames.get(r.index) {
                    r.elapsed.min(r.offset + *ts as f64 / 1e6)
                } else {
                    m.now
                };
                m.tick(now);
            }
        }
        if !m.nodes.contains_key(&self.selected)
            && let Some(id) = m.nodes.keys().next()
        {
            self.selected = *id;
        }
        if !m.notice.is_empty() {
            let msg = std::mem::take(&mut m.notice);
            self.toast(msg);
        }
    }
    fn rescan(&mut self) {
        self.ports = serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.port_name)
            .collect();
        if self.port.is_empty()
            && let Some(p) = self.ports.first()
        {
            self.port = p.clone();
        }
    }
    fn dialog(&mut self, ctx: &Context) {
        let mut open = self.setup;
        Window::new("连接设置")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(380.);
                ui.spacing_mut().item_spacing = vec2(10., 12.);
                if self.link.is_some() {
                    ui.label(format!(
                        "{}   {}",
                        self.source,
                        if self.ready {
                            "已连接"
                        } else {
                            "正在连接"
                        }
                    ));
                    if let Some(id) = self.monitor.local {
                        ui.label(format!("本地节点 ID    {id}"));
                    } else if self.ready {
                        ui.label("匿名监听中。设置 ID 后将广播心跳并查询节点信息。");
                        ui.horizontal(|ui| {
                            ui.label("本地节点 ID");
                            ui.add(DragValue::new(&mut self.local).range(1..=127));
                            let used = self.monitor.nodes.contains_key(&self.local);
                            if ui.add_enabled(!used, Button::new("应用")).clicked() {
                                self.monitor.activate(self.local);
                                self.setup = false;
                            }
                            if used {
                                ui.colored_label(RED, "ID 已被占用");
                            }
                        });
                        ui.label("请确认该 ID 在总线上未被其他设备使用。");
                    }
                    if ui.button("断开连接").clicked() {
                        self.link = None;
                        self.ready = false;
                        self.monitor.stop();
                        self.source = "已断开".into();
                        self.setup = false;
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.serial, true, "串口  SLCAN");
                        ui.selectable_value(&mut self.serial, false, "UDP 组播");
                    });
                    if self.serial {
                        ui.horizontal(|ui| {
                            ui.label("设备端口");
                            ui.add(
                                TextEdit::singleline(&mut self.port)
                                    .hint_text("COM3")
                                    .desired_width(125.),
                            );
                            ComboBox::from_id_salt("port")
                                .selected_text("选择端口")
                                .width(95.)
                                .show_ui(ui, |ui| {
                                    for p in &self.ports {
                                        ui.selectable_value(&mut self.port, p.clone(), p);
                                    }
                                });
                            if ui.button("刷新").clicked() {
                                self.rescan();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("串口波特率");
                            ui.add(TextEdit::singleline(&mut self.baud).desired_width(110.));
                            ui.label("CAN 速率");
                            ComboBox::from_id_salt("speed")
                                .selected_text(format!("{} kbps", SPEEDS[self.speed] / 1000))
                                .show_ui(ui, |ui| {
                                    for (i, b) in SPEEDS.iter().enumerate().rev() {
                                        ui.selectable_value(
                                            &mut self.speed,
                                            i,
                                            format!("{} kbps", b / 1000),
                                        );
                                    }
                                });
                        });
                        ui.label("连接时按 SLCAN 标准初始化适配器。");
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("逻辑总线");
                            ui.add(DragValue::new(&mut self.bus).range(0..=255));
                            ui.label(format!("239.65.82.{}:57732", self.bus));
                        });
                    }
                    ui.colored_label(MUTED, "默认匿名监听。连接后可在此处设置本地节点 ID。");
                    let baud = self.baud.parse::<u32>().unwrap_or(0);
                    let ok = !self.serial || (!self.port.trim().is_empty() && baud > 0);
                    if ui.add_enabled(ok, Button::new("连接设备")).clicked() {
                        self.reset();
                        let config = if self.serial {
                            self.source = format!("SLCAN  ·  {}", self.port.trim());
                            Config::Slcan {
                                port: self.port.trim().into(),
                                baud,
                                speed: self.speed,
                            }
                        } else {
                            self.source = format!("mcast:{}", self.bus);
                            Config::Multicast(self.bus)
                        };
                        self.link = Some(Connection::open(config));
                        self.setup = false;
                    }
                }
            });
        self.setup &= open;
    }

    fn chrome(&mut self, ui: &mut Ui, r: Rect, nav: f32) {
        let w = r.width();
        let h = r.height();
        fill(ui, rect(0., 0., nav, h), 0, NAV);
        mark(ui, pos2(36., 42.), 0.94);
        strong(
            ui,
            64.,
            31.,
            "DroneCAN",
            if nav < 180. { 17. } else { 19. },
            WHITE,
        );
        text(ui, 65., 55., "G U I   T O O L", 11., DIM);
        let muted = Color32::from_rgb(126, 151, 174);
        text(ui, 24., 106., "工作区", 12., muted);
        for (i, (icon, title)) in PAGES.iter().enumerate() {
            let rr = rect(13., 128. + i as f32 * 50., nav - 26., 42.);
            let response = hit(ui, rr, ("page", i));
            if response.clicked() && i != self.page {
                self.page = i;
                self.filter.clear();
                self.node_filter = None;
                self.frozen = None;
            }
            let active = self.page == i;
            if active || response.hovered() {
                fill(
                    ui,
                    rr,
                    7,
                    if active {
                        Color32::from_rgb(25, 67, 76)
                    } else {
                        Color32::from_rgb(32, 50, 69)
                    },
                );
            }
            let c = if active { MINT } else { DIM };
            center(ui, pos2(36., rr.center().y), icon, 21., c);
            text(
                ui,
                59.,
                rr.center().y,
                title,
                15.,
                if active { WHITE } else { DIM },
            );
            if active {
                dot(ui, pos2(nav - 30., rr.center().y), 3., MINT);
            }
        }
        line(
            ui,
            22.,
            394.,
            nav - 22.,
            394.,
            Color32::from_rgb(48, 66, 85),
        );
        text(ui, 24., 422., "数据源", 12., muted);
        for (i, (ic, name)) in [
            (ico::FOLDER_OPEN, "打开日志"),
            (ico::DOWNLOAD_SIMPLE, "导出日志"),
            (ico::PLAY_CIRCLE, "示例回放"),
        ]
        .iter()
        .enumerate()
        {
            let rr = rect(13., 442. + i as f32 * 43., nav - 26., 39.);
            let res = hit(ui, rr, ("file", i));
            let enabled = i == 1 || self.link.is_none();
            let c = if enabled { DIM } else { muted };
            if res.hovered() && enabled {
                fill(ui, rr, 7, Color32::from_rgb(32, 50, 69));
            }
            center(ui, pos2(36., rr.center().y), ic, 20., c);
            text(ui, 59., rr.center().y, name, 14., c);
            if res.clicked() {
                if !enabled {
                    self.toast("请先断开设备连接");
                } else {
                    match i {
                        0 => self.open_file(),
                        1 => self.export(),
                        _ => self.demo(),
                    }
                }
            }
        }
        let sy = h - 138.;
        let src = rect(14., sy, nav - 28., 80.);
        fill(ui, src, 8, Color32::from_rgb(27, 46, 65));
        dot(
            ui,
            pos2(32., sy + 23.),
            4.,
            if self.ready || !self.replay.frames.is_empty() {
                MINT
            } else {
                DIM
            },
        );
        clip(
            ui,
            rect(44., sy + 8., nav - 69., 30.),
            &self.source,
            14.,
            WHITE,
        );
        text(
            ui,
            28.,
            sy + 54.,
            if self.replay.demo {
                "离线演示  ·  循环播放"
            } else if self.link.is_some() {
                if self.ready {
                    "设备已连接"
                } else {
                    "正在连接…"
                }
            } else if self.replay.frames.is_empty() {
                "无实时数据"
            } else {
                "本地日志回放"
            },
            12.,
            DIM,
        );
        text(ui, 23., h - 28., "v0.1.0", 12., muted);
        right(ui, nav - 23., h - 28., "Rust", 12., muted);

        fill(ui, rect(nav, 0., w - nav, 72.), 0, WHITE);
        line(ui, nav, 72., w, 72., BORDER);
        strong(ui, nav + 25., 36., PAGES[self.page].1, 22., INK);
        let (state, color, bg) = if self.replay.demo {
            ("演示模式", TEAL, TINT)
        } else if !self.replay.frames.is_empty() {
            ("日志回放", BLUE, Color32::from_rgb(233, 241, 255))
        } else if self.ready {
            ("已连接", TEAL, TINT)
        } else if self.link.is_some() {
            ("连接中", ORANGE, LIGHT)
        } else {
            ("已断开", MUTED, LIGHT)
        };
        fill(ui, rect(nav + 132., 23., 87., 26.), 13, bg);
        dot(ui, pos2(nav + 146., 36.), 3.5, color);
        text(ui, nav + 156., 36., state, 13., color);
        if !self.replay.frames.is_empty() {
            let done = self.replay.index == self.replay.frames.len() && !self.replay.demo;
            if button(ui, rect(w - 290., 18., 38., 36.), ico::REWIND, "", false)
                .on_hover_text("从头回放")
                .clicked()
            {
                self.restart()
            }
            let stopped = self.replay.paused;
            if button(
                ui,
                rect(w - 244., 18., 92., 36.),
                if stopped { ico::PLAY } else { ico::PAUSE },
                if done {
                    "重播"
                } else if stopped {
                    "继续"
                } else {
                    "暂停"
                },
                false,
            )
            .clicked()
            {
                if done {
                    self.restart()
                } else {
                    self.replay.paused = !stopped;
                }
            }
        }
        if button(
            ui,
            rect(w - 140., 18., 116., 36.),
            if self.link.is_some() {
                ico::GEAR_SIX
            } else {
                ico::PLUGS
            },
            if self.link.is_some() {
                "连接设置"
            } else {
                "连接设备"
            },
            true,
        )
        .clicked()
        {
            if self.link.is_none() {
                self.rescan();
            }
            self.setup = true;
        }
        let m = &self.monitor;
        fill(ui, rect(nav, h - 34., w - nav, 34.), 0, WHITE);
        line(ui, nav, h - 34., w, h - 34., BORDER);
        text(ui, nav + 23., h - 17., "DroneCAN v0", 12., TEXT);
        text(
            ui,
            nav + 143.,
            h - 17.,
            match m.local {
                Some(id) => format!("本地节点 #{id}"),
                None if self.link.is_some() => "匿名监听".into(),
                _ => "离线查看".into(),
            },
            12.,
            MUTED,
        );
        text(
            ui,
            nav + 258.,
            h - 17.,
            format!(
                "RX  {}     TX  {}      异常  {}     丢帧  {}",
                m.received, m.sent, m.errors, m.dropped
            ),
            12.,
            if m.errors + m.dropped > 0 {
                ORANGE
            } else {
                MUTED
            },
        );
        right(
            ui,
            w - 24.,
            h - 17.,
            format!("{}  {}", ico::CLOCK, duration(m.now as u32)),
            13.,
            TEXT,
        );
    }
    fn restart(&mut self) {
        self.replay.elapsed = 0.;
        self.replay.index = 0;
        self.replay.offset = 0.;
        self.replay.paused = false;
        self.monitor = Monitor::default();
        self.frozen = None;
    }
}

impl App {
    fn draw(&mut self, ctx: &Context) {
        let dt = self.last.elapsed().as_secs_f64();
        self.last = Instant::now();
        self.advance(if self.link.is_some() { dt } else { dt.min(0.2) });
        CentralPanel::default().frame(egui_frame()).show(ctx, |ui| {
            let r = ui.max_rect();
            let nav = if r.width() < 1210. { 169. } else { 192. };
            self.chrome(ui, r, nav);
            let content = rect(nav + 22., 92., r.width() - nav - 44., r.height() - 144.);
            match self.page {
                0 => self.dashboard(ui, content),
                1 | 4 => self.messages(ui, content),
                2 => self.chart(ui, content, true),
                _ => self.parameters(ui, content),
            }
        });
        if self.setup {
            self.dialog(ctx);
        }
        if Instant::now() < self.until {
            Area::new(Id::new("notice"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0., -47.))
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(NAV)
                        .corner_radius(7)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.colored_label(WHITE, &self.note);
                        });
                });
        }
        #[cfg(feature = "preview")]
        self.preview(ctx);
        ctx.request_repaint_after(Duration::from_millis(if self.ready { 25 } else { 60 }));
    }
}

fn egui_frame() -> Frame {
    Frame::new().fill(BG)
}

#[cfg(feature = "preview")]
mod preview;

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.draw(ctx);
    }
}

#[cfg(test)]
mod tests;
