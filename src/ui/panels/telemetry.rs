use super::*;
use crate::ui::workspace as ws;
use dronecan_gui_tool::panels::{CAN_NAMES, NET_NAMES, Rate};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct TelemetryUi {
    fix: Option<u8>,
    heading: Option<u8>,
    corrections: usize,
    correction_node: Option<u8>,
    fresh_only: bool,
    stats_node: Option<u8>,
    port: Option<u8>,
    errors_only: bool,
    traffic_window: usize,
    cleared_at: Option<f64>,
    receiver: Option<(u8, u8)>,
}

fn source(
    ui: &mut Ui,
    key: &str,
    choice: &mut Option<u8>,
    ids: impl Iterator<Item = u8>,
    any: Option<&str>,
) {
    let ids = ids.collect::<BTreeSet<_>>();
    if !choice.is_some_and(|n| ids.contains(&n)) {
        *choice = if any.is_some() {
            None
        } else {
            ids.first().copied()
        };
    }
    if ids.is_empty() {
        return;
    }
    let name = choice.map_or_else(
        || any.unwrap_or_default().to_owned(),
        |n| format!("节点 #{n}"),
    );
    ComboBox::from_id_salt(key)
        .width(136.)
        .selected_text(name)
        .show_ui(ui, |ui| {
            if let Some(label) = any {
                ui.selectable_value(choice, None, label);
            }
            for n in ids {
                ui.selectable_value(choice, Some(n), format!("节点 #{n}"));
            }
        });
}

fn stale(ui: &mut Ui, now: f64, rate: &Rate) {
    if now - rate.last > 5. {
        ws::tag(ui, "数据过期", ORANGE);
    } else {
        ws::caption(ui, format!("{:.1} 秒前更新", (now - rate.last).max(0.)));
    }
}
fn hz(rate: &Rate, now: f64) -> String {
    rate.hz(now).map_or("—".into(), |v| format!("{v:.1}"))
}

// 正北为 0°，顺时针增加。不绘制无效或未上报的航向，避免把无数据画成正北。
fn compass(ui: &mut Ui, degrees: Option<f32>) {
    let (r, _) = ui.allocate_exact_size(vec2(120., 120.), Sense::hover());
    let c = r.center();
    let dir = |angle: f32| vec2(angle.sin(), -angle.cos());
    ui.painter()
        .circle_stroke(c, 44., Stroke::new(1_f32, BORDER));
    for i in 0..24 {
        let offset = dir(i as f32 * std::f32::consts::TAU / 24.);
        ui.painter().line_segment(
            [
                c + offset * if i % 6 == 0 { 33. } else { 39. },
                c + offset * 44.,
            ],
            Stroke::new(1_f32, if i % 6 == 0 { INK } else { BORDER }),
        );
    }
    for (i, name) in ["N", "E", "S", "W"].iter().enumerate() {
        center(
            ui,
            c + dir(i as f32 * std::f32::consts::FRAC_PI_2) * 54.,
            name,
            14.,
            MUTED,
        );
    }
    if let Some(deg) = degrees.filter(|d| d.is_finite()) {
        let d = dir(deg.to_radians());
        let n = vec2(-d.y, d.x);
        ui.painter().add(Shape::convex_polygon(
            vec![
                c + d * 35.,
                c + n * 7. - d * 10.,
                c - d * 4.,
                c - n * 7. - d * 10.,
            ],
            INK,
            Stroke::NONE,
        ));
        dot(ui, c, 2.8, WHITE);
    } else {
        center(ui, c, "—", 19., MUTED);
    }
}

fn empty(ui: &mut Ui, icon: &str, title: &str, detail: &str) {
    ui.horizontal_wrapped(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(46., 46.), Sense::hover());
        dot(ui, r.center(), 22., LIGHT);
        center(ui, r.center(), icon, 24., MUTED);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).strong().size(16.));
            ws::caption(ui, detail);
        });
    });
}

fn protocol_link(ui: &mut Ui, label: &str) -> bool {
    ui.button(format!("{label}   {}", ico::ARROW_UP_RIGHT))
        .on_hover_text("打开总线报文并按类型筛选")
        .clicked()
}

