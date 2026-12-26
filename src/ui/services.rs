//! 节点管理。浏览、编辑草稿与执行请求相互分离，危险操作在发送前明确列出目标。
use super::*;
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
    target: u8,
    target_uid: String,
    generation: u64,
    key: String,
    input: String,
    query: String,
    database: String,
    confirm: Option<Confirmation>,
    feedback: Option<(bool, String)>,
}

fn action_button(ui: &mut Ui, label: &str, enabled: bool, primary: bool) -> Response {
    let fg = if primary { WHITE } else { INK };
    let b = Button::new(RichText::new(label).size(14.).color(fg))
        .corner_radius(20)
        .min_size(vec2(82., 34.))
        .fill(if primary { INK } else { WHITE })
        .stroke(Stroke::new(1_f32, if primary { INK } else { BORDER }));
    ui.add_enabled(enabled, b)
}

fn heading(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(FontId::new(17., FontFamily::Name(STRONG.into())))
            .color(INK),
    );
}

fn explain(ui: &mut Ui, msg: impl Into<String>) {
    ui.colored_label(MUTED, msg.into());
}
fn error(ui: &mut Ui, msg: impl Into<String>) {
    ui.colored_label(RED, msg.into());
}

fn field(ui: &mut Ui, key: &str, value: impl Into<String>) {
    ui.label(RichText::new(key).color(MUTED));
    let value = value.into();
    ui.add(
        Label::new(
            RichText::new(if value.is_empty() {
                "—".into()
            } else {
                value
            })
            .monospace()
            .color(INK),
        )
        .wrap()
        .selectable(true),
    );
    ui.end_row();
}

impl App {
    pub(super) fn edit_param(&mut self, name: &str) {
        self.service_ui.tab = Tab::Params;
        self.service_ui.target = self.selected;
        self.service_ui.target_uid = self
            .monitor
            .nodes
            .get(&self.selected)
            .map(|n| n.uid.clone())
            .unwrap_or_default();
        self.service_ui.generation = self.services.generation(self.selected);
        self.service_ui.confirm = None;
        self.service_ui.feedback = None;
        self.service_ui.query.clear();
        self.service_ui.key = name.to_string();
        self.service_ui.input = self
            .monitor
            .nodes
            .get(&self.selected)
            .and_then(|n| n.params.get(name))
            .map(|p| p.value.to_string())
            .unwrap_or_default();
    }

