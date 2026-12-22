//! Look and feel: a light workspace with one teal accent (the app icon's), picture cards for
//! choices, and filled two-tone icons drawn here with the painter (no image assets, all our own).

use egui::{Color32, CornerRadius, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

/// The colours of a theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Panels and windows.
    pub panel: Color32,
    /// Text fields and other sunken areas.
    pub field: Color32,
    /// Buttons at rest.
    pub widget: Color32,
    /// Buttons under the pointer.
    pub hover: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub accent: Color32,
    /// A faint tint of the accent: selected rows, pressed buttons.
    pub accent_soft: Color32,
    /// Text on the accent.
    pub on_accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    /// The 3D view's background, top to bottom.
    pub view_top: Color32,
    pub view_bottom: Color32,
}

const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// SlicerCam's own light look, the default.
const LIGHT: Palette = Palette {
    dark: false,
    panel: hex(0xffffff),
    field: hex(0xf6f7f9),
    widget: hex(0xf2f3f6),
    hover: hex(0xe6eeee),
    line: hex(0xdee0e5),
    ink: hex(0x22262c),
    muted: hex(0x737a84),
    accent: hex(0x0b8077),
    accent_soft: hex(0xd9f0ee),
    on_accent: hex(0xffffff),
    ok: hex(0x1e9650),
    warn: hex(0xc47800),
    err: hex(0xc83232),
    view_top: hex(0xf2f3f6),
    view_bottom: hex(0xdedfe2),
};

