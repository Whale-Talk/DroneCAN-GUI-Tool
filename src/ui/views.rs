use super::*;
use dronecan_gui_tool::model::{Node, Series};

fn health(ui: &Ui, x: f32, y: f32, n: &Node, t: f64) {
    let (icon, c) = if !n.online(t) {
        (ico::WARNING_CIRCLE, RED)
    } else {
        match n.health {
            0 => (ico::CHECK_CIRCLE, TEXT),
            1 => (ico::WARNING, ORANGE),
            _ => (ico::WARNING_OCTAGON, RED),
        }
    };
    center(ui, pos2(x + 8., y), icon, 17., c);
    text(ui, x + 22., y, n.state(t), 13., c);
}

pub(super) fn table(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    count: usize,
    height: f32,
    mut row: impl FnMut(&mut Ui, Rect, usize),
) {
    let mut child = ui.new_child(UiBuilder::new().max_rect(r).id_salt(id));
    child.set_clip_rect(r);
    child.spacing_mut().item_spacing.y = 0.;
    ScrollArea::vertical().auto_shrink([false; 2]).show_rows(
        &mut child,
        height,
        count,
        |ui, range| {
            for i in range {
                let (bounds, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                row(ui, bounds, i);
            }
        },
    );
}

// 仅从当前节点挑选一个近期信号；与大图共用真实采样值。
fn overview_signal(
    series: &std::collections::BTreeMap<String, Series>,
    id: u8,
    now: f64,
) -> Option<(&str, &Series)> {
    let prefix = format!("#{id}  ");
    series
        .iter()
        .filter(|(key, s)| {
            key.starts_with(&prefix) && s.back().is_some_and(|(t, _)| now - t <= 15.)
        })
        .min_by_key(|(key, _)| !key.contains("转速"))
        .map(|(key, s)| (key.as_str(), s))
}

fn sparkline(ui: &Ui, r: Rect, series: &Series, now: f64) {
    let recent: Vec<_> = series.iter().filter(|(t, _)| now - t <= 15.).collect();
    let (min, max) = recent
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), (_, v)| {
            (min.min(*v), max.max(*v))
        });
    let points: Vec<_> = recent
        .iter()
        .map(|(t, v)| {
            let frac = if max > min {
                (*v - min) / (max - min)
            } else {
                0.5
            };
            pos2(
                r.right() - r.width() * ((now - t) / 15.) as f32,
                r.bottom() - frac * r.height(),
            )
        })
        .collect();
    if let Some(p) = points.last() {
        dot(ui, *p, 3., INK);
    }
    if points.len() > 1 {
        ui.painter()
            .add(Shape::line(points, Stroke::new(1.6_f32, INK)));
    }
}

impl App {
    pub(super) fn dashboard(&mut self, ui: &mut Ui, r: Rect) {
        let top = (r.height() * 0.51).clamp(314., 408.).round();
        let side = (r.width() * 0.309).clamp(292., 396.).round();
        let divider = r.right() - side;
        self.nodes(ui, rect(r.left(), r.top(), r.width() - side, top));
        line(ui, divider, r.top(), divider, r.top() + top, BORDER);
        self.detail(ui, rect(divider, r.top(), side, top));
        // 持续显示总线全局消息。查看指定节点时由「查看报文」进入筛选后的完整列表。
        if self.page == 0 {
            self.messages(
                ui,
                rect(r.left(), r.top() + top, r.width(), r.height() - top),
            );
        }
    }

