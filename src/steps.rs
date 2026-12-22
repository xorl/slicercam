//! The CAM workspace's four steps (Import, Setup, Paths, Export) floating over the 3D view: the
//! steps across the top, the step's list on the left, and a card about what is selected on the
//! right with one main button for what comes next.

use crate::cam::{OpKind, ToolKind};
use crate::theme;
use crate::tools::{self, Tool};
use crate::{AfterMake, App, Step, Xf};
use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, pos2, vec2};

const STEPS: [(Step, &str); 4] = [(Step::Import, "Import"), (Step::Setup, "Setup"), (Step::Paths, "Paths"), (Step::Export, "Export")];
const SETUP_ROWS: [&str; 5] = ["Facing up", "Stock", "Held in", "Heights and accuracy", "Pace"];
const EDGE: f32 = 24.0;
const LIST_W: f32 = 316.0;
const CARD_W: f32 = 300.0;

/// A card floating over the view.
fn card() -> egui::Frame {
    egui::Frame::new().fill(theme::panel()).corner_radius(10.0).stroke(Stroke::new(1.0, theme::line())).inner_margin(16.0).shadow(egui::Shadow { offset: [0, 2], blur: 12, spread: 0, color: egui::Color32::from_black_alpha(40) })
}

/// Shows `add` in a layer of its own over the view, at `at`, `w` wide and at most `h` high: the
/// view behind takes no clicks or scrolling meant for it.
fn float(ctx: &egui::Context, id: &str, at: Pos2, w: f32, h: f32, frame: egui::Frame, add: impl FnOnce(&mut egui::Ui)) {
    // not kept on screen by egui: a card too wide would be slid left, frame by frame, until it
    // covered the whole view and took its clicks
    egui::Area::new(egui::Id::unique(id)).fixed_pos(at).constrain(false).order(egui::Order::Middle).show(ctx, |ui| {
        // an area lays out in last frame's size: a child of the full size lets the contents grow
        let room = Rect::from_min_size(at, vec2(w, h));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room));
        roomy(&mut child);
        frame.show(&mut child, |ui| {
            let m = frame.total_margin().sum();
            ui.set_width(w - m.x);
            egui::ScrollArea::vertical().max_height((h - m.y).max(80.0)).show(ui, add);
        });
        // only the card's own room takes the pointer, however wide its contents ran
        ui.allocate_rect(child.min_rect().intersect(room), Sense::hover());
    });
}

/// The cards' and lists' type and spacing: larger than the rest of the app's, to be read over
/// the view.
fn roomy(ui: &mut egui::Ui) {
    use egui::TextStyle;
    let st = ui.style_mut();
    for (t, size) in [(TextStyle::Body, 15.0), (TextStyle::Button, 15.0), (TextStyle::Small, 13.0), (TextStyle::Heading, 20.0)] {
        st.text_styles.insert(t, FontId::proportional(size));
    }
    st.spacing.item_spacing = vec2(8.0, 8.0);
    st.spacing.button_padding = vec2(12.0, 7.0);
    st.spacing.interact_size.y = 30.0;
}

/// A tool as the path list names it: its size and kind, as "6 mm flat end mill".
fn tool_short(p: &crate::cam::Pass) -> String {
    short(p.tool, p.d, p.angle)
}

/// What a saved job holds, from its file: the model's kind and the material, e.g. "STEP part, 6061".
fn job_about(path: &std::path::Path) -> String {
    let Some(v) = std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return String::new() };
    let kind = v["model"].as_str().and_then(|m| std::path::Path::new(m).extension()).map(|e| e.to_string_lossy().to_uppercase()).map(|e| if e == "DXF" { "DXF drawing".to_string() } else { format!("{e} part") });
    let material = v["material"].as_str().map(str::trim).filter(|m| !m.is_empty());
    match (kind, material) {
        (Some(k), Some(m)) => format!("{k}, {m}"),
        (Some(k), None) => k,
        (None, Some(m)) => m.to_string(),
        (None, None) => String::new(),
    }
}

/// The same for a library tool.
fn tool_short_of(t: &Tool) -> String {
    short(t.kind, t.diameter, t.angle)
}

fn short(kind: ToolKind, d: f64, angle: Option<f64>) -> String {
    let d = format!("{} mm", (d * 100.0).round() / 100.0);
    match kind {
        ToolKind::Flat => format!("{d} flat end mill"),
        ToolKind::Ball => format!("{d} ball end mill"),
        ToolKind::Drill => format!("{d} drill"),
        ToolKind::Chamfer => angle.map_or("V bit".to_string(), |a| format!("{a}° V bit")),
    }
}

/// A row of a step's list, 44 high: `small` over `big` when `label_first`, else `big` over
/// `small`. Only the selected row is filled.
fn row(ui: &mut egui::Ui, big: &str, small: &str, on: bool, label_first: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    let p = ui.painter_at(r);
    if on {
        p.rect_filled(r, 8.0, theme::panel());
    } else if resp.hovered() {
        p.rect_filled(r, 8.0, theme::panel().gamma_multiply(0.5));
    }
    let big_c = if on { theme::accent() } else { theme::ink() };
    let (top, bottom) = if label_first { ((small, 13.0, theme::muted()), (big, 16.0, big_c)) } else { ((big, 16.0, big_c), (small, 13.0, theme::muted())) };
    // too long for the row: cut short with an ellipsis
    let line = |(text, size, c): (&str, f32, egui::Color32)| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), c);
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 24.0);
        p.layout_job(job)
    };
    let (top, bottom) = (line(top), line(bottom));
    let at = r.left_bottom() + vec2(12.0, -4.0 - bottom.size().y);
    p.galley(r.left_top() + vec2(12.0, 4.0), top, theme::ink());
    p.galley(at, bottom, theme::ink());
    resp
}

/// A line of a card: a name, and its value beside it.
fn fact(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(116.0, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(116.0);
            ui.label(egui::RichText::new(k).color(theme::muted()));
        });
        ui.add(egui::Label::new(v).wrap());
    });
    ui.separator();
}

/// A choice of a card, filled when it is the one taken.
fn choice(ui: &mut egui::Ui, on: bool, text: &str) -> bool {
    let b = egui::Button::new(egui::RichText::new(text).color(if on { theme::accent() } else { theme::ink() })).fill(if on { theme::p().hover } else { egui::Color32::TRANSPARENT }).stroke(Stroke::new(1.0, if on { theme::accent() } else { theme::line() })).corner_radius(8.0).min_size(vec2(0.0, 36.0));
    ui.add(b).clicked()
}

/// A length as the cards show it: up to two decimals, none when whole.
fn mm(v: f64) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

/// A kind of feature the part showed: from its exact faces, its round holes of one diameter or
/// its countersinks; from its triangles, one of its [`Area`]s.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Feature {
    Holes(f64),
    Countersinks,
    Area(usize),
}

/// What a flat or wall area of the part is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// The flat faces at the part's top.
    Top,
    /// Floors closed in on every side, all one depth.
    Pocket,
    /// Floors open to the outside, all one depth.
    Step,
    /// The walls around the outside of the part.
    Outside,
}

/// Faces of the part found from its triangles, by kind and depth below the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub spot: Spot,
    pub depth: f64,
    /// How many separate floors.
    pub n: usize,
    /// Indices into the part's triangles.
    pub tris: Vec<usize>,
    /// mm²
    pub size: f64,
}

/// The top face, pockets, steps and outside walls of a part, Z up, from a top-down picture of it.
pub(crate) fn areas(tris: &[crate::cam::Tri]) -> Vec<Area> {
    look(tris).areas
}

/// What a part with no exact faces shows from its triangles alone.
#[derive(Default)]
pub(crate) struct Look {
    pub areas: Vec<Area>,
    /// Through holes, and blind ones with flat bottoms, each kept only when its wall's corners
    /// lie on a circle.
    pub holes: Vec<crate::cam::Hole>,
    /// Countersinks round those holes' tops.
    pub cones: Vec<crate::cam::Cone>,
    /// Rounded inside corners of the walls.
    pub corners: Vec<crate::cam::Hole>,
}

