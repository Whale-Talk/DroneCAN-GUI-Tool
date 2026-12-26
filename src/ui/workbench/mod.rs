//! 原版 Tools 入口。每个工具有独立的窗口、过滤条件与缓存，采集和发送仍共用 Monitor。
use super::*;
use dronecan_gui_tool::{
    dsdl::{self, Info},
    model::Row,
    wire::{Header, hex},
};
use regex::RegexBuilder;
use rhai::{Engine, Scope};
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
mod analyzer;
mod console;
mod raw;
use analyzer::{Plotter, Subscriber};
use console::Console;
use raw::Bus;

struct Tool<T> {
    id: u64,
    view: T,
}
#[derive(Default)]
pub(super) struct Workbench {
    next: u64,
    buses: Vec<Tool<Bus>>,
    plots: Vec<Tool<Plotter>>,
    subscribers: Vec<Tool<Subscriber>>,
    console: Console,
    defs: Definitions,
    pub(super) adapter: bool,
    about: bool,
    error: String,
    activity: VecDeque<String>,
}
fn tool_window<T>(
    windows: &mut Vec<Tool<T>>,
    ctx: &Context,
    title: &str,
    size: [f32; 2],
    mut render: impl FnMut(&mut T, &mut Ui),
) {
    windows.retain_mut(|w| {
        let mut open = true;
        Window::new(format!("{title}    #{}", w.id))
            .id(Id::new(("tool", w.id)))
            .open(&mut open)
            .default_size(size)
            .min_width(520.)
            .min_height(315.)
            .resizable(true)
            .show(ctx, |ui| {
                render(&mut w.view, ui);
            });
        open
    });
}

fn edit(ui: &mut Ui, s: &mut String, w: f32, hint: &str) -> Response {
    ui.add(TextEdit::singleline(s).hint_text(hint).desired_width(w))
}
fn file_action(ui: &mut Ui, label: &str) -> Response {
    let sending = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(Id::new("drive_output_running")))
        .unwrap_or(false);
    ui.add_enabled(!sending, Button::new(label))
        .on_disabled_hover_text("请先停止广播，再打开文件对话框")
}
fn save_text(name: &str, text: &str) -> Result<(), String> {
    if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
        std::fs::write(path, text).map_err(|e| e.to_string())?
    }
    Ok(())
}
fn yaml(v: &Value) -> String {
    fn nested(v: &Value, level: usize, out: &mut String) {
        let pad = "  ".repeat(level);
        if let Value::Object(fields) = v
            && !fields.is_empty()
        {
            for (k, v) in fields {
                out.push_str(&format!("{pad}{k}:"));
                if v.is_object() && v.as_object().is_some_and(|m| !m.is_empty()) {
                    out.push('\n');
                    nested(v, level + 1, out);
                } else {
                    out.push_str(&format!(" {v}\n"));
                }
            }
        } else {
            out.push_str(&format!("{pad}{v}\n"));
        }
    }
    let mut out = String::new();
    nested(v, 0, &mut out);
    out
}

#[derive(Default)]
struct Filter {
    text: String,
    regex: bool,
    sensitive: bool,
    compiled: Option<regex::Regex>,
    error: String,
}
impl Filter {
    fn draw(&mut self, ui: &mut Ui) -> bool {
        let changed = edit(ui, &mut self.text, 190., "筛选文本或正则表达式").changed()
            | ui.toggle_value(&mut self.regex, ".*")
                .on_hover_text("正则表达式")
                .changed()
            | ui.toggle_value(&mut self.sensitive, "Aa")
                .on_hover_text("区分大小写")
                .changed();
        if changed {
            self.error.clear();
            let pattern = if self.regex {
                self.text.clone()
            } else {
                regex::escape(&self.text)
            };
            self.compiled = if pattern.is_empty() {
                None
            } else {
                match RegexBuilder::new(&pattern)
                    .case_insensitive(!self.sensitive)
                    .size_limit(1_000_000)
                    .build()
                {
                    Ok(re) => Some(re),
                    Err(e) => {
                        self.error = e.to_string();
                        None
                    }
                }
            };
        }
        if !self.error.is_empty() {
            ui.colored_label(RED, "正则无效").on_hover_text(&self.error);
        }
        changed
    }
    fn accepts(&self, s: &str) -> bool {
        self.error.is_empty() && self.compiled.as_ref().is_none_or(|re| re.is_match(s))
    }
}