/// The themes on offer: id, name, colours. Besides SlicerCam's own three, these are the colour
/// values of published themes (credits and licences in THIRD_PARTY_NOTICES.txt): Tokyo Night
/// (enkia, MIT) and its Day variant (folke/tokyonight.nvim, Apache-2.0), Dracula, Nord,
/// Gruvbox, Catppuccin and Solarized (all MIT).
pub const THEMES: &[(&str, &str, Palette)] = &[
    ("light", "Default", LIGHT),
    (
        "petrol",
        "Clear view",
        Palette { dark: true, panel: hex(0x0d3037), field: hex(0x0a2a30), widget: hex(0x15434b), hover: hex(0x2a555b), line: hex(0x2f6169), ink: hex(0xe9f4f3), muted: hex(0xbfd6d6), accent: hex(0xffb440), accent_soft: hex(0x2a555b), on_accent: hex(0x0a2a30), ok: hex(0x6fcf97), warn: hex(0xf2994a), err: hex(0xff6b6b), view_top: hex(0x15434b), view_bottom: hex(0x15434b) },
    ),
    (
        "dark",
        "Default dark",
        Palette { dark: true, panel: hex(0x1d2126), field: hex(0x15181c), widget: hex(0x2a2f37), hover: hex(0x343a44), line: hex(0x333943), ink: hex(0xdfe4ea), muted: hex(0x8e98a5), accent: hex(0x3ad1c5), accent_soft: hex(0x1d3e3d), on_accent: hex(0x10201f), ok: hex(0x3cc878), warn: hex(0xe0a030), err: hex(0xe86060), view_top: hex(0x2e333b), view_bottom: hex(0x16191e) },
    ),
    (
        "midnight",
        "Midnight",
        Palette { dark: true, panel: hex(0x1a1b26), field: hex(0x16161e), widget: hex(0x292e42), hover: hex(0x343a55), line: hex(0x414868), ink: hex(0xc0caf5), muted: hex(0x8089b3), accent: hex(0x7aa2f7), accent_soft: hex(0x283457), on_accent: hex(0x1a1b26), ok: hex(0x9ece6a), warn: hex(0xe0af68), err: hex(0xf7768e), view_top: hex(0x24283b), view_bottom: hex(0x16161e) },
    ),
    (
        "daybreak",
        "Daybreak",
        Palette { dark: false, panel: hex(0xe1e2e7), field: hex(0xd0d5e3), widget: hex(0xc4c8da), hover: hex(0xb7c1e3), line: hex(0xa8aecb), ink: hex(0x3760bf), muted: hex(0x6172b0), accent: hex(0x2e7de9), accent_soft: hex(0xb7c1e3), on_accent: hex(0xffffff), ok: hex(0x587539), warn: hex(0x8c6c3e), err: hex(0xf52a65), view_top: hex(0xe9e9ed), view_bottom: hex(0xc4c8da) },
    ),
    (
        "violet",
        "Violet",
        Palette { dark: true, panel: hex(0x282a36), field: hex(0x21222c), widget: hex(0x343746), hover: hex(0x44475a), line: hex(0x44475a), ink: hex(0xf8f8f2), muted: hex(0x8b95c9), accent: hex(0xbd93f9), accent_soft: hex(0x44475a), on_accent: hex(0x282a36), ok: hex(0x50fa7b), warn: hex(0xf1fa8c), err: hex(0xff5555), view_top: hex(0x343746), view_bottom: hex(0x21222c) },
    ),
    (
        "frost",
        "Frost",
        Palette { dark: true, panel: hex(0x2e3440), field: hex(0x272c36), widget: hex(0x3b4252), hover: hex(0x434c5e), line: hex(0x4c566a), ink: hex(0xeceff4), muted: hex(0xa3afc2), accent: hex(0x88c0d0), accent_soft: hex(0x434c5e), on_accent: hex(0x2e3440), ok: hex(0xa3be8c), warn: hex(0xebcb8b), err: hex(0xbf616a), view_top: hex(0x3b4252), view_bottom: hex(0x272c36) },
    ),
    (
        "ember",
        "Ember",
        Palette { dark: true, panel: hex(0x282828), field: hex(0x1d2021), widget: hex(0x3c3836), hover: hex(0x504945), line: hex(0x504945), ink: hex(0xebdbb2), muted: hex(0xa89984), accent: hex(0xfabd2f), accent_soft: hex(0x504945), on_accent: hex(0x282828), ok: hex(0xb8bb26), warn: hex(0xfe8019), err: hex(0xfb4934), view_top: hex(0x3c3836), view_bottom: hex(0x1d2021) },
    ),
    (
        "plum",
        "Plum",
        Palette { dark: true, panel: hex(0x1e1e2e), field: hex(0x181825), widget: hex(0x313244), hover: hex(0x45475a), line: hex(0x45475a), ink: hex(0xcdd6f4), muted: hex(0xa6adc8), accent: hex(0xcba6f7), accent_soft: hex(0x45475a), on_accent: hex(0x1e1e2e), ok: hex(0xa6e3a1), warn: hex(0xf9e2af), err: hex(0xf38ba8), view_top: hex(0x313244), view_bottom: hex(0x11111b) },
    ),
    (
        "cream",
        "Cream",
        Palette { dark: false, panel: hex(0xeff1f5), field: hex(0xe6e9ef), widget: hex(0xdce0e8), hover: hex(0xccd0da), line: hex(0xbcc0cc), ink: hex(0x4c4f69), muted: hex(0x6c6f85), accent: hex(0x8839ef), accent_soft: hex(0xe3d5fb), on_accent: hex(0xffffff), ok: hex(0x40a02b), warn: hex(0xdf8e1d), err: hex(0xd20f39), view_top: hex(0xeff1f5), view_bottom: hex(0xccd0da) },
    ),
    (
        "deep-sea",
        "Deep sea",
        Palette { dark: true, panel: hex(0x002b36), field: hex(0x00212b), widget: hex(0x073642), hover: hex(0x0d4452), line: hex(0x2a5561), ink: hex(0xeee8d5), muted: hex(0x93a1a1), accent: hex(0x268bd2), accent_soft: hex(0x073642), on_accent: hex(0xfdf6e3), ok: hex(0x859900), warn: hex(0xb58900), err: hex(0xdc322f), view_top: hex(0x073642), view_bottom: hex(0x00212b) },
    ),
    (
        "sand",
        "Sand",
        Palette { dark: false, panel: hex(0xfdf6e3), field: hex(0xeee8d5), widget: hex(0xeee8d5), hover: hex(0xe4ddc8), line: hex(0xd9d2bf), ink: hex(0x586e75), muted: hex(0x93a1a1), accent: hex(0x268bd2), accent_soft: hex(0xdde8ef), on_accent: hex(0xffffff), ok: hex(0x859900), warn: hex(0xb58900), err: hex(0xdc322f), view_top: hex(0xfdf6e3), view_bottom: hex(0xe4ddc8) },
    ),
];

