use eframe::egui::*;
use egui_phosphor::regular as ico;
// 窗口、导航、按钮只使用中性色。报文配色集中在 messages.rs。
pub const INK: Color32 = Color32::from_gray(12);
pub const TEXT: Color32 = Color32::from_gray(38);
pub const MUTED: Color32 = Color32::from_gray(99);
pub const BORDER: Color32 = Color32::from_gray(228);
pub const LIGHT: Color32 = Color32::from_gray(246);
pub const HOVER: Color32 = Color32::from_gray(237);
pub const WHITE: Color32 = Color32::WHITE;
pub const ORANGE: Color32 = Color32::from_rgb(169, 79, 0);
pub const RED: Color32 = Color32::from_rgb(199, 22, 54);
pub const STRONG: &str = "semibold";

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let load = |paths: &[&str]| paths.iter().find_map(|path| std::fs::read(path).ok());
    let regular = load(&[
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ]);
    if let Some(data) = regular {
        fonts
            .font_data
            .insert("zh".into(), FontData::from_owned(data).into());
        for font in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.get_mut(&font).unwrap().push("zh".into());
        }
    }
    if let Some(data) = load(&[r"C:\Windows\Fonts\segoeui.ttf"]) {
        fonts
            .font_data
            .insert("latin".into(), FontData::from_owned(data).into());
        fonts
            .families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, "latin".into());
    }
    if let Some(data) = load(&[r"C:\Windows\Fonts\consola.ttf"]) {
        fonts
            .font_data
            .insert("code".into(), FontData::from_owned(data).into());
        fonts
            .families
            .get_mut(&FontFamily::Monospace)
            .unwrap()
            .insert(0, "code".into());
    }
    let mut names = fonts.families[&FontFamily::Proportional].clone();
    if let Some(data) = load(&[
        r"C:\Windows\Fonts\msyhbd.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
    ]) {
        fonts
            .font_data
            .insert("bold".into(), FontData::from_owned(data).into());
        names.insert(0, "bold".into());
    }
    fonts
        .families
        .insert(FontFamily::Name(STRONG.into()), names);
    ctx.set_fonts(fonts);
    let mut visuals = Visuals::light();
    visuals.override_text_color = Some(TEXT);
    visuals.window_fill = WHITE;
    visuals.window_stroke = Stroke::new(1_f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(16);
    visuals.hyperlink_color = INK;
    visuals.selection.bg_fill = Color32::from_gray(212);
    visuals.selection.stroke = Stroke::new(1_f32, INK);
    visuals.extreme_bg_color = WHITE;
    visuals.faint_bg_color = LIGHT;
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.open,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        widget.corner_radius = CornerRadius::same(8);
        widget.fg_stroke.color = TEXT;
        widget.bg_stroke = Stroke::new(1_f32, BORDER);
        widget.bg_fill = HOVER;
        widget.weak_bg_fill = HOVER;
    }
    visuals.widgets.inactive.weak_bg_fill = LIGHT;
    visuals.widgets.inactive.bg_fill = LIGHT;
    visuals.widgets.hovered.bg_stroke.color = MUTED;
    visuals.widgets.active.bg_stroke.color = INK;
    visuals.text_cursor.stroke.color = INK;
    ctx.set_visuals(visuals);
    ctx.style_mut(|s| {
        s.spacing.button_padding = vec2(10., 6.);
        s.spacing.interact_size = vec2(38., 30.);
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
    });
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn fill(ui: &Ui, r: Rect, radius: u8, col: Color32) {
    ui.painter().rect_filled(r, radius, col);
}
pub fn outline(ui: &Ui, r: Rect, radius: u8, c: Color32) {
    ui.painter()
        .rect_stroke(r, radius, Stroke::new(1_f32, c), StrokeKind::Inside);
}
pub fn mono(ui: &Ui, x: f32, y: f32, s: impl ToString, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        FontId::monospace(size),
        c,
    );
}
pub fn line(ui: &Ui, x: f32, y: f32, x2: f32, y2: f32, c: Color32) {
    ui.painter()
        .line_segment([pos2(x, y), pos2(x2, y2)], Stroke::new(1_f32, c));
}
pub fn text(ui: &Ui, x: f32, y: f32, s: impl ToString, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
pub fn strong(ui: &Ui, x: f32, y: f32, s: impl ToString, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        FontId::new(size, FontFamily::Name(STRONG.into())),
        c,
    );
}
pub fn right(ui: &Ui, x: f32, y: f32, s: impl ToString, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::RIGHT_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
pub fn center(ui: &Ui, p: Pos2, s: impl ToString, size: f32, c: Color32) {
    ui.painter()
        .text(p, Align2::CENTER_CENTER, s, FontId::proportional(size), c);
}
pub fn clip(ui: &Ui, r: Rect, s: impl ToString, size: f32, c: Color32) {
    ui.painter().with_clip_rect(r).text(
        r.left_center(),
        Align2::LEFT_CENTER,
        s.to_string().replace(['\r', '\n'], " "),
        FontId::proportional(size),
        c,
    );
}
pub fn dot(ui: &Ui, p: Pos2, r: f32, c: Color32) {
    ui.painter().circle_filled(p, r, c);
}
pub fn hit(ui: &Ui, r: Rect, id: impl std::hash::Hash) -> Response {
    ui.interact(r, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}
pub fn button(ui: &Ui, r: Rect, icon: &str, s: &str, primary: bool) -> Response {
    let res = hit(ui, r, (icon, s));
    let over = res.hovered();
    let fg = if primary { WHITE } else { INK };
    fill(
        ui,
        r,
        24,
        match (primary, over) {
            (true, true) => Color32::from_gray(49),
            (true, _) => INK,
            (false, true) => HOVER,
            _ => WHITE,
        },
    );
    if !primary {
        outline(ui, r, 24, Color32::from_gray(208));
    }
    if s.is_empty() {
        center(ui, r.center(), icon, 19., fg);
    } else {
        let w = ui
            .painter()
            .layout_no_wrap(s.into(), FontId::proportional(14.), fg)
            .size()
            .x;
        center(ui, r.center() - vec2(w * 0.5 + 4., 0.), icon, 18., fg);
        text(ui, r.center().x - w * 0.5 + 12., r.center().y, s, 14., fg);
    }
    res
}
pub fn search(ui: &mut Ui, r: Rect, id: &str, value: &mut String, hint: &str) {
    fill(ui, r, 24, LIGHT);
    center(
        ui,
        r.left_center() + vec2(17., 0.),
        ico::MAGNIFYING_GLASS,
        17.,
        MUTED,
    );
    let edit = TextEdit::singleline(value)
        .id_salt(id)
        .hint_text(hint)
        .frame(false)
        .font(FontId::proportional(13.));
    let res = ui.place(
        rect(
            r.left() + 32.,
            r.top() + 6.,
            r.width() - 54.,
            r.height() - 12.,
        ),
        edit,
    );
    if res.has_focus() {
        outline(ui, r, 24, INK);
    }
    if !value.is_empty() {
        let p = r.right_center() - vec2(13., 0.);
        center(ui, p, ico::X, 14., MUTED);
        if hit(ui, Rect::from_center_size(p, vec2(22., 22.)), (id, "clear")).clicked() {
            value.clear();
        }
    }
}
pub fn duration(s: u32) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

// 两个断开的六边形与穿过中心的信号线共用一套几何坐标。
pub fn mark(ui: &Ui, c: Pos2, scale: f32) {
    for (points, color) in [
        (
            &[(-15., -5.), (-15., -9.), (0., -17.), (15., -9.), (15., -5.)][..],
            INK,
        ),
        (
            &[(-15., 5.), (-15., 9.), (0., 17.), (15., 9.), (15., 5.)][..],
            INK,
        ),
        (
            &[
                (-17., 0.),
                (-7., 0.),
                (-3., -6.),
                (3., 6.),
                (7., 0.),
                (17., 0.),
            ][..],
            INK,
        ),
    ] {
        ui.painter().add(Shape::line(
            points
                .iter()
                .map(|(x, y)| c + vec2(*x, *y) * scale)
                .collect(),
            Stroke::new(3. * scale, color),
        ));
    }
}
