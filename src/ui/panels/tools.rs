use super::*;
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
};

pub(super) struct SerialUi {
    node: u8,
    device: i8,
    port: u16,
    lan: bool,
}
impl Default for SerialUi {
    fn default() -> Self {
        Self {
            node: 0,
            device: -1,
            port: 2001,
            lan: false,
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

impl App {
    pub(super) fn serial_page(&mut self, ui: &mut Ui) {
        let edit = &mut self.panel_ui.serial;
        let t = &mut self.panels.serial;
        let m = &mut self.monitor;
        heading(ui, "串口转发");
        note(
            ui,
            "使用 uavcan.tunnel.Targetted 建立双向 TCP 桥。连接后每 0.5 秒保活，120 秒无串口数据或离开此页时停止。",
        );
        let active = t.listening();
        if !active
            && edit.node == 0
            && let Some(id) = m.nodes.keys().next()
        {
            edit.node = *id;
        }
        ui.add_enabled_ui(!active, |ui| {
            ui.horizontal_wrapped(|ui| {
                choose_node(ui, "uart_target", m, &mut edit.node);
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("UART 编号");
                ui.add(DragValue::new(&mut edit.device).range(-1..=15));
                note(ui, "−1 自动");
                ui.label("TCP 端口");
                ui.add(DragValue::new(&mut edit.port).range(1..=65535));
                ui.checkbox(&mut edit.lan, "允许局域网客户端");
            });
        });
        let bind = if edit.lan {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        if edit.lan {
            ui.colored_label(
                ORANGE,
                "监听所有 IPv4 接口。没有 TCP 客户端鉴权，请仅在隔离的可信网络中使用。",
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("波特率");
            pick_u32(
                ui,
                "serial_baud",
                &mut t.baud,
                &[0, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600],
            );
            ui.checkbox(&mut t.lock, "锁定远端 UART");
            ui.add_enabled(!active, Checkbox::new(&mut t.ubx, "u-blox 帧处理"));
        });
        if t.ubx {
            note(
                ui,
                "TCP 输入仅转发校验通过的 UBX 帧。识别 CFG-PRT 后自动同步波特率；设备返回的数据全部透传。",
            );
        }
        ui.horizontal_wrapped(|ui| {
            if active {
                if ui.button("停止转发").clicked() {
                    t.stop(m);
                }
            } else if primary(ui, m.local.is_some(), "开始监听")
                && let Err(e) = t.bind(
                    m,
                    edit.node,
                    SocketAddr::from((bind, edit.port)),
                    edit.device,
                )
            {
                t.notice = e;
            }
            if m.local.is_none() {
                note(ui, "需要连接设备并应用本地 ID。");
            }
            ui.monospace(format!("{bind}:{}", edit.port));
        });
        ui.separator();
        ui.label(if t.notice.is_empty() {
            "尚未启动"
        } else {
            &t.notice
        });
        ui.horizontal_wrapped(|ui| {
            ui.monospace(format!("RX {} B", t.rx));
            ui.monospace(format!("TX {} B", t.tx));
            if let Some(peer) = t.peer {
                note(ui, format!("客户端 {peer}"));
            }
        });
        if t.ubx {
            ui.add_space(8.);
            heading(ui, "UBX 记录");
            if t.trace.is_empty() {
                note(ui, "等待 UBX 报文。");
            }
            for entry in t.trace.iter().rev() {
                ui.monospace(entry);
            }
        }
    }

    pub(super) fn remote_page(&mut self, ui: &mut Ui) {
        let edit = &mut self.panel_ui.remote;
        let rid = &mut self.panels.remote;
        let m = &mut self.monitor;
        heading(ui, "RemoteID 安全配置");
        note(
            ui,
            "发送前会先请求会话密钥，再使用本地签名密钥签署原始命令。两步请求各有 5 秒超时。",
        );
        if !edit.confirm
            && !rid.busy()
            && edit.node == 0
            && let Some(id) = m.nodes.keys().next()
        {
            edit.node = *id;
        }
        ui.add_enabled_ui(!edit.confirm && !rid.busy(), |ui| {
            ui.horizontal_wrapped(|ui| {
                choose_node(ui, "rid_target", m, &mut edit.node);
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("签名私钥");
                if ui.button("选择私钥文件").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_file()
                {
                    edit.key = Some(path);
                }
                if let Some(path) = &edit.key {
                    ui.label(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                    );
                    if ui.button("清除选择").clicked() {
                        edit.key = None;
                    }
                } else {
                    note(ui, "需要 PRIVATE_KEYV1 格式。");
                }
            });
            ui.label("配置命令");
            ui.add(
                TextEdit::multiline(&mut edit.command)
                    .desired_width(ui.available_width() - 15.)
                    .desired_rows(4)
                    .hint_text("输入设备支持的原始配置命令"),
            );
            note(ui, format!("{} / 156 UTF-8 字节", edit.command.len()));
        });
        if rid.busy() {
            if ui.button("停止等待").clicked() {
                rid.cancel();
            }
        } else if !edit.confirm {
            if primary(
                ui,
                m.local.is_some()
                    && edit.key.is_some()
                    && !edit.command.trim().is_empty()
                    && edit.command.len() <= 156,
                "准备发送",
            ) {
                edit.confirm = true;
            }
            if m.local.is_none() {
                note(ui, "需要连接设备并应用本地 ID。");
            }
        } else {
            ui.colored_label(
                RED,
                format!(
                    "确认对节点 #{} 写入上方配置？请核对设备身份与命令内容。",
                    edit.node
                ),
            );
            ui.horizontal(|ui| {
                if primary(ui, m.local.is_some(), "确认签名并发送") {
                    if let Some(path) = &edit.key
                        && let Err(e) = rid.request(m, edit.node, path, &edit.command)
                    {
                        rid.notice = e;
                    }
                    edit.confirm = false;
                }
                if ui.button("取消").clicked() {
                    edit.confirm = false;
                }
            });
        }
        ui.separator();
        ui.label(if rid.notice.is_empty() {
            "未发送命令"
        } else {
            &rid.notice
        });
    }
}