/// [`areas`], and the holes, countersinks and rounded inside corners of a part with no exact faces.
pub(crate) fn look(tris: &[crate::cam::Tri]) -> Look {
    use std::collections::HashMap;
    if tris.is_empty() {
        return Look::default();
    }
    let (lo, hi) = crate::bbox(tris);
    let normal = |t: &crate::cam::Tri| {
        let (u, v) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
        let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        if l < 1e-12 { ([0.0; 3], 0.0) } else { ([c[0] / l, c[1] / l, c[2] / l], l / 2.0) }
    };
    // the picture: cells with one empty ring all round, each the highest face over it
    let cell = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 256.0).max(0.05);
    let (w, h) = (((hi[0] - lo[0]) / cell) as usize + 3, ((hi[1] - lo[1]) / cell) as usize + 3);
    let at = |x: f64, y: f64| ((((x - lo[0]) / cell).floor() as isize + 1).clamp(0, w as isize - 1) as usize, (((y - lo[1]) / cell).floor() as isize + 1).clamp(0, h as isize - 1) as usize);
    let cover = |t: &crate::cam::Tri, f: &mut dyn FnMut(usize, f64)| {
        let (a, b) = (at(t[0][0].min(t[1][0]).min(t[2][0]), t[0][1].min(t[1][1]).min(t[2][1])), at(t[0][0].max(t[1][0]).max(t[2][0]), t[0][1].max(t[1][1]).max(t[2][1])));
        let d = (t[1][1] - t[2][1]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][1] - t[2][1]);
        let mut any = false;
        if d.abs() > 1e-12 {
            for j in a.1..=b.1 {
                for i in a.0..=b.0 {
                    let (x, y) = (lo[0] + (i as f64 - 0.5) * cell, lo[1] + (j as f64 - 0.5) * cell);
                    let l1 = ((t[1][1] - t[2][1]) * (x - t[2][0]) + (t[2][0] - t[1][0]) * (y - t[2][1])) / d;
                    let l2 = ((t[2][1] - t[0][1]) * (x - t[2][0]) + (t[0][0] - t[2][0]) * (y - t[2][1])) / d;
                    let l3 = 1.0 - l1 - l2;
                    if l1 >= -1e-9 && l2 >= -1e-9 && l3 >= -1e-9 {
                        f(j * w + i, l1 * t[0][2] + l2 * t[1][2] + l3 * t[2][2]);
                        any = true;
                    }
                }
            }
        }
        if !any {
            let c = at((t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0);
            f(c.1 * w + c.0, t[0][2].max(t[1][2]).max(t[2][2]));
        }
    };
    let mut height = vec![f64::NEG_INFINITY; w * h];
    for t in tris {
        if normal(t).0[2].abs() > 0.05 {
            cover(t, &mut |k, z| height[k] = height[k].max(z));
        }
    }
    let grow = |seed: Vec<usize>, ok: &dyn Fn(usize) -> bool| {
        let mut seen = vec![false; w * h];
        let mut todo = seed;
        for &k in &todo {
            seen[k] = true;
        }
        while let Some(k) = todo.pop() {
            let (i, j) = (k % w, k / w);
            for (di, dj) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                let (a, b) = (i as isize + di, j as isize + dj);
                if a >= 0 && b >= 0 && (a as usize) < w && (b as usize) < h {
                    let n = b as usize * w + a as usize;
                    if !seen[n] && ok(n) {
                        seen[n] = true;
                        todo.push(n);
                    }
                }
            }
        }
        seen
    };
    // empty cells reached from the edge of the picture; empty cells inside are holes
    let outside = grow(vec![0], &|n| height[n] == f64::NEG_INFINITY);
    // flat faces facing up, joined where they share a corner at the same height
    let flat: Vec<usize> = (0..tris.len()).filter(|&i| normal(&tris[i]).0[2] > 0.999).collect();
    let mut parent: Vec<usize> = (0..flat.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut corner: HashMap<[i64; 3], usize> = HashMap::new();
    for (f, &i) in flat.iter().enumerate() {
        for v in tris[i] {
            let key = v.map(|c| (c * 1000.0).round() as i64);
            match corner.get(&key) {
                Some(&g) => {
                    let (a, b) = (root(&mut parent, f), root(&mut parent, g));
                    parent[a] = b;
                }
                None => {
                    corner.insert(key, f);
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for f in 0..flat.len() {
        let r = root(&mut parent, f);
        groups.entry(r).or_default().push(flat[f]);
    }
    let mut groups: Vec<Vec<usize>> = groups.into_values().collect();
    groups.sort_by_key(|g| g[0]);
    let least = ((hi[0] - lo[0]) * (hi[1] - lo[1]) * 0.001).max(1.0);
    let size = |g: &[usize]| g.iter().map(|&i| normal(&tris[i]).1).sum::<f64>();
    let mut out: Vec<Area> = Vec::new();
    let add = |spot: Spot, depth: f64, mut g: Vec<usize>, out: &mut Vec<Area>| {
        let s = size(&g);
        match out.iter_mut().find(|a| a.spot == spot && (a.depth - depth).abs() < 0.01) {
            Some(a) => {
                a.n += 1;
                a.size += s;
                a.tris.append(&mut g);
            }
            None => out.push(Area { spot, depth, n: 1, tris: g, size: s }),
        }
    };
    // the corners of the walls, for fitting circles to
    let wall_pts: Vec<[f64; 3]> = tris.iter().filter(|t| normal(t).0[2].abs() < 0.05 && normal(t).1 > 0.0).flatten().copied().collect();
    let centre = |cells: &[usize]| {
        let n = cells.len() as f64;
        let (sx, sy) = cells.iter().fold((0.0, 0.0), |(x, y), &k| (x + lo[0] + ((k % w) as f64 - 0.5) * cell, y + lo[1] + ((k / w) as f64 - 0.5) * cell));
        ([sx / n, sy / n], (n / std::f64::consts::PI).sqrt() * cell)
    };
    // a round hole about `c`, roughly `r0` across, when the wall corners near that radius lie on a circle all round
    let fit = |c: [f64; 2], r0: f64| -> Option<crate::cam::Hole> {
        let band = 0.3 * r0 + 1.5 * cell;
        let near: Vec<&[f64; 3]> = wall_pts.iter().filter(|p| ((p[0] - c[0]).hypot(p[1] - c[1]) - r0).abs() < band).collect();
        if near.len() < 8 {
            return None;
        }
        let ([x, y], r) = circle(&near.iter().map(|p| [p[0], p[1]]).collect::<Vec<_>>()).filter(|f| f.1 >= 0.25)?;
        let (cx, cy) = (x - c[0], y - c[1]);
        // all the way round: no gap wider than a sixth of a turn between corners
        let mut ang: Vec<f64> = near.iter().map(|p| (p[1] - c[1] - cy).atan2(p[0] - c[0] - cx)).collect();
        ang.sort_by(f64::total_cmp);
        let gap = ang.windows(2).map(|w| w[1] - w[0]).fold(ang[0] + std::f64::consts::TAU - ang[ang.len() - 1], f64::max);
        if gap > std::f64::consts::TAU / 6.0 {
            return None;
        }
        let (bottom, top) = near.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[2]), b.max(p[2])));
        Some(crate::cam::Hole { at: [c[0] + cx, c[1] + cy], d: 2.0 * r, top, bottom })
    };
    let mut holes = Vec::new();
    // through holes: the open patches the outside doesn't reach
    let mut done = vec![false; w * h];
    for k in 0..w * h {
        if done[k] || outside[k] || height[k] != f64::NEG_INFINITY {
            continue;
        }
        let patch = grow(vec![k], &|n| !outside[n] && height[n] == f64::NEG_INFINITY);
        let cells: Vec<usize> = (0..w * h).filter(|&n| patch[n]).collect();
        for &n in &cells {
            done[n] = true;
        }
        let (c, r0) = centre(&cells);
        holes.extend(fit(c, r0));
    }
    for g in groups {
        let z = tris[g[0]][0][2];
        if z >= hi[2] - 0.01 {
            add(Spot::Top, 0.0, g, &mut out);
            continue;
        }
        if g.iter().map(|&i| normal(&tris[i]).1).sum::<f64>() < least {
            continue;
        }
        let mut mine = Vec::new();
        for &i in &g {
            cover(&tris[i], &mut |k, _| mine.push(k));
        }
        // flowing out at this floor's level without climbing: reaching the outside makes it a step
        mine.sort_unstable();
        mine.dedup();
        let reach = grow(mine.clone(), &|n| height[n] <= z + 0.01);
        let spot = if reach.iter().zip(&outside).any(|(r, o)| *r && *o) { Spot::Step } else { Spot::Pocket };
        // a round pocket the size of its floor is a blind hole
        if spot == Spot::Pocket {
            let (c, r0) = centre(&mine);
            if let Some(hole) = fit(c, r0).filter(|h| (h.bottom - z).abs() < 0.05) {
                holes.push(hole);
                continue;
            }
        }
        add(spot, ((hi[2] - z) * 100.0).round() / 100.0, g, &mut out);
    }
    let walls: Vec<usize> = (0..tris.len())
        .filter(|&i| {
            let (n, a) = normal(&tris[i]);
            let l = n[0].hypot(n[1]);
            if a == 0.0 || n[2].abs() > 0.05 || l < 1e-9 {
                return false;
            }
            let t = &tris[i];
            let c = at((t[0][0] + t[1][0] + t[2][0]) / 3.0 + n[0] / l * cell * 1.5, (t[0][1] + t[1][1] + t[2][1]) / 3.0 + n[1] / l * cell * 1.5);
            outside[c.1 * w + c.0]
        })
        .collect();
    if !walls.is_empty() {
        let s = size(&walls);
        out.push(Area { spot: Spot::Outside, depth: 0.0, n: 1, tris: walls, size: s });
    }
    out.sort_by(|a, b| (a.spot as u8, a.depth).partial_cmp(&(b.spot as u8, b.depth)).unwrap_or(std::cmp::Ordering::Equal));
    // countersinks: the sloped faces round a hole's top, their corners' distance from its axis
    // growing in a straight line with height
    let mut cones = Vec::new();
    for h in &holes {
        let r = h.d / 2.0;
        let pts: Vec<[f64; 3]> = tris
            .iter()
            .filter(|t| (0.1..0.99).contains(&normal(t).0[2]))
            .flatten()
            .filter(|p| p[2] >= h.top - 0.01 && (p[0] - h.at[0]).hypot(p[1] - h.at[1]) < 4.0 * r + 1.0)
            .copied()
            .collect();
        if pts.len() < 8 {
            continue;
        }
        let dist = |p: &[f64; 3]| (p[0] - h.at[0]).hypot(p[1] - h.at[1]);
        let n = pts.len() as f64;
        let (mz, md) = (pts.iter().map(|p| p[2]).sum::<f64>() / n, pts.iter().map(dist).sum::<f64>() / n);
        let (sxy, sxx) = pts.iter().fold((0.0, 0.0), |(a, b), p| (a + (p[2] - mz) * (dist(p) - md), b + (p[2] - mz).powi(2)));
        if sxx < 1e-9 {
            continue;
        }
        let k = sxy / sxx;
        let half = k.atan().to_degrees();
        let off = |p: &[f64; 3]| (dist(p) - (md + k * (p[2] - mz))).abs();
        let mut ang: Vec<f64> = pts.iter().map(|p| (p[1] - h.at[1]).atan2(p[0] - h.at[0])).collect();
        ang.sort_by(f64::total_cmp);
        let gap = ang.windows(2).map(|w| w[1] - w[0]).fold(ang[0] + std::f64::consts::TAU - ang[ang.len() - 1], f64::max);
        if (1.0..89.0).contains(&half) && gap <= std::f64::consts::TAU / 6.0 && pts.iter().all(|p| off(p) < (0.02 * r).max(0.03)) {
            let (bottom, top) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[2]), b.max(p[2])));
            cones.push(crate::cam::Cone { at: h.at, apex: mz - md / k, half_angle: half, bottom, top });
        }
    }
    let corners = inside_corners(tris, &holes);
    Look { areas: out, holes, cones, corners }
}

