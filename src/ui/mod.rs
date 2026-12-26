mod adapters;
mod panels;
mod services;
mod workbench;
mod workspace;
use dronecan_gui_tool::{panels::Panels, services::Services};
use workbench::Workbench;
mod messages;
mod style;
mod views;
use dronecan_gui_tool::{
    capture::{self, Log},
    link::{Connection, Event as BusEvent},
    model::Monitor,
};
use eframe::egui::*;
use egui_phosphor::regular as ico;
use std::{
    io::{BufWriter, Write},
    time::{Duration, Instant},
};
use style::*;

const PAGES: [(&str, &str); 8] = [
    (ico::GRAPH, "节点监视"),
    (ico::WAVEFORM, "总线报文"),
    (ico::CHART_LINE, "实时曲线"),
    (ico::SLIDERS_HORIZONTAL, "节点参数"),
    (ico::TERMINAL_WINDOW, "调试日志"),
    (ico::CPU, "节点管理"),
    (ico::FADERS, "设备面板"),
    (ico::WRENCH, "调试工具"),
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
    services: Services,
    service_ui: services::ServiceUi,
    panels: Panels,
    panel_ui: panels::PanelUi,
    work: Workbench,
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
    frozen: Option<Vec<dronecan_gui_tool::model::Row>>,
    logs: std::collections::VecDeque<dronecan_gui_tool::model::Row>,
    log_stopped: bool,
    pressed_payload: Option<Vec<u8>>,
    message_tab: usize,
    light_messages: bool,
    node_filter: Option<u8>,
    setup: bool,
    adapters: adapters::Adapters,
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
            services: Default::default(),
            service_ui: Default::default(),
            panels: Default::default(),
            panel_ui: Default::default(),
            work: Workbench::default(),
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
            logs: Default::default(),
            log_stopped: false,
            pressed_payload: None,
            message_tab: 0,
            light_messages: false,
            node_filter: None,
            setup: false,
            adapters: Default::default(),
            local: 127,
            note: String::new(),
            until: Instant::now(),
            #[cfg(feature = "preview")]
            count: 0,
        };
        app.demo();
        app.work.init_custom();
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
    fn end_session(&mut self) {
        self.monitor.pending.clear();
        self.panels.leave(&mut self.monitor);
        if self.ready
            && let Some(link) = &self.link
            && !self.monitor.pending.is_empty()
            && let Err(e) = link.finish(std::mem::take(&mut self.monitor.pending))
        {
            self.toast(format!("停止帧未确认，检查设备状态。{e}"));
        }
        self.monitor.stop();
        self.monitor.fd = false;
        self.link = None;
        self.ready = false;
        self.services = Default::default();
        self.service_ui = Default::default();
        self.panels = Default::default();
        self.panel_ui = Default::default();
        self.work.reset_session();
    }
    fn reset(&mut self) {
        self.end_session();
        self.clear_session_data();
        self.page = 0;
    }
    fn clear_session_data(&mut self) {
        self.services = Default::default();
        self.service_ui = Default::default();
        self.panels = Default::default();
        self.panel_ui = Default::default();
        self.work.reset_session();
        self.replay = Replay::default();
        let fd = self.monitor.fd;
        self.monitor = Monitor::default();
        self.monitor.fd = fd;
        self.selected = 0;
        self.search.clear();
        self.pressed_payload = None;
        self.message_tab = 0;
        self.logs.clear();
        self.log_stopped = false;
        self.filter.clear();
        self.signal.clear();
        self.node_filter = None;
        self.frozen = None;
        self.last = Instant::now();
        self.page = 0;
    }
    fn toast(&mut self, msg: impl Into<String>) {
        self.note = msg.into();
        self.work.notice(self.monitor.now, &self.note);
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
    /// 在同一条事件流中处理接收、发送和总线边界，切换前的帧不得进入新会话。
    fn deliver(
        &mut self,
        t: f64,
        tx: bool,
        frame: dronecan_gui_tool::wire::Frame,
    ) -> Result<(), String> {
        let m = &mut self.monitor;
        let before = m.transfers;
        let active = m.local.is_some();
        m.now = t;
        m.push(t, tx, frame);
        self.work.frame(m);
        if active && m.local.is_none() {
            return Err("本地节点 ID 冲突，已中断连接及未发送任务".into());
        }
        if let Some(id) = m.identity_change {
            self.services.identity_changed(id);
            self.service_ui = Default::default();
            self.panels.leave(m);
            self.panels = Default::default();
            self.panel_ui = Default::default();
            self.work.reset_session();
        }
        if m.transfers != before
            && let Some(row) = m.rows.pop_back()
        {
            self.services.observe(m, &row);
            self.panels.observe(m, &row);
            self.work.observe(m, &row);
            if !self.log_stopped && row.h.dest.is_none() && row.h.kind == 16383 {
                if self.logs.len() >= 4096 {
                    self.logs.pop_front();
                }
                self.logs.push_back(row.clone());
            }
            m.rows.push_back(row);
        }
        Ok(())
    }
    fn fail_session(&mut self, why: String) {
        self.ready = false;
        self.end_session();
        self.source = "连接已中断".into();
        self.toast(why);
    }
    fn flush_commands(&mut self) {
        if let Some(link) = &self.link
            && self.ready
            && self
                .monitor
                .pending
                .drain(..)
                .any(|f| link.outgoing.send(f).is_err())
        {
            self.fail_session("驱动已关闭".into());
        }
    }
    fn advance(&mut self, delta: f64) {
        if let Some(link) = &self.link {
            let epoch = link.started_at;
            for _ in 0..8192 {
                let event = match self.link.as_ref().unwrap().events.try_recv() {
                    Ok(e) => e,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.fail_session("适配器收发线程已退出".into());
                        return;
                    }
                };
                match event {
                    BusEvent::Ready => self.ready = true,
                    BusEvent::BusChanged { bus, filtered } => self.apply_bus_change(bus, filtered),
                    BusEvent::Stamped { at, tx, frame } => {
                        if let Err(reason) = self.deliver(
                            at.saturating_duration_since(epoch).as_secs_f64(),
                            tx,
                            frame,
                        ) {
                            self.fail_session(reason);
                            return;
                        }
                    }
                    BusEvent::Dropped(n) => self.monitor.dropped += n,
                    BusEvent::Failed(e) => {
                        self.fail_session(e);
                        return;
                    }
                }
            }
            let m = &mut self.monitor;
            m.tick(epoch.elapsed().as_secs_f64());
            if self.ready {
                self.services.tick(m);
                self.panels.tick(m);
                self.work.tick(m);
                self.flush_commands();
            }
        } else if !self.replay.paused && !self.replay.frames.is_empty() {
            self.replay.elapsed += delta;
            for _ in 0..16384 {
                let r = &mut self.replay;
                let Some((ts, f)) = r.frames.get(r.index) else {
                    if r.demo {
                        r.offset += 30.05;
                        r.index = 0;
                        continue;
                    }
                    r.paused = true;
                    r.elapsed = self.monitor.now;
                    break;
                };
                let t = r.offset + *ts as f64 / 1e6;
                if t > r.elapsed {
                    break;
                }
                let frame = f.clone();
                r.index += 1;
                // 回放没有本地 ID，不进入任何驱动发送队列。
                if let Err(e) = self.deliver(t, false, frame) {
                    self.replay.paused = true;
                    self.toast(e);
                    break;
                }
            }
            let r = &self.replay;
            let now = r.frames.get(r.index).map_or(self.monitor.now, |(ts, _)| {
                r.elapsed.min(r.offset + *ts as f64 / 1e6)
            });
            self.monitor.tick(now);
            self.work.tick(&mut self.monitor);
        }
        let m = &mut self.monitor;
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
    fn navigate(&mut self, page: usize) {
        if self.page == page {
            return;
        }
        if self.page == 6 {
            self.panels.leave(&mut self.monitor);
            self.flush_commands();
            self.panel_ui.cancel_pending();
        }
        self.page = page;
        self.pressed_payload = None;
        self.filter.clear();
        self.node_filter = None;
        self.frozen = None;
        self.message_tab = 0;
    }

    fn chrome(&mut self, ui: &mut Ui, r: Rect, nav: f32) {
        let w = r.width();
        let h = r.height();
        let compact = nav < 190.;
        let left = if compact { 20. } else { 28. };
        line(ui, nav - 1., 0., nav - 1., h, BORDER);
        mark(ui, pos2(left + 12., 33.), 0.88);
        strong(
            ui,
            left + 38.,
            32.,
            "DroneCAN",
            if compact { 18. } else { 20. },
            INK,
        );

        for (i, (icon, title)) in PAGES.iter().enumerate() {
            let rr = rect(left - 12., 85. + i as f32 * 52., nav - 2. * left + 24., 46.);
            let res = hit(ui, rr, ("page", i));
            if res.clicked() {
                self.navigate(i);
            }
            if res.hovered() {
                fill(ui, rr, 24, LIGHT);
            }
            let cy = rr.center().y;
            center(ui, pos2(left + 12., cy), icon, 25., INK);
            if self.page == i {
                strong(ui, left + 41., cy, title, 17., INK);
                dot(ui, pos2(rr.right() - 16., cy), 3.3, INK);
            } else {
                text(ui, left + 41., cy, title, 16., TEXT);
            }
        }
        line(ui, left, 509., nav - left, 509., BORDER);
        let pitch = (nav - 20.) / 3.;
        for (i, (ic, name)) in [
            (ico::FOLDER_OPEN, "打开"),
            (ico::DOWNLOAD_SIMPLE, "导出"),
            (ico::PLAY_CIRCLE, "示例"),
        ]
        .iter()
        .enumerate()
        {
            let rr = rect(10. + pitch * i as f32, 523., pitch, 57.);
            let res = hit(ui, rr, ("file", i))
                .on_hover_text(["打开 CAN 日志", "导出 CAN 日志", "示例回放"][i]);
            let sending = self.panels.drive.active().is_some();
            let enabled = !sending && (i == 1 || self.link.is_none());
            if res.hovered() && enabled {
                fill(ui, rr, 14, LIGHT);
            }
            let c = if enabled { TEXT } else { MUTED };
            center(ui, rr.center() - vec2(0., 10.), ic, 21., c);
            center(ui, rr.center() + vec2(0., 13.), name, 12.5, c);
            if res.clicked() {
                if sending {
                    self.toast("请先停止广播，再打开文件对话框");
                } else if !enabled {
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
        let sy = h - 86.;
        line(ui, left, sy - 42., nav - left, sy - 42., BORDER);
        let p = pos2(left + 15., sy);
        dot(ui, p, 18., INK);
        center(
            ui,
            p,
            if self.link.is_some() {
                ico::PLUGS_CONNECTED
            } else {
                ico::WAVE_SINE
            },
            22.,
            WHITE,
        );
        clip(
            ui,
            rect(left + 45., sy - 23., nav - left - 56., 24.),
            &self.source,
            14.,
            INK,
        );
        let desc = if self.replay.demo {
            "离线演示"
        } else if self.ready {
            "设备已连接"
        } else if self.link.is_some() {
            "正在连接…"
        } else if self.replay.frames.is_empty() {
            "无实时数据"
        } else {
            "本地回放"
        };
        text(ui, left + 45., sy + 12., desc, 12., MUTED);
        text(
            ui,
            left,
            h - 24.,
            concat!("GUI Tool   v", env!("CARGO_PKG_VERSION")),
            12.,
            MUTED,
        );

        line(ui, nav, 67., w, 67., BORDER);
        strong(ui, nav + 24., 33., PAGES[self.page].1, 22., INK);
        let state = if self.replay.demo {
            "演示模式"
        } else if !self.replay.frames.is_empty() {
            "日志回放"
        } else if self.ready {
            "已连接"
        } else if self.link.is_some() {
            "连接中"
        } else {
            "已断开"
        };
        line(ui, nav + 130., 23., nav + 130., 43., BORDER);
        text(ui, nav + 147., 34., state, 14., MUTED);
        if !self.replay.frames.is_empty() {
            let done = self.replay.index == self.replay.frames.len() && !self.replay.demo;
            if button(ui, rect(w - 292., 15., 38., 38.), ico::REWIND, "", false)
                .on_hover_text("从头回放")
                .clicked()
            {
                self.restart()
            }
            let stopped = self.replay.paused;
            if button(
                ui,
                rect(w - 246., 15., 92., 38.),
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
            rect(w - 142., 15., 118., 38.),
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
        let cy = h - 18.;
        line(ui, nav, h - 36., w, h - 36., BORDER);
        text(ui, nav + 22., cy, "DroneCAN v0", 12.5, TEXT);
        let identity = match m.local {
            Some(id) => format!("本地节点 #{id}"),
            None if self.link.is_some() => "匿名监听".into(),
            _ => "离线查看".into(),
        };
        text(ui, nav + 133., cy, identity, 12.5, MUTED);
        line(ui, nav + 230., cy - 7., nav + 230., cy + 7., BORDER);
        mono(
            ui,
            nav + 249.,
            cy,
            format!("RX {}   TX {}", m.received, m.sent),
            13.,
            TEXT,
        );
        let error_color = if m.errors + m.dropped > 0 {
            ORANGE
        } else {
            MUTED
        };
        right(
            ui,
            w - 276.,
            cy,
            format!("异常 {}    丢帧 {}", m.errors, m.dropped),
            12.5,
            error_color,
        );
        right(
            ui,
            w - 142.,
            cy,
            format!("{}   {} 帧/秒", ico::PULSE, m.rate),
            13.,
            TEXT,
        );
        right(
            ui,
            w - 22.,
            cy,
            format!("{}   {}", ico::CLOCK, duration(m.now as u32)),
            13.,
            TEXT,
        );
    }
    fn restart(&mut self) {
        self.end_session();
        self.logs.clear();
        self.log_stopped = false;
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
        if (self.setup || !ctx.input(|i| i.focused)) && self.panels.drive.active().is_some() {
            self.panels.drive.stop(&mut self.monitor);
        }
        self.work.shortcuts(ctx);
        self.panel_shortcuts(ctx);
        self.advance(if self.link.is_some() { dt } else { dt.min(0.2) });
        CentralPanel::default().frame(egui_frame()).show(ctx, |ui| {
            let r = ui.max_rect();
            let nav = if r.width() < 1210. { 178. } else { 206. };
            self.chrome(ui, r, nav);
            let content = rect(nav, 68., r.width() - nav, r.height() - 104.);
            match self.page {
                0 => self.dashboard(ui, content),
                1 | 4 => self.messages(ui, content),
                2 => self.chart(ui, content),
                3 => self.parameters(ui, content),
                5 => self.service_page(ui, content),
                6 => self.panels_page(ui, content),
                _ => self.tools_page(ui, content),
            }
        });
        // 原生文件选择器会阻塞当前线程。主动广播时不能因此挂起停止和超时处理。
        ctx.data_mut(|data| {
            data.insert_temp(
                Id::new("drive_output_running"),
                self.panels.drive.active().is_some(),
            )
        });
        self.work.windows(ctx, &mut self.monitor);
        if self.work.adapter {
            self.work.adapter = false;
            self.open_adapter_panel();
        }
        self.adapter_panel(ctx);
        if self.setup {
            self.dialog(ctx);
        }
        // 发送用户刚确认的操作，不等待下一帧的计时器，也不跨会话暂存。
        self.flush_commands();
        if Instant::now() < self.until {
            Area::new(Id::new("notice"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0., -47.))
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(INK)
                        .corner_radius(7)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.colored_label(WHITE, &self.note);
                        });
                });
        }
        #[cfg(feature = "preview")]
        self.preview(ctx);
        ctx.request_repaint_after(Duration::from_millis(
            self.panels
                .repaint_ms()
                .unwrap_or(if self.ready { 16 } else { 60 }),
        ));
    }
}

fn egui_frame() -> Frame {
    Frame::new().fill(WHITE)
}

#[cfg(feature = "preview")]
mod preview;

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.end_session();
    }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.draw(ctx);
    }
}

#[cfg(test)]
mod tests;