    pub(super) fn service_page(&mut self, ui: &mut Ui, r: Rect) {
        let state = &mut self.service_ui;
        let s = &mut self.services;
        let m = &mut self.monitor;
        let tabs = [
            (Tab::Device, "节点属性"),
            (Tab::Params, "参数配置"),
            (Tab::Allocator, "动态 ID 分配"),
            (Tab::Files, "文件服务"),
        ];
        for (i, (kind, name)) in tabs.iter().enumerate() {
            let bounds = rect(r.left() + 12. + i as f32 * 124., r.top(), 124., 54.);
            let resp = hit(ui, bounds, ("service_tab", i));
            if resp.hovered() {
                fill(ui, bounds, 0, LIGHT);
            }
            if resp.clicked() {
                state.tab = *kind;
                state.feedback = None;
            }
            let active = state.tab == *kind;
            center(
                ui,
                bounds.center(),
                name,
                15.,
                if active { INK } else { MUTED },
            );
            if active {
                fill(
                    ui,
                    rect(bounds.center().x - 27., bounds.bottom() - 4., 54., 3.),
                    2,
                    INK,
                );
            }
        }
        line(
            ui,
            r.left(),
            r.top() + 54.,
            r.right(),
            r.top() + 54.,
            BORDER,
        );
        let active = m.local.is_some() && self.ready && self.link.is_some();
        let badge = match m.local {
            Some(id) if active => format!("本地节点  #{id}"),
            _ if self.link.is_some() => "匿名监听".into(),
            _ => "离线查看".into(),
        };
        right(ui, r.right() - 24., r.top() + 27., badge, 14., MUTED);
        let bounds = rect(
            r.left() + 24.,
            r.top() + 72.,
            r.width() - 48.,
            r.height() - 138.,
        );
        let mut child = ui.new_child(UiBuilder::new().id_salt("node_services").max_rect(bounds));
        child.set_clip_rect(bounds);
        child.spacing_mut().item_spacing = vec2(10., 12.);
        ScrollArea::vertical()
            .id_salt(("body", state.tab as u8))
            .auto_shrink([false; 2])
            .show(&mut child, |ui| {
                if matches!(state.tab, Tab::Device | Tab::Params) {
                    ui.horizontal_wrapped(|ui| {
                        let selected = m
                            .nodes
                            .get(&self.selected)
                            .map_or("选择在线节点".into(), |n| {
                                format!("#{}   {}", n.id, n.label())
                            });
                        ComboBox::from_id_salt("service_node")
                            .width(267.)
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for n in m.nodes.values() {
                                    ui.selectable_value(
                                        &mut self.selected,
                                        n.id,
                                        format!(
                                            "#{}   {}   ·   {}",
                                            n.id,
                                            n.label(),
                                            n.state(m.now)
                                        ),
                                    );
                                }
                            });
                        if let Some(n) = m.nodes.get(&self.selected) {
                            ui.label(format!(
                                "{}    ·    {}    ·    {}",
                                n.state(m.now),
                                n.mode_name(),
                                duration(n.uptime)
                            ));
                        }
                    });
                    let generation = s.generation(self.selected);
                    let uid = m.nodes.get(&self.selected).map_or("", |n| n.uid.as_str());
                    if state.target != self.selected
                        || generation != state.generation
                        || state.target_uid != uid
                    {
                        state.target = self.selected;
                        state.generation = generation;
                        state.target_uid = uid.to_owned();
                        state.key.clear();
                        state.input.clear();
                        state.feedback = None;
                        state.confirm = None;
                    }
                    if !m.nodes.contains_key(&state.target) {
                        explain(ui, "尚未收到节点心跳。");
                        return;
                    }
                    let ready = active
                        && !s.busy()
                        && !m.fetching()
                        && m.nodes[&state.target].online(m.now);
                    if !active {
                        explain(
                            ui,
                            "连接设备并在连接设置中应用本地节点 ID 后可发起远端操作。",
                        );
                    }
                    if state.tab == Tab::Device {
                        state.device(ui, s, m, ready)
                    } else {
                        state.parameters(ui, s, m, ready)
                    }
                } else if state.tab == Tab::Allocator {
                    state.allocator(ui, s, m, active)
                } else {
                    state.files(ui, s, active);
                }
            });
        let y = r.bottom() - 54.;
        line(ui, r.left(), y, r.right(), y, BORDER);
        let mut footer = ui.new_child(UiBuilder::new().max_rect(rect(
            r.left() + 22.,
            y + 8.,
            r.width() - 44.,
            40.,
        )));
        footer.horizontal_centered(|ui| {
            if s.busy() && action_button(ui, "取消队列", true, false).clicked() {
                s.cancel();
            }
            if s.total > 0 {
                ui.label(format!("已复读  {} / {}", s.verified, s.total));
            }
            if !s.busy()
                && let Some((bad, msg)) = &state.feedback
            {
                ui.add(
                    Label::new(RichText::new(msg).color(if *bad { RED } else { TEXT })).truncate(),
                )
                .on_hover_text(msg);
            } else if !s.status.is_empty() {
                ui.add(
                    Label::new(RichText::new(&s.status).color(if s.error { RED } else { TEXT }))
                        .truncate(),
                )
                .on_hover_text(&s.status);
            } else {
                explain(ui, "读取操作无需确认。所有写入、重启和升级请求均需确认。");
            }
        });
        state.confirmation(ui.ctx(), s, m, active);
    }
}

impl ServiceUi {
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
                ui.set_width(490.);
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

