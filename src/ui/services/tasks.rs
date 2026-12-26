//! 节点管理工作区。左侧选择和筛选只改变本地草稿，写请求始终经过父级确认框。
use super::*;
use dronecan_gui_tool::model::Param;
use std::collections::BTreeMap;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Different,
    Draft,
}

#[derive(Clone)]
struct Draft {
    original: Value,
    input: String,
}

#[derive(Default)]
pub(super) struct TaskState {
    filter: Filter,
    drafts: BTreeMap<String, Draft>,
    reveal: bool,
    scroll_top: bool,
    sqlite: bool,
    observed: Option<Value>,
}

impl TaskState {
    pub(super) fn dirty(&self) -> bool {
        !self.drafts.is_empty()
    }
    /// 从参数监视表跳转时，保留当前节点其余草稿，并滚动到指定参数。
    pub(super) fn reveal(&mut self) {
        self.filter = Filter::All;
        self.reveal = true;
    }

    fn remember(&mut self, key: &str, parameter: &Param, input: &str) {
        if params::validate(key, parameter, input).is_ok_and(|v| v == parameter.value) {
            self.drafts.remove(key);
        } else {
            self.drafts
                .entry(key.to_owned())
                .or_insert_with(|| Draft {
                    original: parameter.value.clone(),
                    input: String::new(),
                })
                .input = input.to_owned();
        }
    }

    fn change(&self, node: &Node, key: &str) -> Result<Change, String> {
        let parameter = node
            .params
            .get(key)
            .ok_or_else(|| format!("设备未返回 {key}"))?;
        let draft = self.drafts.get(key).ok_or("没有修改")?;
        if draft.original != parameter.value {
            return Err(format!("{key} 设备值已变化，请撤销草稿后重新编辑"));
        }
        Ok(Change {
            name: key.to_owned(),
            from: draft.original.clone(),
            to: params::validate(key, parameter, &draft.input)?,
        })
    }
}

fn pill(ui: &mut Ui, icon: &str, label: &str, enabled: bool, primary: bool) -> Response {
    let text = if icon.is_empty() {
        label.to_owned()
    } else {
        format!("{icon}  {label}")
    };
    ws::action(ui, enabled, text, primary)
}

fn rule(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    line(
        ui,
        area.left(),
        area.center().y,
        area.right(),
        area.center().y,
        BORDER,
    );
}

fn search_box(ui: &mut Ui, query: &mut String, width: f32) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(width, 38.), Sense::hover());
    fill(ui, r, 20, LIGHT);
    center(
        ui,
        r.left_center() + vec2(19., 0.),
        ico::MAGNIFYING_GLASS,
        19.,
        MUTED,
    );
    let edit = ui.place(
        r.shrink2(vec2(35., 5.)),
        TextEdit::singleline(query)
            .id_salt("service_param_search")
            .font(FontId::proportional(16.))
            .frame(false)
            .hint_text("搜索参数名"),
    );
    if edit.has_focus() {
        outline(ui, r, 20, INK);
    }
    if !query.is_empty() {
        let p = r.right_center() - vec2(18., 0.);
        center(ui, p, ico::X, 16., MUTED);
        if hit(
            ui,
            Rect::from_center_size(p, vec2(28., 28.)),
            "clear_param_search",
        )
        .on_hover_text("清空搜索")
        .clicked()
        {
            query.clear();
            return true;
        }
    }
    edit.changed()
}

fn different(p: &Param) -> bool {
    !matches!(p.default, Value::Empty) && p.value != p.default
}

fn display(v: &Value) -> String {
    match v {
        Value::Bool(true) => "启用".into(),
        Value::Bool(false) => "关闭".into(),
        Value::Text(s) if s.is_empty() => "空字符串".into(),
        other => other.to_string(),
    }
}

fn value_column(ui: &mut Ui, label: &str, value: &Value) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.;
        ws::caption(ui, label);
        let s = display(value);
        ui.add(Label::new(RichText::new(&s).monospace().size(18.).color(INK)).truncate())
            .on_hover_text(&s);
    });
}

impl ServiceUi {
    pub(super) fn choose_param(&mut self, n: &Node, key: &str) {
        self.key = key.to_owned();
        self.tasks.observed = n.params.get(key).map(|p| p.value.clone());
        self.input = self
            .tasks
            .drafts
            .get(key)
            .map(|d| d.input.clone())
            .or_else(|| n.params.get(key).map(|p| p.value.to_string()))
            .unwrap_or_default();
    }

