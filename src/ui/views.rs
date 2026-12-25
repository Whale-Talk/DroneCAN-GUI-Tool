use super::*;
use dronecan_gui_tool::{
    model::{Node, Row},
    wire::hex,
};

fn color(n: &Node, t: f64) -> Color32 {
    if !n.online(t) {
        MUTED
    } else {
        [TEAL, ORANGE, RED, RED][n.health as usize]
    }
}
fn pill(ui: &Ui, x: f32, y: f32, n: &Node, t: f64) {
    let c = color(n, t);
    let b = if c == TEAL {
        TINT
    } else if c == ORANGE {
        Color32::from_rgb(255, 244, 221)
    } else if c == MUTED {
        BG
    } else {
        Color32::from_rgb(255, 231, 232)
    };
    fill(ui, rect(x, y - 11., 59., 22.), 11, b);
    dot(ui, pos2(x + 12., y), 3., c);
    text(ui, x + 21., y, n.state(t), 12., c);
}

fn table(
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

pub struct DisplayRow {
    t: f64,
    tx: bool,
    src: u8,
    dst: Option<u8>,
    req: bool,
    kind: u16,
    tid: u8,
    name: String,
    summary: String,
    bytes: String,
    priority: u8,
}
impl From<&Row> for DisplayRow {
    fn from(r: &Row) -> Self {
        Self {
            t: r.t,
            tx: r.tx,
            src: r.h.source,
            dst: r.h.dest,
            req: r.h.request,
            kind: r.h.kind,
            tid: r.tid,
            name: r.h.name(),
            summary: r.summary.clone(),
            bytes: hex(&r.payload),
            priority: r.h.priority,
        }
    }
}

impl App {
    pub(super) fn dashboard(&mut self, ui: &mut Ui, r: Rect) {
        let x = r.left();
        let y = r.top();
        let w = r.width();
        let h = r.height();
        let m = &self.monitor;
        let live = m.nodes.values().filter(|n| n.online(m.now)).count();
        let healthy = m
            .nodes
            .values()
            .filter(|n| n.online(m.now) && n.health == 0)
            .count();
        let stats_h = if h < 640. { 72. } else { 86. };
        let stat = rect(x, y, w, stats_h);
        card(ui, stat);
        let vals = [
            (
                ico::SHARE_NETWORK,
                "在线节点",
                live,
                BLUE,
                Color32::from_rgb(235, 241, 255),
            ),
            (ico::CHECK_CIRCLE, "健康节点", healthy, TEAL, TINT),
            (
                ico::WARNING,
                "告警节点",
                live - healthy,
                ORANGE,
                Color32::from_rgb(255, 245, 226),
            ),
            (
                ico::PULSE,
                "接收速率",
                m.rate,
                Color32::from_rgb(110, 84, 206),
                Color32::from_rgb(242, 238, 255),
            ),
        ];
        for (i, (ic, title, value, fg, bg)) in vals.into_iter().enumerate() {
            let l = x + w * i as f32 / 4.;
            let cy = stat.center().y;
            if i > 0 {
                line(ui, l, cy - 22., l, cy + 22., BORDER);
            }
            fill(ui, rect(l + 22., cy - 21., 42., 42.), 11, bg);
            center(ui, pos2(l + 43., cy), ic, 24., fg);
            text(ui, l + 79., cy - 15., title, 13., MUTED);
            strong(ui, l + 78., cy + 11., value, 25., INK);
            if i == 3 {
                let num = ui.painter().layout_no_wrap(
                    value.to_string(),
                    FontId::new(25., FontFamily::Name(STRONG.into())),
                    INK,
                );
                text(ui, l + 85. + num.size().x, cy + 15., "帧 / 秒", 12., MUTED);
            }
        }
        let top = y + stats_h + 16.;
        let mid = (h - stats_h - 32. - 196.).clamp(284., 388.);
        let side = (w * 0.29).clamp(288., 360.);
        self.nodes(ui, rect(x, top, w - side - 16., mid));
        self.detail(ui, rect(r.right() - side, top, side, mid));
        self.chart(
            ui,
            rect(x, top + mid + 16., w, r.bottom() - top - mid - 16.),
            false,
        );
    }

    fn nodes(&mut self, ui: &mut Ui, r: Rect) {
        card(ui, r);
        let (x, y, w) = (r.left(), r.top(), r.width());
        strong(ui, x + 20., y + 28., "设备列表", 16., INK);
        let m = &self.monitor;
        fill(ui, rect(x + 96., y + 17., 31., 22.), 7, BG);
        center(ui, pos2(x + 111., y + 28.), m.nodes.len(), 13., TEXT);
        search(
            ui,
            rect(r.right() - 222., y + 12., 202., 32.),
            "node_search",
            &mut self.search,
            "搜索名称或节点 ID",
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
        fill(ui, rect(x + 1., y + 56., w - 2., 35.), 0, LIGHT);
        let cols = [20., w * 0.129, w * 0.46, w * 0.63, w * 0.803];
        for (dx, title) in cols
            .iter()
            .zip(["ID", "节点名称", "健康状态", "工作模式", "运行时间"])
        {
            text(ui, x + dx, y + 73.5, title, 12.5, MUTED);
        }
        let body = rect(x + 1., y + 91., w - 2., r.height() - 97.);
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
        let rh = (body.height() / 6.).clamp(30., 48.);
        table(ui, body, "nodes", nodes.len(), rh, |ui, rr, i| {
            let n = nodes[i];
            let cy = rr.center().y;
            let res = hit(ui, rr, ("node", n.id));
            if res.clicked() {
                self.selected = n.id;
            }
            let selected = self.selected == n.id;
            if selected {
                fill(ui, rr, 0, Color32::from_rgb(233, 248, 245));
                fill(ui, rect(x + 1., rr.top(), 3., rh), 0, TEAL);
            } else if res.hovered() {
                fill(ui, rr, 0, LIGHT);
            }
            if i > 0 {
                line(
                    ui,
                    x + 15.,
                    rr.top(),
                    r.right() - 15.,
                    rr.top(),
                    Color32::from_rgb(236, 240, 245),
                );
            }
            strong(
                ui,
                x + 20.,
                cy,
                n.id,
                14.,
                if selected { TEAL } else { TEXT },
            );
            clip(
                ui,
                rect(x + cols[1], cy - 13., cols[2] - cols[1] - 9., 26.),
                n.label(),
                14.,
                if selected { TEAL } else { INK },
            );
            pill(ui, x + cols[2], cy, n, m.now);
            text(ui, x + cols[3], cy, n.mode_name(), 13., TEXT);
            text(ui, x + cols[4], cy, duration(n.uptime), 13., TEXT);
            res.on_hover_text(n.label());
        });
    }

    fn detail(&mut self, ui: &mut Ui, r: Rect) {
        card(ui, r);
        let (x, y, w) = (r.left(), r.top(), r.width());
        strong(ui, x + 20., y + 28., "节点详情", 16., INK);
        let m = &self.monitor;
        let Some(n) = m.nodes.get(&self.selected) else {
            center(ui, r.center(), "在设备列表中选择节点", 14., MUTED);
            return;
        };
        pill(ui, r.right() - 78., y + 28., n, m.now);
        line(ui, x + 1., y + 56., r.right() - 1., y + 56., BORDER);
        let compact = r.height() < 345.;
        let name_y = y + if compact { 83. } else { 96. };
        fill(ui, rect(x + 20., name_y - 20., 40., 40.), 9, TINT);
        center(ui, pos2(x + 40., name_y), ico::CPU, 24., TEAL);
        clip(
            ui,
            rect(x + 72., name_y - 24., w - 86., 26.),
            n.label(),
            16.,
            INK,
        );
        text(
            ui,
            x + 72.,
            name_y + 12.,
            format!("Node ID   {}", n.id),
            12.,
            MUTED,
        );
        let dash = |s: &String| {
            if s.is_empty() {
                "—".to_string()
            } else {
                s.clone()
            }
        };
        let items = [
            ("软件版本", dash(&n.software)),
            ("硬件版本", dash(&n.hardware)),
            ("厂商状态码", format!("0x{:04X}", n.vendor)),
            ("最近心跳", format!("{:.2} s 前", (m.now - n.last).max(0.))),
        ];
        let start = name_y + if compact { 37. } else { 47. };
        let spacing = (r.bottom() - start - if compact { 75. } else { 116. }) / 3.;
        for (i, (key, v)) in items.into_iter().enumerate() {
            let cy = start + i as f32 * spacing;
            text(ui, x + 20., cy, key, 13., MUTED);
            right(ui, r.right() - 20., cy, v, 14., INK);
        }
        if !compact {
            let cy = r.bottom() - 83.;
            text(ui, x + 20., cy, "唯一 ID", 13., MUTED);
            let uid = if n.uid.is_empty() {
                "—".into()
            } else {
                format!("{}…{}", &n.uid[..8], &n.uid[24..])
            };
            right(ui, r.right() - 48., cy, uid, 13., INK);
            if !n.uid.is_empty() {
                center(ui, pos2(r.right() - 28., cy), ico::COPY, 17., MUTED);
                if hit(ui, rect(r.right() - 45., cy - 13., 35., 26.), "copy")
                    .on_hover_text(format!("复制 {}", n.uid))
                    .clicked()
                {
                    ui.ctx().copy_text(n.uid.clone());
                }
            }
        }
        let bw = (w - 48.) * 0.5;
        let by = r.bottom() - 52.;
        if button(
            ui,
            rect(x + 19., by, bw, 34.),
            ico::SLIDERS_HORIZONTAL,
            "查看参数",
            false,
        )
        .clicked()
        {
            self.page = 3;
            self.filter.clear();
        }
        if button(
            ui,
            rect(x + 29. + bw, by, bw, 34.),
            ico::WAVEFORM,
            "查看报文",
            false,
        )
        .clicked()
        {
            self.page = 1;
            self.filter.clear();
            self.node_filter = Some(n.id);
            self.frozen = None;
        }
    }

    pub(super) fn chart(&mut self, ui: &mut Ui, r: Rect, full: bool) {
        card(ui, r);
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
        strong(
            ui,
            x + 20.,
            y + 27.,
            if full { "信号分析" } else { "实时曲线" },
            16.,
            INK,
        );
        let key = self.signal.clone();
        let short = key.split("  ").last().unwrap_or("");
        if !full {
            if !key.is_empty() {
                line(ui, x + 109., y + 19., x + 109., y + 35., BORDER);
                text(ui, x + 127., y + 27., short, 14., MUTED);
            }
            if button(
                ui,
                rect(r.right() - 123., y + 11., 105., 32.),
                ico::ARROWS_OUT_SIMPLE,
                "展开",
                false,
            )
            .clicked()
            {
                self.page = 2;
            }
        } else {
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
        let colors = [Color32::from_rgb(0, 158, 138), BLUE];
        let span = if full { 30. } else { 15. };
        let start = m.now - span;

        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        let mut legend = r.right() - if full { 24. } else { 146. };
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
            dot(ui, pos2(legend, y + 27.), 4., colors[i]);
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
                painter.add(Shape::line(points, Stroke::new(2_f32, colors[i])));
            }
        }
        if let Some(p) = ui.ctx().pointer_hover_pos().filter(|p| plot.contains(*p)) {
            let time = start + (p.x - plot.left()) as f64 / plot.width() as f64 * span;
            line(ui, p.x, plot.top(), p.x, plot.bottom(), MUTED);
            let left = (p.x + 12.).min(plot.right() - 161.);
            let tip = rect(left, plot.top() + 5., 160., 14. + keys.len() as f32 * 24.);
            fill(ui, tip, 6, NAV);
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

    pub(super) fn messages(&mut self, ui: &mut Ui, r: Rect) {
        card(ui, r);
        let (x, y, w) = (r.left(), r.top(), r.width());
        let debug = self.page == 4;
        strong(
            ui,
            x + 20.,
            y + 30.,
            if debug {
                "设备日志"
            } else {
                "传输记录"
            },
            16.,
            INK,
        );
        search(
            ui,
            rect(x + 121., y + 14., (w * 0.34).min(330.), 32.),
            "message_search",
            &mut self.filter,
            "类型、ID 或内容",
        );
        if let Some(id) = self.node_filter
            && button(
                ui,
                rect(x + w * 0.56, y + 14., 99., 32.),
                ico::X,
                &format!("节点 {id}"),
                false,
            )
            .clicked()
        {
            self.node_filter = None;
        }
        let frozen = self.frozen.is_some();
        if button(
            ui,
            rect(r.right() - 147., y + 13., 128., 34.),
            if frozen { ico::PLAY } else { ico::PAUSE },
            if frozen {
                "继续滚动"
            } else {
                "冻结列表"
            },
            false,
        )
        .clicked()
        {
            self.frozen = if frozen {
                None
            } else {
                Some(
                    self.monitor
                        .rows
                        .iter()
                        .rev()
                        .map(DisplayRow::from)
                        .collect(),
                )
            };
        }
        let cols = [18., w * 0.125, w * 0.205, w * 0.341, w * 0.561, w * 0.63];
        fill(ui, rect(x + 1., y + 60., w - 2., 36.), 0, LIGHT);
        for (dx, label) in cols.iter().zip([
            "时间 / s",
            "方向",
            "源 → 目标",
            "数据类型",
            "T-ID",
            "解码内容",
        ]) {
            text(ui, x + dx, y + 78., label, 13., MUTED);
        }
        let q = self.filter.to_lowercase();
        let matches = |src: u8, dst: Option<u8>, kind: u16, name: &str, summary: &str| {
            (!debug || (dst.is_none() && kind == 16383))
                && self
                    .node_filter
                    .is_none_or(|id| id == src || Some(id) == dst)
                && (q.is_empty()
                    || format!("{src} {kind} {name} {summary}")
                        .to_lowercase()
                        .contains(&q))
        };
        let mut filtered = vec![];
        if let Some(rows) = &self.frozen {
            for (i, row) in rows.iter().enumerate() {
                if matches(row.src, row.dst, row.kind, &row.name, &row.summary) {
                    filtered.push(i)
                }
            }
        } else {
            for (i, row) in self.monitor.rows.iter().rev().enumerate() {
                if (q.is_empty() && !debug && self.node_filter.is_none())
                    || matches(
                        row.h.source,
                        row.h.dest,
                        row.h.kind,
                        &row.h.name(),
                        &row.summary,
                    )
                {
                    filtered.push(i);
                }
            }
        }
        let body = rect(x + 1., y + 96., w - 2., r.height() - 139.);
        if filtered.is_empty() {
            center(ui, body.center(), "暂无匹配的传输", 14., MUTED);
        }
        table(ui, body, "records", filtered.len(), 36., |ui, rr, i| {
            let j = filtered[i];
            let live;
            let row = if let Some(f) = &self.frozen {
                &f[j]
            } else {
                live = DisplayRow::from(&self.monitor.rows[self.monitor.rows.len() - 1 - j]);
                &live
            };
            let cy = rr.center().y;
            let res = hit(ui, rr, ("row", i));
            if res.hovered() {
                fill(ui, rr, 0, TINT);
            } else if i % 2 == 1 {
                fill(ui, rr, 0, LIGHT);
            }
            let dir = if row.tx { "TX" } else { "RX" };
            let dest = match row.dst {
                None => "广播".into(),
                Some(n) => n.to_string(),
            };
            let suffix = if row.dst.is_none() {
                ""
            } else if row.req {
                "请求"
            } else {
                "响应"
            };
            let values = [
                format!("{:.3}", row.t),
                dir.into(),
                format!("{} → {}", row.src, dest),
                row.name.clone(),
                row.tid.to_string(),
                row.summary.clone(),
            ];
            for (j, value) in values.iter().enumerate() {
                clip(
                    ui,
                    rect(
                        x + cols[j],
                        cy - 13.,
                        cols.get(j + 1).copied().unwrap_or(w - 12.) - cols[j] - 6.,
                        26.,
                    ),
                    value,
                    13.,
                    match j {
                        1 if row.tx => BLUE,
                        1 => TEAL,
                        3 => INK,
                        _ => TEXT,
                    },
                );
            }
            if res.clicked() {
                ui.ctx().copy_text(row.bytes.clone());
            }
            res.on_hover_ui(|ui| {
                ui.label(format!(
                    "{}  {}  ·  类型 ID {}  ·  优先级 {}",
                    row.name, suffix, row.kind, row.priority
                ));
                ui.label(&row.summary);
                ui.monospace(&row.bytes);
                ui.label("单击复制载荷");
            });
        });
        line(
            ui,
            x + 1.,
            r.bottom() - 42.,
            r.right() - 1.,
            r.bottom() - 42.,
            BORDER,
        );
        text(
            ui,
            x + 18.,
            r.bottom() - 21.,
            format!(
                "{} 条记录    ·    最近 4,096 条传输    ·    悬停查看详情，单击复制载荷",
                filtered.len()
            ),
            13.,
            MUTED,
        );
    }

    pub(super) fn parameters(&mut self, ui: &mut Ui, r: Rect) {
        card(ui, r);
        let (x, y, w) = (r.left(), r.top(), r.width());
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
                    if j == 2 { TEAL } else { TEXT },
                );
            }
            let res = hit(ui, rr, ("param", i));
            if res.clicked() {
                ui.ctx().copy_text(format!("{name} = {}", p.value));
            }
            res.on_hover_text(format!("{name} = {}   ·   点击复制", p.value));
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
                "按索引读取 GetSet，仅查询，不修改设备参数。"
            },
            13.,
            MUTED,
        );
    }
}
