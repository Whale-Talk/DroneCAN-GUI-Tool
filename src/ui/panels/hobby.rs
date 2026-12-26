use super::*;
use crate::ui::workspace as ws;

const OPTIONS: [&str; 8] = [
    "CAN 波特率",
    "油门通道",
    "节点 ID",
    "旋转方向",
    "油门来源",
    "StatusMsg1 频率",
    "StatusMsg2 频率",
    "StatusMsg3 频率",
];

pub(super) struct HobbyUi {
    target: Option<u8>,
    baud: u32,
    channel: u8,
    new_id: u8,
    ccw: bool,
    pwm: bool,
    rates: [u16; 3],
    field: usize,
    online_only: bool,
    query: String,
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
            field: 0,
            online_only: false,
            query: String::new(),
            pending: None,
        }
    }
}

fn display<T: ToString>(v: Option<T>) -> String {
    v.map_or("—".into(), |v| v.to_string())
}
fn volts(v: Option<f32>) -> String {
    v.map_or("—".into(), |v| format!("{v:.1}"))
}
fn direction(ccw: bool) -> &'static str {
    if ccw { "逆时针 CCW" } else { "顺时针 CW" }
}
fn source(pwm: bool) -> &'static str {
    if pwm { "PWM" } else { "CAN" }
}

impl HobbyUi {
    fn setting(&self) -> Setting {
        match self.field {
            0 => Setting::Baud(self.baud),
            1 => Setting::Throttle(self.channel),
            2 => Setting::Node(self.new_id),
            3 => Setting::CounterClockwise(self.ccw),
            4 => Setting::Pwm(self.pwm),
            i => Setting::Rate(20050 + (i - 5) as u16, self.rates[i - 5]),
        }
    }
    fn editor(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt("hw_field")
                .width(204.)
                .selected_text(OPTIONS[self.field])
                .show_ui(ui, |ui| {
                    for (i, label) in OPTIONS.iter().enumerate() {
                        if i == 3 || i == 5 {
                            ui.separator();
                        }
                        ui.selectable_value(&mut self.field, i, *label);
                    }
                });
            match self.field {
                0 => pick_u32(ui, "hw_baud", &mut self.baud, &BAUDS),
                1 => {
                    ui.add(
                        DragValue::new(&mut self.channel)
                            .range(1..=32)
                            .prefix("通道 "),
                    );
                }
                2 => {
                    ui.add(DragValue::new(&mut self.new_id).range(1..=127).prefix("#"));
                }
                3 => {
                    ui.selectable_value(&mut self.ccw, false, "顺时针 CW");
                    ui.selectable_value(&mut self.ccw, true, "逆时针 CCW");
                }
                4 => {
                    ui.selectable_value(&mut self.pwm, false, "CAN");
                    ui.selectable_value(&mut self.pwm, true, "PWM");
                }
                i => {
                    let rate = &mut self.rates[i - 5];
                    ComboBox::from_id_salt(("hw_rate", i))
                        .width(122.)
                        .selected_text(format!("{rate} Hz"))
                        .show_ui(ui, |ui| {
                            for opt in RATES {
                                ui.selectable_value(rate, opt, format!("{opt} Hz"));
                            }
                        });
                }
            }
        });
    }
}