    fn import_params(&mut self, n: &Node) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("参数文件", &["parm", "param", "txt"])
            .pick_file()
        else {
            return;
        };
        let parsed = std::fs::metadata(&path)
            .map_err(|e| e.to_string())
            .and_then(|meta| {
                if meta.len() > 8 * 1024 * 1024 {
                    return Err("参数文件超过 8 MiB".into());
                }
                let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                params::import(n, &text)
            });
        match parsed {
            Ok(plan) => {
                let summary = format!(
                    "{} 项变更，{} 项相同，跳过 {} 项未知参数。",
                    plan.changes.len(),
                    plan.unchanged,
                    plan.ignored.len()
                );
                if plan.changes.is_empty() {
                    self.info(summary)
                } else {
                    self.propose(n, "导入参数", summary, Action::Write(plan.changes))
                }
            }
            Err(e) => self.fail(e),
        }
    }

    fn export_params(&mut self, n: &Node) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("node-{}.parm", n.id))
            .add_filter("参数文件", &["parm"])
            .save_file()
        else {
            return;
        };
        match params::export(n)
            .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()))
        {
            Ok(()) => self.info(format!("已导出设备值至 {}", path.display())),
            Err(e) => self.fail(e),
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, n: &Node, ready: bool, busy: bool, fetching: bool) -> bool {
        let mut reload = false;
        let populated = !n.params.is_empty();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.spacing_mut().button_padding.x = 11.;
            let sw = (ui.available_width() - 536.).clamp(194., 462.);
            if search_box(ui, &mut self.query, sw) {
                self.tasks.scroll_top = true;
            }
            reload = pill(
                ui,
                ico::ARROWS_CLOCKWISE,
                if fetching {
                    "读取中"
                } else {
                    "读取全部"
                },
                ready,
                !populated,
            )
            .on_hover_text("从节点重新读取参数，保留本地草稿")
            .clicked();
            if pill(
                ui,
                ico::UPLOAD_SIMPLE,
                "导入",
                populated && !busy && !fetching,
                false,
            )
            .on_hover_text("导入 .parm，并在发送前核对差异")
            .clicked()
            {
                self.import_params(n);
            }
            if pill(
                ui,
                ico::DOWNLOAD_SIMPLE,
                "导出",
                populated && !fetching,
                false,
            )
            .on_hover_text("导出设备上的参数值，不包含未写入的草稿")
            .clicked()
            {
                self.export_params(n);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // 擦除动作与常用按钮隔离，仍需核对目标节点并再次确认。
                ui.menu_button(RichText::new(ico::DOTS_THREE).size(21.), |ui| {
                    if ui
                        .add_enabled(ready, Button::new(RichText::new("擦除全部配置").color(RED)))
                        .clicked()
                    {
                        ui.close();
                        self.propose(
                            n,
                            "擦除全部配置",
                            "会清空该节点的非易失性配置，请先导出备份。设备可能需要重新启动。",
                            Action::Erase,
                        );
                    }
                })
                .response
                .on_hover_text("更多设备操作");
                if pill(ui, ico::FLOPPY_DISK, "持久化保存", ready, false)
                    .on_hover_text("将当前设备值保存到非易失性存储，不会发送本地草稿")
                    .clicked()
                {
                    self.propose(
                        n,
                        "保存全部配置",
                        "设备将保存当前全部参数。尚未写入的草稿不在本次保存范围内。",
                        Action::Save,
                    );
                }
            });
        });
        reload
    }

    fn param_list(&mut self, ui: &mut Ui, n: &Node, s: &Services, height: f32) -> bool {
        let q = self.query.trim().to_lowercase();
        let count = n.params.values().filter(|p| different(p)).count();
        let drafts = self.tasks.drafts.len();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 10.;
            for (mode, label, num) in [
                (Filter::All, "全部", n.params.len()),
                (Filter::Different, "非默认", count),
                (Filter::Draft, "草稿", drafts),
            ] {
                let active = self.tasks.filter == mode;
                let btn = Button::new(
                    RichText::new(format!("{label}  {num}"))
                        .size(15.)
                        .color(if active { WHITE } else { TEXT }),
                )
                .corner_radius(20)
                .fill(if active { INK } else { LIGHT })
                .stroke(Stroke::NONE)
                .min_size(vec2(0., 34.));
                let response = ui.add(btn);
                if response.clicked() {
                    self.tasks.filter = mode;
                    self.tasks.scroll_top = true;
                }
                if mode == Filter::Different {
                    response.on_hover_text("只显示设备值与默认值不同的参数");
                }
            }
        });
        let mut rows = n
            .params
            .iter()
            .filter(|(key, p)| {
                (q.is_empty() || key.to_lowercase().contains(&q))
                    && match self.tasks.filter {
                        Filter::All => true,
                        Filter::Different => different(p),
                        Filter::Draft => self.tasks.drafts.contains_key(*key),
                    }
            })
            .collect::<Vec<_>>();
        rows.sort_by_cached_key(|(key, _)| s.param_index(n.id, key).unwrap_or(u16::MAX));
        if let Some((first, _)) = rows.first()
            && !rows.iter().any(|(key, _)| **key == self.key)
        {
            self.choose_param(n, first);
        }
        let column = [0.04, 0.55, 0.78];
        let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
        for (offset, name) in column.iter().zip(["参数名", "设备值", "默认值"]) {
            text(
                ui,
                h.left() + h.width() * offset,
                h.center().y,
                name,
                14.,
                MUTED,
            );
        }
        line(ui, h.left(), h.bottom(), h.right(), h.bottom(), BORDER);
        if rows.is_empty() {
            ui.add_space(14.);
            ws::caption(
                ui,
                match self.tasks.filter {
                    Filter::Draft if self.query.is_empty() => "暂无本地草稿",
                    Filter::Different if self.query.is_empty() => "没有与默认值不同的参数",
                    _ => "没有匹配的参数",
                },
            );
            if action_button(ui, "显示全部", true, false).clicked() {
                self.query.clear();
                self.tasks.filter = Filter::All;
                self.tasks.scroll_top = true;
            }
            return false;
        }
        const ROW_HEIGHT: f32 = 46.;
        let mut scroll = ScrollArea::vertical()
            .id_salt(("service_param_rows", n.id))
            .max_height(height)
            .auto_shrink([false, true]);
        if self.tasks.reveal {
            let selected = rows.iter().position(|(k, _)| **k == self.key).unwrap_or(0);
            scroll = scroll.vertical_scroll_offset(
                ((selected as f32 + 0.5) * ROW_HEIGHT - height * 0.5).max(0.),
            );
            self.tasks.reveal = false;
        } else if self.tasks.scroll_top {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        self.tasks.scroll_top = false;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            scroll.show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                for i in range {
                    let (key, p) = rows[i];
                    let (r, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), ROW_HEIGHT),
                        Sense::hover(),
                    );
                    let response = hit(ui, r, ("pick_param", key));
                    if response.clicked() {
                        self.choose_param(n, key);
                    }
                    let current = *key == self.key;
                    if current || response.hovered() {
                        fill(ui, r, 0, if current { HOVER } else { LIGHT });
                    }
                    if current {
                        fill(ui, rect(r.left(), r.top(), 3., r.height()), 1, INK);
                    }
                    let cy = r.center().y;
                    let draft = self.tasks.drafts.contains_key(key);
                    let x = |j: usize| r.left() + r.width() * column[j];
                    if draft {
                        center(ui, pos2(x(1) - 18., cy), ico::PENCIL_SIMPLE, 17., INK);
                    }
                    ws::text_line(
                        ui,
                        rect(
                            x(0),
                            cy - 15.,
                            x(1) - x(0) - if draft { 32. } else { 9. },
                            30.,
                        ),
                        key,
                        FontId::proportional(16.),
                        INK,
                    );
                    ws::text_line(
                        ui,
                        rect(x(1), cy - 15., x(2) - x(1) - 8., 30.),
                        display(&p.value),
                        FontId::monospace(16.),
                        TEXT,
                    );
                    ws::text_line(
                        ui,
                        rect(x(2), cy - 15., r.right() - x(2) - 9., 30.),
                        display(&p.default),
                        FontId::monospace(16.),
                        MUTED,
                    );
                    line(
                        ui,
                        r.left(),
                        r.bottom() - 1.,
                        r.right(),
                        r.bottom() - 1.,
                        BORDER,
                    );
                    response.on_hover_text(format!(
                        "{key}\n设备值   {}\n默认值   {}",
                        display(&p.value),
                        display(&p.default)
                    ));
                }
            });
        });
        true
    }

    fn editor(&mut self, ui: &mut Ui, n: &Node, p: &Param, s: &Services, ready: bool) -> bool {
        let mut reread = false;
        ws::block(ui, "node_param_editor", |ui| {
            ui.spacing_mut().item_spacing.y = 11.;
            let (header, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
            let title = rect(header.left(), header.top(), header.width() - 46., 34.);
            ws::text_line(ui, title, &self.key, ws::bold(19.), INK);
            ui.interact(title, ui.id().with("active_parameter"), Sense::hover())
                .on_hover_text(&self.key);
            let refresh = rect(header.right() - 34., header.top(), 34., 34.);
            if ready {
                reread = ws::icon_button(
                    ui,
                    refresh,
                    "read_active_parameter",
                    ico::ARROW_CLOCKWISE,
                    "重新读取当前参数",
                )
                .clicked();
            } else {
                center(ui, refresh.center(), ico::ARROW_CLOCKWISE, 20., MUTED);
                ui.interact(refresh, ui.id().with("read_blocked"), Sense::hover())
                    .on_hover_text("连接在线节点后可重新读取");
            }
            let meta = s.param_index(n.id, &self.key).map_or_else(
                || p.value.kind().to_string(),
                |i| format!("索引 {i}    ·    {}", p.value.kind()),
            );
            let range = if matches!(p.value, Value::Int(_) | Value::Float(_))
                && (p.min != Value::Empty || p.max != Value::Empty)
            {
                format!("    ·    范围 {} ～ {}", p.min, p.max)
            } else {
                String::new()
            };
            ws::caption(ui, format!("{meta}{range}"));
            rule(ui);
            ui.columns(2, |cols| {
                value_column(&mut cols[0], "设备值", &p.value);
                value_column(&mut cols[1], "默认值", &p.default);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("新值").size(16.).color(INK));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            p.default != Value::Empty,
                            Button::new(RichText::new("填入默认值").size(14.)).frame(false),
                        )
                        .on_hover_text("仅修改本地草稿")
                        .clicked()
                    {
                        self.input = p.default.to_string();
                        self.tasks.remember(&self.key, p, &self.input);
                    }
                    if ui
                        .add_enabled(
                            self.tasks.drafts.contains_key(&self.key),
                            Button::new(RichText::new("撤销").size(14.)).frame(false),
                        )
                        .on_hover_text("重置为设备值")
                        .clicked()
                    {
                        self.tasks.drafts.remove(&self.key);
                        self.input = p.value.to_string();
                    }
                });
            });
            let changed = if matches!(p.value, Value::Bool(_)) {
                let mut on = self.input == "true";
                let changed = ui.checkbox(&mut on, "启用").changed();
                if changed {
                    self.input = on.to_string();
                }
                changed
            } else {
                let edit = if self.key == "STARTUP_TUNE" {
                    TextEdit::multiline(&mut self.input)
                        .desired_rows(3)
                        .hint_text("AM32 · RTTTL 或 hex: 原始数据")
                } else {
                    TextEdit::singleline(&mut self.input).hint_text("输入新值")
                };
                ui.add(
                    edit.id_salt(("node_param_input", n.id, &self.key))
                        .font(FontId::monospace(18.))
                        .margin(Margin::symmetric(11, 8))
                        .desired_width(f32::INFINITY),
                )
                .changed()
            };
            if changed {
                self.tasks.remember(&self.key, p, &self.input);
            }
            let draft = self.tasks.drafts.contains_key(&self.key);
            let change = self.tasks.change(n, &self.key);
            match &change {
                Err(_) if draft && s.busy() => ws::caption(ui, "正在核对设备响应…"),
                Err(msg) if draft => error(ui, msg),
                Ok(c) => {
                    let diff = match (&c.from, &c.to) {
                        (Value::Int(a), Value::Int(b)) => {
                            format!("   ({:+})", *b as i128 - *a as i128)
                        }
                        (Value::Float(a), Value::Float(b)) => {
                            format!("   ({:+.4})", *b as f64 - *a as f64)
                        }
                        _ => String::new(),
                    };
                    let msg = format!("{}  →  {}{diff}", display(&c.from), display(&c.to));
                    ui.add(Label::new(RichText::new(&msg).size(15.).color(INK)).truncate())
                        .on_hover_text(msg);
                }
                _ => ws::caption(ui, "与设备值一致"),
            };
            ui.horizontal_wrapped(|ui| {
                if action_button(ui, "写入并复读", ready && change.is_ok(), true)
                    .on_disabled_hover_text("连接在线节点并输入有效的新值后可写入")
                    .clicked()
                    && let Ok(c) = change
                {
                    self.propose(
                        n,
                        "写入节点参数",
                        "只写入当前参数，不执行持久化保存。",
                        Action::Write(vec![c]),
                    );
                }
                if self.tasks.drafts.len() > 1
                    && action_button(
                        ui,
                        &format!("写入全部草稿 ({})", self.tasks.drafts.len()),
                        ready,
                        false,
                    )
                    .clicked()
                {
                    let changes = self
                        .tasks
                        .drafts
                        .keys()
                        .map(|k| self.tasks.change(n, k))
                        .collect::<Result<Vec<_>, _>>();
                    match changes {
                        Ok(changes) => self.propose(
                            n,
                            "写入全部草稿",
                            "包括当前筛选范围外的草稿，不执行持久化保存。",
                            Action::Write(changes),
                        ),
                        Err(msg) => self.fail(msg),
                    }
                }
            });
        });
        reread
    }

    pub(super) fn parameters(
        &mut self,
        ui: &mut Ui,
        s: &mut Services,
        m: &mut Monitor,
        ready: bool,
    ) {
        let n = &m.nodes[&self.target];
        // 草稿按参数名分开保存。回读完成后只消除与实际响应一致的项，保留失败项。
        if !m.fetching() && !s.busy() {
            self.tasks.drafts.retain(|k, d| {
                n.params
                    .get(k)
                    .is_none_or(|p| !params::validate(k, p, &d.input).is_ok_and(|v| v == p.value))
            });
        }
        if let Some((id, key, value)) = s.last_read.take()
            && id == n.id
            && key == self.key
            && !self.tasks.drafts.contains_key(&key)
        {
            self.input = value.to_string();
        }
        if self.tasks.reveal
            || self.tasks.observed.as_ref() != n.params.get(&self.key).map(|p| &p.value)
        {
            let name = self.key.clone();
            self.choose_param(n, &name);
        }
        let reload = self.toolbar(ui, n, ready, s.busy(), m.fetching());
        rule(ui);
        let mut reread = false;
        if n.params.is_empty() {
            ui.add_space(24.);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(ico::SLIDERS_HORIZONTAL)
                        .size(31.)
                        .color(MUTED),
                );
                heading(
                    ui,
                    if m.fetching() {
                        "正在读取参数"
                    } else {
                        "尚无参数"
                    },
                );
                ws::caption(
                    ui,
                    if ready {
                        "点击「读取全部」获取当前节点的参数"
                    } else {
                        "连接后读取参数，也可以查看日志中的参数快照"
                    },
                );
            });
        } else {
            if !n.params.contains_key(&self.key) {
                let pick = n
                    .params
                    .iter()
                    .find(|(_, p)| different(p))
                    .or_else(|| n.params.first_key_value());
                if let Some((key, _)) = pick {
                    self.choose_param(n, key);
                }
            }
            let height = (ui.available_height() - 90.).clamp(194., 520.);
            ui.columns(2, |cols| {
                if self.param_list(&mut cols[0], n, s, height)
                    && let Some(p) = n.params.get(&self.key)
                {
                    reread = self.editor(&mut cols[1], n, p, s, ready);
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
}
fn service_header(
    ui: &mut Ui,
    icon: &str,
    title: &str,
    state: &str,
    enabled: bool,
    action: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(38., 38.), Sense::hover());
        dot(ui, r.center(), 19., if enabled { INK } else { LIGHT });
        center(ui, r.center(), icon, 22., if enabled { WHITE } else { INK });
        ws::title(ui, title);
        ws::tag(ui, state, if enabled { ws::OK } else { MUTED });
        ui.with_layout(Layout::right_to_left(Align::Center), action);
    });
}