static CURRENT: std::sync::RwLock<Palette> = std::sync::RwLock::new(LIGHT);

/// The theme in use.
pub fn p() -> Palette {
    *CURRENT.read().unwrap_or_else(|e| e.into_inner())
}

pub fn accent() -> Color32 {
    p().accent
}
pub fn accent_soft() -> Color32 {
    p().accent_soft
}
pub fn on_accent() -> Color32 {
    p().on_accent
}
pub fn ink() -> Color32 {
    p().ink
}
pub fn muted() -> Color32 {
    p().muted
}
pub fn line() -> Color32 {
    p().line
}
pub fn panel() -> Color32 {
    p().panel
}
pub fn warn() -> Color32 {
    p().warn
}
pub fn err() -> Color32 {
    p().err
}
pub fn ok() -> Color32 {
    p().ok
}

/// `light` on the default theme, as it always was; `themed` on the others.
pub fn or_light(light: Color32, themed: impl Fn(Palette) -> Color32) -> Color32 {
    let p = p();
    if p == LIGHT { light } else { themed(p) }
}

/// The part and the vise in a theme that colours them its own way, as Clear view does.
pub fn scene_colours() -> Option<(Color32, Color32)> {
    (p() == find("petrol").2).then_some((hex(0xa9d4d5), hex(0x4e8389)))
}

/// Saira for the interface, with egui's own fonts behind it for the symbols it lacks (Ø, °, arrows),
/// and its SemiBold as the [`bold`] family for titles and main buttons.
pub fn fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut f = FontDefinitions::default();
    f.font_data.insert("saira".into(), std::sync::Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Saira-Regular.ttf"))));
    f.font_data.insert("saira-semibold".into(), std::sync::Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Saira-SemiBold.ttf"))));
    let rest = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    f.families.insert(FontFamily::Proportional, [vec!["saira".to_string()], rest.clone()].concat());
    f.families.insert(bold(), [vec!["saira-semibold".to_string()], rest].concat());
    ctx.set_fonts(f);
}

/// The font family for titles and main buttons.
pub fn bold() -> egui::FontFamily {
    egui::FontFamily::Name("bold".into())
}

/// The ids themes had before they were renamed, and their names now: settings files keep the old.
const RENAMED: [(&str, &str); 9] = [("tokyonight", "midnight"), ("tokyonight-day", "daybreak"), ("dracula", "violet"), ("nord", "frost"), ("gruvbox", "ember"), ("catppuccin", "plum"), ("catppuccin-latte", "cream"), ("solarized", "deep-sea"), ("solarized-light", "sand")];

/// A theme by id, or the default for an unknown one.
pub fn find(id: &str) -> &'static (&'static str, &'static str, Palette) {
    let id = RENAMED.iter().find(|r| r.0 == id).map_or(id, |r| r.1);
    THEMES.iter().find(|t| t.0 == id).unwrap_or(&THEMES[0])
}