#[derive(Default)]
struct Definitions {
    open: bool,
    filter: String,
    name: String,
    report: String,
    custom: String,
}
impl Definitions {
    fn load(&mut self, path: Option<&std::path::Path>) {
        match dsdl::load_dir(path) {
            Ok(n) => {
                self.custom = path.map_or_else(String::new, |p| p.display().to_string());
                self.report = format!("已加载 {n} 个自定义定义");
                self.filter.clear();
                self.name.clear();
            }
            Err(e) => self.report = format!("加载失败，已保留原类型库。{e}"),
        }
    }
    fn show(&mut self, ctx: &Context, active: bool) {
        if !self.open {
            return;
        }
        let mut open = true;
        Window::new("DSDL 类型库")
            .open(&mut open)
            .default_size([875., 540.])
            .min_width(600.)
            .show(ctx, |ui| {
                let list = dsdl::list();
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{} 个定义", list.len()));
                    if ui
                        .add_enabled(!active, Button::new("加载命名空间目录"))
                        .clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        self.load(Some(&dir));
                    }
                    if ui.add_enabled(!active, Button::new("恢复内置")).clicked() {
                        self.load(None);
                    }
                    if active {
                        ui.label("断开连接后可更换定义");
                    }
                });
                if !self.custom.is_empty() {
                    ui.label(&self.custom);
                }
                if !self.report.is_empty() {
                    ui.label(&self.report);
                }
                ui.separator();
                ui.columns(2, |cols| {
                    let left = &mut cols[0];
                    edit(
                        left,
                        &mut self.filter,
                        left.available_width(),
                        "类型、ID 或命名空间",
                    );
                    let q = self.filter.to_lowercase();
                    ScrollArea::vertical()
                        .id_salt("defs_list")
                        .auto_shrink([false; 2])
                        .show(left, |ui| {
                            for def in &list {
                                let label = format!(
                                    "{} {}  {}",
                                    if def.service { "S" } else { "M" },
                                    def.id.map_or_else(|| "—".into(), |v| v.to_string()),
                                    def.name
                                );
                                if label.to_lowercase().contains(&q) {
                                    if self.name.is_empty() {
                                        self.name = def.name.clone();
                                    }
                                    ui.selectable_value(&mut self.name, def.name.clone(), label);
                                }
                            }
                        });
                    let right = &mut cols[1];
                    if let Some(def) = list.iter().find(|d| d.name == self.name) {
                        right.strong(&def.name);
                        right.monospace(format!(
                            "Signature {:016X}   CRC {:04X}",
                            def.signature, def.seed
                        ));
                        if right.button("复制定义").clicked() {
                            ctx.copy_text(def.source.to_string());
                        }
                        ScrollArea::both()
                            .id_salt("dsdl_src")
                            .auto_shrink([false; 2])
                            .show(right, |ui| {
                                ui.add(
                                    Label::new(RichText::new(def.source.as_ref()).monospace())
                                        .extend(),
                                );
                            });
                    }
                });
            });
        self.open = open;
    }
}
impl Workbench {
    #[cfg(feature = "preview")]
    pub(super) fn preview(&mut self, id: usize) {
        match id {
            8 => self.open_bus(),
            9 => self.subscribe(),
            10 => self.open_plot(),
            11 => self.console.open = true,
            12 => self.defs.open = true,
            _ => (),
        }
    }
    pub(super) fn init_custom(&mut self) {
        if let Some(dir) = std::env::var_os("DroneCAN_CUSTOM_DSDL_PATH").filter(|v| !v.is_empty()) {
            self.defs.load(Some(std::path::Path::new(&dir)));
            if self.defs.report.starts_with("加载失败") {
                self.defs.open = true;
            }
        }
    }
    pub(super) fn reset_session(&mut self) {
        self.buses.clear();
        self.subscribers.clear();
        self.plots.clear();
        self.console = Default::default();
        self.activity.clear();
    }
    pub(super) fn notice(&mut self, t: f64, s: &str) {
        if self.activity.len() >= 200 {
            self.activity.pop_front();
        }
        self.activity.push_back(format!("{t:>9.3}   {s}"));
    }
    pub(super) fn open_bus(&mut self) {
        self.next += 1;
        self.buses.push(Tool {
            id: self.next,
            view: Default::default(),
        });
    }
    pub(super) fn open_plot(&mut self) {
        self.next += 1;
        self.plots.push(Tool {
            id: self.next,
            view: Default::default(),
        });
    }
    fn subscribe(&mut self) {
        self.next += 1;
        self.subscribers.push(Tool {
            id: self.next,
            view: Default::default(),
        });
    }
    pub(super) fn observe(&mut self, m: &mut Monitor, r: &Row) {
        for s in &mut self.subscribers {
            s.view.observe(r)
        }
        for p in &mut self.plots {
            p.view.observe(r)
        }
        self.console.observe(m, r);
    }
    pub(super) fn frame(&mut self, m: &Monitor) {
        for bus in &mut self.buses {
            bus.view.feed(m);
        }
    }
    pub(super) fn tick(&mut self, m: &mut Monitor) {
        for bus in &mut self.buses {
            bus.view.tick(m);
        }
        self.console.tick(m);
    }
    pub(super) fn shortcuts(&mut self, ctx: &Context) {
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, k));
        if key(Key::B) {
            self.open_bus();
        }
        if key(Key::T) {
            self.console.open = true;
        }
        if key(Key::P) {
            self.open_plot();
        }
        if key(Key::S) {
            self.subscribe();
        }
        if key(Key::A) {
            self.adapter = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Q)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
    pub(super) fn windows(&mut self, ctx: &Context, m: &mut Monitor) {
        let types = if self.plots.is_empty() && self.subscribers.is_empty() {
            Vec::new()
        } else {
            dsdl::list()
        };
        let active: BTreeSet<_> = if types.is_empty() {
            BTreeSet::new()
        } else {
            m.rows
                .iter()
                .map(|r| (r.h.dest.is_some(), r.h.kind))
                .collect()
        };
        tool_window(
            &mut self.buses,
            ctx,
            "总线监视器",
            [965., 580.],
            |bus, ui| bus.draw(ui, m, &mut self.defs),
        );
        tool_window(
            &mut self.subscribers,
            ctx,
            "订阅器",
            [710., 490.],
            |sub, ui| sub.draw(ui, m, &types, &active),
        );
        tool_window(&mut self.plots, ctx, "绘图器", [890., 560.], |p, ui| {
            p.draw(ui, m, &types, &active)
        });
        self.console.show(ctx, m);
        self.defs.show(ctx, m.local.is_some());
        if self.about {
            Window::new("关于 DroneCAN GUI Tool")
                .resizable(false)
                .open(&mut self.about)
                .show(ctx, |ui| {
                    ui.heading(concat!("DroneCAN GUI Tool   ", env!("CARGO_PKG_VERSION")));
                    ui.label("Rust 中文桌面版  ·  MIT  ·  独立维护");
                    ui.hyperlink_to(
                        "项目主页",
                        "https://github.com/Whale-Talk/DroneCAN-GUI-Tool",
                    );
                    ui.hyperlink_to("DroneCAN 官网", "https://dronecan.github.io/");
                    ui.label("Ctrl + Q 退出    ·    断开连接会停止当前会话的主动服务");
                });
        }
    }
}

