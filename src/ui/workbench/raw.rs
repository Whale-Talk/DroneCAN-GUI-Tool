use super::*;
use dronecan_gui_tool::wire::{Assembler, Frame as CanFrame};
use egui_plot::{Line, Plot};
use std::collections::HashSet;

#[derive(Clone)]
struct Sample {
    seq: u64,
    t: f64,
    tx: bool,
    frame: CanFrame,
}
impl Sample {
    fn fields(&self) -> [String; 9] {
        let f = &self.frame;
        let h = Header::from_id(f.id);
        let ascii = f
            .data
            .iter()
            .map(|b| {
                if b.is_ascii_graphic() || *b == 32 {
                    *b as char
                } else {
                    '.'
                }
            })
            .collect();
        [
            if self.tx { "TX".into() } else { "RX".into() },
            format!("{:.6}", self.t),
            format!(
                "{} {}",
                if f.fd { "FD" } else { "CAN" },
                if f.extended { "EXT" } else { "STD" }
            ),
            if f.extended {
                format!("{:08X}", f.id)
            } else {
                format!("{:03X}", f.id)
            },
            hex(&f.data),
            ascii,
            if f.extended {
                h.source.to_string()
            } else {
                "—".into()
            },
            if f.extended {
                h.dest.map_or("广播".into(), |v| v.to_string())
            } else {
                "—".into()
            },
            if f.extended {
                h.name()
            } else {
                "标准帧".into()
            },
        ]
    }
}