    fn nodes(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        let m = &self.monitor;
        let online = m.nodes.values().filter(|n| n.online(m.now)).count();
        let alerts = m
            .nodes
            .values()
            .filter(|n| n.online(m.now) && n.health > 0)
            .count();
        let pad = if w < 600. { 16. } else { 24. };
        strong(ui, x + pad, y + 33., "节点列表", 17., INK);
        text(
            ui,
            x + pad + 89.,
            y + 34.,
            format!("{online} 在线"),
            13.,
            MUTED,
        );
        if alerts > 0 {
            dot(ui, pos2(x + pad + 151., y + 34.), 1.6, MUTED);
            text(
                ui,
                x + pad + 162.,
                y + 34.,
                format!("{alerts} 告警"),
                13.,
                ORANGE,
            );
        }
        let sw = (w * 0.335).clamp(190., 264.);
        search(
            ui,
            rect(r.right() - pad - sw, y + 15., sw, 36.),
            "node_search",
            &mut self.search,
            "搜索名称或 ID",
        );
        let q = self.search.trim().to_lowercase();
        let nodes: Vec<_> = m
            .nodes
            .values()
            .filter(|n| {
                n.name.to_lowercase().contains(&q)
                    || n.id.to_string().contains(q.trim_start_matches('#'))
            })
            .collect();
        let cols = [pad, w * 0.12, w * 0.46, w * 0.645, w * 0.812];
        for (dx, title) in cols
            .iter()
            .zip(["ID", "节点名称", "健康状态", "工作模式", "运行时间"])
        {
            text(ui, x + dx, y + 81., title, 13., MUTED);
        }
        line(ui, x, y + 99., r.right(), y + 99., BORDER);
        let body = rect(x, y + 100., w, r.height() - 100.);
        if nodes.is_empty() {
            center(
                ui,
                body.center(),
                if q.is_empty() {
                    "等待节点心跳 NodeStatus"
                } else {
                    "没有匹配的节点"
                },
                14.,
                MUTED,
            );
        }
        let rh = (body.height() / 6.).clamp(33., 52.);
        table(ui, body, "nodes", nodes.len(), rh, |ui, rr, i| {
            let n = nodes[i];
            let cy = rr.center().y;
            let res = hit(ui, rr, ("node", n.id));
            if res.clicked() {
                self.selected = n.id;
            }
            let selected = self.selected == n.id;
            if selected {
                fill(ui, rr, 0, Color32::from_gray(242));
                fill(ui, rect(x, rr.top(), 3., rh), 0, INK);
            } else if res.hovered() {
                fill(ui, rr, 0, LIGHT);
            }
            if i > 0 {
                line(
                    ui,
                    x,
                    rr.top(),
                    r.right(),
                    rr.top(),
                    Color32::from_gray(237),
                );
            }
            strong(ui, x + pad, cy, n.id, 14., INK);
            clip(
                ui,
                rect(x + cols[1], cy - 13., cols[2] - cols[1] - 9., 26.),
                n.label(),
                15.,
                INK,
            );
            health(ui, x + cols[2], cy, n, m.now);
            let mode_color = match n.mode {
                1 => Color32::from_rgb(0, 105, 145),
                2 | 3 => Color32::from_rgb(143, 42, 137),
                7 => RED,
                _ => TEXT,
            };
            text(ui, x + cols[3], cy, n.mode_name(), 13.5, mode_color);
            mono(ui, x + cols[4], cy, duration(n.uptime), 14., TEXT);
            res.on_hover_text(n.label());
        });
    }