/// The circle nearest `pts` in least squares, when every point lies within 2% of its radius
/// (0.02 mm for small ones).
fn circle(pts: &[[f64; 2]]) -> Option<([f64; 2], f64)> {
    if pts.len() < 3 {
        return None;
    }
    // x² + y² + Dx + Ey + F = 0, about the points' mean to keep the numbers small
    let n = pts.len() as f64;
    let c = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
    let (mut m, mut v) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for p in pts {
        let (x, y) = (p[0] - c[0], p[1] - c[1]);
        let row = [x, y, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += row[i] * row[j];
            }
            v[i] -= row[i] * (x * x + y * y);
        }
    }
    let det = |m: &[[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = det(&m);
    if d.abs() < 1e-12 {
        return None;
    }
    let solve = |k: usize| {
        let mut a = m;
        for i in 0..3 {
            a[i][k] = v[i];
        }
        det(&a) / d
    };
    let (cx, cy) = (-solve(0) / 2.0, -solve(1) / 2.0);
    let r = (cx * cx + cy * cy - solve(2)).sqrt();
    let on = |p: &[f64; 2]| ((p[0] - c[0] - cx).hypot(p[1] - c[1] - cy) - r).abs() <= (0.02 * r).max(0.02);
    (r.is_finite() && pts.iter().all(on)).then_some(([c[0] + cx, c[1] + cy], r))
}

/// Rounded inside corners from the walls' footprints: runs of small turns towards the open side,
/// each corner's radius from its facets' length and turn. Square corners, single bends and the
/// holes' own walls are left out.
fn inside_corners(tris: &[crate::cam::Tri], holes: &[crate::cam::Hole]) -> Vec<crate::cam::Hole> {
    use std::collections::HashMap;
    let key = |p: [f64; 2]| [(p[0] * 1000.0).round() as i64, (p[1] * 1000.0).round() as i64];
    // each wall's footprint once: its two ends, the way it faces, and the heights it spans
    let mut segs: HashMap<([i64; 2], [i64; 2]), ([[f64; 2]; 2], [f64; 2], f64, f64)> = HashMap::new();
    for t in tris {
        let (u, v) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
        let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        if l < 1e-12 || (c[2] / l).abs() > 0.05 {
            continue;
        }
        let n = [c[0] / l, c[1] / l];
        let nl = n[0].hypot(n[1]);
        let n = [n[0] / nl, n[1] / nl];
        // the two corners farthest apart across the wall
        let p: Vec<[f64; 2]> = t.iter().map(|p| [p[0], p[1]]).collect();
        let far = [(0, 1), (0, 2), (1, 2)].into_iter().max_by(|a, b| {
            let d = |(i, j): (usize, usize)| (p[i][0] - p[j][0]).hypot(p[i][1] - p[j][1]);
            d(*a).total_cmp(&d(*b))
        });
        let Some((i, j)) = far else { continue };
        if (p[i][0] - p[j][0]).hypot(p[i][1] - p[j][1]) < 1e-4 {
            continue;
        }
        let (a, b) = if key(p[i]) <= key(p[j]) { (p[i], p[j]) } else { (p[j], p[i]) };
        let (lo, hi) = (t[0][2].min(t[1][2]).min(t[2][2]), t[0][2].max(t[1][2]).max(t[2][2]));
        let e = segs.entry((key(a), key(b))).or_insert(([a, b], n, lo, hi));
        (e.2, e.3) = (e.2.min(lo), e.3.max(hi));
    }
    let segs: Vec<_> = segs.into_values().collect();
    let mut at: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
    for (i, s) in segs.iter().enumerate() {
        for p in s.0 {
            at.entry(key(p)).or_default().push(i);
        }
    }
    // each bend: where its arc's centre is, the radius, the heights, and its three corners
    let mut bends: Vec<([f64; 2], f64, f64, f64, [[f64; 2]; 3])> = Vec::new();
    for (k, s) in &at {
        let [i, j] = s[..] else { continue };
        let ((sa, na, la, ha), (sb, nb, lb, hb)) = (&segs[i], &segs[j]);
        let v = if key(sa[0]) == *k { sa[0] } else { sa[1] };
        let other = |s: &[[f64; 2]; 2]| if key(s[0]) == *k { s[1] } else { s[0] };
        let (a, b) = (other(sa), other(sb));
        // towards the open side: the other wall lies in front of this one
        if na[0] * (b[0] - v[0]) + na[1] * (b[1] - v[1]) <= 1e-6 {
            continue;
        }
        let turn = (na[0] * nb[0] + na[1] * nb[1]).clamp(-1.0, 1.0).acos();
        if !(0.5f64.to_radians()..46f64.to_radians()).contains(&turn) {
            continue;
        }
        // an arc's facets are alike: a facet meeting a long wall is where the arc ends
        let (l1, l2) = ((a[0] - v[0]).hypot(a[1] - v[1]), (b[0] - v[0]).hypot(b[1] - v[1]));
        if l1 > 2.0 * l2 || l2 > 2.0 * l1 {
            continue;
        }
        let len = (l1 + l2) / 2.0;
        let r = len / (2.0 * (turn / 2.0).sin());
        let (mx, my) = (na[0] + nb[0], na[1] + nb[1]);
        let ml = mx.hypot(my);
        bends.push(([v[0] + mx / ml * r, v[1] + my / ml * r], r, la.min(*lb), ha.max(*hb), [a, v, b]));
    }
    // an arc is two bends or more about one centre, its corners on one circle; a hole's own wall
    // is not a corner, nor is a sliver of wall
    let near = |c: [f64; 2], r: f64, at: [f64; 2], r2: f64| (at[0] - c[0]).hypot(at[1] - c[1]) < 0.15 * r + 0.05 && (r2 - r).abs() < 0.15 * r + 0.02;
    let mut groups: Vec<([f64; 2], f64, f64, f64, Vec<[f64; 2]>, usize)> = Vec::new();
    for (c, r, lo, hi, pts) in bends {
        if holes.iter().any(|h| near(c, r, h.at, h.d / 2.0)) {
            continue;
        }
        match groups.iter_mut().find(|g| near(g.0, g.1, c, r)) {
            Some(g) => {
                (g.2, g.3, g.5) = (g.2.min(lo), g.3.max(hi), g.5 + 1);
                g.4.extend(pts);
            }
            None => groups.push((c, r, lo, hi, pts.to_vec(), 1)),
        }
    }
    groups
        .into_iter()
        .filter(|g| g.5 >= 2 && g.3 - g.2 >= 0.1)
        .filter_map(|(_, _, lo, hi, mut pts, _)| {
            pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            pts.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-4);
            let (at, r) = circle(&pts)?;
            (!holes.iter().any(|h| near(at, r, h.at, h.d / 2.0))).then_some(crate::cam::Hole { at, d: 2.0 * r, top: hi, bottom: lo })
        })
        .fold(Vec::new(), |mut out: Vec<crate::cam::Hole>, c| {
            // one corner found twice, at different heights
            match out.iter_mut().find(|o| (o.at[0] - c.at[0]).hypot(o.at[1] - c.at[1]) < 0.05 && (o.d - c.d).abs() < 0.02 * c.d) {
                Some(o) => (o.top, o.bottom) = (o.top.max(c.top), o.bottom.min(c.bottom)),
                None => out.push(c),
            }
            out
        })
}

