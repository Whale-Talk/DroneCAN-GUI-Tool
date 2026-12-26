use super::*;
use dronecan_gui_tool::panels::{CAN_NAMES, NET_NAMES};

impl App {
    pub(super) fn rtk_page(&mut self, ui: &mut Ui) {
        let nav = &self.panels.nav;
        let now = self.monitor.now;
        heading(ui, "GNSS 定位  /  Fix2");
        if nav.fixes.is_empty() {
            note(ui, "等待 Fix2 报文。");
        } else {
            grid(
                ui,
                "rtk_fix",
                &["节点", "定位状态", "参与解算卫星", "频率 Hz", "距今"],
                |ui| {
                    for (&id, f) in &nav.fixes {
                        ui.monospace(format!("#{id}"));
                        ui.label(f.label());
                        ui.monospace(f.sats.to_string());
                        speed(ui, &f.rate, now);
                        ui.end_row();
                    }
                },
            );
        }
        ui.separator();
        heading(ui, "相对航向  /  RelPosHeading");
        if nav.headings.is_empty() {
            note(ui, "等待相对位置与航向消息。");
        } else {
            grid(
                ui,
                "rtk_head",
                &[
                    "节点",
                    "航向 °",
                    "航向精度 °",
                    "距离 m",
                    "相对向下 m",
                    "频率 Hz",
                    "距今",
                ],
                |ui| {
                    for (&id, h) in &nav.headings {
                        ui.monospace(format!("#{id}"));
                        ui.monospace(format!("{:.2}", h.angle));
                        ui.monospace(h.accuracy.map_or("—".into(), |v| format!("{v:.2}")));
                        ui.monospace(format!("{:.3}", h.distance));
                        ui.monospace(format!("{:.3}", h.down));
                        speed(ui, &h.rate, now);
                        ui.end_row();
                    }
                },
            );
        }
        for (moving, title) in [
            (true, "移动基线  /  MovingBaselineData"),
            (false, "RTCM 差分流  /  RTCMStream"),
        ] {
            ui.separator();
            heading(ui, title);
            if nav.rtcm.keys().all(|(_, kind, _, _)| *kind != moving) {
                note(ui, "等待完整的 RTCM 3 数据包。");
            } else {
                grid(
                    ui,
                    title,
                    &["节点", "RTCM ID", "包长 B", "累计包数", "频率 Hz", "距今"],
                    |ui| {
                        for (&(id, kind, msg, len), rate) in &nav.rtcm {
                            if kind != moving {
                                continue;
                            }
                            ui.monospace(format!("#{id}"));
                            ui.monospace(msg.to_string());
                            ui.monospace(len.to_string());
                            ui.monospace(rate.samples.to_string());
                            speed(ui, rate, now);
                            ui.end_row();
                        }
                    },
                );
            }
        }
        if nav.bad_crc > 0 {
            ui.colored_label(
                ORANGE,
                format!("已丢弃 {} 个 RTCM 校验失败的数据包", nav.bad_crc),
            );
        }
    }
    pub(super) fn stats_page(&mut self, ui: &mut Ui) {
        let stats = &mut self.panels.stats;
        let now = self.monitor.now;
        ui.horizontal_wrapped(|ui| {
            heading(ui, "节点通信统计");
            if ui.button("清零本地统计").clicked() {
                stats.clear();
            }
            note(ui, "以收到的计数器为基准，超过 5 秒未更新的条目隐藏。");
        });
        ui.separator();
        heading(ui, "DroneCAN  /  Stats");
        if !stats.network.values().any(|c| now - c.last <= 5.) {
            note(ui, "暂无 Stats 消息。");
        } else {
            let mut names = vec!["节点"];
            names.extend(NET_NAMES);
            grid(ui, "dronecan_stats", &names, |ui| {
                for (&id, c) in &stats.network {
                    if now - c.last > 5. {
                        continue;
                    }
                    ui.monospace(format!("#{id}"));
                    for v in c.values() {
                        ui.monospace(v.to_string());
                    }
                    ui.end_row();
                }
            });
        }
        ui.separator();
        heading(ui, "CAN 接口  /  CanStats");
        if !stats.can.values().any(|c| now - c.last <= 5.) {
            note(ui, "暂无 CanStats 消息。");
        } else {
            let mut names = vec!["节点", "接口"];
            names.extend(CAN_NAMES);
            grid(ui, "dronecan_can_stats", &names, |ui| {
                for (&(id, port), c) in &stats.can {
                    if now - c.last > 5. {
                        continue;
                    }
                    ui.monospace(format!("#{id}"));
                    ui.monospace(port.to_string());
                    for v in c.values() {
                        ui.monospace(v.to_string());
                    }
                    ui.end_row();
                }
            });
        }
    }