/// Switches to theme `id`: the visuals, roomier spacing, and the colours the app paints with.
pub fn apply(ctx: &egui::Context, id: &str) {
    let &(id, _, pal) = find(id);
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = pal;
    let dark = pal.dark;
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut style = (*ctx.global_style()).clone();
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    if id == "light" {
        // the default, as it always looked
        v.panel_fill = pal.panel;
        v.window_fill = pal.panel;
        v.extreme_bg_color = pal.field;
        v.faint_bg_color = Color32::from_rgb(248, 249, 251);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.line);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.ink);
        v.widgets.inactive.bg_fill = pal.widget;
        v.widgets.inactive.weak_bg_fill = pal.widget;
        v.widgets.hovered.weak_bg_fill = pal.hover;
        v.widgets.active.weak_bg_fill = pal.accent_soft;
    } else if id != "dark" {
        v.panel_fill = pal.panel;
        v.window_fill = pal.panel;
        v.extreme_bg_color = pal.field;
        v.faint_bg_color = pal.field;
        v.code_bg_color = pal.field;
        v.window_stroke = Stroke::new(1.0, pal.line);
        v.widgets.noninteractive.bg_fill = pal.panel;
        v.widgets.noninteractive.weak_bg_fill = pal.panel;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.line);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.ink);
        for (w, fill) in [(&mut v.widgets.inactive, pal.widget), (&mut v.widgets.hovered, pal.hover), (&mut v.widgets.active, pal.accent_soft), (&mut v.widgets.open, pal.hover)] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.fg_stroke = Stroke::new(1.0, pal.ink);
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.line);
        v.warn_fg_color = pal.warn;
        v.error_fg_color = pal.err;
    }
    v.selection.bg_fill = pal.accent;
    v.selection.stroke = Stroke::new(1.0, pal.on_accent);
    v.hyperlink_color = pal.accent;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(5);
    }
    v.window_corner_radius = CornerRadius::same(10);
    style.visuals = v;
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    ctx.set_global_style(style);
}

/// A filled accent button: the main action of a panel.
pub fn primary(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).color(on_accent()).strong()).fill(if enabled { accent() } else { muted() });
    ui.add_enabled(enabled, b)
}

/// A full-width primary button.
pub fn primary_wide(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).color(on_accent()).strong()).fill(if enabled { accent() } else { muted() }).min_size(vec2(ui.available_width(), 30.0));
    ui.add_enabled(enabled, b)
}

/// A plain full-width button.
pub fn wide(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    ui.add_enabled(enabled, egui::Button::new(text).min_size(vec2(ui.available_width(), 30.0)))
}

/// A bold section heading with a hairline under it.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(text).strong().size(14.0));
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, line()));
    ui.add_space(4.0);
}

