//! 可选的界面回归截图工具，仅使用离线样本。
use super::*;

impl App {
    pub(super) fn preview(&mut self, ctx: &Context) {
        let Ok(dir) = std::env::var("DRONECAN_PREVIEW") else {
            return;
        };
        if self.count == 0 {
            self.replay.paused = true;
            self.light_messages = std::env::var("DRONECAN_LIGHT").is_ok_and(|value| value == "1");
            if let Ok(page) = std::env::var("DRONECAN_PAGE") {
                let n = page.parse().unwrap_or(0);
                self.page = n.min(7);
                if (50..54).contains(&n) {
                    self.page = 5;
                    self.service_ui.set_preview(n - 50);
                }
                if (60..68).contains(&n) {
                    self.page = 6;
                    self.panel_ui.set_preview(n - 60);
                }
                if (8..=12).contains(&n) {
                    self.work.preview(n);
                }
                if n == 13 {
                    self.setup = true;
                }
                ctx.style_mut(|s| s.animation_time = 0.0);
            }
        }
        self.count += 1;
        if self.count == 14 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let close = ctx.input(|input| {
            for ev in &input.events {
                if let Event::Screenshot { image, .. } = ev {
                    let path = std::path::Path::new(&dir).join(format!(
                        "page-{}.png",
                        std::env::var("DRONECAN_PAGE")
                            .ok()
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(self.page)
                    ));
                    let file = std::fs::File::create(path).unwrap();
                    let mut enc =
                        png::Encoder::new(file, image.width() as u32, image.height() as u32);
                    enc.set_color(png::ColorType::Rgba);
                    enc.set_depth(png::BitDepth::Eight);
                    let mut w = enc.write_header().unwrap();
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                    w.write_image_data(&bytes).unwrap();
                    return true;
                }
            }
            false
        });
        if close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}