#[derive(Default)]
pub(super) struct Bus {
    seeded: bool,
    stopped: bool,
    paused: Option<VecDeque<Sample>>,
    frames: VecDeque<Sample>,
    bookmarks: HashSet<u64>,
    next: u64,
    rx: u64,
    tx: u64,
    rate: VecDeque<[f64; 2]>,
    next_tick: f64,
    filter: Filter,
    mark_only: bool,
    dir: usize,
    first: Option<(u64, f64)>,
    last: Option<(u64, f64)>,
    detail: String,
    ty: String,
    notice: String,
}
impl Bus {
    fn append(&mut self, t: u64, tx: bool, f: &CanFrame) {
        if self.stopped {
            return;
        }
        if self.frames.len() >= 60000
            && let Some(old) = self.frames.pop_front()
        {
            self.bookmarks.remove(&old.seq);
        }
        self.next += 1;
        if tx {
            self.tx += 1
        } else {
            self.rx += 1
        }
        self.frames.push_back(Sample {
            seq: self.next,
            t: t as f64 * 1e-6,
            tx,
            frame: f.clone(),
        });
    }
    pub(super) fn feed(&mut self, m: &Monitor) {
        if self.seeded
            && let Some((t, f)) = m.history.back()
        {
            self.append(*t, *m.history_tx.back().unwrap_or(&false), f);
        }
    }
    pub(super) fn tick(&mut self, m: &Monitor) {
        if self.stopped || self.next_tick > m.now {
            return;
        }
        self.next_tick = m.now + 0.25;
        let count = self
            .frames
            .iter()
            .rev()
            .take_while(|f| f.t > m.now - 1.)
            .count();
        self.rate.push_back([m.now, count as f64]);
        while self.rate.len() > 480 {
            self.rate.pop_front();
        }
    }
    fn inspect(frames: &VecDeque<Sample>, index: usize) -> (String, String) {
        let s = &frames[index];
        let f = &s.frame;
        let summary = format!(
            "CAN ID {:X}   ·   {} B   ·   {}\n",
            f.id,
            f.data.len(),
            hex(&f.data)
        );
        if !f.extended || f.data.is_empty() {
            return (String::new(), summary);
        }
        let h = Header::from_id(f.id);
        let key = dsdl::info(h).map_or(h.name(), |i| i.name);
        let Some(start) = (0..=index).rev().find(|&i| {
            let other = &frames[i];
            s.tx == other.tx
                && other.frame.id == f.id
                && other.frame.fd == f.fd
                && other.frame.data.last().is_some_and(|b| b & 128 != 0)
        }) else {
            return (key, format!("{summary}找不到起始帧"));
        };
        let mut rx = Assembler::default();
        for other in frames
            .iter()
            .skip(start)
            .filter(|v| v.tx == s.tx && v.frame.id == f.id && v.frame.fd == f.fd)
        {
            match rx.feed(other.t, &other.frame) {
                Ok(Some(tr)) => {
                    let txt = if other.seq < s.seq {
                        "所选帧不属于完整传输".into()
                    } else {
                        dsdl::decode(h, &tr.payload)
                            .map(|v| yaml(&v))
                            .unwrap_or_else(|e| format!("{e}\n{}", hex(&tr.payload)))
                    };
                    return (
                        key.clone(),
                        format!(
                            "{summary}{key}   T-ID {}   优先级 {}\n{txt}",
                            tr.tid, h.priority
                        ),
                    );
                }
                Err(e) => return (key, format!("{summary}{e}")),
                _ => (),
            }
        }
        (key, format!("{summary}传输尚未完整"))
    }
    pub(super) fn draw(&mut self, ui: &mut Ui, m: &Monitor, defs: &mut Definitions) {
        if !self.seeded {
            for ((t, f), tx) in m.history.iter().zip(&m.history_tx) {
                self.append(*t, *tx, f);
            }
            // 打开窗口时回填最近两分钟的滑动帧率，不把历史数据全算在打开的那一秒。
            let mut t = self.frames.front().map_or(m.now, |s| s.t).max(m.now - 120.);
            let (mut lo, mut hi) = (0, 0);
            while t < m.now {
                while self.frames.get(hi).is_some_and(|f| f.t <= t) {
                    hi += 1;
                }
                while lo < hi && self.frames[lo].t <= t - 1. {
                    lo += 1;
                }
                self.rate.push_back([t, (hi - lo) as f64]);
                t += 0.25;
            }
            self.seeded = true;
            self.tick(m);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if self.stopped {
                    "恢复捕获"
                } else {
                    "停止捕获"
                })
                .clicked()
            {
                self.stopped = !self.stopped;
            }
            if ui
                .button(if self.paused.is_some() {
                    "继续显示"
                } else {
                    "暂停显示"
                })
                .clicked()
            {
                self.paused = if self.paused.is_some() {
                    None
                } else {
                    Some(self.frames.clone())
                }
            }
            if ui.button("清空").clicked() {
                *self = Self {
                    seeded: true,
                    ..Default::default()
                };
            }
            self.filter.draw(ui);
            ComboBox::from_id_salt("direction")
                .selected_text(["全部方向", "RX", "TX"][self.dir])
                .width(85.)
                .show_ui(ui, |ui| {
                    for (i, d) in ["全部方向", "RX", "TX"].into_iter().enumerate() {
                        ui.selectable_value(&mut self.dir, i, d);
                    }
                });
            ui.toggle_value(&mut self.mark_only, "只看标记");
        });
        let frames = self.paused.as_ref().unwrap_or(&self.frames);
        let visible = frames
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, s)| {
                if (self.dir == 1 && s.tx)
                    || (self.dir == 2 && !s.tx)
                    || (self.mark_only && !self.bookmarks.contains(&s.seq))
                {
                    return None;
                }
                if !self.filter.text.is_empty() && !self.filter.accepts(&s.fields().join(" ")) {
                    return None;
                }
                Some(i)
            })
            .collect::<Vec<_>>();
        ui.horizontal_wrapped(|ui| {
            ui.monospace(format!(
                "RX {}   TX {}   {} 帧/秒   显示 {}",
                self.rx,
                self.tx,
                self.rate.back().map_or(0., |p| p[1]),
                visible.len()
            ));
            if file_action(ui, "导出 CSV").clicked() {
                let mut csv =
                    String::from("\u{feff}方向,时间,帧类型,CAN ID,Hex,ASCII,源,目标,类型\n");
                for &idx in visible.iter().rev() {
                    let fields = frames[idx].fields().map(|s| {
                        let safe = if s.starts_with(['=', '+', '-', '@']) {
                            format!("'{s}")
                        } else {
                            s
                        };
                        format!("\"{}\"", safe.replace('"', "\"\""))
                    });
                    csv.push_str(&fields.join(","));
                    csv.push('\n');
                }
                self.notice = save_text("frames.csv", &csv).err().unwrap_or_default();
            }
            if ui
                .add_enabled(!self.ty.is_empty(), Button::new("查看 DSDL"))
                .clicked()
            {
                defs.name = self.ty.clone();
                defs.filter.clear();
                defs.open = true;
            }
            if ui.button("复制解析").clicked() {
                ui.ctx().copy_text(self.detail.clone());
            }
        });
        if !self.notice.is_empty() {
            ui.colored_label(RED, &self.notice);
        }
        let max_data = visible
            .iter()
            .map(|&i| frames[i].frame.data.len())
            .max()
            .unwrap_or(8)
            .max(8) as f32;
        let hexw = max_data * 23. + 15.;
        let ascii = max_data * 8. + 17.;
        let cols = [
            9.,
            68.,
            158.,
            239.,
            336.,
            336. + hexw,
            336. + hexw + ascii,
            388. + hexw + ascii,
            448. + hexw + ascii,
        ];
        let height = (ui.available_height() - 206.).max(90.);
        let width = ui.available_width();
        let mut pick = None;
        ScrollArea::horizontal()
            .max_height(height + 42.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                let inner = width.max(cols[8] + 195.);
                let (head, _) = ui.allocate_exact_size(vec2(inner, 30.), Sense::hover());
                fill(ui, head, 0, LIGHT);
                for (dx, title) in cols.iter().zip([
                    "方向",
                    "时间 / s",
                    "帧",
                    "CAN ID",
                    "Hex",
                    "ASCII",
                    "源",
                    "目标",
                    "数据类型",
                ]) {
                    text(ui, head.left() + dx, head.center().y, title, 12., MUTED);
                }
                ScrollArea::vertical()
                    .id_salt("raw-scroll")
                    .max_height(height)
                    .auto_shrink([false; 2])
                    .show_rows(ui, 25., visible.len(), |ui, range| {
                        for j in range {
                            let index = visible[j];
                            let s = &frames[index];
                            let (r, _) = ui.allocate_exact_size(vec2(inner, 25.), Sense::hover());
                            let res = hit(ui, r, ("raw", s.seq));
                            let marked = self.bookmarks.contains(&s.seq);
                            if self.last.is_some_and(|p| p.0 == s.seq) {
                                fill(ui, r, 0, HOVER);
                            } else if res.hovered() {
                                fill(ui, r, 0, LIGHT);
                            }
                            let fields = s.fields();
                            let id = Header::from_id(s.frame.id);
                            let bright = if s.frame.extended {
                                255 - (31 - id.priority) * 3
                            } else {
                                255
                            };
                            fill(
                                ui,
                                rect(r.left() + cols[3] - 4., r.top() + 1., 91., 23.),
                                3,
                                Color32::from_rgb(255, bright, 255),
                            );
                            for (i, v) in fields.iter().enumerate() {
                                let c = if s.frame.extended || i == 0 {
                                    crate::ui::messages::raw_cell(
                                        id,
                                        s.tx,
                                        s.frame.data.last().copied().unwrap_or_default() & 31,
                                        i,
                                    )
                                } else {
                                    TEXT
                                };
                                mono(ui, r.left() + cols[i], r.center().y, v, 13., c);
                            }
                            if marked {
                                dot(ui, r.left_center() + vec2(39., 0.), 4., ORANGE);
                            }
                            if res.clicked() {
                                if res
                                    .interact_pointer_pos()
                                    .is_some_and(|p| p.x < r.left() + 60.)
                                {
                                    if marked {
                                        self.bookmarks.remove(&s.seq);
                                    } else {
                                        self.bookmarks.insert(s.seq);
                                    }
                                }
                                pick = Some(index);
                            }
                            res.context_menu(|ui| {
                                if ui.button("复制帧").clicked() {
                                    ui.ctx().copy_text(fields.join("\t"));
                                    ui.close();
                                }
                                if ui.button("查看定义").clicked() {
                                    if let Some(info) = dsdl::info(id) {
                                        defs.name = info.name;
                                        defs.filter.clear();
                                        defs.open = true;
                                    }
                                    ui.close();
                                }
                            });
                        }
                    });
            });
        if let Some(i) = pick {
            let s = &frames[i];
            if !ui.input(|i| i.modifiers.shift) || self.first.is_none() {
                self.first = Some((s.seq, s.t));
            }
            self.last = Some((s.seq, s.t));
            (self.ty, self.detail) = Self::inspect(frames, i);
        }
        if let (Some((a, t)), Some((b, u))) = (self.first, self.last)
            && a != b
        {
            let dt = (t - u).abs();
            let n = a.abs_diff(b);
            ui.label(format!(
                "选区 {} 帧   Δt {:.6} s   平均 {}",
                n + 1,
                dt,
                if dt > 0. {
                    format!("{:.1} 帧/秒", n as f64 / dt)
                } else {
                    "—".into()
                }
            ));
        } else {
            ui.label("点击方向列标记帧，点击其他列解析传输，按住 Shift 选择区间");
        }
        ui.columns(2, |cols| {
            ScrollArea::both()
                .id_salt("detail")
                .max_height(109.)
                .show(&mut cols[0], |ui| {
                    ui.monospace(&self.detail);
                });
            let points = self.rate.iter().copied().collect::<Vec<_>>();
            Plot::new("fps").height(109.).show(&mut cols[1], |p| {
                p.line(Line::new("帧/秒", points).color(INK));
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspect_middle_of_interleaved_transfer() {
        let frames = dronecan_gui_tool::capture::read(dronecan_gui_tool::capture::DEMO).unwrap();
        let mut bus = Bus::default();
        for (t, f) in frames.iter().take(32) {
            bus.append(*t, false, f);
        }
        let (ty, text) = Bus::inspect(&bus.frames, 4);
        assert!(ty.ends_with("GetNodeInfo"));
        assert!(text.contains("software_version"));
        bus.stopped = true;
        bus.append(1, false, &frames[0].1);
        assert_eq!(bus.frames.len(), 32);
    }
}
