//! 把发送预设与设备回报并排。选中行只改变查看目标，不隐式启用通道或发送。
use super::*;
use crate::ui::workspace as ws;
use dronecan_gui_tool::panels::{Drive, Panels};

struct Reading {
    index: Option<u8>,
    node: u8,
    hw: bool,
    age: f64,
    /// 第一项是转速或位置，后续指标按设备种类显示。
    values: [String; 6],
}
fn optional(v: Option<f32>) -> String {
    v.filter(|f| f.is_finite())
        .map_or_else(|| "—".into(), |v| format!("{v:.2}"))
}
fn readings(p: &Panels, esc: bool, t: f64) -> Vec<Reading> {
    let mut out = Vec::new();
    if esc {
        for (&(node, index), s) in &p.drive.esc_status {
            out.push(Reading {
                index: Some(index),
                node,
                hw: false,
                age: (t - s.t).max(0.),
                values: [
                    s.rpm.to_string(),
                    optional(Some(s.voltage)),
                    optional(Some(s.current)),
                    if s.temperature.is_finite() {
                        format!("{:.1}", s.temperature)
                    } else {
                        "—".into()
                    },
                    format!("{}%", s.pct),
                    s.errors.to_string(),
                ],
            });
        }
        for (&node, s) in &p.hobby.units {
            let power = s.power_at.is_some_and(|time| t - time < 5.);
            out.push(Reading {
                index: s.throttle.and_then(|c| c.checked_sub(1)),
                node,
                hw: true,
                age: (t - s.rpm_at.unwrap_or(s.last)).max(0.),
                values: [
                    s.rpm.map_or("—".into(), |v| v.to_string()),
                    optional(s.voltage.filter(|_| power)),
                    optional(s.current.filter(|_| power)),
                    s.temperature
                        .filter(|_| power)
                        .map_or("—".into(), |v| v.to_string()),
                    "—".into(),
                    "—".into(),
                ],
            });
        }
    } else {
        for (&(node, index), s) in &p.drive.actuator_status {
            out.push(Reading {
                index: Some(index),
                node,
                hw: false,
                age: (t - s.t).max(0.),
                values: [
                    format!("{:.3}", s.position),
                    format!("{:.3}", s.force),
                    format!("{:.3}", s.speed),
                    if s.pct == 127 {
                        "—".into()
                    } else {
                        format!("{}%", s.pct)
                    },
                    "—".into(),
                    "—".into(),
                ],
            });
        }
    }
    out.sort_by(|a, b| {
        a.index
            .cmp(&b.index)
            .then_with(|| a.age.total_cmp(&b.age))
            .then_with(|| a.node.cmp(&b.node))
    });
    out
}

fn section(ui: &Ui, r: Rect, id: impl std::hash::Hash, text: &str, selected: bool) -> Response {
    let res = hit(ui, r, id);
    if selected || res.hovered() {
        fill(ui, r, 18, if selected { INK } else { HOVER });
    }
    center(
        ui,
        r.center(),
        text,
        15.,
        if selected { WHITE } else { TEXT },
    );
    res
}

fn gauge(ui: &Ui, r: Rect, current: f32) {
    let y = r.center().y;
    let midpoint = r.center().x;
    let end = midpoint + current.clamp(-1., 1.) * r.width() / 2.;
    fill(ui, rect(r.left(), y - 3., r.width(), 6.), 3, BORDER);
    fill(
        ui,
        rect(end.min(midpoint), y - 3., (end - midpoint).abs(), 6.),
        3,
        INK,
    );
    line(ui, midpoint, y - 8., midpoint, y + 8., MUTED);
    dot(ui, pos2(end, y), 6., INK);
}

fn trace(ui: &Ui, r: Rect, series: &dronecan_gui_tool::model::Series, t: f64) {
    let visible: Vec<_> = series.iter().filter(|(time, _)| t - time <= 15.).collect();
    let (min, max) = visible
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), (_, v)| {
            (lo.min(*v), hi.max(*v))
        });
    let pts: Vec<_> = visible
        .iter()
        .map(|(time, v)| {
            pos2(
                r.right() - ((t - time) / 15.) as f32 * r.width(),
                r.bottom()
                    - if max > min {
                        (*v - min) / (max - min) * r.height()
                    } else {
                        r.height() * 0.5
                    },
            )
        })
        .collect();
    for i in 0..3 {
        let y = r.top() + i as f32 * r.height() * 0.5;
        line(ui, r.left(), y, r.right(), y, BORDER);
    }
    if let Some(&last) = pts.last() {
        dot(ui, last, 3.4, INK);
    }
    if pts.len() > 1 {
        ui.painter()
            .add(Shape::line(pts, Stroke::new(1.8_f32, INK)));
    }
}