impl App {
    pub(super) fn hobby_page(&mut self, ui: &mut Ui) {
        let hw = &mut self.panels.hobby;
        let edit = &mut self.panel_ui.hobby;
        let m = &mut self.monitor;
        let live = m.local.is_some();
        let fresh = hw.units.values().filter(|s| m.now - s.last <= 5.).count();
        ui.horizontal_wrapped(|ui| {
            heading(ui, "好盈电调");
            ws::tag(
                ui,
                &format!("{} 台近期有数据", fresh),
                if fresh > 0 { ws::OK } else { MUTED },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ws::action(ui, live, "查询 ID 和配置", true).clicked() {
                    hw.query(m);
                }
                ui.add_enabled(live, Checkbox::new(&mut hw.discovery, "每 500 ms 查询"));
            });
        });
        if !live {
            ws::caption(
                ui,
                "当前只读。可查看设备上报的状态，连接设备并应用本地 ID 后可主动查询或修改。",
            );
        }
        if hw.units.is_empty() {
            let mut inspect = None;
            ws::block(ui, "hw_empty", |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(52., 52.), Sense::hover());
                    dot(ui, r.center(), 25., LIGHT);
                    center(ui, r.center(), ico::ENGINE, 27., MUTED);
                    ui.vertical(|ui| {
                        heading(ui, "尚未发现好盈电调");
                        note(
                            ui,
                            "请检查设备是否发布好盈专用报文。可按下列类型直接筛选总线记录。",
                        );
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    for (name, q) in [
                        ("电调 ID", "GetEscID"),
                        ("状态消息", "StatusMsg"),
                        ("主配置", "GetMajorConfig"),
                    ] {
                        if ui
                            .button(format!("{name}  {}", ico::ARROW_UP_RIGHT))
                            .on_hover_text(q)
                            .clicked()
                        {
                            inspect = Some(q);
                        }
                    }
                });
            });

            let standard = &self.panels.drive.esc_status;
            if !standard.is_empty() {
                ws::block(ui, "hw_standard", |ui| {
                    ui.horizontal(|ui| {
                        heading(ui, "已收到标准电调反馈");
                        ws::tag(ui, "esc.Status", MUTED);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(format!("查看报文  {}", ico::ARROW_UP_RIGHT))
                                .clicked()
                            {
                                inspect = Some("esc.Status");
                            }
                        });
                    });
                    note(
                        ui,
                        "这些节点上报了通用电调数据。仅凭标准报文无法确认品牌或写入好盈配置。",
                    );
                    grid(
                        ui,
                        "standard_esc",
                        &[
                            "节点",
                            "序号",
                            "转速 rpm",
                            "电压 V",
                            "电流 A",
                            "温度 °C",
                            "距今",
                        ],
                        |ui| {
                            for (&(id, index), s) in standard {
                                ui.monospace(format!("#{id}"));
                                ui.monospace(index.to_string());
                                ui.monospace(s.rpm.to_string());
                                ui.monospace(format!("{:.2}", s.voltage));
                                ui.monospace(format!("{:.2}", s.current));
                                ui.monospace(format!("{:.1}", s.temperature));
                                age(ui, m.now - s.t);
                                ui.end_row();
                            }
                        },
                    );
                });
            }
            if let Some(filter) = inspect {
                self.navigate(1);
                self.filter = filter.into();
            }
            return;
        }

        let can_apply = live && !hw.busy();
        let mut change = None;
        ui.columns(2, |cols| {
            ws::block(&mut cols[0], "hw_devices", |ui| {
                ui.horizontal_wrapped(|ui| {
                    heading(ui, "选择设备");
                    ui.checkbox(&mut edit.online_only, "仅最近 5 秒");
                });
                ui.add(
                    TextEdit::singleline(&mut edit.query)
                        .desired_width(ui.available_width() - 15.)
                        .hint_text("搜索节点 ID 或油门通道"),
                );
                let q = edit.query.trim().trim_start_matches('#').to_owned();
                let mut visible = 0;
                ScrollArea::vertical()
                    .id_salt("hw_list")
                    .max_height(165.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        for (&id, s) in &hw.units {
                            let stale =
                                s.rpm_at.is_some_and(|at| m.now - at >= 5.) || m.now - s.last > 5.;
                            if edit.online_only && stale {
                                continue;
                            }
                            if !q.is_empty()
                                && !id.to_string().contains(&q)
                                && s.throttle.is_none_or(|ch| !ch.to_string().contains(&q))
                            {
                                continue;
                            }
                            visible += 1;
                            let (r, res) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 48.),
                                Sense::click(),
                            );
                            let selected = edit.target == Some(id);
                            if selected || res.hovered() {
                                fill(ui, r, 8, if selected { HOVER } else { LIGHT });
                            }
                            let y = r.center().y;
                            if selected {
                                fill(ui, rect(r.left(), r.top() + 6., 3., 36.), 2, INK);
                            }
                            strong(ui, r.left() + 14., y, format!("#{id}"), 17., INK);
                            text(
                                ui,
                                r.left() + 80.,
                                y,
                                format!("通道 {}", display(s.throttle)),
                                16.,
                                TEXT,
                            );
                            right(
                                ui,
                                r.right() - 16.,
                                y,
                                if stale {
                                    "已过期".into()
                                } else {
                                    format!("{} rpm", display(s.rpm))
                                },
                                15.,
                                if stale { ORANGE } else { TEXT },
                            );
                            if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                // 更换节点时同时撤销上次的确认，并使用新设备的已知配置。
                                edit.target = Some(id);
                                edit.pending = None;
                                edit.channel = s.throttle.unwrap_or(1).clamp(1, 32);
                                edit.new_id = id;
                                edit.ccw = s.ccw.unwrap_or(false);
                                edit.pwm = s.analog.unwrap_or(false);
                                edit.baud = BAUDS[0];
                                edit.rates = [50, 10, 10];
                            }
                        }
                    });
                if visible == 0 {
                    ws::caption(ui, "没有匹配的设备。");
                    if ui.button("清除筛选").clicked() {
                        edit.query.clear();
                        edit.online_only = false;
                    }
                }
            });
            ws::block(&mut cols[1], "hw_detail", |ui| {
                let Some((id, s)) = edit.target.and_then(|n| hw.units.get(&n).map(|s| (n, s)))
                else {
                    heading(ui, "实时反馈");
                    ws::caption(ui, "从左侧选择一台设备即可查看电压、电流、温度及当前方向。");
                    return;
                };
                ui.horizontal_wrapped(|ui| {
                    heading(ui, &format!("节点 #{id}"));
                    ws::tag(ui, &format!("通道 {}", display(s.throttle)), INK);
                    age(ui, m.now - s.last);
                });
                let rpm = s.rpm_at.is_some_and(|at| m.now - at < 5.);
                let power = s.power_at.is_some_and(|at| m.now - at < 5.);
                ui.columns(3, |c| {
                    ws::metric(&mut c[0], "转速", display(s.rpm.filter(|_| rpm)), "rpm");
                    ws::metric(&mut c[1], "电压", volts(s.voltage.filter(|_| power)), "V");
                    ws::metric(&mut c[2], "电流", volts(s.current.filter(|_| power)), "A");
                });
                if s.rpm_at.is_some() && !rpm {
                    ui.colored_label(ORANGE, "转速反馈超时");
                }
                if s.power_at.is_some() && !power {
                    ui.colored_label(ORANGE, "电压和电流反馈超时");
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(s.ccw.map_or("方向未知", direction));
                    ui.separator();
                    ui.label(s.analog.map_or("来源未知", source));
                    ui.separator();
                    ui.label(format!("{} °C", display(s.temperature.filter(|_| power))));
                });
                if let Some([mos, cap, motor]) = s
                    .temperatures
                    .filter(|_| s.temperatures_at.is_some_and(|at| m.now - at < 5.))
                {
                    ws::caption(
                        ui,
                        format!("MOS {mos} °C  ·  电容 {cap} °C  ·  电机 {motor} °C"),
                    );
                } else {
                    ws::caption(ui, "暂无 MOS、电容和电机温度。");
                }
            });
        });
        if let Some(target) = edit.target
            && let Some(s) = hw.units.get(&target)
        {
            ws::block(ui, "hw_edit", |ui| {
                ui.horizontal_wrapped(|ui| {
                    heading(ui, &format!("修改节点 #{target}"));
                    if m.now - s.last > 5. {
                        ws::tag(ui, "数据已过期，请重新查询", ORANGE);
                    }
                    if hw.busy() {
                        ws::tag(ui, "正在等待回复", ORANGE);
                    }
                });
                if let Some(setting) = edit.pending {
                    ui.label(
                        RichText::new(format!("#{target}   →   {}", setting.label()))
                            .size(18.)
                            .strong(),
                    );
                    ui.colored_label(
                        RED,
                        "即将修改真实电调。请确认设备已停转，目标节点和设置值无误。",
                    );
                    ui.horizontal_wrapped(|ui| {
                        if primary(ui, can_apply, "确认写入") {
                            change = Some((target, setting));
                            edit.pending = None;
                        }
                        if ui.button("返回编辑").clicked() {
                            edit.pending = None;
                        }
                    });
                } else {
                    ui.add_enabled_ui(can_apply, |ui| edit.editor(ui));
                    ui.horizontal_wrapped(|ui| {
                        if primary(ui, can_apply, "核对设置") {
                            edit.pending = Some(edit.setting());
                        }
                        note(
                            ui,
                            match edit.field {
                                0 => "当前波特率未上报。更改后可能需要按新速率重新连接。",
                                1 => "可选通道 1–32，保留当前节点 ID。",
                                2 => "保留当前油门通道。请选择未使用的节点 ID。",
                                3 => "方向按上报状态显示，修改前请确认电调停转。",
                                4 => "切换来源前请确认对应控制信号。",
                                _ => "频率为待写值，0 Hz 表示停发所选状态消息。",
                            },
                        );
                    });
                }
            });
        }
        if let Some((target, setting)) = change
            && let Err(e) = hw.apply(m, target, setting)
        {
            hw.notice = e.into();
        }
        if !hw.notice.is_empty() {
            ui.label(&hw.notice);
        }
    }
}
