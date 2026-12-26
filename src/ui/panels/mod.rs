//! 专用设备工作区。面板选择只更改显示；控制输出必须单独确认。
mod controls;
mod telemetry;
mod tools;
use super::*;
use dronecan_gui_tool::panels::{BAUDS, Output, RATES, Setting};

const TABS: [&str; 8] = [
    "电调",
    "执行器",
    "RTK",
    "串口转发",
    "通信统计",
    "RemoteID",
    "好盈电调",
    "遥控器",
];

#[derive(Default)]
pub(super) struct PanelUi {
    tab: usize,
    confirm: Option<Output>,
    radio_channels: usize,
    rc_note: String,
    serial: tools::SerialUi,
    remote: tools::RemoteUi,
    hobby: controls::HobbyUi,
}

impl App {
    /// 与原版 Panels 菜单顺序一致。切换到另一个面板前撤销输出授权。
    pub(super) fn panel_shortcuts(&mut self, ctx: &Context) {
        if self.setup || ctx.wants_keyboard_input() {
            return;
        }
        let key = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
        ];
        if let Some(chosen) = ctx.input_mut(|i| {
            key.iter()
                .position(|k| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, *k))
        }) {
            self.navigate(6);
            if self.panel_ui.tab != chosen {
                self.panels.leave(&mut self.monitor);
                self.panel_ui.cancel_pending();
                self.panel_ui.tab = chosen;
            }
        }
    }
    pub(super) fn panels_page(&mut self, ui: &mut Ui, r: Rect) {
        let mut chosen = self.panel_ui.tab;
        let pad = 16.;
        let width = (r.width() - pad * 2.) / TABS.len() as f32;
        line(
            ui,
            r.left(),
            r.top() + 51.,
            r.right(),
            r.top() + 51.,
            BORDER,
        );
        for (i, label) in TABS.iter().enumerate() {
            let tab = rect(r.left() + pad + i as f32 * width, r.top(), width, 51.);
            let res =
                hit(ui, tab, ("equipment", i)).on_hover_text(format!("Ctrl + Shift + {}", i + 1));
            if res.clicked() {
                chosen = i
            }
            if res.hovered() {
                fill(ui, tab.shrink2(vec2(3., 6.)), 20, LIGHT);
            }
            let active = chosen == i;
            if active {
                fill(
                    ui,
                    rect(tab.center().x - 19., tab.bottom() - 3., 38., 3.),
                    2,
                    INK,
                );
            }
            center(
                ui,
                tab.center(),
                label,
                15.,
                if active { INK } else { MUTED },
            );
        }
        if self.panel_ui.tab != chosen {
            self.panels.leave(&mut self.monitor);
            self.panel_ui.cancel_pending();
            self.panel_ui.tab = chosen;
        }
        let bounds = rect(
            r.left() + 22.,
            r.top() + 67.,
            r.width() - 44.,
            r.height() - 73.,
        );
        let mut body = ui.new_child(
            UiBuilder::new()
                .id_salt(("equipment_page", chosen))
                .max_rect(bounds),
        );
        body.set_clip_rect(bounds);
        body.spacing_mut().item_spacing = vec2(11., 9.);
        body.spacing_mut().button_padding = vec2(11., 6.);
        body.style_mut().visuals.widgets.inactive.weak_bg_fill = WHITE;
        body.style_mut().visuals.widgets.inactive.bg_stroke =
            Stroke::new(1_f32, Color32::from_gray(209));
        body.style_mut().visuals.widgets.inactive.corner_radius = CornerRadius::same(14);
        // 零输出与停止按钮始终保留在表格滚动区域之外。
        if chosen <= 1 {
            self.drive_page(
                &mut body,
                if chosen == 0 {
                    Output::Esc
                } else {
                    Output::Actuator
                },
            );
            return;
        }
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(&mut body, |ui| {
                match chosen {
                    2 => self.rtk_page(ui),
                    3 => self.serial_page(ui),
                    4 => self.stats_page(ui),
                    5 => self.remote_page(ui),
                    6 => self.hobby_page(ui),
                    7 => self.radio_page(ui),
                    _ => unreachable!(),
                }
                ui.add_space(15.);
            });
    }
}

impl PanelUi {
    pub(super) fn cancel_pending(&mut self) {
        self.confirm = None;
        self.remote.confirm = false;
        self.hobby.pending = None;
    }
}

fn heading(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(FontId::new(17., FontFamily::Name(STRONG.into())))
            .color(INK),
    );
}