/// A picture card: a dark tile with an icon over a caption. Clicked or not.
pub fn card(ui: &mut Ui, icon: Icon, title: &str, sub: &str, selected: bool, enabled: bool) -> Response {
    let size = vec2(170.0, 150.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter_at(rect.expand(2.0));
    let tile = Rect::from_min_size(rect.min, vec2(size.x, 100.0));
    let fill = if !enabled {
        Color32::from_gray(150)
    } else if resp.hovered() {
        Color32::from_rgb(40, 44, 54)
    } else {
        Color32::from_rgb(26, 28, 34)
    };
    p.rect_filled(tile, 8.0, fill);
    if selected || resp.hovered() && enabled {
        p.rect_stroke(tile, 8.0, Stroke::new(2.0, accent()), StrokeKind::Outside);
    }
    draw(&p, tile.shrink(18.0), icon, Color32::from_rgb(230, 232, 238));
    p.text(pos2(rect.center().x, tile.bottom() + 14.0), egui::Align2::CENTER_CENTER, title, egui::FontId::proportional(13.5), if enabled { ink() } else { muted() });
    p.text(pos2(rect.center().x, tile.bottom() + 32.0), egui::Align2::CENTER_CENTER, sub, egui::FontId::proportional(11.0), muted());
    resp
}

/// A square icon-only button for the floating tool bar: tinted when its tool is open.
pub fn bar_button(ui: &mut Ui, icon: Icon, hint: &str, on: bool, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter_at(rect);
    if on {
        p.rect_filled(rect, 8.0, accent_soft());
    } else if resp.hovered() && enabled {
        p.rect_filled(rect, 8.0, or_light(Color32::from_rgb(236, 240, 241), |p| p.hover));
    }
    let c = if !enabled {
        or_light(Color32::from_gray(185), |p| p.line)
    } else if on {
        accent()
    } else {
        ink()
    };
    let tone = if enabled { accent().gamma_multiply(0.55) } else { c.gamma_multiply(0.4) };
    draw_toned(&p, rect.shrink(8.0), icon, c, tone);
    resp.on_hover_text(hint)
}

/// A small icon-only button.
pub fn icon_button(ui: &mut Ui, icon: Icon, hint: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let p = ui.painter_at(rect);
    if resp.hovered() {
        p.rect_filled(rect, 4.0, or_light(Color32::from_rgb(232, 235, 240), |p| p.hover));
    }
    draw(&p, rect.shrink(5.0), icon, if resp.hovered() { accent() } else { muted() });
    resp.on_hover_text(hint)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Home,
    Objects,
    Open,
    Move,
    Rotate,
    Scale,
    Mirror,
    Array,
    Undo,
    Redo,
    Fit,
    Eye,
    EyeOff,
    Copy,
    Trash,
    Up,
    Down,
    Plus,
    Tools,
    Material,
    Log,
    Gear,
    Camera,
    // Operation and job pictures
    Face,
    Pocket,
    Contour,
    Surface,
    Drill,
    Bore,
    Chamfer,
    Cutout,
    Model3d,
    Outline2d,
    Setup,
    Play,
    Pause,
    Stop,
}

/// Draws `icon` inside `r`: the main shapes in `c` over a lighter tone of the accent.
pub fn draw(p: &egui::Painter, r: Rect, icon: Icon, c: Color32) {
    draw_toned(p, r, icon, c, accent().gamma_multiply(0.55));
}

/// Draws `icon` inside `r`, SlicerCam's own style: filled, rounded shapes in two tones, the main
/// ones in `c` and the rest in `tone`.
pub fn draw_toned(p: &egui::Painter, r: Rect, icon: Icon, c: Color32, tone: Color32) {
    use std::f32::consts::{PI, TAU};
    let w = r.width();
    let at = |x: f32, y: f32| pos2(r.left() + x * w, r.top() + y * r.height());
    let bold = Stroke::new((w / 9.0).clamp(1.5, 3.5), c);
    let thin = Stroke::new((w / 18.0).clamp(1.0, 2.0), c);
    // a polyline with round ends and joins
    let stroke_pts = |pts: Vec<Pos2>, s: Stroke| {
        for q in &pts {
            p.circle_filled(*q, s.width / 2.0, s.color);
        }
        p.add(Shape::line(pts, s));
    };
    let line_in = |pts: &[(f32, f32)], s: Stroke| stroke_pts(pts.iter().map(|&(x, y)| at(x, y)).collect(), s);
    let line = |pts: &[(f32, f32)]| line_in(pts, bold);
    let fill = |pts: &[(f32, f32)], col: Color32| {
        p.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| at(x, y)).collect(), col, Stroke::NONE));
    };
    let rr = |x0: f32, y0: f32, x1: f32, y1: f32, col: Color32| {
        p.rect_filled(Rect::from_min_max(at(x0, y0), at(x1, y1)), (w * 0.08).max(1.0), col);
    };
    let disc = |x: f32, y: f32, rad: f32, col: Color32| {
        p.circle_filled(at(x, y), rad * w, col);
    };
    let arc = |cx: f32, cy: f32, rad: f32, a0: f32, a1: f32| -> Vec<Pos2> { (0..=24).map(|i| a0 + (a1 - a0) * i as f32 / 24.0).map(|t| at(cx + rad * t.cos(), cy + rad * t.sin())).collect() };
    // a solid arrowhead at (x, y) pointing along (dx, dy)
    let head = |x: f32, y: f32, dx: f32, dy: f32, size: f32| {
        let l = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (ux, uy) = (dx / l, dy / l);
        fill(&[(x + ux * size, y + uy * size), (x - uy * size * 0.85, y + ux * size * 0.85), (x + uy * size * 0.85, y - ux * size * 0.85)], c);
    };
    // An isometric slab, the stock most job pictures sit on: its top in the tone, its sides solid.
    let slab = || {
        fill(&[(0.05, 0.62), (0.5, 0.40), (0.95, 0.62), (0.5, 0.84)], tone);
        fill(&[(0.05, 0.62), (0.5, 0.84), (0.5, 0.96), (0.05, 0.74)], c.gamma_multiply(0.75));
        fill(&[(0.5, 0.84), (0.95, 0.62), (0.95, 0.74), (0.5, 0.96)], c.gamma_multiply(0.5));
    };
    // A cutter coming down to (x, y).
    let cutter = |x: f32, y: f32| {
        rr(x - 0.035, y - 0.32, x + 0.035, y, c);
        rr(x - 0.07, y - 0.54, x + 0.07, y - 0.3, c);
    };
    match icon {
        Icon::Home => {
            fill(&[(0.06, 0.5), (0.5, 0.08), (0.94, 0.5)], c);
            rr(0.18, 0.44, 0.82, 0.92, tone);
            rr(0.41, 0.6, 0.59, 0.92, c);
        }
        Icon::Objects => {
            for y in [0.08, 0.39, 0.7] {
                rr(0.06, y, 0.3, y + 0.22, c);
                rr(0.38, y + 0.03, 0.94, y + 0.19, tone);
            }
        }
        Icon::Open => {
            rr(0.06, 0.12, 0.46, 0.32, tone);
            rr(0.06, 0.22, 0.94, 0.88, tone);
            fill(&[(0.18, 0.42), (0.98, 0.42), (0.86, 0.88), (0.04, 0.88)], c);
        }
        Icon::Plus => {
            rr(0.41, 0.1, 0.59, 0.9, c);
            rr(0.1, 0.41, 0.9, 0.59, c);
        }
        Icon::Move => {
            disc(0.5, 0.5, 0.2, tone);
            line(&[(0.5, 0.2), (0.5, 0.8)]);
            line(&[(0.2, 0.5), (0.8, 0.5)]);
            head(0.5, 0.2, 0.0, -1.0, 0.18);
            head(0.5, 0.8, 0.0, 1.0, 0.18);
            head(0.2, 0.5, -1.0, 0.0, 0.18);
            head(0.8, 0.5, 1.0, 0.0, 0.18);
        }
        Icon::Rotate => {
            disc(0.5, 0.5, 0.15, tone);
            let (a0, a1) = (0.45, TAU - 0.35);
            stroke_pts(arc(0.5, 0.5, 0.36, a0, a1), bold);
            // the arrow at the start, pointing back along the arc
            let (x, y) = (0.5 + 0.36 * a0.cos(), 0.5 + 0.36 * a0.sin());
            head(x, y, a0.sin(), -a0.cos(), 0.2);
        }
        Icon::Scale => {
            rr(0.06, 0.44, 0.56, 0.94, tone);
            line(&[(0.34, 0.66), (0.74, 0.26)]);
            head(0.74, 0.26, 1.0, -1.0, 0.2);
        }
        Icon::Mirror => {
            p.add(Shape::dashed_line(&[at(0.5, 0.04), at(0.5, 0.96)], thin, 2.5, 2.5));
            fill(&[(0.08, 0.86), (0.4, 0.14), (0.4, 0.86)], tone);
            fill(&[(0.92, 0.86), (0.6, 0.14), (0.6, 0.86)], c);
        }
        Icon::Array => {
            rr(0.06, 0.06, 0.44, 0.44, c);
            rr(0.56, 0.06, 0.94, 0.44, tone);
            rr(0.06, 0.56, 0.44, 0.94, tone);
            rr(0.56, 0.56, 0.94, 0.94, c);
        }
        Icon::Undo | Icon::Redo => {
            let m = |x: f32| if icon == Icon::Undo { x } else { 1.0 - x };
            let pts: Vec<Pos2> = (0..=20).map(|i| PI * (1.0 - i as f32 / 20.0)).map(|t| at(m(0.56 + 0.3 * t.cos()), 0.64 - 0.3 * t.sin())).collect();
            stroke_pts(pts, bold);
            disc(m(0.86), 0.66, 0.1, tone);
            head(m(0.26), 0.64, 0.0, 1.0, 0.2);
        }
        Icon::Fit => {
            rr(0.32, 0.32, 0.68, 0.68, tone);
            for (a, b, cc) in [((0.08, 0.32), (0.08, 0.08), (0.32, 0.08)), ((0.68, 0.08), (0.92, 0.08), (0.92, 0.32)), ((0.92, 0.68), (0.92, 0.92), (0.68, 0.92)), ((0.32, 0.92), (0.08, 0.92), (0.08, 0.68))] {
                line(&[a, b, cc]);
            }
        }
        Icon::Eye | Icon::EyeOff => {
            let top: Vec<(f32, f32)> = (0..=16).map(|i| i as f32 / 16.0).map(|t| (0.04 + 0.92 * t, 0.5 - 0.32 * (PI * t).sin())).collect();
            let bot: Vec<(f32, f32)> = (0..=16).rev().map(|i| i as f32 / 16.0).map(|t| (0.04 + 0.92 * t, 0.5 + 0.32 * (PI * t).sin())).collect();
            fill(&[top.clone(), bot.clone()].concat(), tone);
            line_in(&top, thin);
            line_in(&bot, thin);
            disc(0.5, 0.5, 0.15, c);
            if icon == Icon::EyeOff {
                line(&[(0.12, 0.88), (0.88, 0.12)]);
            }
        }
        Icon::Copy => {
            rr(0.06, 0.06, 0.62, 0.62, tone);
            rr(0.34, 0.34, 0.94, 0.94, c);
        }
        Icon::Trash => {
            rr(0.36, 0.04, 0.64, 0.2, c);
            rr(0.08, 0.14, 0.92, 0.27, c);
            fill(&[(0.18, 0.33), (0.82, 0.33), (0.74, 0.95), (0.26, 0.95)], tone);
            line_in(&[(0.42, 0.46), (0.42, 0.82)], thin);
            line_in(&[(0.58, 0.46), (0.58, 0.82)], thin);
        }
        Icon::Up => line(&[(0.2, 0.64), (0.5, 0.32), (0.8, 0.64)]),
        Icon::Down => line(&[(0.2, 0.36), (0.5, 0.68), (0.8, 0.36)]),
        Icon::Tools => {
            rr(0.38, 0.04, 0.62, 0.42, c);
            rr(0.33, 0.42, 0.67, 0.96, tone);
            line_in(&[(0.36, 0.56), (0.64, 0.68)], bold);
            line_in(&[(0.36, 0.76), (0.64, 0.88)], bold);
        }
        Icon::Material | Icon::Model3d => {
            fill(&[(0.5, 0.08), (0.92, 0.3), (0.5, 0.52), (0.08, 0.3)], tone);
            fill(&[(0.08, 0.3), (0.5, 0.52), (0.5, 0.94), (0.08, 0.72)], c);
            fill(&[(0.5, 0.52), (0.92, 0.3), (0.92, 0.72), (0.5, 0.94)], c.gamma_multiply(0.7));
            if icon == Icon::Model3d {
                disc(0.5, 0.3, 0.09, c);
            }
        }
        Icon::Log => {
            rr(0.12, 0.04, 0.88, 0.96, tone);
            for y in [0.3, 0.5, 0.7] {
                line(&[(0.3, y), (0.7, y)]);
            }
        }
        Icon::Gear => {
            for i in 0..8 {
                let t = i as f32 * TAU / 8.0;
                let (ux, uy, nx, ny) = (t.cos(), t.sin(), -t.sin(), t.cos());
                fill(&[(0.5 + ux * 0.3 + nx * 0.1, 0.5 + uy * 0.3 + ny * 0.1), (0.5 + ux * 0.48 + nx * 0.075, 0.5 + uy * 0.48 + ny * 0.075), (0.5 + ux * 0.48 - nx * 0.075, 0.5 + uy * 0.48 - ny * 0.075), (0.5 + ux * 0.3 - nx * 0.1, 0.5 + uy * 0.3 - ny * 0.1)], c);
            }
            disc(0.5, 0.5, 0.34, c);
            disc(0.5, 0.5, 0.15, tone);
        }
        Icon::Camera => {
            rr(0.3, 0.12, 0.7, 0.32, tone);
            rr(0.06, 0.24, 0.94, 0.88, c);
            disc(0.5, 0.56, 0.21, tone);
            disc(0.5, 0.56, 0.09, c);
        }
        Icon::Face => {
            slab();
            for k in 0..4 {
                let f = k as f32 * 0.11;
                line_in(&[(0.18 + f, 0.56 - f * 0.5), (0.6 + f, 0.77 - f * 0.5)], thin);
            }
            cutter(0.62, 0.5);
        }
        Icon::Pocket => {
            slab();
            fill(&[(0.3, 0.62), (0.5, 0.52), (0.7, 0.62), (0.5, 0.72)], c.gamma_multiply(0.85));
            cutter(0.5, 0.6);
        }
        Icon::Contour => {
            slab();
            line_in(&[(0.22, 0.62), (0.5, 0.48), (0.78, 0.62), (0.5, 0.76), (0.22, 0.62)], thin);
            line_in(&[(0.15, 0.62), (0.5, 0.445), (0.85, 0.62), (0.5, 0.795), (0.15, 0.62)], thin);
            cutter(0.78, 0.6);
        }
        Icon::Surface => {
            slab();
            for k in 0..5 {
                let f = k as f32 * 0.09;
                let pts: Vec<(f32, f32)> = (0..=12).map(|i| i as f32 / 12.0).map(|t| (0.15 + f + 0.42 * t, 0.6 - f * 0.5 + 0.21 * t - 0.08 * (PI * t).sin())).collect();
                line_in(&pts, thin);
            }
            cutter(0.55, 0.48);
        }
        Icon::Drill | Icon::Bore => {
            slab();
            for (x, y) in [(0.32, 0.62), (0.68, 0.62), (0.5, 0.53), (0.5, 0.71)] {
                p.add(Shape::ellipse_filled(at(x, y), vec2(w * 0.07, r.height() * 0.035), c));
            }
            if icon == Icon::Bore {
                let pts: Vec<Pos2> = (0..=30).map(|i| i as f32 / 30.0 * TAU * 2.0).map(|t| at(0.5 + 0.08 * t.cos(), 0.3 + 0.03 * t.sin() + t * 0.012)).collect();
                stroke_pts(pts, thin);
            } else {
                fill(&[(0.44, 0.05), (0.56, 0.05), (0.56, 0.38), (0.5, 0.48), (0.44, 0.38)], c);
            }
        }
        Icon::Chamfer => {
            slab();
            line_in(&[(0.15, 0.62), (0.5, 0.44), (0.85, 0.62)], thin);
            fill(&[(0.44, 0.06), (0.56, 0.06), (0.56, 0.4), (0.5, 0.48), (0.44, 0.4)], c);
        }
        Icon::Cutout => {
            slab();
            fill(&[(0.3, 0.6), (0.5, 0.5), (0.7, 0.6), (0.5, 0.7)], c);
            for (x, y) in [(0.4, 0.55), (0.6, 0.65)] {
                disc(x, y, 0.03, tone);
            }
            cutter(0.7, 0.58);
        }
        Icon::Outline2d => {
            let pts = [(0.1, 0.2), (0.6, 0.2), (0.9, 0.5), (0.6, 0.85), (0.1, 0.85)];
            fill(&pts, tone);
            line_in(&[pts.as_slice(), &pts[..1]].concat(), bold);
            disc(0.4, 0.52, 0.12, c);
        }
        Icon::Setup => {
            slab();
            fill(&[(0.02, 0.48), (0.18, 0.56), (0.18, 0.86), (0.02, 0.78)], c);
            fill(&[(0.98, 0.48), (0.82, 0.56), (0.82, 0.86), (0.98, 0.78)], c);
            fill(&[(0.35, 0.55), (0.5, 0.48), (0.65, 0.55), (0.5, 0.62)], c);
        }
        Icon::Play => fill(&[(0.25, 0.12), (0.85, 0.5), (0.25, 0.88)], c),
        Icon::Pause => {
            rr(0.22, 0.12, 0.42, 0.88, c);
            rr(0.58, 0.12, 0.78, 0.88, c);
        }
        Icon::Stop => rr(0.18, 0.18, 0.82, 0.82, c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_theme_ids_find_their_new_names() {
        for (old, new) in RENAMED {
            assert_eq!(find(old).0, new);
            assert!(THEMES.iter().any(|t| t.0 == new), "{new} is a theme");
        }
        assert_eq!(find("petrol").1, "Clear view");
        assert_eq!(find("no such theme").0, "light");
    }
}
