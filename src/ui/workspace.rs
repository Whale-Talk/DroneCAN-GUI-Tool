//! 「节点管理」与「设备面板」的排版组件。字号、按钮高度仅在这两个工作区生效。
use super::*;
use std::hash::Hash;

pub(super) const SUBTLE: Color32 = Color32::from_gray(249);
pub(super) const RULE: Color32 = Color32::from_gray(217);
pub(super) const OK: Color32 = Color32::from_rgb(0, 114, 83);

pub(super) fn apply(ui: &mut Ui) {
    let s = ui.style_mut();
    for (style, font) in [
        (TextStyle::Body, FontId::proportional(16.)),
        (TextStyle::Button, FontId::proportional(15.)),
        (TextStyle::Monospace, FontId::monospace(16.)),
        (TextStyle::Small, FontId::proportional(14.)),
        (TextStyle::Heading, bold(19.)),
    ] {
        s.text_styles.insert(style, font);
    }
    s.spacing.interact_size = vec2(38., 34.);
    s.spacing.item_spacing = vec2(10., 10.);
    s.spacing.button_padding = vec2(13., 7.);
    s.spacing.combo_height = 310.;
    s.spacing.icon_width = 18.;
    s.spacing.icon_spacing = 7.;
    s.spacing.scroll.floating = true;
    let v = &mut s.visuals;
    v.widgets.inactive.weak_bg_fill = WHITE;
    v.widgets.inactive.bg_fill = WHITE;
    v.widgets.inactive.bg_stroke = Stroke::new(1_f32, RULE);
    v.widgets.inactive.fg_stroke.color = TEXT;
    v.widgets.hovered.bg_stroke.color = MUTED;
    v.widgets.hovered.weak_bg_fill = LIGHT;
    v.widgets.active.weak_bg_fill = HOVER;
    v.widgets.open.weak_bg_fill = HOVER;
    v.selection.bg_fill = Color32::from_gray(222);
    for widget in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.open,
        &mut v.widgets.active,
    ] {
        widget.corner_radius = CornerRadius::same(9);
    }
}
pub(super) fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

pub(super) fn title(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).font(bold(19.)).color(INK));
}
pub(super) fn caption(ui: &mut Ui, label: impl ToString) {
    ui.label(RichText::new(label.to_string()).size(14.).color(MUTED));
}
pub(super) fn tag(ui: &mut Ui, label: &str, color: Color32) {
    let fill_color = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if color == INK { 13 } else { 23 },
    );
    let size = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(14.), color)
        .size();
    let (box_rect, _) = ui.allocate_exact_size(vec2(size.x + 22., 28.), Sense::hover());
    fill(ui, box_rect, 14, fill_color);
    center(ui, box_rect.center(), label, 14., color);
}
pub(super) fn block(ui: &mut Ui, id: impl Hash, draw: impl FnOnce(&mut Ui)) {
    ui.push_id(id, |ui| {
        Frame::new()
            .fill(WHITE)
            .stroke(Stroke::new(1_f32, BORDER))
            .corner_radius(12)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                draw(ui);
            });
    });
}
pub(super) fn metric(ui: &mut Ui, label: &str, value: impl ToString, unit: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        caption(ui, label);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.add(
                Label::new(RichText::new(value.to_string()).font(bold(24.)).color(INK)).truncate(),
            );
            if !unit.is_empty() {
                caption(ui, unit);
            }
        });
    });
}
pub(super) fn text_line(ui: &Ui, r: Rect, label: impl ToString, font: FontId, color: Color32) {
    let mut job = egui_text::LayoutJob::simple_singleline(
        label.to_string().replace(['\r', '\n'], " "),
        font,
        color,
    );
    job.wrap = egui_text::TextWrapping::truncate_at_width(r.width().max(1.));
    let g = ui.painter().layout_job(job);
    ui.painter()
        .with_clip_rect(r)
        .galley(r.left_center() - vec2(0., g.size().y / 2.), g, color);
}
use eframe::egui::text as egui_text;

/// 等宽槽，活动标签通过字重、反白以及形状共同标识，失去颜色也能辨认。
pub(super) fn tabs(ui: &Ui, r: Rect, key: &str, labels: &[(&str, &str)], selected: usize) -> usize {
    let n = labels.len();
    let cap = if n > 4 {
        r.width()
    } else {
        (r.width() - 154.).min(728.)
    };
    let pad = if r.width() < 940. { 12. } else { 20. };
    let gap = if r.width() < 940. { 3. } else { 6. };
    let tile = (cap - pad * 2. + gap) / n as f32;
    let mut next = selected;
    for (i, (icon, name)) in labels.iter().enumerate() {
        let b = rect(
            r.left() + pad + tile * i as f32,
            r.top() + 11.,
            tile - gap,
            40.,
        );
        let res = hit(ui, b, (key, i));
        if res.clicked() {
            next = i
        }
        let selected = i == next;
        if selected || res.hovered() {
            fill(ui, b, 22, if selected { INK } else { LIGHT });
        }
        let fg = if selected { WHITE } else { TEXT };
        let font = if selected {
            bold(16.)
        } else {
            FontId::proportional(16.)
        };
        let g = ui.painter().layout_no_wrap(name.to_string(), font, fg);
        let has_icon = b.width() >= g.size().x + 28.;
        let x = b.center().x - g.size().x * 0.5 + if has_icon { 13. } else { 0. };
        if has_icon {
            center(ui, pos2(x - 17., b.center().y), icon, 19., fg);
        }
        ui.painter()
            .galley(pos2(x, b.center().y - g.size().y / 2.), g, fg);
        if n > 4 {
            res.on_hover_text(format!("{name}    Ctrl + Shift + {}", i + 1));
        }
    }
    line(
        ui,
        r.left(),
        r.top() + 62.,
        r.right(),
        r.top() + 62.,
        BORDER,
    );
    next
}
pub(super) fn action(ui: &mut Ui, enabled: bool, label: impl ToString, primary: bool) -> Response {
    let fg = if enabled {
        if primary { WHITE } else { INK }
    } else {
        MUTED
    };
    let fill = if !enabled {
        LIGHT
    } else if primary {
        INK
    } else {
        WHITE
    };
    let stroke = if primary && enabled { INK } else { RULE };
    // 直接提供可读的禁用文字颜色，避免二次淡化后丢失对比。
    ui.scope(|ui| {
        ui.visuals_mut().disabled_alpha = 1.;
        ui.add_enabled(
            enabled,
            Button::new(
                RichText::new(label.to_string())
                    .font(if primary {
                        bold(15.)
                    } else {
                        FontId::proportional(15.)
                    })
                    .color(fg),
            )
            .fill(fill)
            .stroke(Stroke::new(1_f32, stroke))
            .corner_radius(19)
            .min_size(vec2(78., 36.)),
        )
    })
    .inner
}
pub(super) fn icon_button(ui: &Ui, r: Rect, id: impl Hash, icon: &str, tip: &str) -> Response {
    let res = hit(ui, r, id).on_hover_text(tip);
    if res.hovered() {
        fill(ui, r, 17, HOVER);
    }
    center(
        ui,
        r.center(),
        icon,
        20.,
        if res.hovered() { INK } else { MUTED },
    );
    res
}