fn empty(ui: &mut Ui, icon: &str, heading: &str, caption: &str) {
    ui.add_space(8.);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 5.;
        ui.label(RichText::new(icon).size(28.).color(MUTED));
        ui.label(RichText::new(heading).font(ws::bold(16.)).color(INK));
        ws::caption(ui, caption);
    });
    ui.add_space(8.);
}

impl ServiceUi {
    fn database_options(&mut self, ui: &mut Ui, running: bool) {
        if !self.database.is_empty() && self.database.trim() != ":memory:" {
            self.tasks.sqlite = true;
        }
        ui.horizontal_wrapped(|ui| {
            ws::caption(ui, "分配表");
            if running {
                let mode = if self.tasks.sqlite {
                    self.database.as_str()
                } else {
                    "仅保存在内存"
                };
                ui.add(Label::new(RichText::new(mode).monospace().size(15.)).truncate())
                    .on_hover_text(mode);
            } else {
                if ui
                    .selectable_label(!self.tasks.sqlite, RichText::new("仅在内存").color(INK))
                    .clicked()
                {
                    self.tasks.sqlite = false;
                    self.database.clear();
                }
                if ui
                    .selectable_label(self.tasks.sqlite, RichText::new("SQLite 文件").color(INK))
                    .clicked()
                {
                    self.tasks.sqlite = true;
                }
                if self.tasks.sqlite {
                    let sw = (ui.available_width() - 200.).max(160.);
                    ui.add(
                        TextEdit::singleline(&mut self.database)
                            .hint_text("数据库路径")
                            .desired_width(sw),
                    );
                    if action_button(ui, "打开", true, false).clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        self.database = path.display().to_string();
                    }
                    if action_button(ui, "新建", true, false).clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_file_name("allocation.sqlite")
                            .save_file()
                    {
                        self.database = path.display().to_string();
                    }
                } else {
                    ws::caption(ui, "停止后不保留记录");
                }
            }
        });
    }

    pub(super) fn allocator(&mut self, ui: &mut Ui, s: &mut Services, m: &Monitor, active: bool) {
        ws::block(ui, "allocator_status", |ui| {
            let running = s.allocator.is_some();
            let state = if running {
                "运行中"
            } else if active {
                "已停止"
            } else {
                "等待连接"
            };
            service_header(ui, ico::NETWORK, "动态 ID 分配", state, running, |ui| {
                if running {
                    if pill(ui, ico::STOP, "停止分配", true, true).clicked() {
                        s.allocator = None;
                        self.info("动态 ID 分配已停止");
                    }
                } else {
                    let valid_db = !self.tasks.sqlite
                        || (!self.database.trim().is_empty() && self.database.trim() != ":memory:");
                    if pill(ui, ico::PLAY, "启动分配", active && valid_db, true)
                        .on_disabled_hover_text(if active {
                            "请先选择 SQLite 分配表"
                        } else {
                            "请先连接设备并设置本地节点 ID"
                        })
                        .clicked()
                    {
                        match Allocator::start(m, Path::new(self.database.trim())) {
                            Ok(a) => {
                                s.allocator = Some(a);
                                self.info("动态 ID 分配已启动");
                            }
                            Err(e) => self.fail(e),
                        }
                    }
                }
            });
            let running = s.allocator.is_some();
            self.database_options(ui, running);
            if let Some(a) = &s.allocator {
                ws::caption(ui, &a.status);
            } else if active {
                ws::caption(ui, "启动前请确认总线上没有其他分配器。");
            } else {
                ws::caption(
                    ui,
                    "连接设备、设置本地节点 ID 后可启动。一个网络仅运行一台分配器。",
                );
            }
        });
        ui.add_space(2.);
        // 未启动时仍可检查已有节点，避免把当前观测到的 ID 误当作已发放的 ID。
        let mut rows = Vec::new();
        if let Some(a) = &s.allocator {
            for (&id, uid) in &a.entries {
                let state = if m.local == Some(id) {
                    "本机"
                } else if m.nodes.get(&id).is_some_and(|n| n.online(m.now)) {
                    "在线"
                } else {
                    "已保留"
                };
                rows.push((
                    id,
                    uid.map_or_else(String::new, |bytes| hex(&bytes).replace(' ', "")),
                    state,
                ));
            }
        } else {
            for node in m.nodes.values().filter(|n| n.online(m.now)) {
                rows.push((node.id, node.uid.clone(), "在线"));
            }
            if let Some(local) = m.local {
                rows.push((local, String::new(), "本机"));
            }
            rows.sort_by_key(|r| r.0);
        }
        let running = s.allocator.is_some();
        ui.horizontal(|ui| {
            heading(
                ui,
                if running {
                    "分配记录"
                } else {
                    "已观测节点"
                },
            );
            ws::tag(ui, &rows.len().to_string(), INK);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ws::caption(
                    ui,
                    if running {
                        "可分配范围 1 – 125"
                    } else {
                        "仅预览，未分配 ID"
                    },
                );
            });
        });
        if rows.is_empty() {
            empty(
                ui,
                ico::BROADCAST,
                "等待节点上线",
                "收到心跳后会在这里列出节点和硬件 UID。",
            );
            return;
        }
        let labels = [
            (0.02, "节点 ID"),
            (0.16, "节点名称"),
            (0.425, "硬件 UID"),
            (0.885, "状态"),
        ];
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
        fill(ui, header, 6, ws::SUBTLE);
        for (frac, label) in labels {
            text(
                ui,
                header.left() + frac * header.width(),
                header.center().y,
                label,
                14.,
                MUTED,
            );
        }
        let mut copied = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let row_height = ((ui.available_height() - 8.) / 6.).clamp(37., 49.).floor();
            ScrollArea::vertical()
                .id_salt("dna_list")
                .max_height(ui.available_height().max(155.))
                .show_rows(ui, row_height, rows.len(), |ui, range| {
                    for i in range {
                        let (id, uid, state) = &rows[i];
                        let (r, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), row_height),
                            Sense::hover(),
                        );
                        let x = |j: usize| r.left() + r.width() * labels[j].0;
                        let cy = r.center().y;
                        strong(ui, x(0), cy, format!("#{id}"), 16., INK);
                        let name = if m.local == Some(*id) {
                            "DroneCAN GUI Tool"
                        } else {
                            m.nodes.get(id).map_or("—", Node::label)
                        };
                        ws::text_line(
                            ui,
                            rect(x(1), cy - 14., x(2) - x(1) - 13., 28.),
                            name,
                            FontId::proportional(16.),
                            TEXT,
                        );
                        if uid.is_empty() || uid.bytes().all(|c| c == b'0') {
                            text(ui, x(2), cy, "未知", 15., MUTED);
                        } else {
                            let rr = rect(x(2), cy - 18., x(3) - x(2) - 15., 36.);
                            let copy = hit(ui, rr, ("copy_uid", id))
                                .on_hover_text(format!("点击复制  {uid}"));
                            ws::text_line(
                                ui,
                                rect(rr.left(), rr.top(), rr.width() - 25., rr.height()),
                                uid,
                                FontId::monospace(16.),
                                INK,
                            );
                            let icon_x = (rr.left()
                                + ui.painter()
                                    .layout_no_wrap(uid.clone(), FontId::monospace(16.), INK)
                                    .size()
                                    .x
                                + 20.)
                                .min(rr.right() - 10.);
                            center(ui, pos2(icon_x, cy), ico::COPY, 17., MUTED);
                            if copy.clicked() {
                                ui.ctx().copy_text(uid.clone());
                                copied = Some(*id);
                            }
                        }
                        text(
                            ui,
                            x(3),
                            cy,
                            state,
                            15.,
                            if *state == "已保留" { MUTED } else { TEXT },
                        );
                        line(
                            ui,
                            r.left(),
                            r.bottom() - 1.,
                            r.right(),
                            r.bottom() - 1.,
                            BORDER,
                        );
                    }
                });
        });
        if let Some(id) = copied {
            self.info(format!("已复制节点 #{id} 的硬件 UID"));
        }
    }

    fn add_paths(&mut self, ui: &mut Ui, s: &mut Services) {
        let mut paths = Vec::new();
        if pill(
            ui,
            ico::FILE_PLUS,
            "添加文件",
            true,
            s.files.paths.is_empty(),
        )
        .clicked()
        {
            paths = rfd::FileDialog::new().pick_files().unwrap_or_default();
        }
        if pill(ui, ico::FOLDER_PLUS, "添加目录", true, false)
            .on_hover_text("共享该目录及其子目录中的普通文件")
            .clicked()
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            paths.push(dir);
        }
        if paths.is_empty() {
            return;
        }
        let mut added = 0;
        let mut errors = Vec::new();
        for path in &paths {
            match s.files.add(path) {
                Ok(()) => added += 1,
                Err(e) => errors.push(format!("{}  {e}", path.display())),
            }
        }
        if errors.is_empty() {
            self.info(format!("已添加 {added} 条共享路径"))
        } else {
            self.fail(format!(
                "已添加 {added} 条，{} 条未添加。{}",
                errors.len(),
                errors[0]
            ))
        }
    }

    fn firmware(&mut self, ui: &mut Ui, s: &mut Services) {
        if let Some(d) = &s.files.delivery {
            let mut end = false;
            ws::block(ui, "firmware_delivery", |ui| {
                service_header(
                    ui,
                    ico::HARD_DRIVE,
                    "固件供应",
                    if d.reads == 0 {
                        "等待设备读取"
                    } else {
                        "供应中"
                    },
                    true,
                    |ui| {
                        end = action_button(ui, "结束供应", true, false).clicked();
                    },
                );
                ui.horizontal(|ui| {
                    ui.strong(format!("#{}", d.target));
                    ui.add_sized(
                        [(ui.available_width() - 212.).max(120.), 25.],
                        Label::new(&d.name).truncate().halign(Align::Min),
                    )
                    .on_hover_text(&d.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.monospace(&d.key);
                        ws::caption(ui, "短路径");
                    });
                });
                ui.add(
                    ProgressBar::new(d.furthest as f32 / d.size() as f32)
                        .fill(INK)
                        .desired_height(6.),
                );
                ws::caption(
                    ui,
                    format!(
                        "读取 {} 次    ·    最高偏移 {} / {} 字节    ·    30 秒无读取自动关闭",
                        d.reads,
                        d.furthest,
                        d.size()
                    ),
                );
                ws::caption(ui, "最高读取偏移无法确认烧录结果，请核对重启后的版本。");
            });
            if end {
                s.end_delivery();
                self.info("已关闭固件供应。");
            }
        } else {
            ui.horizontal(|ui| {
                heading(ui, "固件供应");
                ws::tag(ui, "未启动", MUTED);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, "前往节点属性", true, false).clicked() {
                        self.tab = Tab::Device;
                        self.feedback = None;
                    }
                });
            });
            ws::caption(ui, "在节点属性中选择固件并确认后，仅向目标节点提供镜像。");
        }
    }

    pub(super) fn files(&mut self, ui: &mut Ui, s: &mut Services, active: bool) {
        let running = s.files.running;
        let count = s.files.paths.len();
        let hits = s.files.paths.iter().map(|p| p.hits).sum::<u64>();
        ws::block(ui, "file_server_status", |ui| {
            let state = if running {
                "共享中"
            } else if !active {
                "等待连接"
            } else if count == 0 {
                "等待添加"
            } else {
                "已停止"
            };
            service_header(
                ui,
                ico::FOLDER_OPEN,
                "只读文件服务",
                state,
                running,
                |ui| {
                    if running {
                        if pill(ui, ico::STOP, "停止共享", true, true).clicked() {
                            s.files.stop();
                            self.info("共享已关闭，升级镜像独立供应");
                        }
                    } else if pill(ui, ico::PLAY, "启动共享", active && count > 0, true)
                        .on_disabled_hover_text("请先添加路径、连接设备并设置本地节点 ID")
                        .clicked()
                    {
                        s.files.running = true;
                        self.info("已开放选定的只读共享路径");
                    }
                },
            );
            ui.horizontal(|ui| {
                ws::caption(ui, format!("{count} 条路径    ·    {hits} 次命中    ·"));
                if !active {
                    ws::caption(ui, "连接并设置本地节点 ID 后可启动共享。");
                } else {
                    ws::caption(ui, "总线节点可读取共享文件及目录下的普通文件。");
                }
            });
        });
        if s.files.delivery.is_some() {
            self.firmware(ui, s);
        }
        if s.files.paths.is_empty() {
            let inset = if ui.available_height() > 380. { 28 } else { 16 };
            Frame::new()
                .fill(ws::SUBTLE)
                .corner_radius(10)
                .inner_margin(inset)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    empty(
                        ui,
                        ico::FOLDER_PLUS,
                        "选择共享路径",
                        "可多选文件。添加目录后，目录下的普通文件也会开放读取。",
                    );
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 228.) * 0.5).max(0.));
                        self.add_paths(ui, s);
                    });
                });
        } else {
            ui.horizontal(|ui| {
                heading(ui, "共享路径");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.add_paths(ui, s);
                });
            });
            self.shared_list(ui, s);
        }
        if s.files.delivery.is_none() {
            rule(ui);
            self.firmware(ui, s);
        }
    }

    fn shared_list(&mut self, ui: &mut Ui, s: &mut Services) {
        let mut remove = None;
        let rows = &s.files.paths;
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::hover());
        fill(ui, header, 6, ws::SUBTLE);
        for (frac, label) in [
            (0.02, "文件 / 目录"),
            (0.59, "短路径"),
            (0.79, "命中次数"),
            (0.925, "操作"),
        ] {
            text(
                ui,
                header.left() + header.width() * frac,
                header.center().y,
                label,
                14.,
                MUTED,
            );
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let height = (ui.available_height() - 105.).clamp(130., 435.);
            ScrollArea::vertical()
                .id_salt("shared_file_rows")
                .max_height(height)
                .show_rows(ui, 64., rows.len(), |ui, range| {
                    for i in range {
                        let item = &rows[i];
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 64.), Sense::hover());
                        let x = |f: f32| r.left() + f * r.width();
                        let cy = r.center().y;
                        let path = item.path.display().to_string();
                        let name = item
                            .path
                            .file_name()
                            .map_or_else(|| path.clone(), |p| p.to_string_lossy().into_owned());
                        let dir = item.key.is_none();
                        center(
                            ui,
                            pos2(x(0.02) + 9., cy),
                            if dir { ico::FOLDER } else { ico::FILE },
                            21.,
                            INK,
                        );
                        let left = x(0.02) + 30.;
                        let width = x(0.59) - left - 14.;
                        ws::text_line(
                            ui,
                            rect(left, cy - 25., width, 25.),
                            name,
                            ws::bold(16.),
                            INK,
                        );
                        ws::text_line(
                            ui,
                            rect(left, cy, width, 23.),
                            &path,
                            FontId::proportional(14.),
                            MUTED,
                        );
                        if hit(ui, rect(left, cy - 25., width, 47.), ("copy_path", i))
                            .on_hover_text(format!("点击复制  {path}"))
                            .clicked()
                        {
                            ui.ctx().copy_text(path);
                            self.info("已复制本机路径");
                        }
                        if let Some(key) = &item.key {
                            mono(ui, x(0.59), cy, key, 16., INK);
                            if ws::icon_button(
                                ui,
                                rect(x(0.59) + 72., cy - 16., 32., 32.),
                                ("copy_key", i),
                                ico::COPY,
                                "复制短路径",
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(key.clone());
                                self.info("已复制短路径");
                            }
                        } else {
                            text(ui, x(0.59), cy, "按相对路径", 14., MUTED);
                        }
                        mono(ui, x(0.79), cy, item.hits, 16., TEXT);
                        if ws::icon_button(
                            ui,
                            rect(x(0.925), cy - 16., 32., 32.),
                            ("remove_shared", i),
                            ico::TRASH,
                            "移出共享，不删除本机文件",
                        )
                        .clicked()
                        {
                            remove = Some(i);
                        }
                        line(
                            ui,
                            r.left(),
                            r.bottom() - 1.,
                            r.right(),
                            r.bottom() - 1.,
                            BORDER,
                        );
                    }
                });
        });
        if let Some(i) = remove {
            s.files.remove(i);
            self.info("已移出共享路径");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_are_scoped_to_device_identity_and_session() {
        let mut view = ServiceUi::default();
        let uid = "12345678901234567890123456789012";
        let other = "98765432101234567890123456789012";
        let p = Param {
            value: Value::Int(3),
            default: Value::Empty,
            min: Value::Int(1),
            max: Value::Int(10),
        };
        view.select_target(51, uid, 1);
        view.tasks.remember("A", &p, "8");
        view.select_target(52, other, 1);
        assert!(!view.tasks.dirty());
        view.select_target(51, uid, 1);
        assert_eq!(view.tasks.drafts["A"].input, "8");
        view.select_target(52, other, 1);
        view.select_target(51, uid, 2);
        assert!(!view.tasks.dirty());
        view.tasks.remember("A", &p, "9");
        view.select_target(51, other, 2);
        assert!(!view.tasks.dirty());
    }

    #[test]
    fn changes_remain_local_and_survive_row_selection() {
        let mut n = Node::default();
        let mut ui = ServiceUi::default();
        let p = Param {
            value: Value::Int(2),
            default: Value::Int(1),
            min: Value::Int(0),
            max: Value::Int(10),
        };
        assert!(different(&p));
        n.params.insert("A".into(), p.clone());
        n.params.insert("B".into(), p.clone());
        ui.tasks.remember("A", &p, "8");
        ui.tasks.remember("B", &p, "9");
        ui.choose_param(&n, "B");
        assert_eq!(ui.input, "9");
        ui.tasks.filter = Filter::Draft;
        ui.tasks.reveal();
        ui.choose_param(&n, "A");
        assert_eq!(ui.input, "8");
        assert_eq!(ui.tasks.change(&n, "A").unwrap().to, Value::Int(8));
        assert_eq!(n.params["A"].value, Value::Int(2));
        assert!(ui.confirm.is_none());
        ui.tasks.remember("A", &p, "2");
        assert!(!ui.tasks.drafts.contains_key("A"));
        assert_eq!(ui.tasks.drafts.len(), 1);
    }

    #[test]
    fn invalid_or_stale_drafts_cannot_be_applied() {
        let mut n = Node::default();
        let p = Param {
            value: Value::Float(1.25),
            default: Value::Empty,
            min: Value::Float(0.),
            max: Value::Float(10.),
        };
        assert!(!different(&p));
        n.params.insert("GAIN".into(), p.clone());
        let mut tasks = TaskState::default();
        tasks.remember("GAIN", &p, "14");
        assert!(tasks.change(&n, "GAIN").is_err());
        tasks.remember("GAIN", &p, "2.25");
        assert!(tasks.change(&n, "GAIN").is_ok());
        n.params.get_mut("GAIN").unwrap().value = Value::Float(3.);
        assert!(tasks.change(&n, "GAIN").is_err());
    }
}