fn stat_rows(ui: &mut Ui, names: &[&str], values: &[u32], errors_only: bool, normal: &[usize]) {
    let mut count = 0;
    for (i, (&name, &value)) in names.iter().zip(values).enumerate() {
        let anomalous = !normal.contains(&i) && value != 0;
        if errors_only && !anomalous {
            continue;
        }
        count += 1;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
        let c = if anomalous { ORANGE } else { TEXT };
        let cy = r.center().y;
        if anomalous {
            dot(ui, pos2(r.left() + 4., cy), 3.5, c);
        }
        text(ui, r.left() + 16., cy, name, 16., c);
        right(ui, r.right() - 6., cy, value.to_string(), 17., c);
        line(ui, r.left(), r.bottom(), r.right(), r.bottom(), LIGHT);
    }
    if count == 0 {
        ws::caption(ui, "所选来源的异常计数均为零。");
    }
}

// 将已缓存帧按本机时间分桶，每格显示帧数，不把帧数当作总线利用率。
fn traffic(ui: &mut Ui, m: &Monitor, window: &mut usize) {
    ui.horizontal_wrapped(|ui| {
        heading(ui, "收发趋势");
        for (color, label) in [(INK, "TX"), (Color32::from_gray(150), "RX")] {
            let (dot_rect, _) = ui.allocate_exact_size(vec2(12., 12.), Sense::hover());
            fill(ui, dot_rect, 3, color);
            note(ui, label);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (i, s) in [5, 10, 15].into_iter().enumerate().rev() {
                ui.selectable_value(window, i, format!("{s} 秒"));
            }
        });
    });
    let seconds = [5u64, 10, 15][*window];
    let step = seconds * 20_000;
    let mut buckets = [(0u32, 0u32); 50];
    let now = (m.now * 1e6).round() as u64;
    for ((stamp, _), &tx) in m.history.iter().zip(&m.history_tx).rev() {
        let i = (now.saturating_sub(*stamp) / step) as usize;
        if i >= buckets.len() {
            break;
        }
        let b = &mut buckets[49 - i];
        if tx { b.0 += 1 } else { b.1 += 1 }
    }
    let peak = buckets.iter().map(|(tx, rx)| tx + rx).max().unwrap_or(0);
    let height = if ui.available_width() < 920. {
        92.
    } else {
        144.
    };
    let (chart, hover) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let w = chart.width() / 50.;
    let scale = (height - 3.) / peak.max(1) as f32;
    for division in 0..=3 {
        let y = chart.bottom() - height * division as f32 / 3.;
        line(ui, chart.left(), y, chart.right(), y, BORDER);
    }
    for (i, &(tx, rx)) in buckets.iter().enumerate() {
        let x = chart.left() + i as f32 * w;
        let y = chart.bottom() - rx as f32 * scale;
        if rx > 0 {
            fill(
                ui,
                rect(x + 2., y, w - 4., rx as f32 * scale),
                2,
                Color32::from_gray(150),
            );
        }
        if tx > 0 {
            fill(
                ui,
                rect(x + 2., y - tx as f32 * scale, w - 4., tx as f32 * scale),
                2,
                INK,
            );
        }
    }
    if peak == 0 {
        center(ui, chart.center(), "当前时段没有收发记录", 16., MUTED);
    }
    if let Some(pos) = hover.hover_pos() {
        let i = (((pos.x - chart.left()) / w) as usize).min(49);
        let (tx, rx) = buckets[i];
        let age = (49 - i) as f32 * step as f32 / 1e6;
        fill(
            ui,
            rect(chart.left() + i as f32 * w, chart.top(), w, height),
            2,
            Color32::from_black_alpha(26),
        );
        hover.on_hover_text(format!(
            "{:.1} 至 {:.1} 秒前   ·   TX {tx}   RX {rx}",
            age + step as f32 / 1e6,
            age
        ));
    }
    ui.horizontal(|ui| {
        ws::caption(ui, format!("−{seconds} s"));
        ws::caption(
            ui,
            format!(
                "缓存帧数   ·   每格 {} ms   ·   峰值 {peak} 帧",
                step / 1000
            ),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ws::caption(ui, "当前")
        });
    });
}