/// The part's features with how many there are of each: holes by diameter, smallest first,
/// then the countersinks, then the areas found from its triangles.
pub(crate) fn features(holes: &[crate::cam::Hole], cones: &[crate::cam::Cone], areas: &[Area]) -> Vec<(Feature, usize)> {
    let mut ds: Vec<f64> = Vec::new();
    for h in holes {
        if !ds.iter().any(|d| (d - h.d).abs() < 0.01) {
            ds.push(h.d);
        }
    }
    ds.sort_by(f64::total_cmp);
    let mut out: Vec<(Feature, usize)> = ds.into_iter().map(|d| (Feature::Holes(d), holes.iter().filter(|h| (h.d - d).abs() < 0.01).count())).collect();
    if !cones.is_empty() {
        out.push((Feature::Countersinks, cones.len()));
    }
    out.extend(areas.iter().enumerate().map(|(i, a)| (Feature::Area(i), a.n)));
    out
}

fn feature_name(f: &Feature, n: usize, areas: &[Area]) -> String {
    let depth = |a: &Area| mm(a.depth);
    match (f, n) {
        (Feature::Area(i), n) => match areas.get(*i) {
            Some(a @ Area { spot: Spot::Pocket, .. }) if n == 1 => format!("Pocket {} mm deep", depth(a)),
            Some(a @ Area { spot: Spot::Pocket, .. }) => format!("{n} pockets {} mm deep", depth(a)),
            Some(a @ Area { spot: Spot::Step, .. }) if n == 1 => format!("Step {} mm down", depth(a)),
            Some(a @ Area { spot: Spot::Step, .. }) => format!("{n} steps {} mm down", depth(a)),
            Some(Area { spot: Spot::Top, .. }) => "Top face".into(),
            Some(Area { spot: Spot::Outside, .. }) => "Outside walls".into(),
            None => String::new(),
        },
        (Feature::Holes(d), 1) => format!("Hole {} mm", mm(*d)),
        (Feature::Holes(d), n) => format!("{n} holes {} mm", mm(*d)),
        (Feature::Countersinks, 1) => "Countersink".into(),
        (Feature::Countersinks, n) => format!("{n} countersinks"),
    }
}

/// The triangles of `part` on the walls of feature `f`, each moved a hair off its wall towards
/// the axis, so they paint over the part.
pub(crate) fn feature_tris(part: &[crate::cam::Tri], setup: &crate::cam::Setup, f: &Feature, areas: &[Area]) -> Vec<crate::cam::Tri> {
    const TOL: f64 = 0.02;
    const LIFT: f64 = 0.03;
    if let Feature::Area(i) = f {
        // each lifted a hair off its face
        return areas.get(*i).map_or(Vec::new(), |a| {
            a.tris
                .iter()
                .filter_map(|&i| part.get(i))
                .map(|t| {
                    let (u, v) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
                    let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                    let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt().max(1e-12);
                    t.map(|p| [p[0] + c[0] / l * LIFT, p[1] + c[1] / l * LIFT, p[2] + c[2] / l * LIFT])
                })
                .collect()
        });
    }
    // each axis: where it is, how far its wall is from it at a height, and the heights it spans
    let walls: Vec<([f64; 2], Box<dyn Fn(f64) -> f64>, f64, f64)> = match f {
        Feature::Holes(d) => setup.holes.iter().filter(|h| (h.d - d).abs() < 0.01).map(|h| (h.at, Box::new(move |_| h.d / 2.0) as Box<dyn Fn(f64) -> f64>, h.bottom, h.top)).collect(),
        Feature::Area(_) => Vec::new(),
        Feature::Countersinks => setup
            .cones
            .iter()
            .map(|c| {
                let (apex, t) = (c.apex, c.half_angle.to_radians().tan());
                (c.at, Box::new(move |z: f64| (z - apex) * t) as Box<dyn Fn(f64) -> f64>, c.bottom, c.top)
            })
            .collect(),
    };
    let mut out = Vec::new();
    for t in part {
        for (at, r, lo, hi) in &walls {
            let on = |v: &[f64; 3]| v[2] >= lo - TOL && v[2] <= hi + TOL && ((v[0] - at[0]).hypot(v[1] - at[1]) - r(v[2])).abs() < TOL;
            if t.iter().all(on) {
                out.push(t.map(|v| {
                    let d = (v[0] - at[0]).hypot(v[1] - at[1]);
                    let k = if d > 2.0 * LIFT { (d - LIFT) / d } else { 1.0 };
                    [at[0] + (v[0] - at[0]) * k, at[1] + (v[1] - at[1]) * k, v[2]]
                }));
                break;
            }
        }
    }
    out
}

/// The card's main button: what comes next.
fn main_button(ui: &mut egui::Ui, enabled: bool, text: &str) -> bool {
    ui.add_space(8.0);
    let b = egui::Button::new(egui::RichText::new(text).color(theme::on_accent()).family(theme::bold()).size(17.0)).fill(if enabled { theme::accent() } else { theme::muted() }).corner_radius(8.0);
    let clicked = ui.add_enabled_ui(enabled, |ui| ui.add_sized(vec2(ui.available_width(), 52.0), b)).inner.clicked();
    ui.add_space(2.0);
    clicked
}

/// A card's title.
fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(22.0).family(theme::bold()).color(theme::accent()));
}

impl App {
    /// Opens `step`; the toolpaths show in Paths and Export once there are some.
    pub(crate) fn go(&mut self, step: Step) {
        (self.step, self.dirty) = (step, true);
        if step != Step::Paths {
            self.editing = None;
        }
    }

    /// The preview follows the step: on in Paths and Export when there are toolpaths.
    pub(crate) fn follow_step(&mut self) {
        let want = matches!(self.step, Step::Paths | Step::Export) && self.sliced.is_some();
        if want != self.previewing {
            (self.previewing, self.playing, self.dirty) = (want, false, true);
        }
    }

    /// Make paths: chooses the cutting steps from the part if there are none, then stops at
    /// Setup, asks, or calculates the toolpaths, as the settings say.
    pub(crate) fn make_paths(&mut self) {
        if self.ops.is_empty() {
            self.choose_steps();
        }
        if self.ops.is_empty() {
            return self.go(Step::Setup);
        }
        match self.settings.after_make {
            AfterMake::Setup => self.go(Step::Setup),
            AfterMake::Ask => {
                self.go(Step::Setup);
                self.ask_next = true;
            }
            AfterMake::Paths => self.see_paths(),
        }
    }

    /// Calculates the toolpaths if there are none or the job has changed since, and opens Paths.
    fn see_paths(&mut self) {
        if self.sliced.is_none() || self.stale {
            self.try_slice();
        }
        self.go(Step::Paths);
    }

    /// Chooses the cutting steps from the part and the tools; a failure shows on the card.
    fn choose_steps(&mut self) {
        self.auto();
        self.path_error = self.error.clone();
    }

    /// Starts calculating the toolpaths; a failure shows on the card.
    fn try_slice(&mut self) {
        self.slice();
        self.path_error = self.error.clone();
    }

