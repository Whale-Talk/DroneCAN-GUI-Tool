use super::*;

impl App {
    pub(super) fn drive_page(&mut self, ui: &mut Ui, kind: Output) {
        let p = &mut self.panels;
        let d = &mut p.drive;
        let m = &mut self.monitor;
        let esc = kind == Output::Esc;
        let active = d.active() == Some(kind);
        let lock = d.locked_by(kind, m.now);
        let live = m.local.is_some();
        let confirm = &mut self.panel_ui.confirm;
        let focused = ui.input(|i| i.focused);
        if lock.is_some() || !live || !focused || self.setup {
            *confirm = None;
            if active {
                d.stop(m);
            }
        }
        ui.horizontal_wrapped(|ui| {
            heading(
                ui,
                if esc {
                    "电调控制"
                } else {
                    "执行器控制"
                },
            );
            ui.separator();
            if let Some(src) = lock {
                ui.colored_label(ORANGE, format!("监视模式 · 外部控制器 #{src}"));
            } else if !live {
                note(ui, "只读监视 · 连接后应用本地 ID 可发送");
            } else if active {
                ui.colored_label(
                    RED,
                    format!("正在广播 · {:.1} s 后停止", d.time_left(m.now)),
                );
            } else {
                note(ui, "监视模式 · 未发送控制指令");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        active,
                        Button::new(RichText::new("停止广播").color(WHITE)).fill(RED),
                    )
                    .clicked()
                {
                    d.stop(m);
                    *confirm = None;
                }
                if ui.button("全部归零").clicked() {
                    d.zero();
                    *confirm = None;
                }
                if active
                    && ui
                        .button("暂停")
                        .on_hover_text("停止输出，保留本地给定")
                        .clicked()
                {
                    d.pause(m);
                    *confirm = None;
                }
                if active && ui.button("续时 15 秒").clicked() {
                    d.extend(m.now);
                }
                if !active
                    && primary(
                        ui,
                        live && lock.is_none() && focused && !self.setup,
                        "准备广播",
                    )
                {
                    *confirm = Some(kind);
                }
            });
        });

        ui.add_enabled_ui(!active && lock.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("通道数");
                if esc {
                    let before = d.count;
                    if ui.add(DragValue::new(&mut d.count).range(4..=20)).changed() {
                        d.esc[d.count.min(before)..].fill(0);
                    }
                    ui.label("广播频率");
                    ui.add(
                        DragValue::new(&mut d.frequency)
                            .range(1..=500)
                            .suffix(" Hz"),
                    );
                    ui.checkbox(&mut d.also_hobbywing, "同时发送好盈");
                    ui.checkbox(&mut d.safety, "发送 Safety OFF");
                    ui.checkbox(&mut d.arming, "发送 Armed");
                } else {
                    let before = d.slots;
                    if ui.add(DragValue::new(&mut d.slots).range(4..=20)).changed() {
                        for ch in &mut d.actuator[d.slots.min(before)..] {
                            ch.enabled = false;
                            ch.position = 0.;
                        }
                    }
                    ui.label("发送间隔");
                    ui.add(
                        DragValue::new(&mut d.interval)
                            .speed(0.01)
                            .range(0.01..=9.9)
                            .suffix(" s"),
                    );
                    note(ui, "命令类型为归一化控制量，最多同时启用 15 路。");
                }
            });
        });
        if let Err(e) = d.check(kind) {
            ui.colored_label(ORANGE, e);
        }
        if confirm.is_some() {
            let mut warning =
                String::from("即将广播真实控制量，可能引发运动。仅限已拆桨并固定的台架。");
            if esc && d.safety {
                warning.push_str(" 将关闭安全开关。");
            }
            if esc && d.arming {
                warning.push_str(" 将发送解锁状态。");
            }
            ui.colored_label(RED, warning);
            ui.horizontal(|ui| {
                if primary(
                    ui,
                    d.check(kind).is_ok() && live && lock.is_none(),
                    "确认台架条件并广播 15 秒",
                ) {
                    if let Err(e) = d.start(kind, m) {
                        d.notice = e.into();
                    }
                    *confirm = None;
                }
                if ui.button("取消").clicked() {
                    *confirm = None;
                }
            });
        } else if !d.notice.is_empty() {
            note(ui, &d.notice);
        } else if esc {
            note(
                ui,
                "给定范围 −100% 至 100%。实际发送频率受界面刷新率和总线带宽限制。",
            );
        }
        ui.separator();

        ScrollArea::vertical()
            .id_salt("drive_rows")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                if esc {
                    let state = d.external.as_ref().filter(|s| m.now - s.time < 2.).cloned();
                    let external = state.as_ref();
                    let count = d.count.max(external.map_or(0, |s| s.command.len()));
                    grid(
                        ui,
                        "esc_controls",
                        &["序号", "归一化油门 / %", "原始指令", "操作"],
                        |ui| {
                            for i in 0..count {
                                ui.monospace(i.to_string());
                                if let Some(src) = external {
                                    if let Some(&raw) = src.command.get(i) {
                                        let percent = (raw as f32
                                            / if raw < 0 { 8192. } else { 8191. })
                                            * 100.;
                                        ui.label(format!("{percent:.2}%"));
                                        ui.monospace(raw.to_string());
                                        note(ui, format!("来自 #{}", src.id));
                                    } else {
                                        ui.label("—");
                                        ui.label("—");
                                        ui.label("—");
                                    }
                                } else {
                                    ui.scope(|ui| {
                                        ui.spacing_mut().slider_width = 270.;
                                        ui.add(Slider::new(&mut d.esc[i], -100..=100).suffix("%"));
                                    });
                                    ui.monospace(d.value(i).to_string());
                                    if ui.button("归零").clicked() {
                                        d.esc[i] = 0;
                                    }
                                }
                                ui.end_row();
                            }
                        },
                    );
                    let values = external.map_or_else(|| d.values(), |src| src.command.clone());
                    ui.monospace(format!("esc.RawCommand  cmd = {values:?}"));
                    ui.add_space(5.);
                    heading(ui, "电调反馈");
                    if d.esc_status.is_empty() && p.hobby.units.is_empty() {
                        note(ui, "等待 esc.Status 或好盈状态消息。");
                    } else {
                        grid(
                            ui,
                            "esc_feedback",
                            &[
                                "节点",
                                "序号",
                                "转速 / rpm",
                                "电压 / V",
                                "电流 / A",
                                "温度 / °C",
                                "功率",
                                "错误数",
                                "距今",
                            ],
                            |ui| {
                                for (&(source, index), s) in &d.esc_status {
                                    ui.monospace(format!("#{source}"));
                                    ui.monospace(index.to_string());
                                    ui.monospace(s.rpm.to_string());
                                    ui.monospace(format!("{:.2}", s.voltage));
                                    ui.monospace(format!("{:.2}", s.current));
                                    ui.monospace(format!("{:.1}", s.temperature));
                                    ui.monospace(format!("{}%", s.pct));
                                    ui.monospace(s.errors.to_string());
                                    age(ui, m.now - s.t);
                                    ui.end_row();
                                }
                                for (&id, s) in &p.hobby.units {
                                    ui.monospace(format!("#{id} (好盈)"));
                                    ui.label(display(s.throttle.and_then(|ch| ch.checked_sub(1))));
                                    ui.monospace(display(s.rpm));
                                    ui.monospace(volts(s.voltage));
                                    ui.monospace(volts(s.current));
                                    ui.monospace(display(s.temperature));
                                    ui.label("—");
                                    ui.label("—");
                                    age(ui, m.now - s.last);
                                    ui.end_row();
                                }
                            },
                        );
                    }
                } else {
                    grid(
                        ui,
                        "act_controls",
                        &["序号", "启用", "ID", "位置给定", "操作"],
                        |ui| {
                            for (index, ch) in d.actuator.iter_mut().take(d.slots).enumerate() {
                                ui.monospace(index.to_string());
                                ui.add_enabled(!active, Checkbox::without_text(&mut ch.enabled));
                                ui.add_enabled(!active, DragValue::new(&mut ch.id).range(0..=15));
                                ui.scope(|ui| {
                                    ui.spacing_mut().slider_width = 290.;
                                    ui.add_enabled(
                                        lock.is_none(),
                                        Slider::new(&mut ch.position, -1.0..=1.0)
                                            .step_by(0.001)
                                            .fixed_decimals(3),
                                    );
                                });
                                if ui.button("归零").clicked() {
                                    ch.position = 0.;
                                }
                                ui.end_row();
                            }
                        },
                    );
                    ui.monospace(format!(
                        "actuator.ArrayCommand  (ID, value) = {:?}",
                        d.act_values()
                    ));
                    ui.add_space(5.);
                    heading(ui, "执行器反馈");
                    if d.actuator_status.is_empty() {
                        note(ui, "等待 actuator.Status 消息。");
                    } else {
                        grid(
                            ui,
                            "act_feedback",
                            &["节点", "ID", "位置", "力", "速度", "功率", "距今"],
                            |ui| {
                                for (&(source, id), s) in &d.actuator_status {
                                    ui.monospace(format!("#{source}"));
                                    ui.monospace(id.to_string());
                                    ui.monospace(format!("{:.3}", s.position));
                                    ui.monospace(format!("{:.3}", s.force));
                                    ui.monospace(format!("{:.3}", s.speed));
                                    ui.monospace(if s.pct == 127 {
                                        "—".into()
                                    } else {
                                        format!("{}%", s.pct)
                                    });
                                    age(ui, m.now - s.t);
                                    ui.end_row();
                                }
                            },
                        );
                    }
                }
                ui.add_space(18.);
            });
    }

    pub(super) fn hobby_page(&mut self, ui: &mut Ui) {
        let hw = &mut self.panels.hobby;
        let edit = &mut self.panel_ui.hobby;
        let m = &mut self.monitor;
        ui.horizontal_wrapped(|ui| {
            heading(ui, "好盈电调");
            let live = m.local.is_some();
            if ui
                .add_enabled(live, Button::new("查询 ID 和配置"))
                .clicked()
            {
                hw.query(m);
            }
            ui.add_enabled(live, Checkbox::new(&mut hw.discovery, "每 500 ms 发现设备"));
            if !live {
                note(ui, "只读监视 · 应用本地 ID 后可查询和配置");
            }
        });
        if hw.units.is_empty() {
            note(ui, "等待 GetEscID、StatusMsg1 / 2 / 3 或 GetMajorConfig。");
        } else {
            grid(
                ui,
                "hw_table",
                &[
                    "节点",
                    "通道",
                    "rpm",
                    "电压 V",
                    "电流 A",
                    "温度 °C",
                    "方向",
                    "来源",
                    "MOS / 电容 / 电机",
                    "距今",
                ],
                |ui| {
                    for (&id, s) in &hw.units {
                        if ui
                            .selectable_label(edit.target == Some(id), format!("#{id}"))
                            .clicked()
                        {
                            edit.target = Some(id);
                            edit.pending = None;
                            edit.channel = s.throttle.unwrap_or(1).clamp(1, 32);
                            edit.new_id = id;
                            edit.ccw = s.ccw.unwrap_or(false);
                            edit.pwm = s.analog.unwrap_or(false);
                        }
                        ui.monospace(display(s.throttle));
                        ui.monospace(display(s.rpm));
                        ui.monospace(volts(s.voltage));
                        ui.monospace(volts(s.current));
                        ui.monospace(display(s.temperature));
                        ui.label(s.ccw.map_or("—", |b| if b { "CCW" } else { "CW" }));
                        ui.label(s.analog.map_or("—", |b| if b { "PWM" } else { "CAN" }));
                        ui.monospace(
                            s.temperatures.map_or("—".into(), |v| {
                                format!("{} / {} / {}", v[0], v[1], v[2])
                            }),
                        );
                        age(ui, m.now - s.last);
                        ui.end_row();
                    }
                },
            );
        }
        ui.separator();
        let Some(target) = edit.target else {
            note(ui, "选择表格中的节点编号后可更改设置。");
            return;
        };
        heading(ui, &format!("配置节点 #{target}"));
        let can_apply = m.local.is_some() && !hw.busy();
        ui.add_enabled_ui(can_apply && edit.pending.is_none(), |ui| {
            Grid::new("hw_settings").spacing([22., 9.]).show(ui, |ui| {
                ui.label("CAN 波特率");
                pick_u32(ui, "hw_baud", &mut edit.baud, &BAUDS);
                if ui.button("设置").clicked() {
                    edit.pending = Some(Setting::Baud(edit.baud));
                }
                ui.end_row();
                ui.label("油门通道");
                ui.add(DragValue::new(&mut edit.channel).range(1..=32));
                if ui.button("设置").clicked() {
                    edit.pending = Some(Setting::Throttle(edit.channel));
                }
                ui.end_row();
                ui.label("节点 ID");
                ui.add(DragValue::new(&mut edit.new_id).range(1..=127));
                if ui.button("设置").clicked() {
                    edit.pending = Some(Setting::Node(edit.new_id));
                }
                ui.end_row();
                ui.label("旋转方向");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut edit.ccw, false, "CW");
                    ui.selectable_value(&mut edit.ccw, true, "CCW");
                });
                if ui.button("设置").clicked() {
                    edit.pending = Some(Setting::CounterClockwise(edit.ccw));
                }
                ui.end_row();
                ui.label("油门来源");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut edit.pwm, false, "CAN");
                    ui.selectable_value(&mut edit.pwm, true, "PWM");
                });
                if ui.button("设置").clicked() {
                    edit.pending = Some(Setting::Pwm(edit.pwm));
                }
                ui.end_row();
                for (i, v) in edit.rates.iter_mut().enumerate() {
                    ui.label(format!("StatusMsg{} 频率", i + 1));
                    ComboBox::from_id_salt(("hw_rate", i))
                        .selected_text(format!("{v} Hz"))
                        .show_ui(ui, |ui| {
                            for rate in RATES {
                                ui.selectable_value(v, rate, format!("{rate} Hz"));
                            }
                        });
                    if ui.button("设置").clicked() {
                        edit.pending = Some(Setting::Rate(20050 + i as u16, *v));
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(setting) = edit.pending {
            ui.colored_label(
                RED,
                format!(
                    "将修改真实电调 #{target} · {}。请确认设备停转。",
                    setting.label()
                ),
            );
            ui.horizontal(|ui| {
                if primary(ui, can_apply, "确认写入") {
                    if let Err(e) = hw.apply(m, target, setting) {
                        hw.notice = e.into();
                    }
                    edit.pending = None;
                }
                if ui.button("取消").clicked() {
                    edit.pending = None;
                }
            });
        }
        if !hw.notice.is_empty() {
            ui.label(&hw.notice);
        }
    }
}

fn display<T: ToString>(value: Option<T>) -> String {
    value.map_or("—".into(), |v| v.to_string())
}
fn volts(value: Option<f32>) -> String {
    value.map_or("—".into(), |v| format!("{v:.1}"))
}

pub(super) struct HobbyUi {
    target: Option<u8>,
    baud: u32,
    channel: u8,
    new_id: u8,
    ccw: bool,
    pwm: bool,
    rates: [u16; 3],
    pub(super) pending: Option<Setting>,
}
impl Default for HobbyUi {
    fn default() -> Self {
        Self {
            target: None,
            baud: 1_000_000,
            channel: 1,
            new_id: 1,
            ccw: false,
            pwm: false,
            rates: [50, 10, 10],
            pending: None,
        }
    }
}