impl App {
    fn inspect_panel_type(&mut self, kind: &str) {
        self.navigate(1);
        self.filter = kind.to_string();
    }

    pub(super) fn rtk_page(&mut self, ui: &mut Ui) {
        let nav = &self.panels.nav;
        let edit = &mut self.panel_ui.telemetry;
        let now = self.monitor.now;
        let mut inspect = None;
        ui.columns(2, |cols| {
            ws::block(&mut cols[0], "gnss_fix", |ui| {
                ui.set_min_height(193.);
                ui.horizontal(|ui| {
                    heading(ui, "GNSS 定位");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        source(
                            ui,
                            "fix_source",
                            &mut edit.fix,
                            nav.fixes.keys().copied(),
                            None,
                        );
                    });
                });
                if let Some(f) = edit.fix.and_then(|id| nav.fixes.get(&id)) {
                    ui.horizontal(|ui| {
                        let color = if f.status < 3 || now - f.rate.last > 5. {
                            ORANGE
                        } else {
                            INK
                        };
                        ws::tag(ui, &f.label(), color);
                        stale(ui, now, &f.rate);
                    });
                    ui.columns(2, |cells| {
                        ws::metric(&mut cells[0], "参与解算卫星", f.sats, "颗");
                        ws::metric(&mut cells[1], "Fix2 频率", hz(&f.rate, now), "Hz");
                    });
                } else {
                    ws::caption(ui, "等待 Fix2，尚无卫星数与定位结果。");
                }
                ui.horizontal(|ui| {
                    if protocol_link(ui, "查看 Fix2") {
                        inspect = Some("gnss.Fix2");
                    }
                });
            });
            ws::block(&mut cols[1], "heading", |ui| {
                ui.set_min_height(193.);
                ui.horizontal(|ui| {
                    heading(ui, "双天线航向");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        source(
                            ui,
                            "heading_source",
                            &mut edit.heading,
                            nav.headings.keys().copied(),
                            None,
                        );
                    });
                });
                let heading = edit.heading.and_then(|id| nav.headings.get(&id));
                ui.horizontal(|ui| {
                    compass(ui, heading.map(|h| h.angle));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.;
                        if let Some(h) = heading {
                            let accuracy = h.accuracy.map_or("—".into(), |v| format!("{v:.2}°"));
                            ui.label(RichText::new(format!("{:.2}°", h.angle)).size(22.).strong());
                            ws::caption(
                                ui,
                                format!("精度 {accuracy}   ·   {} Hz", hz(&h.rate, now)),
                            );
                            ui.label(format!("基线距离   {:.3} m", h.distance));
                            ui.label(format!("相对向下   {:.3} m", h.down));
                            stale(ui, now, &h.rate);
                        } else {
                            ui.label("暂无相对航向");
                            ws::caption(ui, "等待 RelPosHeading");
                            if protocol_link(ui, "查看报文") {
                                inspect = Some("RelPosHeading");
                            }
                        }
                    });
                });
            });
        });
        ws::block(ui, "rtcm", |ui| {
            ui.horizontal_wrapped(|ui| {
                heading(ui, "差分数据流");
                if nav.bad_crc > 0 {
                    ws::tag(ui, &format!("累计 CRC 错误 {}", nav.bad_crc), ORANGE);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.checkbox(&mut edit.fresh_only, "仅最近 5 秒");
                    source(
                        ui,
                        "correction_source",
                        &mut edit.correction_node,
                        nav.rtcm.keys().map(|k| k.0),
                        Some("全部节点"),
                    );
                });
            });
            ui.horizontal_wrapped(|ui| {
                for (i, label) in ["全部", "移动基线", "RTCM 差分"].iter().enumerate() {
                    ui.selectable_value(&mut edit.corrections, i, *label);
                }
            });
            let rows = nav
                .rtcm
                .iter()
                .filter(|((id, moving, ..), r)| {
                    edit.correction_node.is_none_or(|n| n == *id)
                        && (edit.corrections == 0 || *moving == (edit.corrections == 1))
                        && (!edit.fresh_only || now - r.last <= 5.)
                })
                .collect::<Vec<_>>();
            if !rows.is_empty() {
                grid(
                    ui,
                    "rtcm_streams",
                    &[
                        "来源",
                        "节点",
                        "RTCM ID",
                        "长度 B",
                        "包数",
                        "频率 Hz",
                        "距今",
                    ],
                    |ui| {
                        for (&(id, moving, msg, len), rate) in rows {
                            ui.label(if moving { "移动基线" } else { "RTCM" });
                            ui.monospace(format!("#{id}"));
                            ui.monospace(msg.to_string());
                            ui.monospace(len.to_string());
                            ui.monospace(rate.samples.to_string());
                            speed(ui, rate, now);
                            ui.end_row();
                        }
                    },
                );
            } else if nav.rtcm.is_empty() {
                empty(
                    ui,
                    ico::BROADCAST,
                    "尚未收到完整 RTCM 3 数据包",
                    "移动基线和差分流分开组包。可在总线报文中核对分片是否到达。",
                );
                ui.horizontal_wrapped(|ui| {
                    if protocol_link(ui, "移动基线报文") {
                        inspect = Some("MovingBaselineData");
                    }
                    if protocol_link(ui, "RTCM 报文") {
                        inspect = Some("RTCMStream");
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ws::caption(ui, "当前筛选没有匹配的数据流。");
                    if ui.button("清除筛选").clicked() {
                        edit.corrections = 0;
                        edit.fresh_only = false;
                        edit.correction_node = None;
                    }
                });
            }
        });
        if let Some(filter) = inspect {
            self.inspect_panel_type(filter);
        }
    }

    pub(super) fn stats_page(&mut self, ui: &mut Ui) {
        let stats = &mut self.panels.stats;
        let m = &self.monitor;
        let now = m.now;
        let edit = &mut self.panel_ui.telemetry;
        let ids = stats
            .network
            .iter()
            .filter(|(_, c)| now - c.last <= 5.)
            .map(|(&id, _)| id)
            .chain(
                stats
                    .can
                    .iter()
                    .filter(|(_, c)| now - c.last <= 5.)
                    .map(|(&(id, _), _)| id),
            )
            .collect::<BTreeSet<_>>();
        let mut inspect = false;
        ws::block(ui, "host_traffic", |ui| {
            ui.horizontal(|ui| {
                heading(ui, "本地总线流量");
                ws::caption(ui, "本次连接或回放");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if protocol_link(ui, "查看总线报文") {
                        inspect = true;
                    }
                });
            });
            ui.columns(5, |col| {
                ws::metric(&mut col[0], "TX 发送", m.sent, "帧");
                ws::metric(&mut col[1], "RX 接收", m.received, "帧");
                ws::metric(&mut col[2], "接收速率", m.rate, "帧/秒");
                ws::metric(&mut col[3], "异常", m.errors, "");
                ws::metric(&mut col[4], "丢帧", m.dropped, "");
            });
            traffic(ui, m, &mut edit.traffic_window);
        });
        ui.horizontal_wrapped(|ui| {
            heading(ui, "节点自报统计");
            source(
                ui,
                "stats_source",
                &mut edit.stats_node,
                ids.iter().copied(),
                None,
            );
            if !ids.is_empty() {
                ui.checkbox(&mut edit.errors_only, "仅异常项");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button("清零本地统计")
                        .on_hover_text("重置所有节点的显示基准，不向设备发送命令")
                        .clicked()
                    {
                        stats.clear();
                        edit.cleared_at = Some(now);
                    }
                });
            }
        });
        if let Some(id) = edit.stats_node {
            if let Some(t) = edit.cleared_at {
                ws::caption(
                    ui,
                    format!(
                        "显示自 {} 起的增量，设备计数器保持不变。",
                        duration(t as u32)
                    ),
                );
            }
            ui.columns(2, |col| {
                ws::block(&mut col[0], "net", |ui| {
                    ui.horizontal(|ui| {
                        heading(ui, "DroneCAN");
                        if let Some(c) = stats.network.get(&id).filter(|v| now - v.last <= 5.) {
                            age(ui, now - c.last);
                        }
                    });
                    if let Some(c) = stats.network.get(&id).filter(|v| now - v.last <= 5.) {
                        ui.spacing_mut().item_spacing.y = 2.;
                        stat_rows(ui, &NET_NAMES, &c.values(), edit.errors_only, &[0, 2]);
                    } else {
                        ws::caption(ui, "此节点最近 5 秒没有上报 Stats。");
                    }
                });
                ws::block(&mut col[1], "can", |ui| {
                    let ports = stats
                        .can
                        .iter()
                        .filter(|((n, _), c)| *n == id && now - c.last <= 5.)
                        .map(|(&(.., port), _)| port)
                        .collect::<Vec<_>>();
                    if !edit.port.is_some_and(|p| ports.contains(&p)) {
                        edit.port = ports.first().copied();
                    }
                    ui.horizontal_wrapped(|ui| {
                        heading(ui, "CAN 接口");
                        if let Some(port) = edit.port {
                            ComboBox::from_id_salt("can_port")
                                .width(86.)
                                .selected_text(format!("#{port}"))
                                .show_ui(ui, |ui| {
                                    for p in ports {
                                        ui.selectable_value(
                                            &mut edit.port,
                                            Some(p),
                                            format!("#{p}"),
                                        );
                                    }
                                });
                            if let Some(c) = stats.can.get(&(id, port)) {
                                age(ui, now - c.last);
                            }
                        }
                    });
                    if let Some(c) = edit.port.and_then(|p| stats.can.get(&(id, p))) {
                        ui.spacing_mut().item_spacing.y = 2.;
                        stat_rows(ui, &CAN_NAMES, &c.values(), edit.errors_only, &[0, 3, 6]);
                    } else {
                        ws::caption(ui, "此节点最近 5 秒没有上报 CanStats。");
                    }
                });
            });
        } else {
            ws::block(ui, "stats_wait", |ui| {
                empty(
                    ui,
                    ico::CHART_BAR,
                    "最近 5 秒没有节点上报统计",
                    "设备需发布 Stats 或 CanStats 才能显示节点自身的收发计数及错误类型。",
                );
            });
        }
        if inspect {
            self.inspect_panel_type("");
        }
    }

    pub(super) fn radio_page(&mut self, ui: &mut Ui) {
        let view = &mut self.panel_ui;
        let rc = &mut self.panels.rc;
        let now = self.monitor.now;
        if view.radio_channels == 0 {
            view.radio_channels = 16;
        }
        let selected = &mut view.telemetry.receiver;
        if !selected.is_some_and(|key| rc.inputs.contains_key(&key)) {
            *selected = rc.inputs.keys().next().copied();
        }
        ui.horizontal_wrapped(|ui| {
            heading(ui, "遥控输入");
            if let Some((id, rcid)) = *selected {
                ComboBox::from_id_salt("receiver")
                    .width(220.)
                    .selected_text(format!("节点 #{id}  ·  接收机 {rcid}"))
                    .show_ui(ui, |ui| {
                        for &(n, i) in rc.inputs.keys() {
                            ui.selectable_value(
                                selected,
                                Some((n, i)),
                                format!("节点 #{n}  ·  接收机 {i}"),
                            );
                        }
                    });
            }
            if !rc.inputs.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button("重置极值")
                        .on_hover_text("重置所有接收机的本地通道极值")
                        .clicked()
                    {
                        rc.reset_extremes();
                    }
                });
            }
        });
        let mut inspect = false;
        let receiver = selected.and_then(|key| rc.inputs.get(&key));
        if let (Some((id, rcid)), Some(rx)) = (*selected, receiver) {
            ws::block(ui, "rc_link", |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (label, color) = if rx.status & 2 != 0 {
                        ("失控保护", RED)
                    } else if now - rx.last > 5. {
                        ("数据过期", ORANGE)
                    } else if rx.status & 1 != 0 {
                        ("信号有效", INK)
                    } else {
                        ("状态未知", MUTED)
                    };
                    ws::tag(ui, label, color);
                    ui.label(format!("{} 路输入", rx.count));
                    age(ui, now - rx.last);
                    ui.separator();
                    ui.label(format!("信号质量   {} / 255", rx.quality));
                    ui.add(
                        ProgressBar::new(f32::from(rx.quality) / 255.)
                            .desired_width(114.)
                            .desired_height(10.)
                            .fill(INK),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button("Bind 记录")
                            .on_hover_text("只记录 ID，不向接收机发送配对命令")
                            .clicked()
                        {
                            view.rc_note =
                                format!("已记录节点 #{id} 的接收机 ID {rcid}，未发送配对命令。");
                        }
                    });
                });
                if !view.rc_note.is_empty() {
                    ws::caption(ui, &view.rc_note);
                }
            });
        } else {
            ws::block(ui, "rc_wait", |ui| {
                ui.horizontal(|ui| {
                    ws::tag(ui, "等待接收机", MUTED);
                    note(ui, "尚无通道数据，可预选显示路数。");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if protocol_link(ui, "查看 RCInput 报文") {
                            inspect = true;
                        }
                    });
                });
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("显示通道");
            for n in [8, 16, 32] {
                ui.selectable_value(&mut view.radio_channels, n, n.to_string());
            }
            ui.add(
                DragValue::new(&mut view.radio_channels)
                    .range(1..=32)
                    .suffix(" 路"),
            );
            if let Some(rx) = receiver
                && ui.button("按输入路数").clicked()
            {
                view.radio_channels = rx.count.clamp(1, 32);
            }
        });
        ws::caption(
            ui,
            "量程 950–2050 µs   ·   中线 1500 µs   ·   两端标记为历史极值，悬停查看精确值",
        );
        let half = view.radio_channels.div_ceil(2);
        ui.columns(2, |cols| {
            for (ci, col) in cols.iter_mut().enumerate() {
                col.spacing_mut().item_spacing.y = 3.;
                for i in ci * half..((ci + 1) * half).min(view.radio_channels) {
                    let channel = receiver.and_then(|rx| rx.channels[i]);
                    let (r, response) = col.allocate_exact_size(
                        vec2(
                            col.available_width(),
                            if col.available_width() < 430. {
                                31.
                            } else {
                                39.
                            },
                        ),
                        Sense::hover(),
                    );
                    let y = r.center().y;
                    let color = if channel.is_some() { INK } else { MUTED };
                    mono(col, r.left() + 4., y, format!("CH{:02}", i + 1), 16., color);
                    let track = rect(r.left() + 62., y - 5., r.width() - 135., 10.);
                    fill(col, track, 5, HOVER);
                    let pos = |v: u16| {
                        track.left() + track.width() * f32::from(v.clamp(950, 2050) - 950) / 1100.
                    };
                    let origin = pos(1500);
                    if let Some(ch) = channel {
                        let level = pos(ch.value);
                        fill(
                            col,
                            rect(
                                origin.min(level),
                                track.top(),
                                (level - origin).abs(),
                                track.height(),
                            ),
                            4,
                            INK,
                        );
                        for value in [ch.low, ch.high] {
                            line(col, pos(value), y - 9., pos(value), y + 9., ORANGE);
                        }
                        dot(col, pos2(level, y), 4.5, INK);
                        right(col, r.right() - 5., y, ch.value, 17., color);
                        response.on_hover_text(format!(
                            "CH{}  ·  最小 {}   当前 {}   最大 {} µs",
                            i + 1,
                            ch.low,
                            ch.value,
                            ch.high
                        ));
                    } else {
                        right(col, r.right() - 5., y, "—", 17., MUTED);
                    }
                    line(col, origin, y - 8., origin, y + 8., MUTED);
                }
            }
        });
        if inspect {
            self.inspect_panel_type("RCInput");
        }
    }
}