    fn detail(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        let m = &self.monitor;
        let Some(n) = m.nodes.get(&self.selected) else {
            center(ui, r.center(), "在列表中选择节点", 14., MUTED);
            return;
        };
        let left = x + 22.;
        let right_edge = r.right() - 22.;
        let p = pos2(left + 21., y + 39.);
        dot(ui, p, 21., INK);
        center(ui, p, n.id, 18., WHITE);
        clip(
            ui,
            rect(left + 55., y + 13., w - 98., 28.),
            n.label(),
            17.,
            INK,
        );
        text(
            ui,
            left + 55.,
            y + 51.,
            format!("Node ID  {}", n.id),
            12.5,
            MUTED,
        );
        health(ui, left + 151., y + 51., n, m.now);
        let dash = |s: &str| {
            if s.is_empty() {
                "—".into()
            } else {
                s.to_string()
            }
        };
        let uid = if n.uid.is_empty() {
            "—".into()
        } else {
            format!("{}…{}", &n.uid[..8], &n.uid[24..])
        };
        let items = [
            (
                "软件 / 硬件",
                format!("{}   /   {}", dash(&n.software), dash(&n.hardware)),
            ),
            ("厂商状态码", format!("0x{:04X}", n.vendor)),
            ("最近心跳", format!("{:.2} s 前", (m.now - n.last).max(0.))),
            ("唯一 ID", uid),
        ];
        let interval = ((r.height() - 208.) / 4.).clamp(24., 31.);
        for (i, (key, v)) in items.into_iter().enumerate() {
            let cy = y + 88. + i as f32 * interval;
            text(ui, left, cy, key, 13., MUTED);
            let copy = i == 3 && !n.uid.is_empty();
            right(
                ui,
                right_edge - if copy { 26. } else { 0. },
                cy,
                v,
                14.,
                TEXT,
            );
            if copy {
                center(ui, pos2(right_edge - 7., cy), ico::COPY, 17., TEXT);
                if hit(ui, rect(right_edge - 21., cy - 13., 33., 26.), "copy")
                    .on_hover_text(format!("复制 {}", n.uid))
                    .clicked()
                {
                    ui.ctx().copy_text(n.uid.clone());
                }
            }
        }
        let sy = y + 88. + interval * 3. + 23.;
        line(ui, left, sy, right_edge, sy, BORDER);
        let by = r.bottom() - 55.;
        if let Some((name, samples)) = overview_signal(&m.series, n.id, m.now) {
            let sr = rect(left, sy, w - 44., by - sy - 8.);
            let key = name.split("  ").last().unwrap_or(name);
            let unit = key.split_once(" · ").map_or("", |p| p.1);
            let value = samples.back().unwrap().1;
            let value = if value.fract() == 0. {
                format!("{value:.0}")
            } else {
                format!("{value:.2}")
            };
            let series_name = key.split(" · ").next().unwrap_or(key);
            clip(
                ui,
                rect(left, sy + 4., sr.width() - 117., 29.),
                series_name,
                13.,
                MUTED,
            );
            right(
                ui,
                right_edge,
                sy + 18.,
                format!("{value} {unit}"),
                14.,
                INK,
            );
            let graph = rect(
                left + 2.,
                sy + 36.,
                sr.width() - 6.,
                (sr.height() - 47.).max(10.),
            );
            sparkline(ui, graph, samples, m.now);
            if hit(ui, sr, "sparkline")
                .on_hover_text("查看完整曲线")
                .clicked()
            {
                self.signal = name.to_string();
                self.navigate(2);
                return;
            }
        } else {
            center(
                ui,
                pos2(r.center().x, (sy + by) * 0.5),
                "暂无近期遥测",
                13.,
                MUTED,
            );
        }
        let bw = (w - 54.) * 0.5;
        let id = n.id;
        if button(
            ui,
            rect(left, by, bw, 36.),
            ico::SLIDERS_HORIZONTAL,
            "查看参数",
            false,
        )
        .clicked()
        {
            self.navigate(3);
        }
        if button(
            ui,
            rect(left + 10. + bw, by, bw, 36.),
            ico::WAVEFORM,
            "查看报文",
            false,
        )
        .clicked()
        {
            self.navigate(1);
            self.node_filter = Some(id);
        }
    }