    fn device(&mut self, ui: &mut Ui, s: &mut Services, m: &mut Monitor, ready: bool) {
        let n = &m.nodes[&self.target];
        let mut read = None;
        ui.horizontal_wrapped(|ui| {
            if action_button(ui, "刷新信息", ready, false).clicked() {
                read = Some(Action::Info);
            }
            if action_button(ui, "传输统计", ready, false).clicked() {
                read = Some(Action::Stats);
            }
            if action_button(ui, "重启节点", ready, false).clicked() {
                self.propose(
                    n,
                    "重启远端节点",
                    "远端节点会中断当前工作，请先停止依赖该节点的操作。",
                    Action::Restart,
                )
            }
            if action_button(ui, "更新固件", ready && s.files.delivery.is_none(), true).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("固件", &["bin", "apj", "px4", "amj", "hex"])
                    .add_filter("全部文件", &["*"])
                    .pick_file()
            {
                match Delivery::open(n.id, &path) {
                    Ok(d) => self.propose(
                        n,
                        "请求固件升级",
                        "确认后向该节点提供只读镜像并请求升级。文件传输进度见「文件服务」。",
                        Action::Upgrade(d),
                    ),
                    Err(e) => self.fail(e),
                }
            }
        });
        ui.separator();
        let details = s.details.get(&n.id).filter(|d| d.uid == n.uid);
        let commit = details
            .and_then(|d| d.commit)
            .map(|n| format!("{n:08X}"))
            .unwrap_or_default();
        let crc = details
            .and_then(|d| d.crc)
            .map(|n| format!("0x{n:016X}"))
            .unwrap_or_default();
        let cert = details.map_or("", |d| d.certificate.as_str());
        let wide = ui.available_width() >= 910.;
        let describe = |ui: &mut Ui| {
            heading(ui, "节点身份");
            Grid::new("node_identity")
                .num_columns(2)
                .min_col_width(98.)
                .spacing(vec2(18., 12.))
                .show(ui, |ui| {
                    field(ui, "节点名称", n.label());
                    field(ui, "硬件版本", &n.hardware);
                    field(ui, "软件版本", &n.software);
                    field(ui, "VCS 提交", commit);
                    field(ui, "镜像 CRC64", crc);
                    field(ui, "硬件 UID", &n.uid);
                    field(
                        ui,
                        "厂商状态码",
                        format!(
                            "{}    0x{:04X}    0b{:08b}_{:08b}",
                            n.vendor,
                            n.vendor,
                            n.vendor >> 8,
                            n.vendor & 255
                        ),
                    );
                });
            if cert.is_empty() {
                explain(ui, "设备未提供认证证书");
            } else {
                ui.collapsing("认证证书", |ui| {
                    ui.monospace(cert);
                });
            }
        };
        let stats = |ui: &mut Ui| {
            heading(ui, "远端传输统计");
            if let Some(st) = s.stats.get(&n.id) {
                explain(ui, format!("于 {:.2} s 前收到", (m.now - st.time).max(0.)));
                Grid::new("transport_stats")
                    .num_columns(4)
                    .min_col_width(62.)
                    .striped(true)
                    .spacing(vec2(14., 12.))
                    .show(ui, |ui| {
                        for label in ["项目", "发送", "接收", "错误"] {
                            ui.strong(label);
                        }
                        ui.end_row();
                        for (i, counters) in std::iter::once(&st.total).chain(&st.buses).enumerate()
                        {
                            ui.label(if i == 0 {
                                "传输".to_string()
                            } else {
                                format!("CAN {i} 帧")
                            });
                            for value in [counters.tx, counters.rx, counters.errors] {
                                ui.monospace(value.to_string());
                            }
                            ui.end_row();
                        }
                    });
            } else {
                explain(ui, "点击「传输统计」读取总传输量和各 CAN 接口的帧统计。");
            }
            if let Some(d) = &s.files.delivery {
                ui.separator();
                explain(
                    ui,
                    format!("#{} 固件服务进行中，已读取 {} 次", d.target, d.reads),
                );
            }
        };
        if wide {
            ui.columns(2, |c| {
                describe(&mut c[0]);
                stats(&mut c[1]);
            });
        } else {
            describe(ui);
            ui.separator();
            stats(ui);
        }
        if let Some(a) = read {
            self.send(s, m, a)
        }
    }
}

