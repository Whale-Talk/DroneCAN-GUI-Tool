use super::*;
use egui_plot::{HLine, Legend, Line, Plot, PlotPoint, Points, VLine};
use rhai::AST;
type Active = BTreeSet<(bool, u16)>;

struct Selector {
    key: (bool, u16),
    all: bool,
    node: u8,
    query: String,
}
impl Default for Selector {
    fn default() -> Self {
        Self {
            key: (false, 1034),
            all: false,
            node: 0,
            query: String::new(),
        }
    }
}
impl Selector {
    fn show(&mut self, ui: &mut Ui, types: &[Info], active: &Active) -> bool {
        let before = (self.key, self.node);
        ui.horizontal_wrapped(|ui| {
            let name = types
                .iter()
                .find(|d| d.id == Some(self.key.1) && d.service == self.key.0)
                .map_or("选择类型", |d| &d.name);
            ComboBox::from_id_salt("type")
                .width(318.)
                .selected_text(name)
                .truncate()
                .show_ui(ui, |ui| {
                    edit(ui, &mut self.query, 260., "按 ID 或类型名称查找");
                    let q = self.query.to_lowercase();
                    for info in types {
                        let Some(id) = info.id else { continue };
                        let k = (info.service, id);
                        if !self.all && !active.contains(&k) {
                            continue;
                        }
                        let label = format!("{} {id}   {}", if k.0 { "S" } else { "M" }, info.name);
                        if label.to_lowercase().contains(&q) {
                            ui.selectable_value(&mut self.key, k, label);
                        }
                    }
                });
            ui.checkbox(&mut self.all, "全部类型");
            ui.label("源节点");
            ui.add(DragValue::new(&mut self.node).range(0..=127));
            ui.weak("0 = 全部");
        });
        before != (self.key, self.node)
    }
    fn accepts(&self, r: &Row) -> bool {
        self.key == (r.h.dest.is_some(), r.h.kind) && (self.node == 0 || self.node == r.h.source)
    }
}

pub(super) struct Subscriber {
    sel: Selector,
    filter: Filter,
    stopped: bool,
    paused: bool,
    seeded: bool,
    total: u64,
    hits: u64,
    errors: u64,
    items: VecDeque<String>,
    frozen: Vec<String>,
    times: VecDeque<f64>,
    notice: String,
}
impl Default for Subscriber {
    fn default() -> Self {
        Self {
            sel: Selector {
                key: (false, 341),
                ..Default::default()
            },
            filter: Default::default(),
            stopped: false,
            paused: false,
            seeded: false,
            total: 0,
            hits: 0,
            errors: 0,
            items: VecDeque::new(),
            frozen: vec![],
            times: VecDeque::new(),
            notice: String::new(),
        }
    }
}
impl Subscriber {
    fn reset(&mut self) {
        self.items.clear();
        self.total = 0;
        self.hits = 0;
        self.errors = 0;
        self.times.clear();
        self.frozen.clear();
        self.paused = false;
    }
    pub(super) fn observe(&mut self, r: &Row) {
        if self.stopped || !self.sel.accepts(r) {
            return;
        }
        self.total += 1;
        let value = match dsdl::decode(r.h, &r.payload) {
            Ok(v) => yaml(&v),
            Err(e) => {
                self.errors += 1;
                format!("# {e}\npayload: '{}'\n", hex(&r.payload))
            }
        };
        let msg = format!(
            "---\n# {:.6} s   {}   #{} → {}   {}   T-ID {}\n{}",
            r.t,
            if r.tx { "TX" } else { "RX" },
            r.h.source,
            r.h.dest.map_or("广播".into(), |d| d.to_string()),
            r.h.name(),
            r.tid,
            value
        );
        if !self.filter.accepts(&msg) {
            return;
        }
        self.hits += 1;
        self.times.push_back(r.t);
        while self.times.len() > 512 || self.times.front().is_some_and(|t| r.t - t > 5.) {
            self.times.pop_front();
        }
        if self.items.len() >= 1000 {
            self.items.pop_front();
        }
        self.items.push_back(msg);
    }
    pub(super) fn draw(&mut self, ui: &mut Ui, m: &Monitor, types: &[Info], active: &Active) {
        let mut changed = self.sel.show(ui, types, active);
        ui.horizontal_wrapped(|ui| {
            changed |= self.filter.draw(ui);
            if ui
                .button(if self.stopped {
                    "开始订阅"
                } else {
                    "停止订阅"
                })
                .clicked()
            {
                self.stopped = !self.stopped;
                if !self.stopped {
                    self.reset();
                }
            }
            if ui
                .button(if self.paused {
                    "继续"
                } else {
                    "暂停显示"
                })
                .clicked()
            {
                self.paused = !self.paused;
                if self.paused {
                    self.frozen = self.items.iter().cloned().collect();
                }
            }
            if ui.button("清空").clicked() {
                self.reset();
            }
            if file_action(ui, "保存 YAML").clicked() {
                let data = if self.paused {
                    self.frozen.concat()
                } else {
                    self.items.iter().map(String::as_str).collect()
                };
                self.notice = save_text("subscriber.yaml", &data)
                    .err()
                    .unwrap_or_default();
            }
        });
        if changed || !self.seeded {
            self.reset();
            self.seeded = true;
            for r in &m.rows {
                self.observe(r);
            }
        }
        let rate = match (self.times.front(), self.times.back()) {
            (Some(a), Some(b)) if b > a && m.now - b < 3. => {
                (self.times.len() - 1) as f64 / (b - a)
            }
            _ => 0.,
        };
        ui.label(format!(
            "收到 {}    匹配 {}    解析失败 {}    {:.2} Hz    最近 1,000 条",
            self.total, self.hits, self.errors, rate
        ));
        if !self.notice.is_empty() {
            ui.colored_label(RED, &self.notice);
        }
        ui.separator();
        let list: Vec<_> = if self.paused {
            self.frozen.iter().collect()
        } else {
            self.items.iter().collect()
        };
        if list.is_empty() {
            ui.weak("暂无匹配的消息");
            return;
        }
        // 大字段数组可能很长，按块懒加载最近记录，保留完整导出。
        ScrollArea::both()
            .auto_shrink([false; 2])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for item in list.iter().rev().take(100).rev() {
                    ui.add(
                        Label::new(RichText::new(item.as_str()).monospace())
                            .extend()
                            .selectable(true),
                    );
                }
            });
    }
}