    pub(super) fn chart(&mut self, ui: &mut Ui, r: Rect) {
        let m = &self.monitor;
        let (x, y) = (r.left(), r.top());
        let names: Vec<_> = m.series.keys().collect();
        let default_key = names
            .iter()
            .find(|s| s.contains("转速"))
            .or(names.first())
            .map(|s| s.to_string())
            .unwrap_or_default();
        if !m.series.contains_key(&self.signal) {
            self.signal = default_key;
        }
        strong(ui, x + 20., y + 27., "信号分析", 16., INK);
        if button(
            ui,
            rect(x + 450., y + 10., 117., 35.),
            ico::CHART_LINE,
            "自定义绘图",
            true,
        )
        .clicked()
        {
            self.work.open_plot();
        }
        let key = self.signal.clone();
        let short = key.split("  ").last().unwrap_or("");
        {
            let mut child =
                ui.new_child(UiBuilder::new().max_rect(rect(x + 126., y + 12., 340., 35.)));
            ComboBox::from_id_salt("signal")
                .selected_text(&self.signal)
                .width(302.)
                .height(400.)
                .show_ui(&mut child, |ui| {
                    for name in &names {
                        ui.selectable_value(&mut self.signal, (*name).clone(), *name);
                    }
                });
        }
        if names.is_empty() {
            center(
                ui,
                r.center() + vec2(0., 15.),
                "等待电调、GNSS、电池、空速或 KeyValue 数据",
                14.,
                MUTED,
            );
            return;
        }
        let mut keys = vec![&key];
        if let Some(second) = names.iter().find(|n| {
            n.as_str() != key && n.ends_with(short) && key.contains("ESC ") && n.contains("ESC ")
        }) {
            keys.push(*second);
        }
        let colors = [INK, Color32::from_gray(116)];
        let span = 30.;
        let start = m.now - span;

        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        let mut legend = r.right() - 24.;
        for (i, name) in keys.iter().enumerate().rev() {
            let samples = &m.series[*name];
            for &(_, v) in samples.iter().rev().take_while(|(t, _)| *t >= start) {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            let v = samples.back().unwrap().1;
            let label = if key.contains("ESC ") {
                format!(
                    "{}    {v:.0}",
                    name.split("  ").take(2).collect::<Vec<_>>().join("  ")
                )
            } else {
                format!("{}     {v:.2}", name.split("  ").next().unwrap())
            };
            let width = ui
                .painter()
                .layout_no_wrap(label.clone(), FontId::proportional(13.), TEXT)
                .size()
                .x;
            right(ui, legend, y + 27., label, 13., TEXT);
            legend -= width + 12.;
            if i == 0 {
                dot(ui, pos2(legend, y + 27.), 4., colors[i]);
            } else {
                line(ui, legend - 7., y + 27., legend - 1., y + 27., colors[i]);
                line(ui, legend + 2., y + 27., legend + 7., y + 27., colors[i]);
            }
            legend -= 30.;
        }
        if !lo.is_finite() {
            center(ui, r.center(), "当前时间段没有数据", 14., MUTED);
            return;
        }
        let pad = ((hi - lo) * 0.16).max(0.5);
        lo -= pad;
        hi += pad;
        let plot = rect(x + 69., y + 62., r.width() - 100., r.height() - 96.);
        let xy = |t: f64, v: f32| {
            pos2(
                plot.left() + ((t - start) / span) as f32 * plot.width(),
                plot.bottom() - (v - lo) / (hi - lo) * plot.height(),
            )
        };
        let ticks = if plot.height() < 123. { 2 } else { 4 };
        for i in 0..=ticks {
            let v = lo + (hi - lo) * i as f32 / ticks as f32;
            let py = xy(start, v).y;
            line(ui, plot.left(), py, plot.right(), py, BORDER);
            right(
                ui,
                plot.left() - 13.,
                py,
                if hi - lo < 10. {
                    format!("{v:.2}")
                } else {
                    format!("{v:.0}")
                },
                11.5,
                MUTED,
            );
        }
        for i in 0..=5 {
            let px = plot.left() + plot.width() * i as f32 / 5.;
            let secs = span * (5 - i) as f64 / 5.;
            center(
                ui,
                pos2(px, plot.bottom() + 18.),
                if i == 5 {
                    "当前".into()
                } else {
                    format!("-{secs:.0} s")
                },
                12.,
                MUTED,
            );
        }
        let painter = ui.painter().with_clip_rect(plot.expand(4.));
        for (i, name) in keys.iter().enumerate() {
            let points: Vec<_> = m.series[*name]
                .iter()
                .filter(|(t, _)| *t >= start)
                .map(|(t, v)| xy(*t, *v))
                .collect();
            if let Some(&p) = points.last() {
                dot(ui, p, 4., colors[i]);
            }
            if points.len() >= 2 {
                if i == 0 {
                    painter.add(Shape::line(points, Stroke::new(2_f32, colors[i])));
                } else {
                    painter.extend(Shape::dashed_line(
                        &points,
                        Stroke::new(2_f32, colors[i]),
                        7.,
                        4.,
                    ));
                }
            }
        }
        if let Some(p) = ui.ctx().pointer_hover_pos().filter(|p| plot.contains(*p)) {
            let time = start + (p.x - plot.left()) as f64 / plot.width() as f64 * span;
            line(ui, p.x, plot.top(), p.x, plot.bottom(), MUTED);
            let left = (p.x + 12.).min(plot.right() - 161.);
            let tip = rect(left, plot.top() + 5., 160., 14. + keys.len() as f32 * 24.);
            fill(ui, tip, 6, INK);
            for (i, name) in keys.iter().enumerate() {
                if let Some((t, v)) = m.series[*name]
                    .iter()
                    .min_by(|a, b| (a.0 - time).abs().total_cmp(&(b.0 - time).abs()))
                {
                    dot(ui, xy(*t, *v), 4., colors[i]);
                    text(
                        ui,
                        left + 10.,
                        tip.top() + 18. + i as f32 * 24.,
                        format!("{t:.2}s    {v:.2}"),
                        13.,
                        WHITE,
                    );
                }
            }
        }
    }

    pub(super) fn parameters(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        if button(
            ui,
            rect(r.right() - 268., y + 13., 125., 34.),
            ico::FADERS,
            "管理与写入",
            false,
        )
        .clicked()
        {
            self.navigate(5);
            return;
        }
        let mut editing = None;
        let m = &mut self.monitor;
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect(x + 19., y + 14., 260., 35.)));
        let title = m.nodes.get(&self.selected).map_or("选择节点".into(), |n| {
            format!("#{}  {}", n.id, n.label())
        });
        ComboBox::from_id_salt("target")
            .selected_text(title)
            .width(246.)
            .show_ui(&mut child, |ui| {
                for n in m.nodes.values() {
                    ui.selectable_value(
                        &mut self.selected,
                        n.id,
                        format!("#{}  {}", n.id, n.label()),
                    );
                }
            });
        search(
            ui,
            rect(x + 291., y + 14., 240., 32.),
            "parameters",
            &mut self.filter,
            "搜索参数名",
        );
        let ready = m.local.is_some()
            && !m.fetching()
            && !self.services.busy()
            && m.nodes.get(&self.selected).is_some_and(|n| n.online(m.now));
        if ready {
            if button(
                ui,
                rect(r.right() - 133., y + 13., 113., 34.),
                ico::ARROWS_CLOCKWISE,
                "读取参数",
                true,
            )
            .clicked()
            {
                m.fetch_params(self.selected);
            }
        } else {
            right(
                ui,
                r.right() - 21.,
                y + 30.,
                if m.fetching() {
                    "读取中…"
                } else {
                    "只读快照"
                },
                14.,
                MUTED,
            );
        }
        let cols = [20., w * 0.33, w * 0.46, w * 0.60, w * 0.74, w * 0.87];
        fill(ui, rect(x + 1., y + 62., w - 2., 38.), 0, LIGHT);
        for (dx, label) in
            cols.iter()
                .zip(["参数名", "类型", "当前值", "默认值", "最小值", "最大值"])
        {
            text(ui, x + dx, y + 81., label, 13., MUTED);
        }
        let q = self.filter.to_lowercase();
        let params: Vec<_> = m
            .nodes
            .get(&self.selected)
            .into_iter()
            .flat_map(|n| n.params.iter())
            .filter(|(k, _)| k.to_lowercase().contains(&q))
            .collect();
        let body = rect(x + 1., y + 100., w - 2., r.height() - 150.);
        if params.is_empty() {
            center(
                ui,
                body.center(),
                if ready {
                    "点击「读取参数」向在线节点发起查询"
                } else {
                    "该节点暂无匹配的参数响应"
                },
                14.,
                MUTED,
            );
        }
        table(ui, body, "param_rows", params.len(), 45., |ui, rr, i| {
            let (name, p) = params[i];
            if i % 2 == 1 {
                fill(ui, rr, 0, LIGHT);
            }
            let values = [
                name.clone(),
                p.value.kind().into(),
                p.value.to_string(),
                p.default.to_string(),
                p.min.to_string(),
                p.max.to_string(),
            ];
            for (j, v) in values.iter().enumerate() {
                clip(
                    ui,
                    rect(
                        x + cols[j],
                        rr.center().y - 14.,
                        cols.get(j + 1).copied().unwrap_or(w - 10.) - cols[j] - 10.,
                        28.,
                    ),
                    v,
                    14.,
                    if j == 2 { INK } else { TEXT },
                );
            }
            let res = hit(ui, rr, ("param", i));
            if res.double_clicked() && ready {
                editing = Some(name.clone());
            } else if res.clicked() {
                ui.ctx().copy_text(format!("{name} = {}", p.value));
            }
            res.on_hover_text(format!(
                "{name} = {}   ·   点击复制，主动模式下双击编辑",
                p.value
            ));
        });
        text(
            ui,
            x + 19.,
            r.bottom() - 27.,
            if self.link.is_none() {
                "显示回放中的 GetSet 响应，未连接设备。"
            } else if m.local.is_none() {
                "在连接设置中应用本地节点 ID 后可读取参数。"
            } else {
                "双击参数编辑，或进入「管理与写入」查看差异、复读和保存配置。"
            },
            13.,
            MUTED,
        );
        if let Some(name) = editing {
            self.navigate(5);
            self.edit_param(&name);
        }
    }
}