impl ServiceUi {
    fn parameters(&mut self, ui: &mut Ui, s: &mut Services, m: &mut Monitor, ready: bool) {
        let mut reload = false;
        let mut reread = false;
        let n = &m.nodes[&self.target];
        if let Some((id, key, value)) = s.last_read.take()
            && id == n.id
            && key == self.key
        {
            self.input = value.to_string();
        }
        ui.horizontal_wrapped(|ui| {
            reload = action_button(
                ui,
                if m.fetching() {
                    "读取中…"
                } else {
                    "读取全部"
                },
                ready,
                true,
            )
            .clicked();
            if action_button(ui, "导出 .parm", !n.params.is_empty(), false).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("node-{}.parm", n.id))
                    .add_filter("参数文件", &["parm"])
                    .save_file()
            {
                match params::export(n)
                    .and_then(|txt| std::fs::write(&path, txt).map_err(|e| e.to_string()))
                {
                    Ok(()) => self.info(format!("已导出 {}", path.display())),
                    Err(e) => self.fail(e),
                }
            }
            if action_button(
                ui,
                "导入 .parm",
                !n.params.is_empty() && !s.busy() && !m.fetching(),
                false,
            )
            .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("参数文件", &["parm", "param", "txt"])
                    .pick_file()
            {
                let parsed = std::fs::metadata(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|meta| {
                        if meta.len() > 8 * 1024 * 1024 {
                            return Err("参数文件超过 8 MiB".into());
                        }
                        let txt = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                        params::import(n, &txt)
                    });
                match parsed {
                    Ok(plan) => {
                        let msg = format!(
                            "{} 项变更，{} 项相同，{} 项未知参数将跳过。",
                            plan.changes.len(),
                            plan.unchanged,
                            plan.ignored.len()
                        );
                        if plan.changes.is_empty() {
                            self.info(msg);
                        } else {
                            self.propose(n, "导入参数", msg, Action::Write(plan.changes));
                        }
                    }
                    Err(e) => self.fail(e),
                }
            }
            if action_button(ui, "持久化保存", ready, false).clicked() {
                self.propose(
                    n,
                    "保存全部配置",
                    "设备将把当前全部配置写入非易失性存储。",
                    Action::Save,
                )
            }
            if action_button(ui, "擦除配置", ready, false).clicked() {
                self.propose(
                    n,
                    "擦除全部配置",
                    "会清空该节点的非易失性配置，请先导出备份。设备可能需要重新启动。",
                    Action::Erase,
                )
            }
        });
        ui.separator();
        if n.params.is_empty() {
            explain(
                ui,
                if m.fetching() {
                    "正在按索引读取参数…"
                } else {
                    "暂无参数。连接后读取全部参数，或在回放中选择包含参数响应的节点。"
                },
            );
        } else {
            if !n.params.contains_key(&self.key)
                && let Some((name, p)) = n.params.first_key_value()
            {
                self.key = name.clone();
                self.input = p.value.to_string();
            }
            let height = (ui.available_height() - 52.).max(160.);
            ui.columns(2, |cols| {
                let left = &mut cols[0];
                left.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.query)
                            .hint_text("搜索参数")
                            .desired_width((ui.available_width() - 90.).max(80.)),
                    );
                    ui.label(format!("{} 项", n.params.len()));
                });
                let q = self.query.trim().to_lowercase();
                let mut filtered: Vec<_> = n
                    .params
                    .iter()
                    .filter(|(k, _)| k.to_lowercase().contains(&q))
                    .collect();
                filtered.sort_by_cached_key(|(k, _)| s.param_index(n.id, k).unwrap_or(u16::MAX));
                ScrollArea::vertical()
                    .id_salt("param_picker")
                    .max_height(height)
                    .show_rows(left, 32., filtered.len(), |ui, range| {
                        for i in range {
                            let (key, p) = filtered[i];
                            let (rr, response) = ui.allocate_exact_size(
                                vec2(ui.available_width() - 10., 32.),
                                Sense::click(),
                            );
                            if response.clicked() {
                                self.key = key.clone();
                                self.input = p.value.to_string();
                            }
                            if response.hovered() || *key == self.key {
                                fill(ui, rr, 6, if *key == self.key { HOVER } else { LIGHT });
                            }
                            let split = rr.width() * 0.65;
                            clip(
                                ui,
                                rect(rr.left() + 10., rr.top(), split - 12., rr.height()),
                                key,
                                14.,
                                INK,
                            );
                            clip(
                                ui,
                                rect(
                                    rr.left() + split,
                                    rr.top(),
                                    rr.width() - split - 8.,
                                    rr.height(),
                                ),
                                p.value.to_string(),
                                14.,
                                MUTED,
                            );
                            response.on_hover_text(format!("{key} = {}", p.value));
                        }
                    });
                let right = &mut cols[1];
                if let Some(p) = n.params.get(&self.key) {
                    heading(right, &self.key);
                    Grid::new("selected_param")
                        .num_columns(2)
                        .min_col_width(72.)
                        .spacing(vec2(10., 10.))
                        .show(right, |ui| {
                            if let Some(index) = s.param_index(n.id, &self.key) {
                                field(ui, "设备索引", index.to_string());
                            }
                            field(ui, "数据类型", p.value.kind());
                            field(ui, "设备值", p.value.to_string());
                            field(ui, "默认值", p.default.to_string());
                            if matches!(p.value, Value::Int(_) | Value::Float(_)) {
                                field(ui, "最小 / 最大", format!("{}   /   {}", p.min, p.max));
                            }
                        });
                    if matches!(p.value, Value::Bool(_)) {
                        let mut on = self.input == "true";
                        if right.checkbox(&mut on, "启用").changed() {
                            self.input = on.to_string();
                        }
                    } else if self.key == "STARTUP_TUNE" {
                        explain(
                            right,
                            "AM32 启动提示音参数，支持 RTTTL 文本和原始 hex: 字节。",
                        );
                        right.add(
                            TextEdit::multiline(&mut self.input)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        );
                    } else {
                        right.add(
                            TextEdit::singleline(&mut self.input)
                                .hint_text("输入新值")
                                .desired_width(f32::INFINITY),
                        );
                    }
                    let value = params::validate(&self.key, p, &self.input);
                    if let Err(e) = &value {
                        error(right, e);
                    }
                    right.horizontal_wrapped(|ui| {
                        reread = action_button(ui, "重新读取", ready, false).clicked();
                        if action_button(ui, "恢复默认", p.default != Value::Empty, false).clicked()
                        {
                            self.input = p.default.to_string();
                        }
                        if action_button(
                            ui,
                            "写入并复读",
                            ready && value.as_ref().is_ok_and(|v| v != &p.value),
                            true,
                        )
                        .clicked()
                            && let Ok(to) = value
                        {
                            let c = Change {
                                name: self.key.clone(),
                                from: p.value.clone(),
                                to,
                            };
                            self.propose(
                                n,
                                "写入节点参数",
                                "仅修改下列参数，不执行持久化指令。",
                                Action::Write(vec![c]),
                            );
                        }
                    });
                    explain(right, "恢复默认仅修改输入框。设备是否即时保存取决于固件。");
                }
            });
        }
        if reload {
            self.feedback = None;
            self.key.clear();
            self.input.clear();
            m.fetch_params(self.target);
        }
        if reread {
            self.send(s, m, Action::Read(self.key.clone()));
        }
    }

    fn allocator(&mut self, ui: &mut Ui, s: &mut Services, m: &Monitor, active: bool) {
        heading(ui, "集中式节点 ID 分配");
        explain(
            ui,
            "默认内存数据库。可使用原版 SQLite 分配表。启动前请确保网络上只有一台分配器。",
        );
        let running = s.allocator.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled(
                !running,
                TextEdit::singleline(&mut self.database)
                    .hint_text(":memory:")
                    .desired_width(315.),
            );
            if action_button(ui, "打开分配表", !running, false).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                self.database = path.display().to_string();
            }
            if action_button(ui, "新建分配表", !running, false).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name("allocation.sqlite")
                    .save_file()
            {
                self.database = path.display().to_string();
            }
            if action_button(ui, "使用内存", !running, false).clicked() {
                self.database.clear();
            }
            if running {
                if action_button(ui, "停止分配", true, true).clicked() {
                    s.allocator = None;
                    self.info("动态 ID 分配已停止");
                }
            } else if action_button(ui, "启动分配", active, true).clicked() {
                match Allocator::start(m, Path::new(self.database.trim())) {
                    Ok(allocator) => {
                        s.allocator = Some(allocator);
                        self.info("动态 ID 分配已启动");
                    }
                    Err(e) => self.fail(e),
                }
            }
        });
        ui.separator();
        if let Some(allocator) = &s.allocator {
            explain(ui, &allocator.status);
            Grid::new("allocation_table")
                .num_columns(3)
                .striped(true)
                .min_col_width(95.)
                .spacing(vec2(26., 10.))
                .show(ui, |ui| {
                    for name in ["节点 ID", "硬件 UID", "本地观测"] {
                        ui.strong(name);
                    }
                    ui.end_row();
                    for (id, uid) in &allocator.entries {
                        ui.monospace(format!("#{id}"));
                        ui.monospace(uid.as_ref().map_or_else(|| "未知".into(), |k| hex(k)));
                        ui.label(if m.local == Some(*id) {
                            "本机"
                        } else if m.nodes.get(id).is_some_and(|n| n.online(m.now)) {
                            "在线"
                        } else {
                            "已保留"
                        });
                        ui.end_row();
                    }
                });
        } else {
            explain(
                ui,
                if active {
                    "分配服务未启动。"
                } else {
                    "请先连接设备并设置本地节点 ID。"
                },
            );
        }
    }

    fn files(&mut self, ui: &mut Ui, s: &mut Services, active: bool) {
        heading(ui, "只读文件服务");
        explain(
            ui,
            "可按文件名或短路径访问共享文件。添加目录将允许总线节点读取其下的普通文件。",
        );
        ui.horizontal_wrapped(|ui| {
            let mut path = None;
            if action_button(ui, "添加文件", true, false).clicked() {
                path = rfd::FileDialog::new().pick_file();
            }
            if action_button(ui, "添加目录", true, false).clicked() {
                path = rfd::FileDialog::new().pick_folder();
            }
            if let Some(path) = path {
                match s.files.add(&path) {
                    Ok(()) => self.info("已添加共享路径"),
                    Err(e) => self.fail(e),
                }
            }
            if s.files.running {
                if action_button(ui, "停止共享", true, true).clicked() {
                    s.files.stop();
                    self.info("共享已关闭，升级镜像独立供应");
                }
            } else if action_button(ui, "启动共享", active && !s.files.paths.is_empty(), true)
                .clicked()
            {
                s.files.running = true;
                self.info("已开放选定的只读共享路径");
            }
            ui.label(if s.files.running {
                "共享中"
            } else {
                "未启动"
            });
        });
        if !active {
            explain(ui, "连接设备并设置本地节点 ID 后才可启动共享。");
        }
        if !s.files.paths.is_empty() {
            let mut remove = None;
            let max = (ui.available_width() - 320.).max(150.);
            Grid::new("shared_files")
                .striped(true)
                .num_columns(4)
                .min_col_width(70.)
                .spacing(vec2(18., 12.))
                .show(ui, |ui| {
                    for name in ["本机路径", "短路径", "命中次数", "操作"] {
                        ui.strong(name);
                    }
                    ui.end_row();
                    for (i, item) in s.files.paths.iter().enumerate() {
                        ui.add_sized(
                            [max, 28.],
                            Label::new(item.path.display().to_string())
                                .truncate()
                                .halign(Align::Min),
                        )
                        .on_hover_text(item.path.display().to_string());
                        ui.monospace(item.key.as_deref().unwrap_or("目录"));
                        ui.label(item.hits.to_string());
                        if ui.button("移除").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove {
                s.files.remove(i);
            }
        }
        ui.separator();
        heading(ui, "固件供应");
        if let Some(d) = &s.files.delivery {
            ui.label(format!(
                "目标节点 #{}    ·    {}    ·    {}",
                d.target, d.name, d.key
            ));
            ui.add(
                ProgressBar::new(d.furthest as f32 / d.size() as f32)
                    .fill(INK)
                    .text(format!("读取偏移 {} / {} 字节", d.furthest, d.size())),
            );
            explain(
                ui,
                format!(
                    "读取 {} 次。连续 30 秒无读取后自动关闭。最高读取偏移不代表烧录成功，请核对重启后的版本。",
                    d.reads
                ),
            );
            if action_button(ui, "结束固件供应", true, false).clicked() {
                s.end_delivery();
                self.info("已关闭固件供应。");
            }
        } else {
            explain(ui, "在「节点属性」选择更新固件，可仅向指定节点提供镜像。");
        }
    }
}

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
