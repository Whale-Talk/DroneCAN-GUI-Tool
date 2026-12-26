//! 节点管理。浏览、编辑草稿与执行请求相互分离，危险操作在发送前明确列出目标。
use super::*;
use crate::ui::workspace as ws;
use dronecan_gui_tool::{
    model::{Node, Value},
    services::{
        Action, Allocator, Delivery, Services,
        params::{self, Change},
    },
    wire::hex,
};
use std::path::Path;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Device,
    Params,
    Allocator,
    Files,
}

struct Confirmation {
    target: u8,
    uid: String,
    title: &'static str,
    note: String,
    action: Action,
}

#[derive(Default)]
pub(super) struct ServiceUi {
    tab: Tab,
    tasks: tasks::TaskState,
    saved: std::collections::BTreeMap<u8, (String, u64, tasks::TaskState)>,
    node_search: String,
    only_alert: bool,
    base: usize,
    stats_view: bool,
    certificate: bool,
    target: u8,
    target_uid: String,
    generation: u64,
    key: String,
    input: String,
    query: String,
    database: String,
    confirm: Option<Confirmation>,
    feedback: Option<(bool, String)>,
    last_service_status: String,
}

fn action_button(ui: &mut Ui, label: &str, enabled: bool, primary: bool) -> Response {
    ws::action(ui, enabled, label, primary)
}
fn heading(ui: &mut Ui, title: &str) {
    ws::title(ui, title);
}
fn status_color(n: &Node, now: f64) -> Color32 {
    if !n.online(now) || n.health > 1 {
        RED
    } else if n.health == 1 {
        ORANGE
    } else {
        ws::OK
    }
}
fn error(ui: &mut Ui, msg: impl Into<String>) {
    ui.colored_label(RED, msg.into());
}

impl App {
    pub(super) fn edit_param(&mut self, name: &str) {
        let Some(node) = self.monitor.nodes.get(&self.selected) else {
            return;
        };
        self.service_ui
            .select_target(node.id, &node.uid, self.services.generation(node.id));
        self.service_ui.tasks.reveal();
        self.service_ui.tab = Tab::Params;
        self.service_ui.confirm = None;
        self.service_ui.feedback = None;
        self.service_ui.query.clear();
        self.service_ui.choose_param(node, name);
    }