/// 通道详情只读取当前通道的遥测。多个节点报告同一序号时明确给出来源。
fn detail(
    ui: &mut Ui,
    r: Rect,
    esc: bool,
    index: u8,
    data: &[Reading],
    m: &Monitor,
) -> Option<String> {
    let mut graph = None;
    let compact = r.height() < 385.;
    let x = r.left() + 17.;
    let w = r.width() - 34.;
    let y = r.top();
    fill(ui, r, 14, LIGHT);
    strong(
        ui,
        x,
        y + 26.,
        format!("{} {index}", if esc { "通道" } else { "执行器 ID" }),
        17.,
        INK,
    );
    let mut values = data.iter().filter(|s| s.index == Some(index));
    let Some(s) = values.next() else {
        center(ui, r.center() - vec2(0., 45.), ico::PULSE, 32., MUTED);
        center(
            ui,
            r.center(),
            if esc {
                "暂无电调反馈"
            } else {
                "暂无位置反馈"
            },
            17.,
            TEXT,
        );
        center(
            ui,
            r.center() + vec2(0., 31.),
            if esc {
                "等待 esc.Status"
            } else {
                "等待 actuator.Status"
            },
            14.,
            MUTED,
        );
        return None;
    };
    let duplicates = values.count();
    right(
        ui,
        r.right() - 17.,
        y + 26.,
        format!("{} #{}", if s.hw { "好盈" } else { "节点" }, s.node),
        15.,
        TEXT,
    );
    line(ui, x, y + 49., x + w, y + 49., BORDER);
    text(
        ui,
        x,
        y + 71.,
        if esc { "实际转速" } else { "实际位置" },
        15.,
        MUTED,
    );
    right(
        ui,
        x + w,
        y + 71.,
        if s.age >= 5. {
            format!("超时 {:.1} s", s.age)
        } else {
            format!("{:.1} s 前", s.age)
        },
        14.,
        if s.age >= 5. { ORANGE } else { MUTED },
    );
    let size = if compact { 28. } else { 33. };
    let g = ui
        .painter()
        .layout_no_wrap(s.values[0].clone(), ws::bold(size), INK);
    let cx = x + g.size().x + 8.;
    ui.painter()
        .galley(pos2(x, y + 102. - g.size().y / 2.), g, INK);
    if esc {
        text(ui, cx, y + 109., "rpm", 15., MUTED);
    }
    let middle = y + 128.;
    let end = r.bottom() - if duplicates > 0 { 42. } else { 18. };
    let gh = (end - middle - if compact { 132. } else { 160. }).clamp(26., 111.);
    let key = format!("#{}  ESC {index}  转速 · rpm", s.node);
    if esc
        && !s.hw
        && let Some(series) = m.series.get(&key)
        && series.back().is_some_and(|(ts, _)| m.now - ts < 15.)
    {
        let plot = rect(x + 3., middle, w - 6., gh);
        trace(ui, plot, series, m.now);
        let chart = hit(ui, plot.expand(3.), "drive-curve")
            .on_hover_text("查看最近 15 秒的转速 · 点击展开曲线");
        if chart.clicked() {
            graph = Some(key);
        }
    } else if !esc {
        center(
            ui,
            pos2(x + w / 2., middle + gh / 2.),
            "位置单位按设备为 m 或 rad",
            14.,
            MUTED,
        );
    } else {
        center(
            ui,
            pos2(x + w * 0.5, middle + gh * 0.5),
            "暂无近期曲线",
            14.,
            MUTED,
        );
    }
    let top = middle + gh + 13.;
    let rh = (end - top) / 2.;
    let labels = if esc {
        [("电压", "V"), ("电流", "A"), ("温度", "°C"), ("功率", "")]
    } else {
        [("力 / 力矩", ""), ("速度", ""), ("功率", ""), ("来源", "")]
    };
    for (j, (label, unit)) in labels.iter().enumerate() {
        let left = x + (j % 2) as f32 * w * 0.5;
        let top = top + (j / 2) as f32 * rh;
        let v = if !esc && j == 3 {
            format!("#{}", s.node)
        } else {
            s.values[j + 1].clone()
        };
        text(ui, left, top + 12., label, 14., MUTED);
        ws::text_line(
            ui,
            rect(left, top + 22., w * 0.5 - 3., 30.),
            format!("{v} {unit}"),
            ws::bold(if compact { 16. } else { 18. }),
            INK,
        );
    }
    if duplicates > 0 {
        ws::text_line(
            ui,
            rect(x, r.bottom() - 36., w, 28.),
            format!("同 ID 共 {} 条反馈，已显示最近一条", duplicates + 1),
            FontId::proportional(14.),
            ORANGE,
        );
    }
    graph
}

