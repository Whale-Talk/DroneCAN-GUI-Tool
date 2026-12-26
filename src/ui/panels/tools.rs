use super::*;
use crate::ui::workspace as ws;
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
};

pub(super) struct SerialUi {
    node: u8,
    device: i8,
    port: u16,
    lan: bool,
    only_cfg: bool,
}
impl Default for SerialUi {
    fn default() -> Self {
        Self {
            node: 0,
            device: -1,
            port: 2001,
            lan: false,
            only_cfg: false,
        }
    }
}

#[derive(Default)]
pub(super) struct RemoteUi {
    node: u8,
    key: Option<PathBuf>,
    command: String,
    pub(super) confirm: bool,
}

// 仅首次进入时沿用节点监视页的选择。用户手动填写 ID 后，即使节点暂时过期也不跳转。
fn initial_target(m: &Monitor, selected: u8, node: &mut u8) {
    if *node == 0 {
        *node = if m.nodes.get(&selected).is_some_and(|n| n.online(m.now)) {
            selected
        } else {
            m.nodes
                .values()
                .find(|n| n.online(m.now))
                .map_or(1, |n| n.id)
        };
    }
}
fn target_row(
    ui: &mut Ui,
    id: &str,
    m: &Monitor,
    node: &mut u8,
    selected: u8,
    editable: bool,
    connected: bool,
) {
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(editable, |ui| {
            ui.horizontal(|ui| {
                choose_node(ui, id, m, node);
                if selected != *node
                    && m.nodes.get(&selected).is_some_and(|n| n.online(m.now))
                    && ui
                        .button(format!("使用 #{selected}"))
                        .on_hover_text("使用节点监视页选中的节点")
                        .clicked()
                {
                    *node = selected;
                }
            });
        });
        let (label, color) = if !connected {
            ("离线查看", MUTED)
        } else if Some(*node) == m.local {
            ("本地节点", ORANGE)
        } else if m.nodes.get(node).is_some_and(|n| n.online(m.now)) {
            ("节点在线", ws::OK)
        } else {
            ("未收到近期心跳", MUTED)
        };
        ws::tag(ui, label, color);
    });
}

fn line_item(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        note(ui, label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.monospace(value);
        });
    });
}

fn route(ui: &mut Ui, node: u8, device: i8, endpoint: &str, active: bool, client: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.), Sense::hover());
    let cy = r.center().y;
    let x1 = r.left() + 23.;
    let x2 = r.right() - 23.;
    let mid = r.center().x;
    let uart = if device == -1 {
        "自动选择 UART".to_string()
    } else {
        format!("UART {device}")
    };
    for (x, icon) in [(x1, ico::MONITOR), (x2, ico::CPU)] {
        dot(ui, pos2(x, cy), 22., INK);
        center(ui, pos2(x, cy), icon, 23., WHITE);
    }
    strong(ui, x1 + 35., cy - 11., endpoint, 17., INK);
    text(ui, x1 + 35., cy + 13., "TCP 监听地址", 14., MUTED);
    right(
        ui,
        x2 - 35.,
        cy - 11.,
        format!("DroneCAN  #{node}"),
        17.,
        INK,
    );
    right(ui, x2 - 35., cy + 13., uart, 14., MUTED);
    let color = if client { ws::OK } else { MUTED };
    line(ui, x1 + 212., cy, mid - 71., cy, BORDER);
    line(ui, mid + 71., cy, x2 - 202., cy, BORDER);
    center(ui, pos2(mid, cy - 11.), ico::ARROWS_LEFT_RIGHT, 24., color);
    center(
        ui,
        pos2(mid, cy + 13.),
        if client {
            "双向转发中"
        } else if active {
            "等待客户端"
        } else {
            "未监听"
        },
        15.,
        color,
    );
}