    pub(super) fn service_page(&mut self, ui: &mut Ui, r: Rect) {
        ws::apply(ui);
        let state = &mut self.service_ui;
        let s = &mut self.services;
        let m = &mut self.monitor;
        if s.status != state.last_service_status {
            state.last_service_status.clone_from(&s.status);
            state.feedback = None;
        }
        let tabs = [
            (ico::IDENTIFICATION_CARD, "节点属性"),
            (ico::SLIDERS_HORIZONTAL, "参数配置"),
            (ico::SHARE_NETWORK, "动态 ID 分配"),
            (ico::FOLDER_OPEN, "文件服务"),
        ];
        let next = ws::tabs(ui, r, "services", &tabs, state.tab as usize);
        if next != state.tab as usize {
            state.tab = [Tab::Device, Tab::Params, Tab::Allocator, Tab::Files][next];
            state.feedback = None;
        }
        let active = m.local.is_some() && self.ready && self.link.is_some();
        let mode = match m.local {
            Some(id) if active => format!("本地节点 #{id}"),
            _ if self.link.is_some() => "匿名监听".into(),
            _ => "离线查看".into(),
        };
        right(
            ui,
            r.right() - 24.,
            r.top() + 31.,
            format!(
                "{}   {mode}",
                if active { ico::BROADCAST } else { ico::EYE }
            ),
            15.,
            MUTED,
        );
        let area = rect(r.left(), r.top() + 63., r.width(), r.height() - 117.);
        let mut go_messages = false;
        let mut content = area;
        if state.tab == Tab::Device {
            let rail = (area.width() * 0.262).clamp(236., 304.).round();
            state.rail(
                ui,
                rect(area.left(), area.top(), rail, area.height()),
                m,
                &mut self.selected,
            );
            content.min.x += rail;
        } else if state.tab == Tab::Params {
            state.node_header(ui, area, m, &mut self.selected);
            content.min.y += 62.;
        }

        if matches!(state.tab, Tab::Device | Tab::Params) {
            let generation = s.generation(self.selected);
            let uid = m.nodes.get(&self.selected).map_or("", |n| n.uid.as_str());
            state.select_target(self.selected, uid, generation);
        }
        let ready = active
            && !s.busy()
            && !m.fetching()
            && m.nodes.get(&state.target).is_some_and(|n| n.online(m.now));
        let node_missing =
            matches!(state.tab, Tab::Device | Tab::Params) && !m.nodes.contains_key(&state.target);
        if node_missing {
            let c = content.center();
            center(ui, c - vec2(0., 46.), ico::BROADCAST, 34., MUTED);
            center(ui, c - vec2(0., 6.), "等待节点心跳", 19., INK);
            center(
                ui,
                c + vec2(0., 30.),
                "收到 NodeStatus 后，节点会出现在列表里。",
                15.,
                MUTED,
            );
        } else if state.tab == Tab::Device {
            go_messages = state.device(ui, content, s, m, ready);
        } else {
            let inset = if area.width() < 950. { 16. } else { 24. };
            let bounds = content.shrink2(vec2(inset, 14.));
            let mut body = ui.new_child(
                UiBuilder::new()
                    .id_salt(("service_content", state.tab as u8))
                    .max_rect(bounds),
            );
            body.set_clip_rect(bounds);
            ScrollArea::vertical()
                .id_salt(("service_scroll", state.tab as u8, self.selected))
                .auto_shrink([false; 2])
                .show(&mut body, |ui| {
                    match state.tab {
                        Tab::Params => state.parameters(ui, s, m, ready),
                        Tab::Allocator => state.allocator(ui, s, m, active),
                        Tab::Files => state.files(ui, s, active),
                        Tab::Device => {}
                    }
                    ui.add_space(6.);
                });
        }

        let footer = rect(r.left(), r.bottom() - 54., r.width(), 54.);
        fill(ui, footer, 0, ws::SUBTLE);
        line(ui, r.left(), footer.top(), r.right(), footer.top(), BORDER);
        let mut foot = ui.new_child(
            UiBuilder::new()
                .id_salt("service_status")
                .max_rect(footer.shrink2(vec2(20., 6.))),
        );
        foot.horizontal_centered(|ui| {
            if s.busy() && action_button(ui, "取消队列", true, false).clicked() {
                s.cancel();
            }
            if s.total > 0 {
                ui.add(
                    ProgressBar::new(s.verified as f32 / s.total as f32)
                        .desired_width(125.)
                        .desired_height(10.)
                        .fill(INK),
                );
                ui.label(format!("已复读 {} / {}", s.verified, s.total));
            }
            let (bad, msg) = if !s.busy()
                && let Some((bad, msg)) = &state.feedback
            {
                (*bad, msg.as_str())
            } else if !s.status.is_empty() {
                (s.error, s.status.as_str())
            } else if !active {
                (
                    false,
                    if self.link.is_some() {
                        "在连接设置中应用本地 ID 后可执行远程操作。"
                    } else {
                        "当前仅查看数据。连接设备并设置本地 ID 后可执行远程操作。"
                    },
                )
            } else {
                (false, "写入、重启和升级前会再次确认目标节点。")
            };
            let color = if bad { RED } else { MUTED };
            ui.label(
                RichText::new(if bad { ico::WARNING_CIRCLE } else { ico::INFO })
                    .size(18.)
                    .color(color),
            );
            ui.add(Label::new(RichText::new(msg).size(14.).color(color)).truncate())
                .on_hover_text(msg);
        });
        state.confirmation(ui.ctx(), s, m, active);
        if go_messages {
            self.navigate(1);
            self.node_filter = Some(self.selected);
        }
    }
}

