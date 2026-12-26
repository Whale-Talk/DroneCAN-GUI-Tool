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
                self.page = page.parse().unwrap_or(0);
            }
        }
        self.count += 1;
        if self.count == 6 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let close = ctx.input(|input| {
            for ev in &input.events {
                if let Event::Screenshot { image, .. } = ev {
                    let path = std::path::Path::new(&dir).join(format!("page-{}.png", self.page));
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