fn overview(ui: &mut Ui, r: Rect, esc: bool, rows: &[Reading]) {
    let header = if esc {
        vec![
            "节点",
            "通道",
            "转速 / rpm",
            "电压 / V",
            "电流 / A",
            "温度 / °C",
            "功率",
            "错误数",
            "距今",
        ]
    } else {
        vec!["节点", "ID", "位置", "力", "速度", "功率", "距今"]
    };
    let columns: Vec<f32> = if esc {
        vec![0.018, 0.151, 0.23, 0.369, 0.49, 0.61, 0.725, 0.81, 0.904]
    } else {
        vec![0.018, 0.16, 0.265, 0.44, 0.59, 0.74, 0.88]
    };
    fill(ui, rect(r.left(), r.top(), r.width(), 44.), 8, LIGHT);
    for (k, v) in header.iter().enumerate() {
        text(
            ui,
            r.left() + r.width() * columns[k],
            r.top() + 22.,
            v,
            14.,
            MUTED,
        );
    }
    let body = rect(r.left(), r.top() + 44., r.width(), r.height() - 44.);
    if rows.is_empty() {
        center(ui, body.center(), "等待设备发送状态报文", 16., MUTED);
    }
    views::table(ui, body, "drive-overview", rows.len(), 53., |ui, rr, i| {
        let s = &rows[i];
        let mut values = vec![
            format!("{}#{}", if s.hw { "好盈 " } else { "" }, s.node),
            s.index.map_or_else(|| "—".into(), |n| n.to_string()),
        ];
        values.extend_from_slice(&s.values[..if esc { 6 } else { 4 }]);
        values.push(format!("{:.1} s", s.age));
        let res = ui.interact(rr, ui.id().with(("feedback", i)), Sense::hover());
        if res.hovered() {
            fill(ui, rr, 0, ws::SUBTLE);
        }
        for (j, v) in values.iter().enumerate() {
            let x = rr.left() + r.width() * columns[j];
            let width = r.width() * (columns.get(j + 1).copied().unwrap_or(1.) - columns[j]);
            let color = if esc && j == 7 && v.parse::<u32>().is_ok_and(|e| e > 0) {
                RED
            } else if s.age >= 5. {
                ORANGE
            } else {
                TEXT
            };
            ws::text_line(
                ui,
                rect(x, rr.top(), width - 4., rr.height()),
                v,
                if j == 2 {
                    ws::bold(17.)
                } else {
                    FontId::monospace(16.)
                },
                color,
            );
        }
        line(ui, rr.left(), rr.bottom(), rr.right(), rr.bottom(), BORDER);
        res.on_hover_text(values.join("    "));
    });
}

fn preview(d: &Drive, esc: bool, t: f64) -> String {
    if esc {
        let external = d.external.as_ref().filter(|s| t - s.time < 2.);
        let v = external.map_or_else(|| d.values(), |src| src.command.clone());
        format!(
            "{}esc.RawCommand  {v:?}",
            if external.is_some() { "外部  " } else { "" }
        )
    } else {
        format!("actuator.ArrayCommand  {:?}", d.act_values())
    }
}