    /// After Make paths, when the settings say to ask: check the setup first, or go straight to
    /// the toolpaths.
    pub(crate) fn ask_next_window(&mut self, ctx: &egui::Context) {
        if !self.ask_next {
            return;
        }
        let mut paths = false;
        let r = egui::Modal::new(egui::Id::unique("after make paths")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Cutting steps chosen");
            ui.label(format!("{} cutting steps for this part. Check the stock, the holding and the zero first, or make the toolpaths now?", self.ops.len()));
            ui.small("Settings can stop at Setup or make the toolpaths every time instead of asking.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, "Make the toolpaths").clicked() {
                    (paths, self.ask_next) = (true, false);
                }
                if ui.button("Check the setup first").clicked() {
                    self.ask_next = false;
                }
            });
        });
        if r.should_close() {
            self.ask_next = false;
        }
        if paths {
            self.see_paths();
        }
    }

    /// The steps across the top of the view, and the step's list and card.
    pub(crate) fn step_overlays(&mut self, ui: &mut egui::Ui, view: Rect) {
        let ctx = ui.ctx().clone();
        // the steps: each can be opened at any time
        let w = 4.0 * 112.0;
        egui::Area::new(egui::Id::unique("steps")).fixed_pos(pos2(view.center().x - w / 2.0, view.top() + 14.0)).order(egui::Order::Middle).show(&ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (step, name) in STEPS {
                    let (r, resp) = ui.allocate_exact_size(vec2(106.0, 40.0), Sense::click());
                    let on = self.step == step;
                    let c = if on { theme::accent() } else if resp.hovered() { theme::ink() } else { theme::p().ink.gamma_multiply(0.85) };
                    let p = ui.painter();
                    p.text(r.center() - vec2(0.0, 3.0), Align2::CENTER_CENTER, name, FontId::new(17.0, theme::bold()), c);
                    let line = Rect::from_min_max(pos2(r.left(), r.bottom() - 3.0), r.right_bottom());
                    p.rect_filled(line, 1.0, if on { theme::accent() } else { theme::line() });
                    if resp.clicked() {
                        self.go(step);
                    }
                }
            });
        });
        // the job's name, and the standard views
        let name = self.model_path.as_ref().and_then(|p| p.file_name()).map_or_else(|| self.title(), |n| n.to_string_lossy().into_owned());
        ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("job name"))).text(pos2(view.left() + EDGE + 8.0, view.top() + 32.0), Align2::LEFT_CENTER, name, FontId::new(21.0, theme::bold()), theme::ink());
        egui::Area::new(egui::Id::unique("views")).fixed_pos(pos2(view.right() - EDGE - 236.0, view.top() + 16.0)).order(egui::Order::Middle).show(&ctx, |ui| {
            ui.horizontal(|ui| {
                use solidcraft_viewport::StandardView;
                for (v, label) in [(StandardView::Iso, "3D"), (StandardView::Front, "Front"), (StandardView::Top, "Top"), (StandardView::Right, "Right")] {
                    let (r, resp) = ui.allocate_exact_size(vec2(54.0, 32.0), Sense::click());
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(15.5), if resp.hovered() { theme::accent() } else { theme::ink() });
                    if resp.clicked() {
                        self.view.look(v);
                    }
                }
            });
        });
        let top = view.top() + 76.0;
        // room left at the bottom for the command bar, and the playback bar over it
        let h = view.bottom() - top - if self.previewing { 160.0 } else { 96.0 };
        // a transform tool's panel takes the list's place while it is open
        if self.rail.is_none() || self.previewing {
            float(&ctx, "step list", pos2(view.left() + EDGE, top), LIST_W, h, egui::Frame::new(), |ui| self.step_list(ui));
        }
        float(&ctx, "step card", pos2(view.right() - EDGE - CARD_W, top), CARD_W, h - 110.0, card(), |ui| self.step_card(ui));
        self.command_bar(&ctx, view);
    }

    fn step_list(&mut self, ui: &mut egui::Ui) {
        match self.step {
            Step::Import => {
                card().stroke(Stroke::new(1.0, theme::line())).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new("Drop a part here").size(15.0).strong());
                        ui.small("STL, STEP, IGES, OBJ, 3MF, glTF or DXF");
                        ui.add_space(6.0);
                        if ui.button("Open a model…").clicked() {
                            self.open_model_dialog();
                        }
                    });
                });
                if !self.settings.recent.is_empty() {
                    ui.add_space(12.0);
                    ui.label(egui::RichText::new("Recent").small().color(theme::muted()));
                    let mut open = None;
                    for p in self.settings.recent.iter().take(8) {
                        let name = p.file_stem().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().into_owned());
                        let when = std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or("missing".to_string(), |d| format!("saved {}", crate::home::ago(d)));
                        let about = self.recent_about.entry(p.clone()).or_insert_with(|| job_about(p));
                        let when = if about.is_empty() { when } else { format!("{about} · {when}") };
                        let on = self.project_path.as_ref() == Some(p);
                        if row(ui, &name, &when, on, false).on_hover_text(p.display().to_string()).clicked() && !on && p.exists() {
                            open = Some(p.clone());
                        }
                    }
                    if let Some(p) = open {
                        self.open_project(&p);
                    }
                }
            }
            Step::Setup => {
                ui.label(egui::RichText::new("Select one to change it.").small().color(theme::muted()));
                ui.add_space(4.0);
                let [x, y, z] = self.stock.size;
                let mut stock = format!("{x:.1} × {y:.1} × {z:.1} mm");
                if !self.material.trim().is_empty() {
                    stock += &format!(", {}", self.material);
                }
                let sides = format!("{}{}", if self.two_sided { "Top, then bottom" } else { "Top only" }, if self.setups.is_empty() { String::new() } else { format!(", {} side setups", self.setups.len()) });
                let held = match (&self.holder, self.stock.jaws.is_empty()) {
                    (Some(h), _) => h.name.clone(),
                    (None, false) => format!("Jaws: {}", self.stock.jaws.iter().map(|s| format!("{s:?}").to_lowercase()).collect::<Vec<_>>().join(", ")),
                    (None, true) => "Nothing chosen".into(),
                };
                let heights = format!("Safe height {:.1} mm, resolution {:.2} mm", self.stock.safe_z, self.stock.res);
                let pace = self.pace_text();
                for (i, (label, value)) in SETUP_ROWS.iter().zip([sides, stock, held, heights, pace]).enumerate() {
                    if row(ui, &value, label, self.setup_row == i, true).clicked() {
                        self.setup_row = i;
                    }
                }
            }
            Step::Paths if self.sliced.is_some() => {
                self.path_list(ui);
                ui.add_space(8.0);
                egui::CollapsingHeader::new("Change the cutting steps").show(ui, |ui| self.operations_ui(ui));
            }
            Step::Paths => self.operations_ui(ui),
            Step::Export => self.export_list(ui),
        }
    }

    fn step_card(&mut self, ui: &mut egui::Ui) {
        match self.step {
            Step::Import => {
                if self.model.is_none() {
                    title(ui, "No part yet");
                    ui.label("Drop a part on the window, or open one.");
                    return;
                }
                self.import_card(ui);
                if main_button(ui, self.slicing.is_none(), "Make paths") {
                    self.make_paths();
                }
            }
            Step::Setup => {
                title(ui, SETUP_ROWS[self.setup_row]);
                self.setup_ui(ui, self.setup_row);
                let can = self.model.is_some() && self.slicing.is_none();
                if self.ops.is_empty() {
                    if let Some(e) = &self.path_error {
                        ui.colored_label(theme::err(), e);
                    }
                    if main_button(ui, can, "Make paths") {
                        self.choose_steps();
                        if !self.ops.is_empty() {
                            self.see_paths();
                        }
                    }
                } else if main_button(ui, can && self.ops.iter().any(|o| o.enabled), "See the paths") {
                    self.see_paths();
                }
            }
            Step::Paths => {
                if let Some(i) = self.editing.filter(|&i| i < self.ops.len()) {
                    self.op_editor(ui, i);
                    return;
                }
                match self.path_pick.filter(|&i| i < self.runs.len()) {
                    Some(i) => self.run_card(ui, i),
                    None if self.sliced.is_some() => {
                        self.preview_panel(ui);
                        if !self.auto_notes.is_empty() {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Chosen for you").strong());
                            for n in &self.auto_notes {
                                ui.small(format!("• {n}"));
                            }
                        }
                    }
                    None => {
                        title(ui, "No toolpaths yet");
                        ui.label("Choose a cutting step on the left to change it, or make the toolpaths.");
                    }
                }
                if self.stale {
                    ui.colored_label(theme::warn(), "Changed since the toolpaths were generated.");
                }
                if let Some(e) = &self.path_error {
                    ui.colored_label(theme::err(), e);
                }
                let can = self.model.is_some() && self.slicing.is_none() && self.ops.iter().any(|o| o.enabled);
                if self.sliced.is_none() || self.stale {
                    if main_button(ui, can, if self.sliced.is_none() { "Make the toolpaths" } else { "Update the toolpaths" }) {
                        self.try_slice();
                    }
                } else if main_button(ui, true, "Review files") {
                    self.go(Step::Export);
                }
            }
            Step::Export => self.export_card(ui),
        }
    }

    /// The Paths list: the toolpaths' runs in the order they cut, under their setup and tool,
    /// each with its time and how much of it playback has done. A click picks one and moves
    /// playback to its start; another click on it lets go.
    /// The job's pace in a line: its name, and what it changes.
    pub(crate) fn pace_text(&self) -> String {
        let name = match self.pace {
            crate::Pace::Careful => "Careful",
            crate::Pace::Normal => return "Normal: the library's data".into(),
            crate::Pace::Quick => "Quick",
        };
        match self.settings.pace_by(self.pace) {
            Some([f, d]) => format!("{name}: feeds {f:.0}%, layers {d:.0}%"),
            None => format!("{name}: no percentages set, so as Normal"),
        }
    }

    /// When the part has inside corners tighter than every tool cutting its walls: a smaller end
    /// mill from the library that could finish them, and the corner radius the paths leave.
    fn corner_choice(&self) -> Option<(f64, f64, Option<Tool>)> {
        let (m, s) = (self.model.as_ref()?, self.sliced.as_ref()?);
        let r = m.corners.iter().map(|c| c.d / 2.0).reduce(f64::min)?;
        let cut = s.passes.iter().filter(|p| matches!(p.op, OpKind::Rough | OpKind::Waterline | OpKind::Finish | OpKind::Contour) && matches!(p.tool, ToolKind::Flat | ToolKind::Ball)).map(|p| p.d / 2.0).reduce(f64::min)?;
        if cut <= r + 0.005 || self.corner_ok.is_some_and(|k| (k - r).abs() < 1e-6) {
            return None;
        }
        let top = m.bounds().1[2];
        let depth = m.corners.iter().filter(|c| (c.d / 2.0 - r).abs() < 1e-6).map(|c| top - c.bottom).fold(0.0, f64::max);
        Some((r, cut, tools::corner_tool(&self.kit(), &self.material, depth, r).cloned()))
    }

    /// The choice card for tight inside corners, above the list of paths.
    fn corner_card(&mut self, ui: &mut egui::Ui) {
        let Some((r, cut, tool)) = self.corner_choice() else { return };
        let mut add = false;
        let mut leave = false;
        egui::Frame::new().fill(theme::panel()).stroke(Stroke::new(1.0, theme::accent())).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("One choice for you").size(16.0).family(theme::bold()).color(theme::accent()));
            ui.add(egui::Label::new(format!("Some inside corners have a {} mm radius, tighter than the {} mm the smallest tool here leaves. They come out rounder unless a smaller end mill finishes them.", mm(r), mm(cut))).wrap());
            ui.add_space(6.0);
            match &tool {
                Some(t) => {
                    if choice(ui, false, &format!("Finish the walls with the {}", tool_short_of(t))) {
                        add = true;
                    }
                }
                None => {
                    ui.add(egui::Label::new(egui::RichText::new(format!("No flat end mill in the library is {} mm across or smaller with waterline data for {}.", mm(2.0 * r), if self.material.trim().is_empty() { "this material" } else { self.material.trim() })).color(theme::muted())).wrap());
                }
            }
            if choice(ui, false, &format!("Leave them at a {} mm radius", mm(cut))) {
                leave = true;
            }
        });
        ui.add_space(8.0);
        if let (true, Some(t)) = (add, &tool) {
            self.ops.push(crate::cam::Op::new(OpKind::Waterline, &t.name));
            self.dirty = true;
        }
        if add || leave {
            self.corner_ok = Some(r);
        }
    }

    fn path_list(&mut self, ui: &mut egui::Ui) {
        self.corner_card(ui);
        let Some(s) = &self.sliced else { return };
        let at = self.shown.min(s.moves.len());
        let mut click = None;
        let mut last = None;
        for (i, r) in self.runs.iter().enumerate() {
            let p = &s.passes[r.pass];
            let up = s.up_at(r.from);
            if s.ups.len() > 1 && last.is_none_or(|(u, _)| u != up) {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(format!("Setup {}: {}", up + 1, s.ups[up].face.title())).strong());
            }
            if last != Some((up, p.tool_no)) {
                // the tool's time: its runs in a row here
                let min: f64 = self.runs[i..].iter().take_while(|q| s.up_at(q.from) == up && s.passes[q.pass].tool_no == p.tool_no).map(|q| q.min).sum();
                ui.add_space(6.0);
                let name = tool_short(p);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(crate::sim::clock(min)).size(15.0).color(theme::muted()));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(egui::RichText::new(&name).size(15.0).color(theme::muted())).truncate()).on_hover_text(format!("T{} {}", p.tool_no, p.tool_name)));
                    });
                });
                last = Some((up, p.tool_no));
            }
            let on = self.path_pick == Some(i);
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
            let pa = ui.painter_at(rect);
            if on {
                pa.rect_filled(rect, 8.0, theme::panel());
            } else if resp.hovered() {
                pa.rect_filled(rect, 8.0, theme::panel().gamma_multiply(0.5));
            }
            // how much of the run playback has done
            let f = if at >= r.to { 1.0 } else if at <= r.from { 0.0 } else { (at - r.from) as f32 / (r.to - r.from) as f32 };
            let bar = Rect::from_min_size(pos2(rect.left() + 12.0, rect.center().y - 2.0), vec2(28.0, 4.0));
            pa.rect_filled(bar, 2.0, theme::line());
            pa.rect_filled(Rect::from_min_size(bar.min, vec2(28.0 * f, 4.0)), 2.0, theme::accent());
            pa.text(pos2(rect.left() + 52.0, rect.center().y), Align2::LEFT_CENTER, crate::op_label(p.op), FontId::proportional(16.0), if on { theme::accent() } else { theme::ink() });
            pa.text(pos2(rect.right() - 12.0, rect.center().y), Align2::RIGHT_CENTER, crate::sim::clock(r.min), FontId::proportional(15.0), theme::muted());
            if resp.clicked() {
                click = Some(i);
            }
        }
        if let Some(i) = click {
            if self.path_pick == Some(i) {
                self.path_pick = None;
            } else {
                self.path_pick = Some(i);
                (self.shown, self.playing, self.dirty, self.play_hint) = (self.runs[i].from, false, true, false);
            }
        }
    }

    /// The card about run `i`: what it does, its tool and numbers from the tool library or the
    /// cutting step, and its time.
    fn run_card(&mut self, ui: &mut egui::Ui, i: usize) {
        let Some(s) = &self.sliced else { return };
        let r = &self.runs[i];
        let p = &s.passes[r.pass];
        title(ui, crate::op_label(p.op));
        ui.label(format!("{}.", crate::ops_ui::blurb(p.op)));
        ui.add_space(6.0);
        let mut facts = vec![("Tool", format!("T{} {}", p.tool_no, tool_short(p))), ("Spindle", format!("{:.0} rpm", p.rpm)), ("Feed", format!("{:.0} mm/min", p.feed)), ("Plunge", format!("{:.0} mm/min", p.plunge)), ("Each layer", format!("{:.2} mm", p.step_down))];
        if matches!(p.op, crate::cam::OpKind::Face | crate::cam::OpKind::Rough | crate::cam::OpKind::Finish) {
            facts.push(("Stepover", format!("{:.2} mm", p.stepover)));
        }
        if s.ups.len() > 1 {
            facts.push(("Setup", s.ups[s.up_at(r.from)].face.title()));
        }
        facts.push(("Time", crate::sim::clock(r.min)));
        facts.push(("In the library", p.tool_name.clone()));
        for (k, v) in facts {
            fact(ui, k, &v);
        }
        // the cutting step the run came from: the first one switched on of its kind and tool
        let (kind, tool) = (p.op, p.tool_name.clone());
        let op = self.ops.iter().position(|o| o.enabled && o.kind == kind && o.tool == tool);
        if let Some(op) = op
            && ui.button("Change this cutting step").clicked()
        {
            self.editing = Some(op);
        }
    }

    /// The Import card: what the file is, the questions it leaves, and the features found in it.
    fn import_card(&mut self, ui: &mut egui::Ui) {
        let Some(m) = &self.model else { return };
        let mesh = m.dxf.is_none() && self.model_path.as_ref().is_some_and(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("stl")));
        // the scale that reads a file's numbers as inches; a DXF's depth is asked in mm
        let (inch, unitless) = match &m.dxf {
            Some(d) => (Xf::Scale([25.4, 25.4, 1.0]), !d.units_stated),
            None => (Xf::Scale([25.4; 3]), mesh),
        };
        let questions = usize::from(unitless) + usize::from(m.dxf.is_some());
        title(ui, match questions {
            0 => "Ready to go".to_string(),
            1 => "One question".to_string(),
            n => format!("{n} questions"),
        }.as_str());
        ui.label(if m.dxf.is_some() {
            "A flat outline: it has no depth of its own."
        } else if mesh {
            "A mesh: it stores no units, so its round holes and features are found from its triangles."
        } else {
            "Real faces and exact sizes, so there is nothing to answer."
        });
        ui.add_space(4.0);
        let s = m.size();
        fact(ui, "Size", &format!("{} × {} × {} mm", mm(s[0]), mm(s[1]), mm(s[2])));
        if let Some(fs) = &m.setup {
            fact(ui, "From the file", &fs.roles.to_string());
        }
        if unitless {
            ui.label(egui::RichText::new("Its numbers are in").strong());
            let inches = m.xforms.first() == Some(&inch);
            let mut pick = None;
            ui.horizontal(|ui| {
                if choice(ui, !inches, "Millimetres") {
                    pick = Some(false);
                }
                if choice(ui, inches, "Inches") {
                    pick = Some(true);
                }
            });
            if let Some(to) = pick.filter(|&to| to != inches) {
                self.set_inches(inch, to);
            }
        }
        if self.model.as_ref().is_some_and(|m| m.dxf.is_some()) {
            ui.label(egui::RichText::new("How deep, and what to cut").strong());
            self.dxf_ui(ui);
        }
        let Some(m) = &self.model else { return };
        if m.dxf.is_none() {
            let found = features(&m.holes, &m.cones, &m.areas);
            let n: usize = found.iter().map(|f| f.1).sum();
            fact(ui, "Features found", &if n == 0 { "None".to_string() } else { n.to_string() });
            let mut click = None;
            // a busy part: its biggest few areas, the rest behind a button
            const FEW: usize = 8;
            let all_id = ui.scope_id().with("all features");
            let all = ui.ctx().data(|d| d.get_temp::<bool>(all_id)).unwrap_or(false);
            let mut sizes: Vec<f64> = m.areas.iter().map(|a| a.size).collect();
            sizes.sort_by(|a, b| b.total_cmp(a));
            let cut = sizes.get(FEW).copied().unwrap_or(-1.0);
            let shown = |f: &Feature| all || !matches!(f, Feature::Area(i) if m.areas[*i].size <= cut);
            let hidden = found.iter().filter(|(f, _)| !shown(f)).count();
            ui.horizontal_wrapped(|ui| {
                for (i, (f, n)) in found.iter().enumerate() {
                    if (shown(f) || self.feature_pick == Some(i)) && choice(ui, self.feature_pick == Some(i), &feature_name(f, *n, &m.areas)) {
                        click = Some(i);
                    }
                }
                if hidden > 0 && choice(ui, false, &format!("{hidden} more")) {
                    ui.ctx().data_mut(|d| d.insert_temp(all_id, true));
                }
                if all && sizes.len() > FEW && choice(ui, false, "Fewer") {
                    ui.ctx().data_mut(|d| d.insert_temp(all_id, false));
                }
            });
            if let Some(i) = click {
                self.feature_pick = if self.feature_pick == Some(i) { None } else { Some(i) };
                self.dirty = true;
            }
        }
        if ui.button("Replace the model…").clicked() {
            self.open_model_dialog();
        }
    }

    /// Reads the part's numbers as inches (`inch`: the scale that does it, kept first among
    /// the part's changes) or as millimetres; stock sized to the part follows it.
    fn set_inches(&mut self, inch: Xf, on: bool) {
        let Some(m) = &mut self.model else { return };
        if on {
            m.xforms.insert(0, inch);
        } else if m.xforms.first() == Some(&inch) {
            m.xforms.remove(0);
        }
        m.reapply();
        if self.stock.centred {
            let s = m.size();
            (self.stock.size, self.stock.part_at) = ([s[0] + 10.0, s[1] + 10.0, s[2]], [5.0, 5.0, 0.0]);
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::{Cone, Hole, Setup};

    #[test]
    fn groups_holes_by_size_and_finds_their_walls() {
        let holes = vec![Hole { at: [10.0, 10.0], d: 5.5, top: 0.0, bottom: -10.0 }, Hole { at: [50.0, 30.0], d: 16.0, top: 0.0, bottom: -10.0 }, Hole { at: [90.0, 10.0], d: 5.5, top: 0.0, bottom: -10.0 }];
        let cones = vec![Cone { at: [30.0, 30.0], apex: -3.0, half_angle: 45.0, bottom: -1.0, top: 0.0 }];
        let found = features(&holes, &cones, &[]);
        assert_eq!(found, vec![(Feature::Holes(5.5), 2), (Feature::Holes(16.0), 1), (Feature::Countersinks, 1)]);
        assert_eq!(feature_name(&found[0].0, 2, &[]), "2 holes 5.5 mm");
        let setup = Setup { holes, cones, ..Default::default() };
        // a wall of the first hole, a piece of the top face, and the countersink's cone
        let wall = [[12.75, 10.0, 0.0], [10.0, 12.75, 0.0], [12.75, 10.0, -10.0]];
        let top = [[0.0, 0.0, 0.0], [12.75, 10.0, 0.0], [10.0, 12.75, 0.0]];
        let cone = [[33.0, 30.0, 0.0], [30.0, 33.0, 0.0], [32.0, 30.0, -1.0]];
        let lit = feature_tris(&[wall, top, cone], &setup, &Feature::Holes(5.5), &[]);
        assert_eq!(lit.len(), 1);
        assert!(((lit[0][0][0] - 10.0) - 2.72).abs() < 1e-9, "moved towards the axis");
        assert_eq!(feature_tris(&[wall, top, cone], &setup, &Feature::Countersinks, &[]).len(), 1);
    }

    /// A closed mesh of square columns 10 mm wide, `h[j][i]` high (0: none), faces outward.
    fn columns(h: &[&[f64]]) -> Vec<crate::cam::Tri> {
        let mut out = Vec::new();
        let mut quad = |p: [[f64; 3]; 4], want: [f64; 3]| {
            let (u, v) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
            let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let p = if c[0] * want[0] + c[1] * want[1] + c[2] * want[2] < 0.0 { [p[3], p[2], p[1], p[0]] } else { p };
            out.push([p[0], p[1], p[2]]);
            out.push([p[0], p[2], p[3]]);
        };
        let at = |i: isize, j: isize| if i < 0 || j < 0 || j as usize >= h.len() || i as usize >= h[0].len() { 0.0 } else { h[j as usize][i as usize] };
        for j in 0..h.len() as isize {
            for i in 0..h[0].len() as isize {
                let z = at(i, j);
                if z == 0.0 {
                    continue;
                }
                let (x0, y0, x1, y1) = (i as f64 * 10.0, j as f64 * 10.0, i as f64 * 10.0 + 10.0, j as f64 * 10.0 + 10.0);
                quad([[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]], [0.0, 0.0, 1.0]);
                quad([[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]], [0.0, 0.0, -1.0]);
                for (di, dj, a, b) in [(1, 0, [x1, y0], [x1, y1]), (-1, 0, [x0, y0], [x0, y1]), (0, 1, [x0, y1], [x1, y1]), (0, -1, [x0, y0], [x1, y0])] {
                    let n = at(i + di, j + dj);
                    if n < z {
                        quad([[a[0], a[1], n], [b[0], b[1], n], [b[0], b[1], z], [a[0], a[1], z]], [di as f64, dj as f64, 0.0]);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn finds_the_top_pockets_steps_and_outside() {
        // a block 10 high, a pocket 4 deep in the middle, a step 3 down along the left
        let row = |p: bool| -> Vec<f64> { (0..8).map(|i| if i == 0 { 7.0 } else if p && (3..6).contains(&i) { 6.0 } else { 10.0 }).collect() };
        let rows: Vec<Vec<f64>> = (0..6).map(|j| row((2..4).contains(&j))).collect();
        let h: Vec<&[f64]> = rows.iter().map(|r| r.as_slice()).collect();
        let part = columns(&h);
        let found = areas(&part);
        let kinds: Vec<(Spot, f64, usize)> = found.iter().map(|a| (a.spot, a.depth, a.n)).collect();
        assert_eq!(kinds, vec![(Spot::Top, 0.0, 1), (Spot::Pocket, 4.0, 1), (Spot::Step, 3.0, 1), (Spot::Outside, 0.0, 1)]);
        assert_eq!(feature_name(&Feature::Area(1), 1, &found), "Pocket 4 mm deep");
        // the outside walls are the block's own, not the pocket's or the step's riser
        let outer = &found[3].tris;
        assert!(outer.iter().all(|&i| part[i].iter().all(|p| p[0] < 1e-9 || p[0] > 80.0 - 1e-9 || p[1] < 1e-9 || p[1] > 60.0 - 1e-9)));
        assert_eq!(feature_tris(&part, &Setup::default(), &Feature::Area(1), &found).len(), found[1].tris.len());
        let l = look(&part);
        assert!(l.holes.is_empty() && l.corners.is_empty(), "no round holes or rounded corners in a square pocket");
    }

    /// A plate with a round wall of `n` sides at `at`, radius `r`, `depth` deep from the top (10:
    /// through), its floor flat.
    fn plate_with_hole(at: [f64; 2], r: f64, depth: f64, n: usize) -> Vec<crate::cam::Tri> {
        let (lo, hi) = ([0.0, 0.0], [60.0, 40.0]);
        let ring: Vec<[f64; 2]> = (0..n).map(|k| { let a = k as f64 * std::f64::consts::TAU / n as f64; [at[0] + r * a.cos(), at[1] + r * a.sin()] }).collect();
        let bottom = 10.0 - depth;
        let mut out = Vec::new();
        // the top: fans from each plate corner to the ring's quarter it faces, then the gaps between
        let corners = [[hi[0], hi[1]], [lo[0], hi[1]], [lo[0], lo[1]], [hi[0], lo[1]]];
        for k in 0..n {
            let (a, b) = (ring[k], ring[(k + 1) % n]);
            let mid = ((k as f64 + 0.5) / n as f64 * 4.0) as usize % 4;
            out.push([[a[0], a[1], 10.0], [corners[mid][0], corners[mid][1], 10.0], [b[0], b[1], 10.0]]);
        }
        for q in 0..4 {
            let k = q * n / 4;
            out.push([[ring[k][0], ring[k][1], 10.0], [corners[(q + 3) % 4][0], corners[(q + 3) % 4][1], 10.0], [corners[q][0], corners[q][1], 10.0]]);
        }
        // the bottom: the top turned over when the hole goes through
        let top = out.len();
        if depth >= 10.0 {
            for i in 0..top {
                let t: crate::cam::Tri = out[i];
                out.push([[t[0][0], t[0][1], 0.0], [t[2][0], t[2][1], 0.0], [t[1][0], t[1][1], 0.0]]);
            }
        }
        for k in 0..n {
            let (a, b) = (ring[k], ring[(k + 1) % n]);
            // the hole's wall, facing in
            out.push([[a[0], a[1], 10.0], [b[0], b[1], 10.0], [b[0], b[1], bottom]]);
            out.push([[a[0], a[1], 10.0], [b[0], b[1], bottom], [a[0], a[1], bottom]]);
            if depth < 10.0 {
                out.push([[at[0], at[1], bottom], [a[0], a[1], bottom], [b[0], b[1], bottom]]);
            }
        }
        // the outside and the bottom
        let b = |x: f64, y: f64, z: f64| [x, y, z];
        for (p, q) in [([hi[0], lo[1]], [hi[0], hi[1]]), ([hi[0], hi[1]], [lo[0], hi[1]]), ([lo[0], hi[1]], [lo[0], lo[1]]), ([lo[0], lo[1]], [hi[0], lo[1]])] {
            out.push([b(p[0], p[1], 0.0), b(q[0], q[1], 0.0), b(q[0], q[1], 10.0)]);
            out.push([b(p[0], p[1], 0.0), b(q[0], q[1], 10.0), b(p[0], p[1], 10.0)]);
        }
        if depth < 10.0 {
            out.push([b(lo[0], lo[1], 0.0), b(hi[0], hi[1], 0.0), b(hi[0], lo[1], 0.0)]);
            out.push([b(lo[0], lo[1], 0.0), b(lo[0], hi[1], 0.0), b(hi[0], hi[1], 0.0)]);
        }
        out
    }

    /// The walls of a pocket `w` by `h`, its corners rounded to `r` in `n` facets each, facing in.
    fn rounded_pocket_walls(w: f64, h: f64, r: f64, n: usize) -> Vec<crate::cam::Tri> {
        let mut ring: Vec<[f64; 2]> = Vec::new();
        for (q, c) in [[w - r, r], [w - r, h - r], [r, h - r], [r, r]].iter().enumerate() {
            for k in 0..=n {
                let a = (q as f64 - 1.0) * std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::FRAC_PI_2 / n as f64;
                ring.push([c[0] + r * a.cos(), c[1] + r * a.sin()]);
            }
        }
        // going round anticlockwise, the pocket on the left: facing it means facing left
        (0..ring.len())
            .flat_map(|k| {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                [[[a[0], a[1], 5.0], [a[0], a[1], 10.0], [b[0], b[1], 10.0]], [[a[0], a[1], 5.0], [b[0], b[1], 10.0], [b[0], b[1], 5.0]]]
            })
            .filter(|t| (t[0][0] - t[2][0]).hypot(t[0][1] - t[2][1]) > 1e-9)
            .collect()
    }

    #[test]
    fn finds_rounded_inside_corners() {
        let walls = rounded_pocket_walls(30.0, 20.0, 3.0, 6);
        let mut c = inside_corners(&walls, &[]);
        // by position to the micron: corners at the same X differ in its last digits
        let key = |h: &crate::cam::Hole| ((h.at[0] * 1e6).round(), (h.at[1] * 1e6).round());
        c.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
        assert_eq!(c.len(), 4, "{c:?}");
        for (h, at) in c.iter().zip([[3.0, 3.0], [3.0, 17.0], [27.0, 3.0], [27.0, 17.0]]) {
            assert!((h.d - 6.0).abs() < 1e-6 && (h.at[0] - at[0]).abs() < 1e-6 && (h.at[1] - at[1]).abs() < 1e-6 && h.bottom == 5.0 && h.top == 10.0, "{h:?}");
        }
        // a round hole of the same size is a hole, not four corners
        let hole = crate::cam::Hole { at: [3.0, 3.0], d: 6.0, top: 10.0, bottom: 5.0 };
        assert_eq!(inside_corners(&walls, &[hole]).len(), 3);
    }

    #[test]
    fn finds_a_countersink_round_a_mesh_hole() {
        // a 90° countersink widening the 8 mm hole to 12 mm across
        let mut part = plate_with_hole([30.0, 20.0], 4.0, 10.0, 48);
        let n = 48;
        for k in 0..n {
            let (a0, a1) = (k as f64 * std::f64::consts::TAU / n as f64, (k + 1) as f64 * std::f64::consts::TAU / n as f64);
            let p = |a: f64, r: f64, z: f64| [30.0 + r * a.cos(), 20.0 + r * a.sin(), z];
            // facing up and in: from the hole's edge at Z 10 to 6 mm out at Z 12
            part.push([p(a0, 4.0, 10.0), p(a1, 6.0, 12.0), p(a1, 4.0, 10.0)]);
            part.push([p(a0, 4.0, 10.0), p(a0, 6.0, 12.0), p(a1, 6.0, 12.0)]);
        }
        let l = look(&part);
        assert_eq!(l.holes.len(), 1);
        assert_eq!(l.cones.len(), 1, "{:?}", l.holes);
        let c = &l.cones[0];
        assert!((c.half_angle - 45.0).abs() < 1e-6 && (c.apex - 6.0).abs() < 1e-6 && c.bottom == 10.0 && c.top == 12.0, "{c:?}");
    }

    #[test]
    fn finds_round_holes_in_a_mesh() {
        for (depth, n) in [(10.0, 48), (4.0, 32)] {
            let l = look(&plate_with_hole([30.0, 20.0], 4.0, depth, n));
            assert!(l.corners.is_empty(), "a hole's wall is not a corner");
            let holes = l.holes;
            assert_eq!(holes.len(), 1, "depth {depth}");
            let h = &holes[0];
            assert!((h.at[0] - 30.0).abs() < 0.01 && (h.at[1] - 20.0).abs() < 0.01, "{h:?}");
            // the facets' corners are on the circle
            assert!((h.d - 8.0).abs() < 0.01 && (h.top - 10.0).abs() < 1e-9 && (h.bottom - (10.0 - depth)).abs() < 1e-9, "{h:?}");
        }
    }
}
