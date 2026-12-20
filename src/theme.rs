//! Look and feel: a light workspace with one blue accent, picture cards for choices, and icons
//! drawn here with the painter (no image assets, all our own).

use egui::{Color32, CornerRadius, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub const ACCENT: Color32 = Color32::from_rgb(28, 116, 232);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(224, 236, 252);
pub const INK: Color32 = Color32::from_rgb(38, 40, 46);
pub const MUTED: Color32 = Color32::from_rgb(120, 124, 134);
pub const LINE: Color32 = Color32::from_rgb(222, 224, 229);
pub const PANEL: Color32 = Color32::from_rgb(255, 255, 255);
pub const WARN: Color32 = Color32::from_rgb(196, 120, 0);
pub const ERR: Color32 = Color32::from_rgb(200, 50, 50);
pub const OK: Color32 = Color32::from_rgb(30, 150, 80);

/// Light visuals with roomier spacing, applied once at start.
pub fn apply(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut style = (*ctx.global_style()).clone();
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    if !dark {
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = Color32::from_rgb(246, 247, 249);
        v.faint_bg_color = Color32::from_rgb(248, 249, 251);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, INK);
        v.widgets.inactive.bg_fill = Color32::from_rgb(242, 243, 246);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(242, 243, 246);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(232, 236, 244);
        v.widgets.active.weak_bg_fill = ACCENT_SOFT;
    }
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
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
    let b = egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong()).fill(if enabled { ACCENT } else { MUTED });
    ui.add_enabled(enabled, b)
}

/// A full-width primary button.
pub fn primary_wide(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong()).fill(if enabled { ACCENT } else { MUTED }).min_size(vec2(ui.available_width(), 30.0));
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
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, LINE));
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
        p.rect_stroke(tile, 8.0, Stroke::new(2.0, ACCENT), StrokeKind::Outside);
    }
    draw(&p, tile.shrink(18.0), icon, Color32::from_rgb(230, 232, 238));
    p.text(pos2(rect.center().x, tile.bottom() + 14.0), egui::Align2::CENTER_CENTER, title, egui::FontId::proportional(13.5), if enabled { INK } else { MUTED });
    p.text(pos2(rect.center().x, tile.bottom() + 32.0), egui::Align2::CENTER_CENTER, sub, egui::FontId::proportional(11.0), MUTED);
    resp
}