fn controls(
    ui: &mut Ui,
    r: Rect,
    d: &mut Drive,
    view: &mut PanelUi,
    kind: Output,
    m: &Monitor,
    values: &[Reading],
) -> Option<String> {
    let esc = kind == Output::Esc;
    let external = if esc {
        d.external.as_ref().filter(|s| m.now - s.time < 2.).cloned()
    } else {
        None
    };
    let locked = d.locked_by(kind, m.now).is_some();
    let active = d.active().is_some();
    let count = if esc {
        d.count
            .max(external.as_ref().map_or(0, |s| s.command.len()))
    } else {
        d.slots
    };
    let index_of = |i: usize| if esc { i as u8 } else { d.actuator[i].id };
    let rows: Vec<_> = (0..count)
        .filter(|&i| !view.feedback_only || values.iter().any(|v| v.index == Some(index_of(i))))
        .collect();
    if !rows.contains(&view.selected_output) {
        view.selected_output = rows.first().copied().unwrap_or(0);
    }
    let compact = r.width() < 960.;
    let side_width = (r.width() * 0.302).clamp(253., 368.);
    let left_width = r.width() - side_width - if compact { 13. } else { 21. };
    let x = r.left();
    let y = r.top();
    let reset_width = if compact { 49. } else { 70. };
    let right = x + left_width;
    let reset = right - reset_width;
    let measured = reset - if compact { 78. } else { 102. };
    let raw = measured
        - if esc {
            if compact { 63. } else { 81. }
        } else {
            0.
        };
    let slider = x + if esc {
        if compact { 67. } else { 80. }
    } else if compact {
        143.
    } else {
        178.
    };
    let slider_width = raw - slider - 14.;
    let tick = y + 21.;
    fill(ui, rect(x, y, left_width, 42.), 8, LIGHT);
    text(ui, x + 13., tick, "通道", 14., MUTED);
    if !esc {
        text(ui, x + 57., tick, "启用", 14., MUTED);
        text(
            ui,
            x + if compact { 104. } else { 119. },
            tick,
            "ID",
            14.,
            MUTED,
        );
    }
    text(
        ui,
        slider,
        tick,
        if esc { "油门给定" } else { "位置给定" },
        14.,
        MUTED,
    );
    if slider_width > 214. {
        crate::ui::style::right(
            ui,
            slider + slider_width - 3.,
            tick,
            if esc { "−100 至 100%" } else { "−1 至 1" },
            13.,
            MUTED,
        );
    }
    if esc {
        text(ui, raw, tick, "原始值", 14., MUTED);
    }
    text(
        ui,
        measured,
        tick,
        if esc { "转速 rpm" } else { "实际位置" },
        14.,
        MUTED,
    );
    center(
        ui,
        pos2(reset + reset_width * 0.5, tick),
        "归零",
        14.,
        MUTED,
    );
    let list = rect(x, y + 45., left_width, r.height() - 92.);
    let row_h = (list.height() / 4.).clamp(53., 78.);
    if rows.is_empty() {
        center(
            ui,
            list.center(),
            "当前没有反馈，关闭「仅有反馈」可显示全部通道。",
            15.,
            MUTED,
        );
    }
    views::table(
        ui,
        list,
        if esc { "esc_set" } else { "act_set" },
        rows.len(),
        row_h,
        |ui, b, k| {
            let i = rows[k];
            let index = if esc { i as u8 } else { d.actuator[i].id };
            let reading = values.iter().find(|s| s.index == Some(index));
            let cy = b.center().y;
            let selected = i == view.selected_output;
            let pick = hit(
                ui,
                rect(x, b.top(), if esc { 61. } else { 48. }, row_h),
                ("channel", i),
            )
            .on_hover_text("查看本通道反馈");
            let data = hit(
                ui,
                rect(measured - 3., b.top(), reset - measured, row_h),
                ("live_val", i),
            )
            .on_hover_text("查看本通道反馈");
            if pick.clicked() || data.clicked() {
                view.selected_output = i;
            }
            if selected || pick.hovered() || data.hovered() {
                fill(
                    ui,
                    b,
                    0,
                    if selected {
                        Color32::from_gray(245)
                    } else {
                        ws::SUBTLE
                    },
                );
            }
            if selected {
                fill(ui, rect(x, b.top() + 8., 3., row_h - 16.), 2, INK);
            }
            line(ui, x, b.bottom(), right, b.bottom(), BORDER);
            let ch = pos2(x + 27., cy);
            dot(
                ui,
                ch,
                16.,
                if selected {
                    INK
                } else {
                    Color32::from_gray(239)
                },
            );
            ui.painter().text(
                ch,
                Align2::CENTER_CENTER,
                i,
                ws::bold(15.),
                if selected { WHITE } else { TEXT },
            );
            if !esc {
                let chan = &mut d.actuator[i];
                let mut field_ui =
                    ui.new_child(UiBuilder::new().id_salt(("act-id", i)).max_rect(rect(
                        x + 61.,
                        cy - 18.,
                        slider - x - 65.,
                        36.,
                    )));
                field_ui.spacing_mut().item_spacing.x = if compact { 5. } else { 14. };
                field_ui.spacing_mut().interact_size.x = 32.;
                field_ui.horizontal_centered(|ui| {
                    if ui
                        .add_enabled(!active, Checkbox::without_text(&mut chan.enabled))
                        .changed()
                    {
                        view.selected_output = i;
                    }
                    if ui
                        .add_enabled(!active, DragValue::new(&mut chan.id).range(0..=15))
                        .changed()
                    {
                        view.selected_output = i;
                    }
                });
            }
            let mut slot = ui.new_child(UiBuilder::new().id_salt(("set", esc, i)).max_rect(rect(
                slider,
                cy - 19.,
                slider_width,
                38.,
            )));
            let ext = external.as_ref().and_then(|s| s.command.get(i).copied());
            if external.is_some() {
                if let Some(v) = ext {
                    let amount = v as f32 / if v < 0 { 8192. } else { 8191. };
                    gauge(ui, rect(slider, cy - 13., slider_width - 82., 26.), amount);
                    crate::ui::style::right(
                        ui,
                        slider + slider_width - 6.,
                        cy,
                        format!("{:.1}%", amount * 100.),
                        15.,
                        TEXT,
                    );
                } else {
                    text(ui, slider, cy, "无外部指令", 14., MUTED);
                }
            } else {
                let track_width = (slider_width - if esc { 78. } else { 89. }).max(62.);
                slot.spacing_mut().slider_width = track_width;
                slot.spacing_mut().interact_size.x = if esc { 57. } else { 72. };
                slot.horizontal_centered(|ui| {
                    // 让 egui 处理键盘、拖动与焦点，轨道从中点向两端显示有符号给定。
                    let response = ui
                        .scope(|ui| {
                            ui.set_opacity(0.);
                            if esc {
                                ui.add_enabled(
                                    !locked,
                                    Slider::new(&mut d.esc[i], -100..=100).show_value(false),
                                )
                            } else {
                                ui.add_enabled(
                                    !locked,
                                    Slider::new(&mut d.actuator[i].position, -1.0..=1.0)
                                        .step_by(0.001)
                                        .show_value(false),
                                )
                            }
                        })
                        .inner;
                    let mid = response.rect.center();
                    let raw = if esc {
                        d.esc[i] as f32 / 100.
                    } else {
                        d.actuator[i].position
                    };
                    let width = response.rect.width() - response.rect.height() * 0.8;
                    let at = mid + vec2(width * raw * 0.5, 0.);
                    fill(
                        ui,
                        rect(mid.x - width / 2., mid.y - 2.5, width, 5.),
                        3,
                        Color32::from_gray(210),
                    );
                    for n in -2..=2 {
                        let x = mid.x + width * (n as f32) / 4.;
                        let radius = if n == 0 { 6. } else { 3. };
                        line(
                            ui,
                            x,
                            mid.y - radius,
                            x,
                            mid.y + radius,
                            if n == 0 {
                                MUTED
                            } else {
                                Color32::from_gray(185)
                            },
                        );
                    }
                    fill(
                        ui,
                        rect(at.x.min(mid.x), mid.y - 2.5, (at.x - mid.x).abs(), 5.),
                        3,
                        INK,
                    );
                    if response.hovered() || response.has_focus() {
                        dot(ui, at, 14., Color32::from_black_alpha(23));
                    }
                    dot(ui, at, 10., if locked { MUTED } else { INK });
                    dot(ui, at, 3., WHITE);
                    let entry = ui
                        .scope(|ui| {
                            ui.visuals_mut().widgets.inactive.bg_stroke =
                                Stroke::new(1_f32, ws::RULE);
                            ui.visuals_mut().widgets.inactive.bg_fill = WHITE;
                            ui.visuals_mut().widgets.hovered.bg_fill = HOVER;
                            ui.visuals_mut().widgets.active.bg_fill = HOVER;
                            if esc {
                                ui.add_enabled(
                                    !locked,
                                    DragValue::new(&mut d.esc[i]).range(-100..=100).suffix("%"),
                                )
                            } else {
                                ui.add_enabled(
                                    !locked,
                                    DragValue::new(&mut d.actuator[i].position)
                                        .speed(0.001)
                                        .range(-1.0..=1.0)
                                        .fixed_decimals(3),
                                )
                            }
                        })
                        .inner;
                    if response.changed()
                        || response.drag_started()
                        || entry.changed()
                        || entry.gained_focus()
                    {
                        view.selected_output = i;
                    }
                });
            }
            if esc {
                let value = if external.is_none() {
                    d.value(i).to_string()
                } else {
                    ext.map_or_else(|| "—".into(), |v| v.to_string())
                };
                mono(ui, raw, cy, value, 16., MUTED);
            }
            if let Some(s) = reading {
                let c = if s.age > 5. { ORANGE } else { INK };
                ws::text_line(
                    ui,
                    rect(measured, cy - 24., reset - measured - 2., 26.),
                    &s.values[0],
                    ws::bold(17.),
                    c,
                );
                text(ui, measured, cy + 12., format!("#{}", s.node), 14., MUTED);
            } else {
                mono(ui, measured, cy, "—", 17., MUTED);
            }
            if !locked
                && ws::icon_button(
                    ui,
                    rect(reset + reset_width / 2. - 17., cy - 17., 34., 34.),
                    ("reset-drive", i),
                    ico::ARROW_COUNTER_CLOCKWISE,
                    "仅归零此通道",
                )
                .clicked()
            {
                if esc {
                    d.esc[i] = 0
                } else {
                    d.actuator[i].position = 0.;
                }
                view.selected_output = i;
            }
        },
    );
    let cmd = preview(d, esc, m.now);
    let copy = rect(right - 36., r.bottom() - 38., 34., 34.);
    ws::text_line(
        ui,
        rect(x + 7., copy.top(), left_width - 46., 34.),
        &cmd,
        FontId::monospace(14.),
        MUTED,
    );
    if ws::icon_button(ui, copy, "copy-command", ico::COPY, "复制当前指令预览")
        .on_hover_text(&cmd)
        .clicked()
    {
        ui.ctx().copy_text(cmd);
    }
    let chosen = if esc {
        view.selected_output as u8
    } else {
        d.actuator[view.selected_output].id
    };
    detail(
        ui,
        rect(r.right() - side_width, y, side_width, r.height()),
        esc,
        chosen,
        values,
        m,
    )
}