impl ServiceUi {
    /// 已确认身份的节点可在本次会话内暂存草稿。重启、UID 变化与断开时不可沿用。
    fn select_target(&mut self, id: u8, uid: &str, generation: u64) {
        if self.target == id && self.generation == generation && self.target_uid == uid {
            return;
        }
        if self.target != id
            && self.tasks.dirty()
            && self.target_uid.len() == 32
            && self.target_uid.chars().any(|ch| ch != '0')
        {
            self.saved.insert(
                self.target,
                (
                    self.target_uid.clone(),
                    self.generation,
                    std::mem::take(&mut self.tasks),
                ),
            );
        }
        self.tasks = self
            .saved
            .remove(&id)
            .filter(|(u, g, _)| u == uid && *g == generation)
            .map(|(_, _, tasks)| tasks)
            .unwrap_or_default();
        self.target = id;
        self.target_uid = uid.to_owned();
        self.generation = generation;
        self.input.clear();
        self.query.clear();
        self.key.clear();
        self.confirm = None;
        self.feedback = None;
        self.certificate = false;
    }
    /// 常驻节点列表。只过滤列表，不偷偷更换正在核对的目标。
    fn rail(&mut self, ui: &mut Ui, r: Rect, m: &Monitor, selection: &mut u8) {
        let x = r.left();
        let y = r.top();
        let w = r.width();
        line(ui, r.right(), y, r.right(), r.bottom(), BORDER);
        let count = m
            .nodes
            .values()
            .filter(|n| n.health > 0 || !n.online(m.now))
            .count();
        strong(ui, x + 17., y + 27., "总线节点", 17., INK);
        text(ui, x + 96., y + 28., m.nodes.len(), 15., MUTED);
        let flag = rect(r.right() - 98., y + 11., 83., 32.);
        let toggle = hit(ui, flag, "abnormal").on_hover_text("只看告警与离线节点");
        if toggle.clicked() {
            self.only_alert = !self.only_alert;
        }
        if self.only_alert || toggle.hovered() {
            fill(ui, flag, 16, if self.only_alert { INK } else { LIGHT });
        }
        let fg = if self.only_alert {
            WHITE
        } else if count > 0 {
            ORANGE
        } else {
            MUTED
        };
        center(
            ui,
            flag.center(),
            format!("{} 异常 {count}", ico::WARNING),
            14.,
            fg,
        );
        let search_rect = rect(x + 14., y + 52., w - 28., 37.);
        let input = ui.make_persistent_id("target-query");
        if ui
            .ctx()
            .input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F))
        {
            ui.memory_mut(|m| m.request_focus(input));
        }
        fill(ui, search_rect, 20, LIGHT);
        center(
            ui,
            pos2(x + 33., y + 70.),
            ico::MAGNIFYING_GLASS,
            18.,
            MUTED,
        );
        let res = ui.place(
            search_rect.shrink2(vec2(34., 4.)),
            TextEdit::singleline(&mut self.node_search)
                .id(input)
                .frame(false)
                .hint_text("名称或 ID")
                .font(FontId::proportional(15.)),
        );
        if res.has_focus() {
            outline(ui, search_rect, 20, TEXT);
        }
        if !self.node_search.is_empty()
            && ws::icon_button(
                ui,
                rect(search_rect.right() - 34., search_rect.top() + 2., 32., 32.),
                "clear-target",
                ico::X,
                "清除筛选",
            )
            .clicked()
        {
            self.node_search.clear();
        }
        let q = self
            .node_search
            .trim()
            .trim_start_matches('#')
            .to_lowercase();
        let nodes: Vec<_> = m
            .nodes
            .values()
            .filter(|n| {
                (!self.only_alert || n.health != 0 || !n.online(m.now))
                    && (q.is_empty()
                        || n.id.to_string().contains(&q)
                        || n.label().to_lowercase().contains(&q))
            })
            .collect();
        if res.lost_focus()
            && ui.input(|i| i.key_pressed(Key::Enter))
            && let Some(n) = nodes
                .iter()
                .find(|n| n.id.to_string() == q)
                .or(nodes.first())
        {
            *selection = n.id;
        }
        let body = rect(x + 7., y + 100., w - 14., r.height() - 104.);
        if nodes.is_empty() {
            center(
                ui,
                body.center() - vec2(0., 19.),
                if m.nodes.is_empty() {
                    "暂无节点"
                } else {
                    "没有匹配的节点"
                },
                15.,
                MUTED,
            );
            if !m.nodes.is_empty()
                && button(
                    ui,
                    Rect::from_center_size(body.center() + vec2(0., 25.), vec2(118., 36.)),
                    ico::ARROW_COUNTER_CLOCKWISE,
                    "显示全部",
                    false,
                )
                .clicked()
            {
                self.node_search.clear();
                self.only_alert = false;
            }
        }
        let rh = (body.height() / 6.).clamp(61., 74.);
        views::table(ui, body, "device_list", nodes.len(), rh, |ui, b, i| {
            let n = nodes[i];
            let row = b.shrink2(vec2(3., 3.));
            let cy = row.center().y;
            let response = hit(ui, row, ("target", n.id));
            if response.clicked() {
                *selection = n.id;
            }
            let chosen = n.id == *selection;
            let normal = n.health == 0 && n.online(m.now);
            let state = if normal {
                MUTED
            } else if n.health == 1 && n.online(m.now) {
                ORANGE
            } else {
                RED
            };
            if chosen || response.hovered() {
                fill(ui, row, 11, if chosen { HOVER } else { ws::SUBTLE });
            }
            let p = pos2(row.left() + 28., cy);
            dot(
                ui,
                p,
                19.,
                if chosen { INK } else { Color32::from_gray(244) },
            );
            ui.painter().text(
                p,
                Align2::CENTER_CENTER,
                n.id,
                ws::bold(if n.id >= 100 { 14. } else { 16. }),
                if chosen { WHITE } else { TEXT },
            );
            let left = row.left() + 57.;
            ws::text_line(
                ui,
                rect(left, cy - 24., row.right() - left - 10., 25.),
                n.label(),
                if chosen {
                    ws::bold(15.)
                } else {
                    FontId::proportional(15.5)
                },
                INK,
            );
            center(
                ui,
                pos2(left + 7., cy + 12.),
                if normal {
                    ico::CHECK_CIRCLE
                } else {
                    ico::WARNING
                },
                15.,
                state,
            );
            text(ui, left + 20., cy + 12., n.state(m.now), 14., state);
            if chosen {
                center(
                    ui,
                    pos2(row.right() - 17., cy + 12.),
                    ico::CARET_RIGHT,
                    15.,
                    INK,
                );
            }
            response.on_hover_text(format!("#{}   {}   ·   {}", n.id, n.label(), n.mode_name()));
        });
    }

    fn node_header(&mut self, ui: &mut Ui, r: Rect, m: &Monitor, selection: &mut u8) {
        let bar = rect(r.left(), r.top(), r.width(), 62.);
        let mut top = ui.new_child(
            UiBuilder::new()
                .id_salt("param_picker")
                .max_rect(bar.shrink2(vec2(20., 7.))),
        );
        top.horizontal_centered(|ui| {
            ws::caption(ui, "当前节点");
            let label = m.nodes.get(selection).map_or_else(
                || "选择节点".into(),
                |n| format!("#{}   {}", n.id, n.label()),
            );
            ComboBox::from_id_salt("target_pick")
                .width(286.)
                .truncate()
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for n in m.nodes.values() {
                        ui.selectable_value(
                            selection,
                            n.id,
                            format!("#{}   {}    ·    {}", n.id, n.label(), n.state(m.now)),
                        );
                    }
                });
            if let Some(n) = m.nodes.get(selection) {
                ws::tag(ui, n.state(m.now), status_color(n, m.now));
                ui.label(format!("{} 项参数", n.params.len()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_button(ui, "返回节点属性", true, false).clicked() {
                    self.tab = Tab::Device;
                }
            });
        });
        line(
            ui,
            bar.left(),
            bar.bottom(),
            bar.right(),
            bar.bottom(),
            BORDER,
        );
    }
    fn info(&mut self, msg: impl Into<String>) {
        self.feedback = Some((false, msg.into()));
    }
    fn fail(&mut self, msg: impl Into<String>) {
        self.feedback = Some((true, msg.into()));
    }
    fn send(&mut self, s: &mut Services, m: &mut Monitor, action: Action) {
        self.feedback = None;
        if let Err(e) = s.start(m, self.target, action) {
            self.fail(e);
        }
    }
    fn propose(&mut self, n: &Node, title: &'static str, note: impl Into<String>, action: Action) {
        self.confirm = Some(Confirmation {
            target: n.id,
            uid: n.uid.clone(),
            title,
            note: note.into(),
            action,
        });
    }

    fn confirmation(&mut self, ctx: &Context, s: &mut Services, m: &mut Monitor, active: bool) {
        let Some(plan) = &self.confirm else { return };
        let target = m.nodes.get(&plan.target);
        let ready = active
            && target.is_some_and(|n| n.uid == plan.uid && n.online(m.now))
            && self.target == plan.target
            && self.generation == s.generation(plan.target)
            && !s.busy()
            && !m.fetching();
        let mut send = false;
        let modal = Modal::new(Id::new("confirm_node_service"))
            .frame(Frame::new().fill(WHITE).corner_radius(15).inner_margin(22))
            .show(ctx, |ui| {
                ws::apply(ui);
                ui.set_width(520.);
                ui.spacing_mut().item_spacing = vec2(10., 12.);
                heading(ui, plan.title);
                ui.strong(format!(
                    "目标节点  #{}   {}",
                    plan.target,
                    target.map_or("离线", Node::label)
                ));
                if !plan.uid.is_empty() {
                    ui.monospace(format!("UID  {}", plan.uid));
                }
                ui.label(&plan.note);
                match &plan.action {
                    Action::Write(changes) => {
                        ScrollArea::vertical().max_height(205.).show(ui, |ui| {
                            for c in changes {
                                ui.monospace(format!("{}     {}  →  {}", c.name, c.from, c.to));
                            }
                        });
                        ui.colored_label(
                            ORANGE,
                            "逐项写入并复读。若中途失败，先前已写入的项不会自动回滚。",
                        );
                    }
                    Action::Upgrade(d) => {
                        ui.label(format!("{}    ·    {} 字节", d.name, d.size()));
                        ui.colored_label(
                            ORANGE,
                            "请核对目标硬件、固件来源及兼容性。升级期间保持供电和数据连接。",
                        );
                    }
                    _ => {}
                }
                if !ready {
                    error(ui, "设备已变化、离线或正在处理其他请求，请取消并重新核对。");
                }
                ui.horizontal(|ui| {
                    if action_button(ui, "取消", true, false).clicked() {
                        ui.close();
                    }
                    send = action_button(ui, "确认执行", ready, true).clicked();
                });
            });
        if send {
            let action = self.confirm.take().unwrap().action;
            self.send(s, m, action);
        } else if modal.should_close() {
            self.confirm = None;
        }
    }

    fn device(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        s: &mut Services,
        m: &mut Monitor,
        ready: bool,
    ) -> bool {
        let n = &m.nodes[&self.target];
        let compact = r.width() < 750.;
        let pad = if compact { 16. } else { 24. };
        let x = r.left() + pad;
        let y = r.top();
        let end = r.right() - pad;
        let w = end - x;
        let mut action = None;
        let title_h = if r.height() < 560. { 74. } else { 89. };
        let cy = y + title_h * 0.5;
        let actions = if compact { 214. } else { 260. };
        let name = rect(x, cy - 32., w - actions, 34.);
        ws::text_line(
            ui,
            name,
            n.label(),
            ws::bold(if compact { 20. } else { 23. }),
            INK,
        );
        ui.interact(name, ui.id().with("copy_node_name"), Sense::hover())
            .on_hover_text(n.label());
        mono(ui, x, cy + 16., format!("#{}", n.id), 16., MUTED);
        let color = status_color(n, m.now);
        center(
            ui,
            pos2(x + 58., cy + 16.),
            if n.health == 0 && n.online(m.now) {
                ico::CHECK_CIRCLE
            } else {
                ico::WARNING_CIRCLE
            },
            17.,
            color,
        );
        text(ui, x + 72., cy + 16., n.state(m.now), 15., color);
        dot(ui, pos2(x + 119., cy + 16.), 1.8, MUTED);
        text(ui, x + 132., cy + 16., n.mode_name(), 15., MUTED);
        let pw = if compact { 108. } else { 127. };
        let msg = button(
            ui,
            rect(end - actions + 8., cy - 19., actions - pw - 18., 38.),
            ico::WAVEFORM,
            if compact { "报文" } else { "查看报文" },
            false,
        )
        .on_hover_text("查看该节点的收发报文")
        .clicked();
        if button(
            ui,
            rect(end - pw, cy - 19., pw, 38.),
            ico::SLIDERS_HORIZONTAL,
            if compact { "参数" } else { "配置参数" },
            true,
        )
        .clicked()
        {
            self.tab = Tab::Params;
            self.feedback = None;
        }
        let th = if compact { 84. } else { 94. };
        let strip = rect(x, y + title_h, w, th);
        fill(ui, strip, 12, LIGHT);
        let dash = |s: &str| {
            if s.is_empty() {
                "—".into()
            } else {
                s.to_string()
            }
        };
        let ms = (m.now - n.last).max(0.);
        let recent = if ms < 1. {
            format!("{} ms", (ms * 1000.).round() as u64)
        } else {
            format!("{ms:.1} s")
        };
        for (i, (name, val)) in [
            ("运行时间", duration(n.uptime)),
            ("距上次心跳", recent),
            ("软件版本", dash(&n.software)),
            ("硬件版本", dash(&n.hardware)),
        ]
        .into_iter()
        .enumerate()
        {
            let left = x + i as f32 * w / 4.;
            if i > 0 {
                line(
                    ui,
                    left,
                    strip.top() + 19.,
                    left,
                    strip.bottom() - 19.,
                    BORDER,
                );
            }
            let off = if compact { 11. } else { 17. };
            text(ui, left + off, strip.center().y - 16., name, 14., MUTED);
            ws::text_line(
                ui,
                rect(left + off, strip.center().y - 2., w / 4. - off - 4., 36.),
                val,
                ws::bold(if compact { 19. } else { 23. }),
                if i == 1 && !n.online(m.now) { RED } else { INK },
            );
        }
        let middle = strip.bottom() + if r.height() < 560. { 5. } else { 13. };
        for (i, label) in ["身份信息", "传输统计"].iter().enumerate() {
            let b = rect(x + i as f32 * 110., middle, 94., 51.);
            let res = hit(ui, b, ("identity", i));
            if res.clicked() {
                self.stats_view = i == 1;
            }
            let active = (i == 1) == self.stats_view;
            if res.hovered() {
                fill(ui, b.shrink2(vec2(0., 8.)), 16, LIGHT);
            }
            if active {
                strong(ui, b.left() + 4., b.center().y, label, 18., INK);
                fill(ui, rect(b.left() + 4., b.bottom() - 3., 72., 3.), 2, INK);
            } else {
                text(ui, b.left() + 4., b.center().y, label, 16., MUTED);
            }
        }
        let refresh = if self.stats_view {
            "读取统计"
        } else {
            "刷新信息"
        };
        let mut controls = ui.new_child(
            UiBuilder::new()
                .max_rect(rect(end - 122., middle, w.min(122.), 50.))
                .id_salt("info_action"),
        );
        controls.horizontal_centered(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_button(
                    ui,
                    &format!("{}  {}", ico::ARROWS_CLOCKWISE, refresh),
                    ready,
                    false,
                )
                .on_disabled_hover_text("请先连接目标设备并应用本地 ID，等待其他请求结束")
                .clicked()
                {
                    action = Some(if self.stats_view {
                        Action::Stats
                    } else {
                        Action::Info
                    });
                }
            });
        });
        line(ui, x, middle + 51., end, middle + 51., BORDER);

        let foot = rect(x, r.bottom() - 68., w, 68.);
        let viewport = rect(x, middle + 55., w, foot.top() - middle - 60.);
        let mut body = ui.new_child(
            UiBuilder::new()
                .id_salt("device_details")
                .max_rect(viewport),
        );
        body.set_clip_rect(viewport);
        let mut copied = false;
        ScrollArea::vertical()
            .id_salt((self.stats_view, n.id))
            .auto_shrink([false; 2])
            .show(&mut body, |ui| {
                if self.stats_view {
                    if let Some(st) = s.stats.get(&n.id) {
                        ws::caption(ui, format!("更新于 {:.1} 秒前", (m.now - st.time).max(0.)));
                        let mut rows = std::iter::once(&st.total).chain(&st.buses).enumerate();
                        let cols = [0.025, 0.32, 0.565, 0.80];
                        let (head, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
                        fill(ui, head, 7, LIGHT);
                        for (i, k) in ["统计对象", "发送", "接收", "错误"].iter().enumerate()
                        {
                            text(
                                ui,
                                head.left() + head.width() * cols[i],
                                head.center().y,
                                k,
                                14.,
                                MUTED,
                            );
                        }
                        for (i, c) in &mut rows {
                            let (row, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 38.),
                                Sense::hover(),
                            );
                            let cy = row.center().y;
                            text(
                                ui,
                                row.left() + row.width() * cols[0],
                                cy,
                                if i == 0 {
                                    "总传输数".into()
                                } else {
                                    format!("CAN {i} 帧")
                                },
                                16.,
                                TEXT,
                            );
                            for (j, v) in [c.tx, c.rx, c.errors].iter().enumerate() {
                                mono(
                                    ui,
                                    row.left() + row.width() * cols[j + 1],
                                    cy,
                                    v,
                                    17.,
                                    if j == 2 && *v > 0 { RED } else { INK },
                                );
                            }
                            line(
                                ui,
                                row.left(),
                                row.bottom(),
                                row.right(),
                                row.bottom(),
                                BORDER,
                            );
                        }
                    } else {
                        let center_point = viewport.center();
                        center(ui, center_point - vec2(0., 27.), ico::CHART_BAR, 27., MUTED);
                        center(ui, center_point + vec2(0., 4.), "暂无远端统计", 17., INK);
                        center(
                            ui,
                            center_point + vec2(0., 34.),
                            if ready {
                                "点击「读取统计」获取各 CAN 接口的收发和错误计数。"
                            } else {
                                "连接节点后可读取收发和错误计数。"
                            },
                            14.,
                            MUTED,
                        );
                    }
                } else {
                    let d = s.details.get(&n.id).filter(|d| d.uid == n.uid);
                    let commit = d.and_then(|d| d.commit).map(|v| format!("{v:08X}"));
                    let crc = d.and_then(|d| d.crc).map(|v| format!("0x{v:016X}"));
                    let cert = d.map_or("", |d| d.certificate.as_str());
                    let step = (viewport.height() / 5.).clamp(37., 50.);
                    ui.spacing_mut().item_spacing.y = 0.;
                    for (i, (icon, key, value)) in [
                        (ico::FINGERPRINT, "硬件 UID", n.uid.as_str()),
                        (ico::GIT_COMMIT, "VCS 提交", commit.as_deref().unwrap_or("")),
                        (ico::BINARY, "镜像 CRC64", crc.as_deref().unwrap_or("")),
                        (ico::PULSE, "厂商状态码", ""),
                        (ico::SHIELD_CHECK, "认证证书", cert),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let (b, _) = ui
                            .allocate_exact_size(vec2(ui.available_width(), step), Sense::hover());
                        let cy = b.center().y;
                        let left = b.left() + if compact { 143. } else { 175. };
                        if i > 0 {
                            line(
                                ui,
                                b.left(),
                                b.top(),
                                b.right(),
                                b.top(),
                                Color32::from_gray(239),
                            );
                        }
                        center(ui, pos2(b.left() + 12., cy), icon, 18., MUTED);
                        text(ui, b.left() + 32., cy, key, 15., MUTED);
                        if i == 3 {
                            let code = match self.base {
                                1 => format!("0b{:08b}_{:08b}", n.vendor >> 8, n.vendor & 255),
                                2 => n.vendor.to_string(),
                                _ => format!("0x{:04X}", n.vendor),
                            };
                            mono(ui, left, cy, code, 16., INK);
                            for (j, label) in ["HEX", "BIN", "DEC"].iter().enumerate() {
                                let tab =
                                    rect(b.right() - 151. + 50. * j as f32, cy - 13., 47., 26.);
                                let h = hit(ui, tab, ("base", j));
                                if h.clicked() {
                                    self.base = j;
                                }
                                if self.base == j || h.hovered() {
                                    fill(ui, tab, 6, if self.base == j { HOVER } else { LIGHT });
                                }
                                center(
                                    ui,
                                    tab.center(),
                                    label,
                                    13.,
                                    if self.base == j { INK } else { MUTED },
                                );
                            }
                        } else if value.is_empty() {
                            text(ui, left, cy, "未提供", 15., MUTED);
                        } else {
                            let val = if i == 4 {
                                format!("{} 字节   ·   查看证书", value.replace(' ', "").len() / 2)
                            } else {
                                value.to_string()
                            };
                            let target =
                                rect(left, b.top() + 2., b.right() - left - 48., b.height() - 4.);
                            ws::text_line(
                                ui,
                                target,
                                &val,
                                if i == 4 {
                                    FontId::proportional(15.)
                                } else {
                                    FontId::monospace(17.)
                                },
                                INK,
                            );
                            let h = hit(ui, target, ("identity-value", i));
                            if h.clicked() {
                                if i == 4 {
                                    self.certificate = true;
                                } else {
                                    ui.ctx().copy_text(value.into());
                                    copied = true;
                                }
                            }
                            h.on_hover_text(if i == 4 {
                                "展开认证证书".to_string()
                            } else {
                                format!("点击复制 {value}")
                            });
                            if ws::icon_button(
                                ui,
                                rect(b.right() - 37., cy - 16., 32., 32.),
                                ("copy-detail", i),
                                ico::COPY,
                                "复制到剪贴板",
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(value.into());
                                copied = true;
                            }
                        }
                    }
                    if self.certificate {
                        Window::new("认证证书")
                            .open(&mut self.certificate)
                            .default_width(480.)
                            .show(ui.ctx(), |ui| {
                                ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                                    ui.add(
                                        Label::new(RichText::new(cert).monospace())
                                            .wrap()
                                            .selectable(true),
                                    );
                                });
                                if ui.button("复制证书").clicked() {
                                    ui.ctx().copy_text(cert.into());
                                }
                            });
                    }
                }
            });
        if copied {
            self.info("已复制到剪贴板");
        }
        line(ui, x, foot.top(), end, foot.top(), BORDER);
        let mut actions_ui = ui.new_child(UiBuilder::new().max_rect(foot).id_salt("maintenance"));
        let mut restart = false;
        let mut upgrade = false;
        actions_ui.horizontal_centered(|ui| {
            ui.label(RichText::new("设备维护").font(ws::bold(16.)).color(INK));
            if let Some(d) = s.files.delivery.as_ref() {
                ws::caption(ui, format!("#{} 供应中 · {} 次读取", d.target, d.reads));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                upgrade = action_button(
                    ui,
                    &format!("{}  更新固件", ico::CLOUD_ARROW_UP),
                    ready && s.files.delivery.is_none(),
                    false,
                )
                .on_disabled_hover_text("需要主动连接，且没有其他固件供应任务")
                .clicked();
                restart = action_button(ui, &format!("{}  重启节点", ico::POWER), ready, false)
                    .on_disabled_hover_text("需要连接在线设备并设置本地 ID")
                    .clicked();
            });
        });
        if restart {
            self.propose(
                n,
                "重启远端节点",
                "远端节点会中断当前工作，请先停止依赖该节点的操作。",
                Action::Restart,
            );
        }
        if upgrade
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("固件", &["bin", "apj", "px4", "amj", "hex"])
                .add_filter("全部文件", &["*"])
                .pick_file()
        {
            match Delivery::open(n.id, &path) {
                Ok(d) => self.propose(
                    n,
                    "请求固件升级",
                    "确认后向该节点提供只读镜像并请求升级。进度见「文件服务」。",
                    Action::Upgrade(d),
                ),
                Err(e) => self.fail(e),
            }
        }
        if let Some(a) = action {
            self.send(s, m, a);
        }
        msg
    }
}
impl ServiceUi {
    #[cfg(feature = "preview")]
    pub(super) fn set_preview(&mut self, v: usize) {
        self.tab = [Tab::Device, Tab::Params, Tab::Allocator, Tab::Files][v.min(3)];
    }
}
mod tasks;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reboot_clears_drafts_and_confirmation_even_with_reused_id() {
        let ctx = Context::default();
        let mut a = App::new(&ctx);
        a.page = 5;
        a.selected = 51;
        a.replay.paused = true;
        a.edit_param("RPM_MAX");
        a.service_ui.input = "12345".to_owned();
        a.service_ui
            .propose(&a.monitor.nodes[&51], "测试", "待执行", Action::Erase);
        let mut f =
            dronecan_gui_tool::wire::Frame::new(0x14015533, vec![1, 0, 0, 0, 0, 0, 0, 0xc1]);
        f.extended = true;
        a.deliver(a.monitor.now + 0.1, false, f).unwrap();
        let _ = ctx.run(RawInput::default(), |c| a.draw(c));
        assert!(a.service_ui.input.is_empty());
        assert!(a.service_ui.confirm.is_none());
        assert!(a.monitor.pending.is_empty());
    }
    #[test]
    fn management_tabs_work_without_a_physical_adapter() {
        let c = Context::default();
        let mut a = App::new(&c);
        a.page = 5;
        a.selected = 51;
        a.edit_param("RPM_MAX");
        assert_eq!(a.service_ui.input, "14000");
        for size in [vec2(1040., 730.), vec2(1380., 856.)] {
            for tab in [Tab::Device, Tab::Params, Tab::Allocator, Tab::Files] {
                a.service_ui.tab = tab;
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    ..Default::default()
                };
                let _ = c.run(input, |ctx| a.draw(ctx));
                assert!(a.monitor.pending.is_empty() && a.link.is_none());
            }
        }
    }
}