fn note(ui: &mut Ui, s: impl ToString) {
    ui.label(RichText::new(s.to_string()).size(13.).color(MUTED));
}
fn primary(ui: &mut Ui, enabled: bool, label: &str) -> bool {
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(label).color(WHITE))
            .fill(INK)
            .stroke(Stroke::NONE)
            .corner_radius(18),
    )
    .clicked()
}

fn grid(ui: &mut Ui, key: &str, names: &[&str], f: impl FnOnce(&mut Ui)) {
    ScrollArea::horizontal()
        .id_salt(("grid", key))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            Grid::new(("table", key))
                .striped(true)
                .min_row_height(29.)
                .spacing([20., 6.])
                .show(ui, |ui| {
                    for label in names {
                        ui.label(RichText::new(*label).size(13.).color(MUTED));
                    }
                    ui.end_row();
                    f(ui);
                });
        });
}

fn choose_node(ui: &mut Ui, id: &str, m: &Monitor, dst: &mut u8) {
    ui.label("目标节点");
    ui.add(DragValue::new(dst).range(1..=127));
    ComboBox::from_id_salt(id)
        .width(223.)
        .selected_text(m.nodes.get(dst).map_or("选择在线节点", |n| n.label()))
        .show_ui(ui, |ui| {
            for (&key, n) in &m.nodes {
                if n.online(m.now) {
                    ui.selectable_value(dst, key, format!("#{key}  {}", n.label()));
                }
            }
        });
}

fn age(ui: &mut Ui, age: f64) {
    ui.label(
        RichText::new(format!("{:.1} s", age.max(0.))).color(if age > 5. { ORANGE } else { MUTED }),
    );
}
fn speed(ui: &mut Ui, rate: &dronecan_gui_tool::panels::Rate, now: f64) {
    ui.monospace(rate.hz(now).map_or("—".into(), |v| format!("{v:.1}")));
    age(ui, now - rate.last);
}
fn pick_u32(ui: &mut Ui, id: &str, value: &mut u32, values: &[u32]) {
    let name = |v: u32| {
        if v == 0 {
            "不更改".to_owned()
        } else {
            v.to_string()
        }
    };
    ComboBox::from_id_salt(id)
        .width(118.)
        .selected_text(name(*value))
        .show_ui(ui, |ui| {
            for &opt in values {
                ui.selectable_value(value, opt, name(opt));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_loss_and_navigation_cancel_an_offline_simulated_command() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.replay.paused = true;
        app.navigate(6);
        assert!(app.link.is_none());
        assert!(app.monitor.activate(127));
        for focus_loss in [true, false] {
            app.panels.drive.esc[1] = 10;
            app.panels.drive.start(Output::Esc, &app.monitor).unwrap();
            app.panels.tick(&mut app.monitor);
            app.monitor.pending.clear();
            if focus_loss {
                let raw = RawInput {
                    focused: false,
                    screen_rect: Some(rect(0., 0., 1040., 730.)),
                    ..Default::default()
                };
                let _ = ctx.run(raw, |c| app.draw(c));
            } else {
                app.navigate(0);
            }
            assert!(app.panels.drive.active().is_none());
            assert_eq!(app.panels.drive.esc, [0; 20]);
            assert_eq!(app.monitor.pending.len(), 1);
            assert_eq!(app.monitor.pending[0].data[..7], [0; 7]);
            assert!(app.link.is_none());
        }
    }

    #[test]
    fn tabs_and_keys_leave_every_passive_view_offline() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        let keys = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
        ];
        let render = |app: &mut App, events: Vec<Event>, w: f32| {
            let raw = RawInput {
                screen_rect: Some(rect(0., 0., w, 730.)),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |c| app.draw(c));
        };
        render(&mut app, vec![], 1040.);
        for (i, key) in keys.into_iter().enumerate() {
            let key_event = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::CTRL | Modifiers::SHIFT,
            };
            render(&mut app, vec![key_event(true)], 1040.);
            render(&mut app, vec![key_event(false)], 1040.);
            assert_eq!((app.page, app.panel_ui.tab), (6, i));
            assert!(
                app.monitor.pending.is_empty()
                    && app.link.is_none()
                    && !app.panels.serial.listening()
            );
            assert!(app.panels.drive.active().is_none());
        }
        render(&mut app, vec![], 1380.);
        let pos = pos2(572., 93.);
        for pressed in [true, false] {
            render(
                &mut app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::default(),
                    },
                ],
                1380.,
            );
        }
        assert_eq!(app.panel_ui.tab, 2);
        assert!(app.panels.nav.fixes.contains_key(&42));
        assert!(app.panels.drive.esc_status.contains_key(&(51, 0)));
    }
}