impl App {
    pub(super) fn drive_page(&mut self, ui: &mut Ui, kind: Output) {
        let view = &mut self.panel_ui;
        let m = &mut self.monitor;
        let esc = kind == Output::Esc;
        let values = readings(&self.panels, esc, m.now);
        let d = &mut self.panels.drive;
        let lock = d.locked_by(kind, m.now);
        let live = m.local.is_some() && self.link.is_some() && self.ready;
        let focused = ui.input(|i| i.focused);
        if lock.is_some() || !live || !focused || self.setup {
            view.confirm = None;
            if d.active().is_some() {
                d.stop(m);
            }
        }
        let mut active = d.active() == Some(kind);
        if active && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            d.stop(m);
            view.confirm = None;
            active = false;
        }
        let r = ui.max_rect();
        let (x, y, w) = (r.left(), r.top(), r.width());
        let title = if esc {
            "电调控制"
        } else {
            "执行器控制"
        };
        strong(ui, x, y + 20., title, 21., INK);
        let (state, color) = if let Some(src) = lock {
            (format!("外部控制  #{src}"), ORANGE)
        } else if active {
            (format!("广播中  ·  {:.1} s", d.time_left(m.now)), RED)
        } else if !live {
            ("离线预览".to_owned(), MUTED)
        } else {
            ("尚未发送".to_owned(), TEXT)
        };
        let xx = x + if esc { 104. } else { 126. };
        dot(ui, pos2(xx, y + 20.), 3.8, color);
        text(ui, xx + 12., y + 20., state, 15., color);
        let display = r.right() - 246.;
        let segment = rect(display, y, 246., 40.);
        fill(ui, segment, 20, LIGHT);
        if section(
            ui,
            rect(display + 3., y + 3., 117., 34.),
            "channels",
            "通道调节",
            !view.feedback_table,
        )
        .clicked()
        {
            view.feedback_table = false;
        }
        if section(
            ui,
            rect(display + 122., y + 3., 121., 34.),
            "feedback",
            &format!("全部反馈  {}", values.len()),
            view.feedback_table,
        )
        .clicked()
        {
            view.feedback_table = true;
        }
        let toolbar = rect(x, y + 50., w, 44.);
        if !view.feedback_table {
            let mut settings =
                ui.new_child(UiBuilder::new().id_salt("drive-params").max_rect(toolbar));
            settings.horizontal_centered(|ui| {
                ui.add_enabled_ui(!active && lock.is_none(), |ui| {
                    ui.label("通道数");
                    if esc {
                        let before = d.count;
                        if ui.add(DragValue::new(&mut d.count).range(4..=20)).changed() {
                            d.esc[before.min(d.count)..].fill(0);
                        }
                        ui.add_space(7.);
                        ui.label("广播频率");
                        ui.add(
                            DragValue::new(&mut d.frequency)
                                .range(1..=500)
                                .suffix(" Hz"),
                        )
                        .on_hover_text("实际频率受界面调度和总线带宽限制");
                        ui.add_space(7.);
                        let flags = usize::from(d.arming)
                            + usize::from(d.safety)
                            + usize::from(d.also_hobbywing);
                        if ws::action(
                            ui,
                            true,
                            if flags > 0 {
                                format!("{}  发送选项  {flags}", ico::GEAR_SIX)
                            } else {
                                format!("{}  发送选项", ico::GEAR_SIX)
                            },
                            false,
                        )
                        .clicked()
                        {
                            view.drive_settings = true;
                        }
                    } else {
                        let before = d.slots;
                        if ui.add(DragValue::new(&mut d.slots).range(4..=20)).changed() {
                            for c in &mut d.actuator[before.min(d.slots)..] {
                                c.enabled = false;
                                c.position = 0.;
                            }
                        }
                        ui.add_space(7.);
                        ui.label("发送间隔");
                        ui.add(
                            DragValue::new(&mut d.interval)
                                .speed(0.01)
                                .range(0.01..=9.9)
                                .suffix(" s"),
                        );
                        ws::caption(ui, format!("已启用 {} / 15", d.act_values().len()));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.checkbox(&mut view.feedback_only, "仅有反馈");
                    if w > 952. {
                        ws::caption(ui, "点选通道查看详情");
                    }
                });
            });
        } else {
            text(
                ui,
                x,
                toolbar.center().y,
                "显示所有来源的设备反馈，包含调节范围以外的通道。",
                15.,
                MUTED,
            );
            crate::ui::style::right(
                ui,
                r.right(),
                toolbar.center().y,
                "超过 5 秒标记为超时",
                14.,
                MUTED,
            );
        }
        let foot = rect(x, r.bottom() - 61., w, 61.);
        let main = rect(x, y + 105., w, foot.top() - y - 118.);
        let graph = if view.feedback_table {
            overview(ui, main, esc, &values);
            None
        } else {
            controls(ui, main, d, view, kind, m, &values)
        };
        line(ui, x, foot.top(), r.right(), foot.top(), BORDER);
        let mut bottom = ui.new_child(UiBuilder::new().id_salt("drive-action").max_rect(foot));
        let validation = d.check(kind);
        bottom.horizontal_centered(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if active {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(format!("{}  停止广播", ico::STOP_CIRCLE))
                                    .font(ws::bold(16.))
                                    .color(WHITE),
                            )
                            .corner_radius(20)
                            .fill(RED)
                            .min_size(vec2(125., 40.)),
                        )
                        .on_hover_text("Esc 停止，给定全部归零")
                        .clicked()
                    {
                        d.stop(m);
                        view.confirm = None;
                    }
                    if ws::action(ui, true, "暂停", false)
                        .on_hover_text("停止输出，保留本地给定")
                        .clicked()
                    {
                        d.pause(m);
                        view.confirm = None;
                    }
                    if ws::action(ui, true, "续时 15 秒", false).clicked() {
                        d.extend(m.now);
                    }
                } else if view.feedback_only || view.feedback_table {
                    if ws::action(ui, true, "查看全部给定", false).clicked() {
                        view.feedback_only = false;
                        view.feedback_table = false;
                    }
                } else if ws::action(
                    ui,
                    live && lock.is_none() && focused && !self.setup && validation.is_ok(),
                    format!("{}  准备广播", ico::BROADCAST),
                    true,
                )
                .on_disabled_hover_text("确认连接与本地 ID、通道配置和外部控制状态后才可广播。")
                .clicked()
                {
                    view.confirm = Some(kind);
                }
                if ws::action(
                    ui,
                    true,
                    format!("{}  全部归零", ico::ARROW_COUNTER_CLOCKWISE),
                    false,
                )
                .clicked()
                {
                    d.zero();
                    view.confirm = None;
                }
                let (label, color) = if active {
                    ("按 Esc 停止并归零", RED)
                } else if lock.is_some() {
                    ("已检测到外部控制，当前只读", ORANGE)
                } else if view.feedback_only || view.feedback_table {
                    ("筛选仅影响显示，广播前请核对所有通道。", MUTED)
                } else if let Err(reason) = validation {
                    (reason, ORANGE)
                } else if !d.notice.is_empty() {
                    (d.notice.as_str(), MUTED)
                } else if !live {
                    ("仅调整本地预设。连接设备并设置本地 ID 后才可广播。", MUTED)
                } else if d.arming || d.safety {
                    ("已选择安全开关或解锁指令，请核对发送选项。", ORANGE)
                } else {
                    ("广播前将核对通道与给定值。", MUTED)
                };
                let available = ui.available_width();
                let (area, res) = ui.allocate_exact_size(vec2(available, 38.), Sense::hover());
                ws::text_line(ui, area, label, FontId::proportional(14.), color);
                res.on_hover_text(label);
            });
        });

        if view.drive_settings && esc && !active {
            let mut close = false;
            let response = Modal::new(Id::new("output_options"))
                .frame(Frame::new().fill(WHITE).corner_radius(16).inner_margin(24))
                .show(ui.ctx(), |ui| {
                    ws::apply(ui);
                    ui.set_width(450.);
                    ws::title(ui, "发送选项");
                    ws::caption(ui, "以下选项只在确认广播后生效。");
                    ui.add_space(7.);
                    ui.checkbox(&mut d.also_hobbywing, "同时发送好盈指令");
                    ws::caption(ui, "好盈 RawCommand 最多支持 8 路。");
                    ui.separator();
                    ui.checkbox(&mut d.safety, "发送 Safety OFF");
                    ui.checkbox(&mut d.arming, "发送 Armed");
                    ui.colored_label(ORANGE, "这两项可能关闭安全开关或使设备进入解锁状态。");
                    ui.horizontal(|ui| {
                        if ws::action(ui, true, "清空选项", false).clicked() {
                            d.arming = false;
                            d.safety = false;
                            d.also_hobbywing = false;
                        }
                        if ws::action(ui, true, "完成", true).clicked() {
                            close = true;
                        }
                    });
                });
            if close || response.should_close() {
                view.drive_settings = false;
            }
        }
        if view.confirm == Some(kind) {
            let mut launch = false;
            let mut close = false;
            let resp = Modal::new(Id::new("drive_launch"))
                .frame(Frame::new().fill(WHITE).corner_radius(16).inner_margin(24))
                .show(ui.ctx(), |ui| {
                    ws::apply(ui);
                    ui.set_width(510.);
                    ws::title(
                        ui,
                        if esc {
                            "确认电调广播"
                        } else {
                            "确认执行器广播"
                        },
                    );
                    ui.colored_label(
                        RED,
                        "这将发送真实控制量，可能引发运动。请确认已拆桨、固定台架并核对通道。",
                    );
                    ui.label(format!(
                        "本地节点 #{}     ·     {}",
                        m.local.unwrap_or_default(),
                        if esc {
                            format!("{} 路   {} Hz", d.count, d.frequency)
                        } else {
                            format!("{} 路   间隔 {:.2} s", d.act_values().len(), d.interval)
                        }
                    ));
                    ui.add(Label::new(RichText::new(preview(d, esc, m.now)).monospace()).wrap());
                    if esc && d.also_hobbywing {
                        ui.label("同时发送好盈控制指令");
                    }
                    if esc && d.safety {
                        ui.colored_label(RED, "Safety OFF · 将关闭安全开关");
                    }
                    if esc && d.arming {
                        ui.colored_label(RED, "Armed · 将发送解锁状态");
                    }
                    ws::caption(ui, "15 秒后自动停止，可点击续时。切页或失焦将停止广播。");
                    ui.horizontal(|ui| {
                        close = ws::action(ui, true, "取消", false).clicked();
                        launch = ws::action(
                            ui,
                            live && focused
                                && !self.setup
                                && lock.is_none()
                                && d.check(kind).is_ok(),
                            "确认台架条件并广播 15 秒",
                            true,
                        )
                        .clicked();
                    });
                });
            if launch {
                if let Err(e) = d.start(kind, m) {
                    d.notice = e.into();
                }
                view.confirm = None;
            } else if close || resp.should_close() {
                view.confirm = None;
            }
        }
        if let Some(signal) = graph
            && !active
        {
            self.signal = signal;
            self.navigate(2);
        }
    }
}
