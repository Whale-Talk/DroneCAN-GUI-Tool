#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod ui;
use eframe::egui;

fn main() -> eframe::Result<()> {
    let size = [1380., 856.];
    #[cfg(feature = "preview")]
    let size = if std::env::var("DRONECAN_SMALL").is_ok_and(|n| n == "1") {
        [1040., 730.]
    } else {
        size
    };
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size([1040., 730.])
        .with_icon(egui::IconData {
            rgba: include_bytes!(concat!(env!("OUT_DIR"), "/brand.rgba")).to_vec(),
            width: 64,
            height: 64,
        });
    eframe::run_native(
        "DroneCAN GUI Tool",
        eframe::NativeOptions {
            viewport,
            // 主动面板按命令周期申请重绘，避免显示器垂直同步额外限制其调度频率。
            vsync: false,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(ui::App::new(&cc.egui_ctx)))),
    )
}
