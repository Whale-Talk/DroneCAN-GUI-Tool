//! 报文颜色只由线上字段决定，冻结、排序、跨页和换背景都不会改变分类。
//! 颜色之外还保留文字、方向箭头与告警标识，便于在不同显示器上辨认。
use super::*;
use dronecan_gui_tool::{
    model::Row,
    wire::{Header, hex},
};
use views::table;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Plain,
    Gray,
    Mint,
    Sky,
    Purple,
    Pink,
    Gold,
    Red,
    Cyan,
    Lime,
}
use Tone::*;

#[derive(Clone, Copy)]
struct Palette {
    light: bool,
}

impl Palette {
    fn bg(self) -> Color32 {
        if self.light {
            WHITE
        } else {
            Color32::from_gray(10)
        }
    }
    fn rule(self) -> Color32 {
        if self.light {
            BORDER
        } else {
            Color32::from_gray(46)
        }
    }
    fn hover(self) -> Color32 {
        if self.light {
            LIGHT
        } else {
            Color32::from_gray(34)
        }
    }
    fn ink(self, t: Tone) -> Color32 {
        let (light, dark) = match t {
            Plain => (0x141414, 0xf4f4f4),
            Gray => (0x616161, 0xa3a3a3),
            Mint => (0x006d50, 0x53e2af),
            Sky => (0x095caf, 0x75baff),
            Purple => (0x6630bf, 0xc3a0ff),
            Pink => (0xa9176a, 0xff93cd),
            Gold => (0x8d4a00, 0xffc05a),
            Red => (0xb50b32, 0xff707b),
            Cyan => (0x00677d, 0x56daec),
            Lime => (0x446404, 0xbddc74),
        };
        let rgb = if self.light { light } else { dark };
        Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }
    fn wash(self, t: Tone) -> Color32 {
        let c = self.ink(t);
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), if self.light { 21 } else { 29 })
    }
}

fn node_tone(id: u8) -> Tone {
    // 乘法散列打散相邻 ID，避免同一组设备的相近编号挤在一起。
    const COLORS: [Tone; 6] = [Sky, Mint, Purple, Cyan, Pink, Lime];
    COLORS[id.wrapping_mul(108) as usize * COLORS.len() / 256]
}