impl App {
    pub(super) fn serial_page(&mut self, ui: &mut Ui) {
        let edit = &mut self.panel_ui.serial;
        let t = &mut self.panels.serial;
        let m = &mut self.monitor;
        let active = t.listening();
        if !active {
            initial_target(m, self.selected, &mut edit.node);
        }
        ws::block(ui, "serial_endpoint", |ui| {
            ui.spacing_mut().item_spacing.y = 9.;
            target_row(
                ui,
                "uart_target",
                m,
                &mut edit.node,
                self.selected,
                !active,
                self.ready,
            );
            let addr = if edit.lan {
                Ipv4Addr::UNSPECIFIED
            } else {
                Ipv4Addr::LOCALHOST
            };
            route(
                ui,
                edit.node,
                edit.device,
                &format!("{addr}:{}", edit.port),
                active,
                t.peer.is_some(),
            );
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.monospace(format!("RX   {} B", t.rx));
                ui.separator();
                ui.monospace(format!("TX   {} B", t.tx));
                if let Some(peer) = t.peer {
                    ws::caption(ui, format!("客户端 {peer}"));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if active {
                        if ws::action(ui, true, "停止转发", true).clicked() {
                            t.stop(m);
                        }
                    } else if primary(ui, m.local.is_some(), "开始监听")
                        && let Err(e) = t.bind(
                            m,
                            edit.node,
                            SocketAddr::from((addr, edit.port)),
                            edit.device,
                        )
                    {
                        t.notice = e;
                    }
                    let connect = format!("127.0.0.1:{}", edit.port);
                    if ui.button("复制本机地址").on_hover_text(&connect).clicked() {
                        ui.ctx().copy_text(connect);
                    }
                });
            });
            if !t.notice.is_empty() {
                ui.label(&t.notice);
            }
            if m.local.is_none() {
                ws::caption(ui, "先连接设备并在连接设置中应用本地 ID，才能启动监听。");
            }
        });

        ui.columns(2,|cols|{
            ws::block(&mut cols[0],"serial_uart",|ui|{
                ui.spacing_mut().item_spacing.y=9.;ui.set_min_height(222.);
                heading(ui,"远端串口");
                ui.horizontal_wrapped(|ui|{
                    ui.label("UART");
                    ui.add_enabled_ui(!active,|ui|{
                        ui.horizontal(|ui|{
                            ui.add(DragValue::new(&mut edit.device).range(-1..=15));
                            ui.selectable_value(&mut edit.device,-1,"自动");
                        });
                    });
                });
                ui.horizontal(|ui|{
                    ui.label("波特率");
                    pick_u32(ui,"serial_baud",&mut t.baud,&[0,9600,19200,38400,57600,115200,230400,460800,921600]);
                });
                ui.checkbox(&mut t.lock,"锁定远端 UART");
                ui.add_enabled(!active,Checkbox::new(&mut t.ubx,"解析 u-blox 报文"));
                if t.ubx{
                    ws::caption(ui,"TCP 输入仅转发校验通过的 UBX 帧，识别 CFG-PRT 后同步波特率。设备返回数据原样透传。");
                }else{ws::caption(ui,"UART 编号 −1 表示自动选择。默认按字节转发。");}
            });
            ws::block(&mut cols[1],"tcp_settings",|ui|{
                ui.spacing_mut().item_spacing.y=9.;ui.set_min_height(222.);
                heading(ui,"本地 TCP 服务");
                ui.add_enabled_ui(!active,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        ui.label("端口");
                        ui.add(DragValue::new(&mut edit.port).range(1..=65535));
                        if edit.port!=2001 && ui.button("恢复 2001").clicked(){edit.port=2001;}
                    });
                    ui.checkbox(&mut edit.lan,"允许局域网客户端");
                });
                if edit.lan{
                    ui.colored_label(ORANGE,"将监听所有 IPv4 接口，未启用客户端鉴权。请仅在可信隔离网络中使用。");
                }else{
                    ws::caption(ui,"仅允许本机客户端。启动后，将地址粘贴到串口工具的 TCP 连接设置中。");
                }
                ui.separator();
                ws::caption(ui,"限 1 个客户端。每 0.5 秒保活，空闲 120 秒或切换面板时停止。");
            });
        });
        if t.ubx {
            ws::block(ui, "ubx", |ui| {
                ui.horizontal_wrapped(|ui| {
                    heading(ui, "UBX 记录");
                    ui.checkbox(&mut edit.only_cfg, "仅配置及应答");
                    if ui.button("清空记录").clicked() {
                        t.trace.clear();
                    }
                });
                let mut shown = false;
                for entry in t.trace.iter().rev().filter(|s| {
                    !edit.only_cfg
                        || s.contains("CFG-PRT")
                        || s.contains("ACK")
                        || s.contains("NAK")
                }) {
                    ui.monospace(entry);
                    shown = true;
                }
                if !shown {
                    ws::caption(ui, "等待匹配的 UBX 报文。");
                }
            });
        }
    }

    pub(super) fn remote_page(&mut self, ui: &mut Ui) {
        let edit = &mut self.panel_ui.remote;
        let rid = &mut self.panels.remote;
        let m = &mut self.monitor;
        let busy = rid.busy();
        let editable = !busy && !edit.confirm;
        if editable {
            initial_target(m, self.selected, &mut edit.node);
        }
        ws::block(ui, "rid_target", |ui| {
            ui.horizontal_wrapped(|ui| {
                heading(ui, "RemoteID 配置");
                if busy {
                    ws::tag(ui, "等待设备回复", ORANGE);
                } else if edit.confirm {
                    ws::tag(ui, "请核对目标与命令", ORANGE);
                } else if m.local.is_none() {
                    ws::tag(ui, "仅准备配置", MUTED);
                }
            });
            target_row(
                ui,
                "rid_destination",
                m,
                &mut edit.node,
                self.selected,
                editable,
                self.ready,
            );
        });
        ui.columns(2, |cols| {
            ws::block(&mut cols[0], "rid_key", |ui| {
                ui.set_min_height(180.);
                heading(ui, "签名私钥");
                let key_name = edit
                    .key
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|s| s.to_string_lossy().into_owned());
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
                fill(ui, row, 9, LIGHT);
                center(
                    ui,
                    pos2(row.left() + 22., row.center().y),
                    ico::FILE_LOCK,
                    22.,
                    INK,
                );
                ws::text_line(
                    ui,
                    rect(row.left() + 43., row.top(), row.width() - 52., row.height()),
                    key_name.as_deref().unwrap_or("未选择文件"),
                    FontId::proportional(16.),
                    TEXT,
                );
                ui.horizontal_wrapped(|ui| {
                    if ws::action(
                        ui,
                        editable,
                        if edit.key.is_some() {
                            "更换私钥"
                        } else {
                            "选择私钥文件"
                        },
                        false,
                    )
                    .clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        edit.key = Some(path);
                    }
                    if edit.key.is_some() && ws::action(ui, editable, "清除选择", false).clicked()
                    {
                        edit.key = None;
                    }
                });
                ws::caption(ui, "选择本地 PRIVATE_KEYV1 文件。私钥仅用于本地签名。");
            });
            ws::block(&mut cols[1], "rid_command", |ui| {
                ui.set_min_height(180.);
                ui.horizontal(|ui| {
                    heading(ui, "配置命令");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let n = edit.command.len();
                        let color = if n > 156 { RED } else { MUTED };
                        ui.label(
                            RichText::new(format!("{n} / 156 字节"))
                                .color(color)
                                .size(14.),
                        );
                    });
                });
                ui.add_enabled(
                    editable,
                    TextEdit::multiline(&mut edit.command)
                        .desired_width(ui.available_width() - 15.)
                        .desired_rows(4)
                        .font(TextStyle::Monospace)
                        .hint_text("输入目标设备支持的原始命令"),
                );
                if edit.command.len() > 156 {
                    ui.colored_label(RED, "命令超出 156 个 UTF-8 字节。");
                } else {
                    ws::caption(ui, "按 UTF-8 编码，原样保留空格和换行。");
                }
            });
        });
        ws::block(ui, "rid_sign", |ui| {
            let valid = !edit.command.trim().is_empty() && edit.command.len() <= 156;
            let ready = m.local.is_some() && edit.key.is_some() && valid;
            if edit.confirm {
                line_item(
                    ui,
                    "即将写入",
                    &format!("RemoteID  #{}  ·  {} B", edit.node, edit.command.len()),
                );
                ui.colored_label(RED, "请核对上方设备、私钥文件和配置命令，发送后无法撤回。");
                ui.horizontal(|ui| {
                    if primary(ui, m.local.is_some(), "确认签名并发送") {
                        if let Some(path) = &edit.key
                            && let Err(e) = rid.request(m, edit.node, path, &edit.command)
                        {
                            rid.notice = e;
                        }
                        edit.confirm = false;
                    }
                    if ui.button("返回编辑").clicked() {
                        edit.confirm = false;
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    if busy {
                        if ui.button("停止等待").clicked() {
                            rid.cancel();
                        }
                        note(ui, "已发出的请求无法撤回。");
                    } else {
                        if primary(ui, ready, "准备发送") {
                            edit.confirm = true;
                        }
                        let guide = if m.local.is_none() {
                            "先连接设备并在连接设置中应用本地 ID。"
                        } else if edit.key.is_none() {
                            "请选择签名私钥。"
                        } else if !valid {
                            "请检查配置命令和字节数。"
                        } else {
                            "点击后核对配置，确认前不会发送。"
                        };
                        note(ui, guide);
                    }
                });
            }
            if !rid.notice.is_empty() {
                ui.label(&rid.notice);
            }
            ws::caption(
                ui,
                "先申请会话密钥，再发送签名配置。每步等待节点回复的时间上限为 5 秒。",
            );
        });
    }
}