    pub(super) fn radio_page(&mut self, ui: &mut Ui) {
        let view = &mut self.panel_ui;
        let rc = &mut self.panels.rc;
        if view.radio_channels == 0 {
            view.radio_channels = 16;
        }
        ui.horizontal_wrapped(|ui| {
            heading(ui, "遥控输入");
            ui.label("显示通道");
            ui.add(DragValue::new(&mut view.radio_channels).range(1..=32));
            if ui.button("重置极值").clicked() {
                rc.reset_extremes();
            }
            note(ui, "中心 1500 µs · 显示范围 950–2050 µs");
        });
        if !view.rc_note.is_empty() {
            note(ui, &view.rc_note);
        }
        if rc.inputs.is_empty() {
            note(ui, "等待 dronecan.sensors.rc.RCInput。");
        }
        for (&(id, rcid), rx) in &rc.inputs {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("节点 #{id}   ·   接收机 {rcid}"));
                if rx.status & 2 != 0 {
                    ui.colored_label(RED, "失控保护");
                } else if rx.status & 1 != 0 {
                    ui.label("信号有效");
                } else {
                    ui.label("状态未知");
                }
                ui.label(format!("{} 路", rx.count));
                ui.label(format!("质量 {}", rx.quality));
                ui.add(
                    ProgressBar::new(f32::from(rx.quality) / 255.)
                        .desired_width(100.)
                        .fill(INK),
                );
                age(ui, self.monitor.now - rx.last);
                if ui
                    .button("Bind 记录")
                    .on_hover_text("原版仅记录接收机 ID，不发送配对命令")
                    .clicked()
                {
                    view.rc_note = format!(
                        "Bind RC ID: {rcid} · 节点 #{id}。与原版一致，仅记录 ID，不发送配对命令。"
                    );
                }
            });
            ScrollArea::horizontal()
                .id_salt(("rc", id, rcid))
                .show(ui, |ui| {
                    let width = (ui.available_width() / view.radio_channels as f32).clamp(48., 72.);
                    let (r, _) = ui.allocate_exact_size(
                        vec2(width * view.radio_channels as f32, 203.),
                        Sense::hover(),
                    );
                    for (i, &c) in rx.channels.iter().take(view.radio_channels).enumerate() {
                        let x = r.left() + width * (i as f32 + 0.5);
                        let y = r.top() + 79.;
                        let track = rect(x - 6., y - 54., 12., 108.);
                        fill(ui, track, 3, LIGHT);
                        let dim = if c.is_some() { INK } else { MUTED };
                        if let Some(channel) = c {
                            let position =
                                |v: u16| y - (v.clamp(950, 2050) as f32 - 1500.) * (54. / 550.);
                            let level = position(channel.value);
                            fill(
                                ui,
                                rect(x - 6., y.min(level), 12., (level - y).abs()),
                                2,
                                INK,
                            );
                            for pos in [position(channel.low), position(channel.high)] {
                                line(ui, x - 9., pos, x + 9., pos, ORANGE);
                            }
                            center(ui, pos2(x, y - 69.), channel.high, 11., MUTED);
                            center(ui, pos2(x, y + 69.), channel.low, 11., MUTED);
                        }
                        line(ui, x - 8., y, x + 8., y, MUTED);
                        center(ui, pos2(x, y + 88.), format!("CH{}", i + 1), 12., dim);
                        center(
                            ui,
                            pos2(x, y + 108.),
                            c.map_or("—".into(), |v| v.value.to_string()),
                            13.,
                            dim,
                        );
                    }
                });
        }
    }
}