/// 原始帧和已解码传输的方向、节点和类型共享同一组颜色。
pub(super) fn raw_cell(h: Header, tx: bool, tid: u8, column: usize) -> Color32 {
    let p = Palette { light: true };
    p.ink(match column {
        0 if tx => Pink,
        0 => Mint,
        4 | 5 => [Sky, Cyan, Purple, Mint, Lime, Pink][(h.kind as usize + tid as usize) % 6],
        6 => node_tone(h.source),
        7 => h.dest.map_or(Gray, node_tone),
        8 => kind_tone(h),
        _ => Plain,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Level {
    Debug,
    Info,
    Warn,
    Error,
}
impl Level {
    fn label(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
    fn tone(self) -> Tone {
        match self {
            Self::Debug => Gray,
            Self::Info => Mint,
            Self::Warn => Gold,
            Self::Error => Red,
        }
    }
}

// 对于 LogMessage，首字节的高三位是等级，低五位是来源长度。
// 不解析已经格式化的摘要，设备自己的文字不会误触发高亮。
fn log_fields(row: &Row) -> Option<(Level, &[u8], &[u8])> {
    if row.h.dest.is_some() || row.h.kind != 16383 {
        return None;
    }
    let (&flags, body) = row.payload.split_first()?;
    let level =
        *[Level::Debug, Level::Info, Level::Warn, Level::Error].get((flags >> 5) as usize)?;
    let (source, message) = body.split_at_checked((flags & 31) as usize)?;
    Some((level, source, message))
}

fn alert(row: &Row) -> Option<Tone> {
    if let Some((level, ..)) = log_fields(row) {
        return matches!(level, Level::Warn | Level::Error).then_some(level.tone());
    }
    if row.h.kind == 341 && row.h.dest.is_none() && row.payload.len() == 7 {
        let flags = row.payload[4];
        if flags >> 6 >= 2 || flags >> 3 & 7 == 7 {
            return Some(Red);
        }
        if flags >> 6 == 1 {
            return Some(Gold);
        }
    }
    None
}

fn kind_tone(h: Header) -> Tone {
    if h.dest.is_some() {
        return if h.request { Pink } else { Lime };
    }
    match h.kind {
        341 => Sky,
        1030 | 1031 | 1034 | 1036 => Mint,
        1060..=1063 => Purple,
        1020..=1029 => Cyan,
        1090..=1092 => Pink,
        16370 => Lime,
        16383 => Plain,
        _ => [Cyan, Sky, Pink, Lime, Mint, Purple][h.kind as usize % 6],
    }
}

fn matches(row: &Row, debug: bool, tab: usize, node: Option<u8>, q: &str) -> bool {
    let h = row.h;
    if node.is_some_and(|id| id != h.source && Some(id) != h.dest) {
        return false;
    }
    let show = if debug {
        h.dest.is_none()
            && h.kind == 16383
            && (tab == 0 || log_fields(row).is_some_and(|(l, ..)| l as usize + 1 == tab))
    } else {
        match tab {
            1 => h.dest.is_none(),
            2 => h.request,
            3 => h.dest.is_some() && !h.request,
            4 => alert(row).is_some(),
            _ => true,
        }
    };
    show && (q.is_empty()
        || h.name().to_lowercase().contains(q)
        || row.summary.to_lowercase().contains(q)
        || h.kind.to_string().contains(q)
        || h.source.to_string() == q.trim_start_matches('#')
        || h.dest
            .is_some_and(|id| id.to_string() == q.trim_start_matches('#'))
        || q == if row.tx { "tx" } else { "rx" })
}

fn cell(ui: &Ui, r: Rect, value: impl ToString, c: Color32, size: f32) {
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(
        value.to_string().replace(['\r', '\n', '\t'], " "),
        FontId::monospace(size),
        c,
    );
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(r.width());
    let g = ui.painter().layout_job(job);
    let origin = r.left_center() - vec2(0., g.size().y / 2.);
    ui.painter().with_clip_rect(r).galley(origin, g, c);
}

fn tag(ui: &Ui, x: f32, y: f32, text: &str, p: Palette, t: Tone, w: f32) {
    fill(ui, rect(x, y - 10., w, 20.), 5, p.wash(t));
    ui.painter().text(
        pos2(x + w * 0.5, y),
        Align2::CENTER_CENTER,
        text,
        FontId::monospace(13.),
        p.ink(t),
    );
}

fn tool(ui: &Ui, r: Rect, icon: &str, label: &str, p: Palette) -> bool {
    let res = hit(ui, r, ("tool", label)).on_hover_text(label);
    if res.hovered() {
        fill(ui, r, 18, p.hover());
    }
    center(ui, r.center(), icon, 19., p.ink(Plain));
    res.clicked()
}

struct Layout {
    columns: Vec<(f32, &'static str)>,
    debug: bool,
    narrow: bool,
}

impl Layout {
    fn new(w: f32, debug: bool) -> Self {
        let narrow = w < 990.;
        let pad = if narrow { 16. } else { 24. };
        let columns = if debug {
            vec![
                (pad, "时间 / s"),
                (w * 0.15, "级别"),
                (w * 0.275, "节点"),
                (w * 0.385, "来源"),
                (w * 0.565, "正文"),
            ]
        } else if narrow {
            vec![
                (pad, "时间 / s"),
                (92., "方向"),
                (148., "源 → 目标"),
                (247., "数据类型"),
                (440., "T-ID"),
                (486., "解码内容"),
            ]
        } else {
            vec![
                (pad, "时间 / s"),
                (w * 0.116, "方向"),
                (w * 0.19, "源 → 目标"),
                (w * 0.325, "数据类型"),
                (w * 0.533, "T-ID"),
                (w * 0.598, "解码内容"),
            ]
        };
        Self {
            columns,
            debug,
            narrow,
        }
    }
    fn row(&self, ui: &Ui, rr: Rect, row: &Row, p: Palette, hovered: bool) {
        let x = rr.left();
        let y = rr.center().y;
        let col = |i: usize| x + self.columns[i].0;
        let range = |i: usize| {
            let end = self.columns.get(i + 1).map_or(rr.right() - x - 8., |c| c.0);
            rect(col(i), y - 13., x + end - col(i) - 6., 26.)
        };
        let h = row.h;
        let size = if self.narrow { 13. } else { 14. };
        if hovered {
            fill(ui, rr, 0, p.hover());
        }
        if let Some(t) = alert(row) {
            fill(ui, rr, 0, p.wash(t));
            fill(
                ui,
                rect(x, rr.top() + 3., 3., rr.height() - 6.),
                0,
                p.ink(t),
            );
        }
        cell(ui, range(0), format!("{:.3}", row.t), p.ink(Gray), size);
        let source = format!("#{}", h.source);
        if self.debug {
            let Some((level, from, msg)) = log_fields(row) else {
                tag(ui, col(1), y, "?", p, Gray, 57.);
                cell(ui, range(4), &row.summary, p.ink(Gray), size);
                return;
            };
            tag(ui, col(1), y, level.label(), p, level.tone(), 58.);
            cell(ui, range(2), source, p.ink(node_tone(h.source)), size);
            cell(
                ui,
                range(3),
                String::from_utf8_lossy(from),
                p.ink(Cyan),
                size,
            );
            cell(
                ui,
                range(4),
                String::from_utf8_lossy(msg),
                p.ink(level.tone()),
                size,
            );
            return;
        }
        let (arrow, dir, tone) = if row.tx {
            (ico::ARROW_UP_RIGHT, "TX", Pink)
        } else {
            (ico::ARROW_DOWN_LEFT, "RX", Mint)
        };
        center(ui, pos2(col(1) + 6., y), arrow, 15., p.ink(tone));
        mono(ui, col(1) + 18., y, dir, size, p.ink(tone));
        cell(ui, range(2), source, p.ink(node_tone(h.source)), size);
        let offset = if self.narrow { 39. } else { 47. };
        center(
            ui,
            pos2(col(2) + offset, y),
            ico::ARROW_RIGHT,
            14.,
            p.ink(Gray),
        );
        if let Some(dst) = h.dest {
            mono(
                ui,
                col(2) + offset + 15.,
                y,
                format!("#{dst}"),
                size,
                p.ink(node_tone(dst)),
            );
        } else {
            text(ui, col(2) + offset + 15., y, "广播", 12., p.ink(Gray));
        }
        let severity = log_fields(row).map(|(l, ..)| l.tone());
        let t = severity.unwrap_or_else(|| kind_tone(h));
        let name = if h.dest.is_some() {
            format!("{} {}", if h.request { "请求" } else { "响应" }, h.name())
        } else {
            h.name()
        };
        cell(ui, range(3), name, p.ink(t), size);
        cell(ui, range(4), row.tid, p.ink(Gray), size);
        let summary_tone = alert(row).or(severity).unwrap_or(Plain);
        if self.narrow {
            cell(
                ui,
                range(5),
                row.summary.replace("  ·  ", " · "),
                p.ink(summary_tone),
                size,
            );
        } else {
            cell(ui, range(5), &row.summary, p.ink(summary_tone), size);
        }
    }
}

impl App {
    fn freeze(&mut self) {
        self.frozen = if self.frozen.is_some() {
            None
        } else {
            let source = if self.page == 4 {
                &self.logs
            } else {
                &self.monitor.rows
            };
            Some(source.iter().rev().cloned().collect())
        };
    }

    pub(super) fn messages(&mut self, ui: &mut Ui, mut r: Rect) {
        let compact = self.page == 0;
        let debug = self.page == 4;
        let x = r.left();
        let w = r.width();
        let tabs = if debug {
            ["全部", "调试", "信息", "警告", "错误"]
        } else {
            ["全部", "广播", "请求", "响应", "告警"]
        };
        let frozen = self.frozen.is_some();
        if !compact {
            let y = r.top() + 32.;
            let sw = (w * 0.40).min(440.);
            search(
                ui,
                rect(x + 22., y - 18., sw, 36.),
                "message_search",
                &mut self.filter,
                if debug {
                    "搜索来源、节点或正文"
                } else {
                    "搜索节点、类型或解码内容"
                },
            );
            if let Some(id) = self.node_filter
                && button(
                    ui,
                    rect(x + sw + 32., y - 17., 112., 34.),
                    ico::X,
                    &format!("节点 {id}"),
                    false,
                )
                .clicked()
            {
                self.node_filter = None;
            }
            if !debug
                && button(
                    ui,
                    rect(r.right() - 277., y - 18., 116., 36.),
                    ico::BINARY,
                    "原始帧",
                    false,
                )
                .clicked()
            {
                self.work.open_bus();
            }
            if debug {
                if button(
                    ui,
                    rect(r.right() - 386., y - 18., 90., 36.),
                    ico::TRASH,
                    "清空",
                    false,
                )
                .clicked()
                {
                    self.logs.clear();
                    self.frozen = None;
                }
                if button(
                    ui,
                    rect(r.right() - 286., y - 18., 126., 36.),
                    if self.log_stopped {
                        ico::PLAY
                    } else {
                        ico::STOP
                    },
                    if self.log_stopped {
                        "开始捕获"
                    } else {
                        "停止捕获"
                    },
                    false,
                )
                .clicked()
                {
                    self.log_stopped = !self.log_stopped;
                }
            }
            if button(
                ui,
                rect(r.right() - 150., y - 18., 128., 36.),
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
                self.freeze();
            }
            r.min.y += 64.;
        }
        let p = Palette {
            light: self.light_messages,
        };
        let y = r.top();
        fill(ui, r, 0, p.bg());
        if p.light {
            line(ui, x, y, r.right(), y, BORDER);
        }
        let cy = y + 25.;
        let pad = if w < 990. { 16. } else { 24. };
        let title = if compact {
            "实时消息"
        } else if debug {
            "设备日志"
        } else {
            "传输记录"
        };
        center(ui, pos2(x + pad + 9., cy), ico::TERMINAL, 21., p.ink(Plain));
        strong(ui, x + pad + 30., cy, title, 16., p.ink(Plain));
        let tw = if w < 990. { 55. } else { 68. };
        let start = x + pad + 126.;
        for (i, label) in tabs.iter().enumerate() {
            let tab = rect(start + tw * i as f32, y, tw, 50.);
            let res = hit(ui, tab, ("message_tab", i));
            if res.clicked() {
                self.message_tab = i;
            }
            if res.hovered() {
                fill(ui, tab, 0, p.hover());
            }
            let active = i == self.message_tab;
            center(
                ui,
                tab.center(),
                label,
                14.,
                p.ink(if active { Plain } else { Gray }),
            );
            if active {
                fill(
                    ui,
                    rect(tab.center().x - 15., y + 46., 30., 3.),
                    2,
                    p.ink(Plain),
                );
            }
        }

        let right_edge = r.right() - pad;
        let light = self.light_messages;
        let mut cursor = right_edge;
        if compact {
            if tool(
                ui,
                rect(cursor - 31., cy - 16., 32., 32.),
                ico::ARROWS_OUT_SIMPLE,
                "展开总线报文",
                p,
            ) {
                self.page = 1;
                self.filter.clear();
            }
            cursor -= 43.;
            if tool(
                ui,
                rect(cursor - 31., cy - 16., 32., 32.),
                if frozen { ico::PLAY } else { ico::PAUSE },
                if frozen {
                    "继续滚动"
                } else {
                    "冻结消息列表"
                },
                p,
            ) {
                self.freeze();
            }
            cursor -= 39.;
        }
        if tool(
            ui,
            rect(cursor - 31., cy - 16., 32., 32.),
            if light { ico::MOON } else { ico::SUN },
            if light {
                "深色消息区"
            } else {
                "浅色消息区"
            },
            p,
        ) {
            self.light_messages = !light;
        }
        let q = self.filter.trim().to_lowercase();
        let accepts = |row: &&Row| matches(row, debug, self.message_tab, self.node_filter, &q);
        let rows: Vec<&Row> = if let Some(f) = &self.frozen {
            f.iter().filter(accepts).collect()
        } else if debug {
            self.logs.iter().rev().filter(accepts).collect()
        } else {
            self.monitor.rows.iter().rev().filter(accepts).collect()
        };
        let count = if self.frozen.is_some() {
            format!("已冻结  ·  {} 条", rows.len())
        } else {
            format!("{} 条", rows.len())
        };
        right(ui, cursor - 47., cy, count, 13., p.ink(Gray));
        let layout = Layout::new(w, debug);
        line(ui, x, y + 50., r.right(), y + 50., p.rule());
        for (dx, title) in &layout.columns {
            text(ui, x + dx, y + 69., title, 12.5, p.ink(Gray));
        }
        line(ui, x, y + 87., r.right(), y + 87., p.rule());
        let footer = if compact { 0. } else { 39. };
        let body = rect(x, y + 88., w, r.height() - 88. - footer);
        if rows.is_empty() {
            center(ui, body.center(), "暂无匹配的消息", 14., p.ink(Gray));
        }
        let row_h = if compact {
            body.height() / (body.height() / 34.).round().max(1.)
        } else {
            35.
        };
        let id = format!(
            "messages-{}-{}-{:?}-{}",
            self.page,
            self.message_tab,
            self.node_filter,
            !q.is_empty()
        );
        // 实时列表从顶部插入，松开时同一行可能已经被新消息替换。
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            self.pressed_payload = None;
        }
        table(ui, body, &id, rows.len(), row_h, |ui, rr, i| {
            let row = rows[i];
            let res = hit(ui, rr, ("msg", i));
            layout.row(ui, rr, row, p, res.hovered());
            if pressed && res.is_pointer_button_down_on() {
                self.pressed_payload = Some(row.payload.clone());
            }
            if res.clicked() {
                let bytes = self.pressed_payload.take();
                ui.ctx()
                    .copy_text(hex(bytes.as_deref().unwrap_or(&row.payload)));
            }
            res.on_hover_ui(|ui| {
                ui.set_max_width(540.);
                ui.label(format!(
                    "{}   ·   类型 ID {}   ·   优先级 {}   ·   T-ID {}",
                    row.h.name(),
                    row.h.kind,
                    row.h.priority,
                    row.tid
                ));
                ui.label(&row.summary);
                let n = row.payload.len().min(256);
                ui.monospace(hex(&row.payload[..n]));
                ui.label(if row.payload.len() > n {
                    "仅预览前 256 字节，单击复制全部载荷"
                } else {
                    "单击复制载荷"
                });
            });
        });
        if !compact {
            line(ui, x, body.bottom(), r.right(), body.bottom(), p.rule());
            text(
                ui,
                x + pad,
                r.bottom() - 20.,
                if debug {
                    "独立保留最近 4,096 条日志    ·    只停止日志捕获不影响其他窗口"
                } else {
                    "最近 4,096 条传输    ·    悬停查看详情，单击复制载荷"
                },
                12.5,
                p.ink(Gray),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_use_wire_fields_instead_of_message_text() {
        let mut row = Row {
            t: 0.,
            tx: false,
            h: Header::from_id(0x143fff33),
            tid: 0,
            summary: "WARN text containing ERROR".into(),
            payload: vec![0x23, 65, 66, 67, 68],
        };
        assert_eq!(
            log_fields(&row),
            Some((Level::Info, &b"ABC"[..], &b"D"[..]))
        );
        assert_eq!(alert(&row), None);
        assert!(matches(&row, true, 2, None, ""));
        assert!(!matches(&row, true, 4, None, ""));
        row.payload[0] = 0x63;
        assert_eq!(alert(&row), Some(Red));
        assert!(matches(&row, false, 4, None, ""));
        row.payload[0] = 0x5f;
        assert_eq!(log_fields(&row), None);
        assert_eq!(alert(&row), None);
        row.h = Header::service(51, 127, 11, true, 30);
        assert!(matches(&row, false, 2, Some(127), "#51"));
        assert!(!matches(&row, false, 3, None, ""));
        row.h.request = false;
        assert!(matches(&row, false, 3, Some(51), "#127"));
        assert!(!matches(&row, false, 3, Some(42), ""));
    }

    #[test]
    fn demo_exposes_all_severities_and_node_alerts() {
        let app = App::new(&Context::default());
        let rows = &app.monitor.rows;
        for tab in 1..=4 {
            assert!(rows.iter().any(|row| matches(row, true, tab, None, "")));
        }
        assert!(
            rows.iter()
                .any(|row| matches(row, false, 4, Some(83), "nodestatus"))
        );
        assert!(
            !rows
                .iter()
                .any(|row| matches(row, false, 4, Some(51), "nodestatus"))
        );
    }

    #[test]
    fn text_contrast_on_both_message_backgrounds() {
        fn luminance(c: Color32) -> f32 {
            let linear = |x: u8| {
                let v = x as f32 / 255.;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
        }
        for light in [true, false] {
            let p = Palette { light };
            for tone in [Plain, Gray, Mint, Sky, Purple, Pink, Gold, Red, Cyan, Lime] {
                let fg = luminance(p.ink(tone));
                for bg in [p.bg(), p.hover()] {
                    let bg = luminance(bg);
                    let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                    assert!(ratio >= 4.5, "{light} {tone:?} {ratio}");
                }
            }
        }
    }
}