struct Trace {
    key: (bool, u16),
    node: u8,
    expr: AST,
    filter: Option<AST>,
    name: String,
    color: Color32,
    points: VecDeque<[f64; 2]>,
    error: String,
}
pub(super) struct Plotter {
    engine: Engine,
    sel: Selector,
    xy: bool,
    expression: String,
    x: String,
    filter: String,
    color: Color32,
    traces: Vec<Trace>,
    stopped: bool,
    paused: Option<Vec<Vec<[f64; 2]>>>,
    start: f64,
    notice: String,
    reference: Option<PlotPoint>,
    initialized: bool,
    range: f64,
}
pub(super) fn engine() -> Engine {
    let mut engine = Engine::new();
    engine.disable_symbol("eval");
    engine.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    engine
        .set_max_operations(20_000)
        .set_max_expr_depths(48, 24)
        .set_max_call_levels(20)
        .set_max_string_size(131072)
        .set_max_array_size(8192)
        .set_max_map_size(1024);
    engine
}
impl Default for Plotter {
    fn default() -> Self {
        Self {
            engine: engine(),
            sel: Default::default(),
            xy: false,
            expression: "msg.rpm".into(),
            x: "msg.current".into(),
            filter: String::new(),
            color: INK,
            traces: vec![],
            stopped: false,
            paused: None,
            start: 0.,
            notice: String::new(),
            reference: None,
            initialized: false,
            range: 30.,
        }
    }
}
impl Trace {
    fn push(&mut self, engine: &Engine, r: &Row, base: f64) {
        if self.key != (r.h.dest.is_some(), r.h.kind) || (self.node != 0 && self.node != r.h.source)
        {
            return;
        }
        let eval = || -> Result<Option<[f64; 2]>, String> {
            let msg = dsdl::decode(r.h, &r.payload)?;
            let mut scope = Scope::new();
            scope.push_dynamic(
                "msg",
                rhai::serde::to_dynamic(msg).map_err(|e| e.to_string())?,
            );
            scope
                .push("t", r.t - base)
                .push("src", i64::from(r.h.source))
                .push("tid", i64::from(r.tid));
            if let Some(ast) = &self.filter
                && !engine
                    .eval_ast_with_scope::<bool>(&mut scope, ast)
                    .map_err(|e| e.to_string())?
            {
                return Ok(None);
            }
            let v = engine
                .eval_ast_with_scope::<rhai::Array>(&mut scope, &self.expr)
                .map_err(|e| e.to_string())?;
            let number = |i: usize| {
                v.get(i)
                    .and_then(|a| {
                        a.as_float()
                            .ok()
                            .or_else(|| a.as_int().ok().map(|x| x as f64))
                    })
                    .filter(|n| n.is_finite())
                    .ok_or("表达式须返回有限数值")
            };
            Ok(Some([number(0)?, number(1)?]))
        };
        match eval() {
            Ok(Some(point)) => {
                if self.points.len() >= 12000 {
                    self.points.pop_front();
                }
                self.points.push_back(point);
                self.error.clear();
            }
            Ok(None) => (),
            Err(e) => self.error = e,
        }
    }
}
impl Plotter {
    fn add(&mut self, m: &Monitor) -> Result<(), String> {
        if self.traces.len() >= 16 {
            return Err("每个窗口最多 16 条曲线，可再打开一个窗口".into());
        }
        let x = if self.xy { &self.x } else { "t" };
        let expr = self
            .engine
            .compile_expression(format!("[{x}, {}]", self.expression))
            .map_err(|e| e.to_string())?;
        let filter = if self.filter.trim().is_empty() {
            None
        } else {
            Some(
                self.engine
                    .compile_expression(&self.filter)
                    .map_err(|e| e.to_string())?,
            )
        };
        let mut trace = Trace {
            key: self.sel.key,
            node: self.sel.node,
            expr,
            filter,
            name: format!(
                "{} · {} · {}",
                self.sel.key.1,
                if self.sel.node == 0 {
                    "全部".into()
                } else {
                    format!("#{}", self.sel.node)
                },
                self.expression
            ),
            color: self.color,
            points: Default::default(),
            error: String::new(),
        };
        for r in &m.rows {
            if r.t >= self.start {
                trace.push(&self.engine, r, self.start);
            }
        }
        self.traces.push(trace);
        self.paused = None;
        self.color = [
            INK,
            Color32::from_rgb(0, 114, 110),
            Color32::from_rgb(92, 73, 183),
            ORANGE,
            RED,
        ][self.traces.len() % 5];
        Ok(())
    }
    pub(super) fn observe(&mut self, r: &Row) {
        if self.stopped {
            return;
        }
        for trace in &mut self.traces {
            trace.push(&self.engine, r, self.start);
        }
    }
    fn data(&self) -> Vec<Vec<[f64; 2]>> {
        self.traces
            .iter()
            .map(|t| t.points.iter().copied().collect())
            .collect()
    }
    pub(super) fn draw(&mut self, ui: &mut Ui, m: &Monitor, types: &[Info], active: &Active) {
        if !self.initialized {
            self.initialized = true;
            if active.contains(&self.sel.key) {
                self.notice = self.add(m).err().unwrap_or_default();
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_value(&mut self.xy, false, "Y–T 时序")
                .changed()
                | ui.selectable_value(&mut self.xy, true, "X–Y 轨迹")
                    .changed()
            {
                self.traces.clear();
                self.reference = None;
                self.paused = None;
            }
            if ui
                .button(if self.stopped {
                    "开始采样"
                } else {
                    "停止采样"
                })
                .clicked()
            {
                self.stopped = !self.stopped;
            }
            if ui
                .button(if self.paused.is_some() {
                    "继续"
                } else {
                    "暂停显示"
                })
                .clicked()
            {
                self.paused = if self.paused.is_some() {
                    None
                } else {
                    Some(self.data())
                };
            }
            if ui.button("重置时间").clicked() {
                self.start = m.now;
                self.reference = None;
                self.paused = None;
                for t in &mut self.traces {
                    t.points.clear();
                }
            }
            if !self.xy {
                ui.label("时窗");
                ui.add(
                    DragValue::new(&mut self.range)
                        .range(1.0..=3600.0)
                        .suffix(" s"),
                );
            }
            if file_action(ui, "导出 CSV").clicked() {
                let mut csv = "trace,x,y\n".to_string();
                for (i, t) in self.traces.iter().enumerate() {
                    for [x, y] in &t.points {
                        csv.push_str(&format!("{i},{x},{y}\n"));
                    }
                }
                self.notice = save_text("plot.csv", &csv).err().unwrap_or_default();
            }
        });
        self.sel.show(ui, types, active);
        ui.horizontal_wrapped(|ui| {
            if self.xy {
                ui.label("X");
                edit(ui, &mut self.x, 140., "msg.current");
            }
            ui.label("Y");
            edit(ui, &mut self.expression, 154., "msg.rpm");
            edit(ui, &mut self.filter, 162., "msg.esc_index == 0");
            ui.color_edit_button_srgba(&mut self.color);
            if ui.button("添加曲线").clicked() {
                self.notice = self.add(m).err().unwrap_or_default();
            }
        });
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            for (i, t) in self.traces.iter().enumerate() {
                if ui
                    .button(RichText::new(format!("{}  ×", t.name)).color(t.color))
                    .on_hover_text("移除此曲线")
                    .clicked()
                {
                    remove = Some(i);
                }
                if !t.error.is_empty() {
                    ui.colored_label(RED, "字段错误").on_hover_text(&t.error);
                }
            }
        });
        if let Some(i) = remove {
            self.traces.remove(i);
            self.paused = None;
        }
        if !self.notice.is_empty() {
            ui.colored_label(RED, &self.notice);
        }
        let now = m.now - self.start;
        let size = (ui.available_height() - 42.).max(120.);
        let mut point = None;
        Plot::new("custom")
            .height(size)
            .legend(Legend::default())
            .show(ui, |p| {
                for (i, t) in self.traces.iter().enumerate() {
                    let points = if let Some(frozen) = &self.paused {
                        frozen[i].clone()
                    } else {
                        t.points
                            .iter()
                            .filter(|xy| self.xy || self.stopped || xy[0] >= now - self.range)
                            .copied()
                            .collect()
                    };
                    if self.xy {
                        p.points(Points::new(&t.name, points).color(t.color).radius(2_f32));
                    } else {
                        p.line(Line::new(&t.name, points).color(t.color));
                    }
                }
                if p.response().hovered() {
                    point = p.pointer_coordinate();
                }
                if p.response().clicked() {
                    self.reference = point;
                }
                if let Some(anchor) = self.reference {
                    p.vline(VLine::new("X", anchor.x).color(MUTED));
                    p.hline(HLine::new("Y", anchor.y).color(MUTED));
                }
            });
        if let (Some(p), Some(start)) = (point, self.reference) {
            ui.monospace(format!(
                "X {:.4}    Y {:.4}    ΔX {:.4}    ΔY {:.4}",
                p.x,
                p.y,
                p.x - start.x,
                p.y - start.y
            ));
        } else {
            ui.weak("单击设置参考点，双击恢复缩放。表达式可用 msg、src、tid、t。");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row() -> Row {
        let h = Header {
            kind: 1034,
            source: 51,
            priority: 20,
            dest: None,
            request: false,
        };
        let payload = dsdl::encode(h, &json!({"rpm":-1520,"current":6.5,"esc_index":2})).unwrap();
        Row {
            h,
            tid: 0,
            tx: false,
            summary: String::new(),
            payload,
            t: 0.25,
        }
    }
    #[test]
    fn plot_fields_and_filter_use_signed_values_in_xy() {
        let mut plot = Plotter {
            xy: true,
            filter: "msg.esc_index == 2 && src == 51".into(),
            expression: "msg.rpm / 2.0".into(),
            ..Default::default()
        };
        plot.add(&Monitor::default()).unwrap();
        let mut r = row();
        plot.observe(&r);
        r.h.source = 52;
        plot.observe(&r);
        assert_eq!(
            plot.traces[0].points,
            VecDeque::from([[6.5, -760.]]),
            "{}",
            plot.traces[0].error
        );
        plot.stopped = true;
        plot.observe(&row());
        assert_eq!(plot.traces[0].points.len(), 1);
    }
    #[test]
    fn subscriber_preserves_level_and_queues_on_pause() {
        let mut sub = Subscriber::default();
        sub.sel.key = (false, 1034);
        sub.paused = true;
        sub.observe(&row());
        assert!(sub.items[0].contains("rpm: -1520"));
        assert!(sub.frozen.is_empty());
        sub.stopped = true;
        sub.observe(&row());
        assert_eq!(sub.hits, 1);
    }
}