impl App {
    pub(super) fn tools_page(&mut self, ui: &mut Ui, r: Rect) {
        let x = r.left() + 24.;
        let mut y = r.top() + 30.;
        strong(ui, x, y, "分析与调试", 18., INK);
        right(
            ui,
            r.right() - 24.,
            y,
            format!(
                "{} 个活动窗口",
                self.work.plots.len()
                    + self.work.buses.len()
                    + self.work.subscribers.len()
                    + usize::from(self.work.console.open)
            ),
            13.,
            MUTED,
        );
        y += 30.;
        for (i, (ic, label, desc, k)) in [
            (
                ico::BINARY,
                "总线监视器",
                "原始帧、时间差、传输解析与帧率",
                "B",
            ),
            (
                ico::BROADCAST,
                "消息订阅器",
                "按 DSDL 类型查看结构化字段与频率",
                "S",
            ),
            (
                ico::CHART_LINE,
                "多曲线绘图",
                "Y–T / X–Y、表达式过滤与测量",
                "P",
            ),
            (
                ico::TERMINAL_WINDOW,
                "交互控制台",
                "Rust 脚本、订阅、请求与定时任务",
                "T",
            ),
            (ico::PLUGS, "适配器控制", "查看连接状态和适配器命令行", "A"),
            (
                ico::NOTEBOOK,
                "DSDL 类型库",
                "浏览、复制、加载自定义命名空间",
                "",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let rr = rect(r.left(), y, r.width(), 61.);
            let h = hit(ui, rr, ("tool_entry", i));
            if h.hovered() {
                fill(ui, rr, 0, LIGHT);
            }
            line(ui, r.left(), y, r.right(), y, BORDER);
            let cy = rr.center().y;
            center(ui, pos2(x + 13., cy), ic, 23., INK);
            strong(ui, x + 42., cy, label, 15., INK);
            text(ui, x + 205., cy, desc, 14., MUTED);
            if !k.is_empty() {
                mono(
                    ui,
                    r.right() - 220.,
                    cy,
                    format!("Ctrl + Shift + {k}"),
                    13.,
                    MUTED,
                );
            }
            center(
                ui,
                pos2(r.right() - 34., cy),
                ico::ARROW_UP_RIGHT,
                19.,
                TEXT,
            );
            if h.clicked() {
                match i {
                    0 => self.work.open_bus(),
                    1 => self.work.subscribe(),
                    2 => self.work.open_plot(),
                    3 => self.work.console.open = true,
                    4 => self.work.adapter = true,
                    _ => self.work.defs.open = true,
                }
            }
            y += 61.;
        }
        line(ui, r.left(), y, r.right(), y, BORDER);
        if button(
            ui,
            rect(x, y + 20., 115., 34.),
            ico::INFO,
            "关于工具",
            false,
        )
        .clicked()
        {
            self.work.about = true;
        }
        if button(
            ui,
            rect(x + 129., y + 20., 130., 34.),
            ico::FOLDER_OPEN,
            "日志目录",
            false,
        )
        .clicked()
        {
            let dir = std::env::temp_dir().join("DroneCAN-GUI-Tool");
            let log = self
                .work
                .activity
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            let result = std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(dir.join("session.log"), log))
                .and_then(|_| {
                    let cmd = if cfg!(windows) {
                        "explorer.exe"
                    } else if cfg!(target_os = "macos") {
                        "open"
                    } else {
                        "xdg-open"
                    };
                    std::process::Command::new(cmd).arg(dir).spawn()
                });
            if let Err(e) = result {
                self.work.error = e.to_string();
            }
        }
        if !self.work.error.is_empty() {
            text(ui, x, y + 77., &self.work.error, 13., RED);
        }
    }
}