/// A square icon button with a caption under it, for the tool rail.
pub fn rail_button(ui: &mut Ui, icon: Icon, label: &str, on: bool, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(52.0, 46.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter_at(rect);
    if on {
        p.rect_filled(rect.shrink(2.0), 6.0, ACCENT_SOFT);
    } else if resp.hovered() && enabled {
        p.rect_filled(rect.shrink(2.0), 6.0, Color32::from_rgb(238, 240, 244));
    }
    let c = if !enabled {
        Color32::from_gray(180)
    } else if on {
        ACCENT
    } else {
        INK
    };
    draw(&p, Rect::from_center_size(pos2(rect.center().x, rect.top() + 16.0), Vec2::splat(18.0)), icon, c);
    p.text(pos2(rect.center().x, rect.bottom() - 9.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(10.0), c);
    resp.on_hover_text(label)
}

/// A small icon-only button.
pub fn icon_button(ui: &mut Ui, icon: Icon, hint: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let p = ui.painter_at(rect);
    if resp.hovered() {
        p.rect_filled(rect, 4.0, Color32::from_rgb(232, 235, 240));
    }
    draw(&p, rect.shrink(5.0), icon, if resp.hovered() { ACCENT } else { MUTED });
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

/// Draws `icon` inside `r` in colour `c`.
pub fn draw(p: &egui::Painter, r: Rect, icon: Icon, c: Color32) {
    let s = Stroke::new((r.width() / 12.0).clamp(1.2, 3.0), c);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let line = |pts: &[(f32, f32)]| p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), s));
    let poly = |pts: &[(f32, f32)], fill: Color32| p.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| at(x, y)).collect(), fill, s));
    let circle = |x: f32, y: f32, rad: f32| p.circle_stroke(at(x, y), rad * r.width(), s);
    let dim = c.gamma_multiply(0.35);
    // An isometric slab: the stock most job pictures sit on.
    let slab = |fill: Color32| {
        poly(&[(0.05, 0.62), (0.5, 0.40), (0.95, 0.62), (0.5, 0.84)], fill);
        line(&[(0.05, 0.62), (0.05, 0.74), (0.5, 0.96), (0.95, 0.74), (0.95, 0.62)]);
        line(&[(0.5, 0.84), (0.5, 0.96)]);
    };
    // A cutter coming down to (x, y).
    let cutter = |x: f32, y: f32| {
        line(&[(x, y), (x, y - 0.32)]);
        p.rect_stroke(Rect::from_min_max(at(x - 0.06, y - 0.52), at(x + 0.06, y - 0.32)), 1.0, s, StrokeKind::Middle);
    };
    match icon {
        Icon::Home => {
            line(&[(0.1, 0.5), (0.5, 0.12), (0.9, 0.5)]);
            line(&[(0.22, 0.42), (0.22, 0.88), (0.78, 0.88), (0.78, 0.42)]);
        }
        Icon::Objects => {
            for y in [0.22, 0.5, 0.78] {
                line(&[(0.35, y), (0.9, y)]);
                circle(0.15, y, 0.06);
            }
        }
        Icon::Open | Icon::Plus => {
            if icon == Icon::Open {
                line(&[(0.1, 0.3), (0.1, 0.85), (0.9, 0.85), (0.9, 0.4), (0.5, 0.4), (0.4, 0.3), (0.1, 0.3)]);
                line(&[(0.5, 0.52), (0.5, 0.75)]);
                line(&[(0.39, 0.635), (0.61, 0.635)]);
            } else {
                line(&[(0.5, 0.15), (0.5, 0.85)]);
                line(&[(0.15, 0.5), (0.85, 0.5)]);
            }
        }
        Icon::Move => {
            line(&[(0.5, 0.08), (0.5, 0.92)]);
            line(&[(0.08, 0.5), (0.92, 0.5)]);
            for (a, b, cc) in [((0.38, 0.2), (0.5, 0.08), (0.62, 0.2)), ((0.38, 0.8), (0.5, 0.92), (0.62, 0.8)), ((0.2, 0.38), (0.08, 0.5), (0.2, 0.62)), ((0.8, 0.38), (0.92, 0.5), (0.8, 0.62))] {
                line(&[a, b, cc]);
            }
        }
        Icon::Rotate => {
            let pts: Vec<Pos2> = (0..=24).map(|i| i as f32 / 24.0 * 4.9).map(|t| at(0.5 + 0.36 * t.cos(), 0.5 + 0.36 * t.sin())).collect();
            p.add(Shape::line(pts, s));
            line(&[(0.86, 0.22), (0.86, 0.5), (0.62, 0.42)]);
        }
        Icon::Scale => {
            p.rect_stroke(Rect::from_min_max(at(0.1, 0.45), at(0.55, 0.9)), 1.0, s, StrokeKind::Middle);
            line(&[(0.4, 0.6), (0.9, 0.1)]);
            line(&[(0.6, 0.1), (0.9, 0.1), (0.9, 0.4)]);
        }
        Icon::Mirror => {
            p.add(Shape::dashed_line(&[at(0.5, 0.05), at(0.5, 0.95)], s, 3.0, 3.0));
            poly(&[(0.1, 0.8), (0.4, 0.2), (0.4, 0.8)], dim);
            line(&[(0.9, 0.8), (0.6, 0.2), (0.6, 0.8), (0.9, 0.8)]);
        }
        Icon::Array => {
            for (x, y) in [(0.1, 0.1), (0.55, 0.1), (0.1, 0.55), (0.55, 0.55)] {
                p.rect_stroke(Rect::from_min_size(at(x, y), Vec2::splat(r.width() * 0.35)), 1.0, s, StrokeKind::Middle);
            }
        }
        Icon::Undo | Icon::Redo => {
            let m = |x: f32| if icon == Icon::Undo { x } else { 1.0 - x };
            let pts: Vec<Pos2> = (0..=16).map(|i| std::f32::consts::PI * (1.0 - i as f32 / 16.0)).map(|t| at(m(0.55 + 0.3 * t.cos()), 0.6 - 0.3 * t.sin())).collect();
            p.add(Shape::line(pts, s));
            line(&[(m(0.12), 0.42), (m(0.25), 0.62), (m(0.42), 0.48)]);
        }
        Icon::Fit => {
            for (a, b, cc) in [((0.1, 0.35), (0.1, 0.1), (0.35, 0.1)), ((0.65, 0.1), (0.9, 0.1), (0.9, 0.35)), ((0.9, 0.65), (0.9, 0.9), (0.65, 0.9)), ((0.35, 0.9), (0.1, 0.9), (0.1, 0.65))] {
                line(&[a, b, cc]);
            }
        }
        Icon::Eye | Icon::EyeOff => {
            let top: Vec<Pos2> = (0..=16).map(|i| i as f32 / 16.0).map(|t| at(0.05 + 0.9 * t, 0.5 - 0.3 * (std::f32::consts::PI * t).sin())).collect();
            let bot: Vec<Pos2> = (0..=16).map(|i| i as f32 / 16.0).map(|t| at(0.05 + 0.9 * t, 0.5 + 0.3 * (std::f32::consts::PI * t).sin())).collect();
            p.add(Shape::line(top, s));
            p.add(Shape::line(bot, s));
            circle(0.5, 0.5, 0.12);
            if icon == Icon::EyeOff {
                line(&[(0.1, 0.9), (0.9, 0.1)]);
            }
        }
        Icon::Copy => {
            p.rect_stroke(Rect::from_min_max(at(0.3, 0.3), at(0.9, 0.9)), 2.0, s, StrokeKind::Middle);
            line(&[(0.15, 0.7), (0.1, 0.7), (0.1, 0.1), (0.7, 0.1), (0.7, 0.15)]);
        }
        Icon::Trash => {
            line(&[(0.1, 0.22), (0.9, 0.22)]);
            line(&[(0.38, 0.22), (0.38, 0.1), (0.62, 0.1), (0.62, 0.22)]);
            line(&[(0.2, 0.22), (0.27, 0.92), (0.73, 0.92), (0.8, 0.22)]);
        }
        Icon::Up => {
            line(&[(0.2, 0.62), (0.5, 0.32), (0.8, 0.62)]);
        }
        Icon::Down => {
            line(&[(0.2, 0.38), (0.5, 0.68), (0.8, 0.38)]);
        }
        Icon::Tools => {
            line(&[(0.5, 0.05), (0.5, 0.45)]);
            p.rect_stroke(Rect::from_min_max(at(0.36, 0.45), at(0.64, 0.95)), 1.0, s, StrokeKind::Middle);
            line(&[(0.36, 0.6), (0.64, 0.7)]);
            line(&[(0.36, 0.78), (0.64, 0.88)]);
        }
        Icon::Material => {
            poly(&[(0.5, 0.1), (0.9, 0.3), (0.5, 0.5), (0.1, 0.3)], dim);
            line(&[(0.1, 0.3), (0.1, 0.7), (0.5, 0.9), (0.9, 0.7), (0.9, 0.3)]);
            line(&[(0.5, 0.5), (0.5, 0.9)]);
        }
        Icon::Log => {
            p.rect_stroke(Rect::from_min_max(at(0.15, 0.08), at(0.85, 0.92)), 2.0, s, StrokeKind::Middle);
            for y in [0.3, 0.5, 0.7] {
                line(&[(0.3, y), (0.7, y)]);
            }
        }
        Icon::Gear => {
            circle(0.5, 0.5, 0.18);
            for i in 0..8 {
                let t = i as f32 * std::f32::consts::TAU / 8.0;
                line(&[(0.5 + 0.3 * t.cos(), 0.5 + 0.3 * t.sin()), (0.5 + 0.44 * t.cos(), 0.5 + 0.44 * t.sin())]);
            }
            circle(0.5, 0.5, 0.3);
        }
        Icon::Camera => {
            p.rect_stroke(Rect::from_min_max(at(0.08, 0.3), at(0.92, 0.85)), 3.0, s, StrokeKind::Middle);
            line(&[(0.32, 0.3), (0.4, 0.16), (0.6, 0.16), (0.68, 0.3)]);
            circle(0.5, 0.57, 0.16);
        }
        Icon::Face => {
            slab(dim);
            for k in 0..4 {
                let f = k as f32 * 0.11;
                line(&[(0.18 + f, 0.56 - f * 0.5), (0.6 + f, 0.77 - f * 0.5)]);
            }
            cutter(0.62, 0.5);
        }
        Icon::Pocket => {
            slab(dim);
            poly(&[(0.3, 0.62), (0.5, 0.52), (0.7, 0.62), (0.5, 0.72)], c.gamma_multiply(0.6));
            line(&[(0.36, 0.62), (0.5, 0.555), (0.64, 0.62), (0.5, 0.685), (0.36, 0.62)]);
            cutter(0.5, 0.6);
        }
        Icon::Contour => {
            slab(dim);
            line(&[(0.22, 0.62), (0.5, 0.48), (0.78, 0.62), (0.5, 0.76), (0.22, 0.62)]);
            line(&[(0.15, 0.62), (0.5, 0.445), (0.85, 0.62), (0.5, 0.795), (0.15, 0.62)]);
            cutter(0.78, 0.6);
        }
        Icon::Surface => {
            slab(dim);
            for k in 0..5 {
                let f = k as f32 * 0.09;
                let pts: Vec<Pos2> = (0..=12).map(|i| i as f32 / 12.0).map(|t| at(0.15 + f + 0.42 * t, 0.6 - f * 0.5 + 0.21 * t - 0.08 * (std::f32::consts::PI * t).sin())).collect();
                p.add(Shape::line(pts, s));
            }
            cutter(0.55, 0.48);
        }
        Icon::Drill | Icon::Bore => {
            slab(dim);
            for (x, y) in [(0.32, 0.62), (0.68, 0.62), (0.5, 0.53), (0.5, 0.71)] {
                p.add(Shape::ellipse_stroke(at(x, y), vec2(r.width() * 0.07, r.height() * 0.035), s));
            }
            if icon == Icon::Bore {
                let pts: Vec<Pos2> = (0..=30).map(|i| i as f32 / 30.0 * std::f32::consts::TAU * 2.0).map(|t| at(0.5 + 0.08 * t.cos(), 0.3 + 0.03 * t.sin() + t * 0.012)).collect();
                p.add(Shape::line(pts, s));
            } else {
                line(&[(0.5, 0.48), (0.45, 0.38), (0.45, 0.05)]);
                line(&[(0.5, 0.48), (0.55, 0.38), (0.55, 0.05)]);
            }
        }
        Icon::Chamfer => {
            slab(dim);
            line(&[(0.15, 0.62), (0.5, 0.44), (0.85, 0.62)]);
            line(&[(0.42, 0.48), (0.5, 0.36), (0.58, 0.48)]);
            line(&[(0.45, 0.42), (0.45, 0.06)]);
            line(&[(0.55, 0.42), (0.55, 0.06)]);
        }
        Icon::Cutout => {
            slab(dim);
            poly(&[(0.3, 0.6), (0.5, 0.5), (0.7, 0.6), (0.5, 0.7)], c.gamma_multiply(0.7));
            for (x, y) in [(0.4, 0.55), (0.6, 0.65)] {
                p.circle_filled(at(x, y), r.width() * 0.025, c);
            }
            cutter(0.7, 0.58);
        }
        Icon::Model3d => {
            poly(&[(0.5, 0.08), (0.9, 0.28), (0.5, 0.48), (0.1, 0.28)], dim);
            line(&[(0.1, 0.28), (0.1, 0.72), (0.5, 0.92), (0.9, 0.72), (0.9, 0.28)]);
            line(&[(0.5, 0.48), (0.5, 0.92)]);
            circle(0.5, 0.28, 0.08);
        }
        Icon::Outline2d => {
            line(&[(0.1, 0.2), (0.6, 0.2), (0.9, 0.5), (0.6, 0.85), (0.1, 0.85), (0.1, 0.2)]);
            circle(0.4, 0.52, 0.12);
        }
        Icon::Setup => {
            slab(dim);
            line(&[(0.05, 0.5), (0.05, 0.76), (0.2, 0.84), (0.2, 0.58)]);
            line(&[(0.95, 0.5), (0.95, 0.76), (0.8, 0.84), (0.8, 0.58)]);
            poly(&[(0.35, 0.55), (0.5, 0.48), (0.65, 0.55), (0.5, 0.62)], c.gamma_multiply(0.7));
        }
        Icon::Play => {
            poly(&[(0.25, 0.12), (0.85, 0.5), (0.25, 0.88)], c);
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_min_max(at(0.22, 0.12), at(0.42, 0.88)), 1.0, c);
            p.rect_filled(Rect::from_min_max(at(0.58, 0.12), at(0.78, 0.88)), 1.0, c);
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_min_max(at(0.18, 0.18), at(0.82, 0.82)), 2.0, c);
        }
    }
}
