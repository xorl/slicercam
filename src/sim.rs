//! Preview: the stock cut away move by move (a height map swept by each cutter's profile), the
//! playback controls, and the export dialog.

use crate::cam::{Move, Pass, ToolKind};
use crate::theme::{self, Icon};
use crate::{App, op_label};
use cad_values::Vec3;
use egui::vec2;

/// The stock as two grids of heights, its top and its bottom, cut down by the moves played so
/// far: a second side's moves (turned back into the first side's frame) cut the bottom up.
pub struct Sim {
    stock: [f64; 3],
    nx: usize,
    ny: usize,
    res: f64,
    h: Vec<f32>,
    /// The stock's bottom, raised where the second side cut up into it.
    b: Vec<f32>,
    /// Moves applied so far.
    pub applied: usize,
    /// A cutting move went through the stock at rapid: the index of the first.
    pub crash: Option<usize>,
}

/// Cells at most this many: finer looks better, coarser plays faster.
const MAX_CELLS: f64 = 160_000.0;

impl Sim {
    pub fn new(stock: [f64; 3]) -> Sim {
        let res = (stock[0] * stock[1] / MAX_CELLS).sqrt().max(0.1);
        let (nx, ny) = ((stock[0] / res).ceil() as usize + 1, (stock[1] / res).ceil() as usize + 1);
        Sim { stock, nx, ny, res, h: vec![0.0; nx * ny], b: vec![-stock[2] as f32; nx * ny], applied: 0, crash: None }
    }

    pub fn fits(&self, stock: [f64; 3]) -> bool {
        self.stock == stock
    }

    /// Plays `moves` up to `upto`: onward from where it got to, or from the start when going back.
    /// From `side_b` on the tool points up, cutting the stock from below.
    pub fn advance(&mut self, moves: &[Move], passes: &[Pass], side_b: Option<usize>, upto: usize) {
        let upto = upto.min(moves.len());
        if upto < self.applied {
            self.h.fill(0.0);
            self.b.fill(-self.stock[2] as f32);
            (self.applied, self.crash) = (0, None);
        }
        let mut kernels: Vec<Option<Vec<(isize, isize, f32)>>> = vec![None; passes.len()];
        for i in self.applied.max(1)..upto {
            let (a, b) = (moves[i - 1], moves[i]);
            let up = side_b.is_some_and(|f| i >= f);
            if side_b == Some(i) {
                // turning the part over: no move joins the two sides
                continue;
            }
            let k = kernels[b.pass].get_or_insert_with(|| kernel(&passes[b.pass], self.res));
            if b.rapid {
                // a rapid through the stock still standing is a crash: note it, but cut anyway
                if self.crash.is_none() && self.inside(a.p, b.p) {
                    self.crash = Some(i);
                }
            }
            let len = ((b.p[0] - a.p[0]).powi(2) + (b.p[1] - a.p[1]).powi(2)).sqrt();
            let n = (len / (self.res * 0.7)).ceil().max(1.0) as usize;
            for s in 0..=n {
                let t = s as f64 / n as f64;
                let p = [a.p[0] + (b.p[0] - a.p[0]) * t, a.p[1] + (b.p[1] - a.p[1]) * t, a.p[2] + (b.p[2] - a.p[2]) * t];
                self.stamp(p, k, up);
            }
        }
        self.applied = upto.max(self.applied);
    }

    /// Whether the straight line from a to b passes through the stock still standing anywhere
    /// along it (not just at its ends: a long rapid can cross the part between two clear points).
    fn inside(&self, a: [f64; 3], b: [f64; 3]) -> bool {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let n = (len / self.res).ceil().max(1.0) as usize;
        (0..=n).any(|s| {
            let t = s as f64 / n as f64;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
            let (i, j) = ((p[0] / self.res).round(), (p[1] / self.res).round());
            if i < 0.0 || j < 0.0 || i as usize >= self.nx || j as usize >= self.ny {
                return false;
            }
            let c = j as usize * self.nx + i as usize;
            let z = p[2] as f32;
            z < self.h[c] - 0.05 && z > self.b[c] + 0.05
        })
    }

    fn stamp(&mut self, p: [f64; 3], k: &[(isize, isize, f32)], up: bool) {
        let (ci, cj) = ((p[0] / self.res).round() as isize, (p[1] / self.res).round() as isize);
        let z = p[2] as f32;
        let (bottom, top) = (-self.stock[2] as f32, 0.0);
        for &(di, dj, dz) in k {
            let (i, j) = (ci + di, cj + dj);
            if i < 0 || j < 0 || i as usize >= self.nx || j as usize >= self.ny {
                continue;
            }
            let c = j as usize * self.nx + i as usize;
            if up {
                self.b[c] = self.b[c].max(z - dz).min(top);
            } else {
                self.h[c] = self.h[c].min(z + dz).max(bottom);
        }
    }

    }

    /// The stock as it stands: top and bottom surfaces with smooth normals, and the walls round
    /// its edge. Where the two surfaces meet the stock is cut right through: nothing is drawn.
    pub fn mesh(&self) -> cad_mesh::Mesh {
        let mut m = cad_mesh::Mesh::default();
        let (nx, ny, r) = (self.nx, self.ny, self.res);
        let x = |i: usize| (i as f64 * r).min(self.stock[0]);
        let y = |j: usize| (j as f64 * r).min(self.stock[1]);
        let floor = -self.stock[2];
        // a point cut through has both surfaces at the bottom's height, so the two close up there
        let lo = |i: usize, j: usize| f64::from(self.b[j * nx + i]);
        let h = |i: usize, j: usize| f64::from(self.h[j * nx + i]).max(lo(i, j));
        let through = |i: usize, j: usize| [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].iter().all(|&(a, b)| h(a, b) <= lo(a, b) + 1e-3);
        let flat_under = |i: usize, j: usize| [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].iter().all(|&(a, b)| lo(a, b) <= floor + 1e-3);
        let normal = |f: &dyn Fn(usize, usize) -> f64, i: usize, j: usize, s: f64| {
            let (l, rr) = (f(i.saturating_sub(1), j), f((i + 1).min(nx - 1), j));
            let (d, u) = (f(i, j.saturating_sub(1)), f(i, (j + 1).min(ny - 1)));
            let n = Vec3::new(s * (l - rr), s * (d - u), s * 2.0 * r);
            let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
            Vec3::new(n.x / len, n.y / len, n.z / len)
        };
        for j in 0..ny {
            for i in 0..nx {
                m.positions.push(Vec3::new(x(i), y(j), h(i, j)));
                m.normals.push(normal(&h, i, j, 1.0));
            }
        }
        for j in 0..ny - 1 {
            for i in 0..nx - 1 {
                if through(i, j) {
                    continue;
                }
                let a = (j * nx + i) as u32;
                let (b, c, d) = (a + 1, a + nx as u32 + 1, a + nx as u32);
                m.triangles.push([a, b, c]);
                m.triangles.push([a, c, d]);
            }
        }
        // the bottom where the second side cut it, facing down
        let base = m.positions.len() as u32;
        let cut_under = (0..ny - 1).any(|j| (0..nx - 1).any(|i| !flat_under(i, j)));
        if cut_under {
            for j in 0..ny {
                for i in 0..nx {
                    m.positions.push(Vec3::new(x(i), y(j), lo(i, j)));
                    m.normals.push(normal(&lo, i, j, -1.0));
                }
            }
            for j in 0..ny - 1 {
                for i in 0..nx - 1 {
                    if through(i, j) || flat_under(i, j) {
                        continue;
                    }
                    let a = base + (j * nx + i) as u32;
                    let (b, c, d) = (a + 1, a + nx as u32 + 1, a + nx as u32);
                    m.triangles.push([a, c, b]);
                    m.triangles.push([a, d, c]);
                }
            }
        }
        // walls: a strip down each edge to the bottom, then the flat of the bottom
        let quad = |m: &mut cad_mesh::Mesh, p: [Vec3; 4], n: Vec3| {
            let s = m.positions.len() as u32;
            m.positions.extend(p);
            m.normals.extend([n; 4]);
            m.triangles.push([s, s + 1, s + 2]);
            m.triangles.push([s, s + 2, s + 3]);
        };
        for i in 0..nx - 1 {
            for (j, sign) in [(0, -1.0), (ny - 1, 1.0)] {
                let (a, b) = (Vec3::new(x(i), y(j), h(i, j)), Vec3::new(x(i + 1), y(j), h(i + 1, j)));
                let (a0, b0) = (Vec3::new(a.x, a.y, lo(i, j)), Vec3::new(b.x, b.y, lo(i + 1, j)));
                if a.z - a0.z <= 1e-3 && b.z - b0.z <= 1e-3 {
                    continue;
                }
                let p = if sign < 0.0 { [a0, b0, b, a] } else { [b0, a0, a, b] };
                quad(&mut m, p, Vec3::new(0.0, sign, 0.0));
            }
        }
        for j in 0..ny - 1 {
            for (i, sign) in [(0, -1.0), (nx - 1, 1.0)] {
                let (a, b) = (Vec3::new(x(i), y(j), h(i, j)), Vec3::new(x(i), y(j + 1), h(i, j + 1)));
                let (a0, b0) = (Vec3::new(a.x, a.y, lo(i, j)), Vec3::new(b.x, b.y, lo(i, j + 1)));
                if a.z - a0.z <= 1e-3 && b.z - b0.z <= 1e-3 {
                    continue;
                }
                let p = if sign > 0.0 { [a0, b0, b, a] } else { [b0, a0, a, b] };
                quad(&mut m, p, Vec3::new(sign, 0.0, 0.0));
            }
        }
        // the uncut bottom, row by row, in runs of cells
        let down = Vec3::new(0.0, 0.0, -1.0);
        let flat = |i: usize, j: usize| !through(i, j) && flat_under(i, j);
        for j in 0..ny - 1 {
            let mut i = 0;
            while i < nx - 1 {
                if !flat(i, j) {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < nx - 1 && flat(i, j) {
                    i += 1;
                }
                let (x0, x1, y0, y1) = (x(start), x(i), y(j), y(j + 1));
                quad(&mut m, [Vec3::new(x0, y0, floor), Vec3::new(x0, y1, floor), Vec3::new(x1, y1, floor), Vec3::new(x1, y0, floor)], down);
            }
        }
        m.tri_face = vec![0; m.triangles.len()];
        m
    }
}

/// Cells under the cutter and how far each sits above its tip.
fn kernel(p: &Pass, res: f64) -> Vec<(isize, isize, f32)> {
    let rad = p.d / 2.0;
    let n = (rad / res).ceil() as isize;
    let mut k = Vec::new();
    for dj in -n..=n {
        for di in -n..=n {
            let r = ((di * di + dj * dj) as f64).sqrt() * res;
            if r > rad + res * 0.5 {
                continue;
            }
            let r = r.min(rad);
            let dz = match p.tool {
                ToolKind::Flat => 0.0,
                ToolKind::Ball => rad - (rad * rad - r * r).max(0.0).sqrt(),
                ToolKind::Drill | ToolKind::Chamfer => {
                    let half = (p.angle.unwrap_or(if p.tool == ToolKind::Drill { 118.0 } else { 90.0 }) / 2.0).to_radians();
                    ((r - p.tip_d / 2.0).max(0.0)) / half.tan().max(1e-3)
                }
            };
            k.push((di, dj, dz as f32));
        }
    }
    k
}

/// A cutter as a mesh standing on its tip at `p`: a cylinder for the flutes and the shank.
pub fn tool_mesh(p: [f64; 3], d: f64, length: f64) -> cad_mesh::Mesh {
    let mut m = cad_mesh::Mesh::default();
    let (r, n) = (d / 2.0, 24);
    for k in 0..n {
        let (t0, t1) = (k as f64 / n as f64 * std::f64::consts::TAU, (k + 1) as f64 / n as f64 * std::f64::consts::TAU);
        let (c0, s0, c1, s1) = (t0.cos(), t0.sin(), t1.cos(), t1.sin());
        let s = m.positions.len() as u32;
        let v = |c: f64, sn: f64, z: f64| Vec3::new(p[0] + r * c, p[1] + r * sn, p[2] + z);
        m.positions.extend([v(c0, s0, 0.0), v(c1, s1, 0.0), v(c1, s1, length), v(c0, s0, length)]);
        m.normals.extend([Vec3::new(c0, s0, 0.0), Vec3::new(c1, s1, 0.0), Vec3::new(c1, s1, 0.0), Vec3::new(c0, s0, 0.0)]);
        m.triangles.push([s, s + 1, s + 2]);
        m.triangles.push([s, s + 2, s + 3]);
        // the tip disc
        let c = m.positions.len() as u32;
        m.positions.extend([Vec3::new(p[0], p[1], p[2]), v(c1, s1, 0.0), v(c0, s0, 0.0)]);
        m.normals.extend([Vec3::new(0.0, 0.0, -1.0); 3]);
        m.triangles.push([c, c + 1, c + 2]);
    }
    m.tri_face = vec![0; m.triangles.len()];
    m
}

/// What the preview shows.
#[derive(Clone, Copy)]
pub struct Display {
    pub stock: bool,
    pub paths: bool,
    pub part: bool,
    pub tool: bool,
    pub fixtures: bool,
    pub rapids: bool,
}

impl Default for Display {
    fn default() -> Self {
        Display { stock: true, paths: false, part: false, tool: true, fixtures: true, rapids: false }
    }
}

/// The export dialog's choices.
pub struct ExportState {
    pub open: bool,
    /// One file with M6 tool changes, or one file per tool.
    pub one_file: bool,
    pub chosen: Vec<bool>,
    /// Files being written, shown in their own window until closed.
    pub saving: Option<std::sync::Arc<std::sync::Mutex<Saving>>>,
    /// Files to write of which some are already there: waiting on overwrite or new names.
    pub confirm: Option<Vec<(std::path::PathBuf, String)>>,
}

impl Default for ExportState {
    fn default() -> Self {
        ExportState { open: false, one_file: true, chosen: Vec::new(), saving: None, confirm: None }
    }
}

/// G-code files being written in the background, and how far it has got.
#[derive(Default)]
pub struct Saving {
    /// Bytes to write in all, and written so far.
    pub total: u64,
    pub done: u64,
    /// The file being written now.
    pub current: String,
    pub saved: Vec<std::path::PathBuf>,
    pub failed: Vec<String>,
    pub finished: bool,
    /// The outcome has gone to the log.
    pub logged: bool,
}

/// Write `files` on a thread of their own, a piece at a time so the window can show how far it
/// has got (a slow disk or network folder can take a while over a big program).
fn start_saving(files: Vec<(std::path::PathBuf, String)>, ctx: &egui::Context) -> std::sync::Arc<std::sync::Mutex<Saving>> {
    use std::io::Write;
    let state = std::sync::Arc::new(std::sync::Mutex::new(Saving { total: files.iter().map(|f| f.1.len() as u64).sum(), ..Default::default() }));
    let (st, ctx) = (state.clone(), ctx.clone());
    std::thread::spawn(move || {
        let set = |f: &mut dyn FnMut(&mut Saving)| {
            if let Ok(mut s) = st.lock() {
                f(&mut s);
            }
            ctx.request_repaint();
        };
        for (path, text) in files {
            set(&mut |s| s.current = path.display().to_string());
            let wrote = std::fs::File::create(&path).and_then(|mut file| {
                for piece in text.as_bytes().chunks(256 * 1024) {
                    file.write_all(piece)?;
                    set(&mut |s| s.done += piece.len() as u64);
                }
                file.sync_all()
            });
            match wrote {
                Ok(()) => set(&mut |s| s.saved.push(path.clone())),
                Err(e) => set(&mut |s| s.failed.push(format!("{}: {e}", path.display()))),
            }
        }
        set(&mut |s| (s.finished, s.current) = (true, String::new()));
    });
    state
}

/// Show `path` in the system's file browser, selected where it can be.
fn reveal(path: &std::path::Path) {
    let r = if cfg!(target_os = "windows") {
        std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn()
    };
    let _ = r;
}

fn time(min: f64) -> String {
    format!("{}h {:02}m", (min / 60.0) as u32, (min % 60.0).ceil() as u32)
}

impl App {
    /// The right panel while previewing: what is shown, the job's numbers, the warnings.
    pub(crate) fn preview_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if theme::icon_button(ui, Icon::Up, "Back to the cutting steps").clicked() {
                self.exit_preview();
            }
            ui.heading("Simulation");
        });
        let Some(s) = &self.sliced else {
            ui.label("Generate the toolpaths to simulate them.");
            return;
        };
        theme::section(ui, "Display");
        let d = &mut self.display;
        let mut changed = false;
        changed |= ui.checkbox(&mut d.stock, "Material left").changed();
        changed |= ui.checkbox(&mut d.paths, "Tool paths").changed();
        if d.paths {
            changed |= ui.checkbox(&mut d.rapids, "Rapid moves").changed();
            changed |= ui.add(egui::Slider::new(&mut self.show_layers, 0..=s.layers).text("layers")).changed();
        }
        changed |= ui.checkbox(&mut d.part, "Final part").changed();
        changed |= ui.checkbox(&mut d.tool, "Tool").changed();
        changed |= ui.checkbox(&mut d.fixtures, "Vise and fixtures").changed();
        if changed {
            self.dirty = true;
        }
        theme::section(ui, "Job");
        let (cut, rapid, min) = crate::cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
        egui::Grid::new("job stats").num_columns(2).show(ui, |ui| {
            ui.label("Estimated time");
            ui.strong(time(min));
            ui.end_row();
            ui.label("Cutting");
            ui.label(format!("{:.1} m", cut / 1000.0));
            ui.end_row();
            ui.label("Rapids");
            ui.label(format!("{:.1} m", rapid / 1000.0));
            ui.end_row();
            ui.label("Tool runs");
            ui.label(s.split.len().to_string());
            ui.end_row();
        });
        ui.small("At programmed feeds; acceleration makes it longer.");
        if let Some(i) = self.sim.as_ref().and_then(|m| m.crash) {
            ui.colored_label(theme::err(), format!("A rapid move goes through stock at move {i}: check the safe height."));
        }
        if s.flip_at.is_some() {
            ui.colored_label(theme::warn(), "Two-sided: the part is turned over front to back half-way.");
        }
        for w in &s.warnings {
            ui.colored_label(theme::warn(), format!("• {w}"));
        }
        theme::section(ui, "Tool runs");
        let mut last = usize::MAX;
        for p in &s.passes {
            if p.tool_no != last {
                ui.strong(format!("T{} {}", p.tool_no, p.tool_name));
                last = p.tool_no;
            }
            ui.weak(format!("   {}: {:.0} mm/min, {:.0} rpm", op_label(p.op), p.feed, p.rpm));
        }
    }

    /// Play, pause, scrub and speed, over the bottom of the 3D view.
    pub(crate) fn playback_bar(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let Some(s) = &self.sliced else { return };
        let n = s.moves.len();
        let bar = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 34.0), vec2((rect.width() - 40.0).min(760.0), 44.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        egui::Frame::new().fill(theme::panel()).corner_radius(10.0).stroke(egui::Stroke::new(1.0, theme::line())).inner_margin(egui::Margin::symmetric(12, 8)).show(&mut ui, |ui| {
            ui.horizontal(|ui| {
                let icon = if self.playing { Icon::Pause } else { Icon::Play };
                let play = theme::icon_button(ui, icon, if self.playing { "Pause" } else { "Play" });
                if self.play_hint && !self.playing {
                    // new toolpaths wait at the start: a pulsing ring and a word on what to do
                    let t = ui.input(|i| i.time) as f32;
                    let pulse = 0.5 + 0.5 * (t * 4.0).sin();
                    let ring = play.rect.expand(2.0 + 3.0 * pulse);
                    let fg = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("play hint")));
                    fg.rect_stroke(ring, 8.0, egui::Stroke::new(2.0, theme::accent().gamma_multiply(0.5 + 0.5 * pulse)), egui::StrokeKind::Outside);
                    let text = "Press play to run the simulation";
                    let galley = fg.layout_no_wrap(text.into(), egui::FontId::proportional(13.0), theme::on_accent());
                    let at = egui::Rect::from_min_size(egui::pos2(play.rect.left() - 4.0, play.rect.top() - 18.0 - galley.size().y), galley.size() + vec2(16.0, 8.0));
                    fg.rect_filled(at, 6.0, theme::accent());
                    fg.galley(at.min + vec2(8.0, 4.0), galley, theme::on_accent());
                    ui.ctx().request_repaint();
                }
                if play.clicked() {
                    if !self.playing && self.shown >= n {
                        self.shown = 0;
                    }
                    self.playing = !self.playing;
                    self.play_hint = false;
                }
                if theme::icon_button(ui, Icon::Stop, "Show the finished job").clicked() {
                    (self.playing, self.shown, self.dirty, self.play_hint) = (false, usize::MAX, true, false);
                }
                let mut at = self.shown.min(n);
                ui.spacing_mut().slider_width = (ui.available_width() - 250.0).max(80.0);
                if ui.add(egui::Slider::new(&mut at, 0..=n).show_value(false)).changed() {
                    (self.shown, self.playing, self.dirty, self.play_hint) = (at, false, true, false);
                }
                let label = s.moves.get(at.max(1) - 1).filter(|_| at < n).map_or("done".to_string(), |m| {
                    let p = &s.passes[m.pass];
                    format!("T{} {} · Z {:.2}", p.tool_no, op_label(p.op), m.p[2])
                });
                ui.label(egui::RichText::new(label).small());
                egui::ComboBox::from_id_salt("speed").width(70.0).selected_text(format!("{}×", self.play_rate / 100.0)).show_ui(ui, |ui| {
                    for r in [25.0, 100.0, 400.0, 1600.0, 6400.0] {
                        ui.selectable_value(&mut self.play_rate, r, format!("{}×", r / 100.0));
                    }
                });
            });
        });
    }

    /// The export dialog: which programs, one file or one per tool, save or send.
    /// Two-sided playback stopped where the part is turned over: what to do on the machine there.
    pub(crate) fn turn_over_window(&mut self, ctx: &egui::Context) {
        if !self.turn_note || !self.previewing {
            self.turn_note = false;
            return;
        }
        let mut open = true;
        egui::Window::new("Turn the part over").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, [0.0, 70.0]).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label("Side A is done. On the machine, before side B:");
            ui.add_space(6.0);
            for (n, step) in [
                "Turn the part over front to back: the front edge goes to the back, left stays left.",
                "Clamp it down again, flat, in the same place.",
                "Re-zero (index) X and Y on the stock's front-left corner.",
                "Re-zero Z on the new top.",
            ]
            .iter()
            .enumerate()
            {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{}.", n + 1));
                    ui.label(*step);
                });
            }
            ui.add_space(4.0);
            ui.weak("The job pauses here (M0) so you can, or side B comes as its own files.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, "Carry on with side B").clicked() {
                    (self.turn_note, self.playing) = (false, true);
                }
                if ui.button("Stay here").clicked() {
                    self.turn_note = false;
                }
            });
        });
        if !open {
            self.turn_note = false;
        }
    }

    /// The files being saved: a bar while they are written, then what was saved, or not.
    fn saving_window(&mut self, ctx: &egui::Context) {
        let Some(t) = self.export.saving.clone() else { return };
        let Ok(mut st) = t.lock() else { return };
        if st.finished && !st.logged {
            st.logged = true;
            if !st.saved.is_empty() {
                let names: Vec<String> = st.saved.iter().map(|p| p.display().to_string()).collect();
                self.note = Some(format!("saved {}", names.join(", ")));
            }
            if !st.failed.is_empty() {
                self.error = Some(format!("Could not save {}", st.failed.join("; ")));
            }
        }
        let mut close = false;
        egui::Window::new("Saving G-code").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(520.0);
            let mb = |b: u64| b as f64 / 1e6;
            if !st.finished {
                ui.label(format!("Writing {}", st.current));
                ui.add(egui::ProgressBar::new(st.done as f32 / st.total.max(1) as f32).show_percentage());
                ui.small(format!("{:.1} of {:.1} MB", mb(st.done), mb(st.total)));
                return;
            }
            if st.failed.is_empty() {
                ui.label(format!("Saved {} {} ({:.1} MB):", st.saved.len(), if st.saved.len() == 1 { "file" } else { "files" }, mb(st.total)));
            } else {
                ui.colored_label(theme::err(), format!("{} of {} files could not be saved:", st.failed.len(), st.failed.len() + st.saved.len()));
                for f in &st.failed {
                    ui.colored_label(theme::err(), f);
                }
                if !st.saved.is_empty() {
                    ui.label("Saved:");
                }
            }
            for p in &st.saved {
                ui.monospace(p.display().to_string());
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if let Some(first) = st.saved.first()
                    && theme::primary(ui, true, "Show in folder").clicked()
                {
                    reveal(first);
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        drop(st);
        if close {
            self.export.saving = None;
        }
    }

    /// Some of the files to save are already there: overwrite them, save under new names beside
    /// them, or not save.
    fn overwrite_window(&mut self, ctx: &egui::Context) {
        let Some(files) = &self.export.confirm else { return };
        let paths: Vec<std::path::PathBuf> = files.iter().map(|f| f.0.clone()).collect();
        let there: Vec<&std::path::PathBuf> = paths.iter().filter(|p| p.exists()).collect();
        let renamed = fresh_names(paths.clone());
        let (mut choice, mut cancel) = (None, false);
        egui::Modal::new(egui::Id::unique("overwrite g-code")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(if there.len() == 1 { "This file is already there" } else { "These files are already there" });
            for p in &there {
                ui.monospace(p.display().to_string());
            }
            ui.add_space(4.0);
            if let Some(first) = renamed.first() {
                ui.small(format!("New files would be named like {}", first.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned())));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, "Overwrite").clicked() {
                    choice = Some(true);
                }
                if ui.button("Save as new files").clicked() {
                    choice = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if cancel {
            self.export.confirm = None;
        }
        if let Some(overwrite) = choice
            && let Some(mut files) = self.export.confirm.take()
        {
            if !overwrite {
                for (f, p) in files.iter_mut().zip(renamed) {
                    f.0 = p;
                }
            }
            self.export.saving = Some(start_saving(files, ctx));
        }
    }

    pub(crate) fn export_window(&mut self, ctx: &egui::Context) {
        self.saving_window(ctx);
        self.overwrite_window(ctx);
        if !self.export.open {
            return;
        }
        let Some(s) = &self.sliced else {
            self.export.open = false;
            return;
        };
        if self.export.chosen.len() != s.split.len() {
            self.export.chosen = vec![true; s.split.len()];
        }
        let mut open = true;
        let (mut save, mut send) = (false, false);
        egui::Window::new("Save G-code").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.export.one_file, true, "One file, M6 tool changes");
                ui.selectable_value(&mut self.export.one_file, false, "One file per tool");
            });
            ui.small(if self.export.one_file { "For gSender and controllers set up for tool changes." } else { "For GRBL senders without tool changes: pick which programs to save." });
            ui.separator();
            egui::Grid::new("programs").striped(true).num_columns(4).show(ui, |ui| {
                for h in ["", "Tool run", "Cutting steps", "Tool"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (i, (name, _)) in s.split.iter().enumerate() {
                    ui.add_enabled(!self.export.one_file, egui::Checkbox::without_text(&mut self.export.chosen[i]));
                    ui.label(format!("{}", i + 1));
                    let tool = name.rsplit(": ").next().unwrap_or(name);
                    let ops: Vec<&str> = s.passes.iter().filter(|p| p.tool_name == tool).map(|p| op_label(p.op)).collect();
                    ui.label(ops.join(", "));
                    ui.label(name);
                    ui.end_row();
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if theme::primary(ui, true, "Save…").clicked() {
                    save = true;
                }
                if ui.button("Go to Machine →").clicked() {
                    send = true;
                }
            });
        });
        let name = self.model.as_ref().map_or("job".to_string(), |m| m.name.clone());
        if save {
            if self.export.one_file {
                if let Some(path) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "ngc"]).set_file_name(format!("{name}.nc")).save_file() {
                    self.export.saving = Some(start_saving(vec![(path, s.m6.clone())], ctx));
                    open = false;
                }
            } else if !self.export.chosen.iter().any(|c| *c) {
                self.error = Some("Tick at least one tool run to save".into());
            } else if let Some(path) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "ngc"]).set_file_name(format!("{name}.nc")).save_file() {
                // A file name, not a folder: Windows' folder picker gives nothing back for some
                // places (libraries, some Quick access entries). Each program goes beside it.
                let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                let stem = path.file_stem().map_or(name.clone(), |s| s.to_string_lossy().into_owned());
                let ext = path.extension().map_or("nc".to_string(), |e| e.to_string_lossy().into_owned());
                let files: Vec<(std::path::PathBuf, String)> = s.split.iter().enumerate().filter(|(i, _)| self.export.chosen[*i]).map(|(i, (tool, g))| (dir.join(format!("{stem}_T{}_{}.{ext}", i + 1, short(tool))), g.clone())).collect();
                // the save dialog asked about the name given, not the files made from it
                if files.iter().any(|f| f.0.exists()) {
                    self.export.confirm = Some(files);
                } else {
                    self.export.saving = Some(start_saving(files, ctx));
                }
                open = false;
            }
        }
        if send {
            (self.tab, open) = (crate::Tab::Device, false);
        }
        self.export.open = open;
    }
}

/// `paths` renamed `name (2).nc`, or the first number that frees every one of them, so a set of
/// programs saved again keeps one number between them.
fn fresh_names(paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let named = |p: &std::path::Path, n: u32| {
        let stem = p.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let ext = p.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        p.with_file_name(format!("{stem} ({n}){ext}"))
    };
    let n = (2..10_000).find(|&n| paths.iter().all(|p| !named(p, n).exists())).unwrap_or(10_000);
    paths.iter().map(|p| named(p, n)).collect()
}

/// A tool run's name made fit for a file name: letters and digits, the rest as single
/// underscores, at most 40 long (tool names run long and Windows paths stop at 260).
fn short(tool: &str) -> String {
    let mut out = String::new();
    for c in tool.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let cut: String = out.chars().take(40).collect();
    cut.trim_end_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::OpKind;

    fn pass(tool: ToolKind, d: f64) -> Pass {
        Pass {
            op: OpKind::Rough,
            tool_name: "t".into(),
            tool_no: 1,
            tool,
            d,
            flute_len: None,
            angle: None,
            tip_d: 0.0,
            center_cutting: true,
            ramp_angle: None,
            step_down: 1.0,
            stepover: 1.0,
            leave: 0.0,
            shallow_only: false,
            rings: false,
            rows: crate::cam::Rows::Auto,
            one_way: false,
            feed: 100.0,
            plunge: 100.0,
            rpm: 1000.0,
        }
    }

    /// Saving writes every file whole, counts every byte, and names a file it could not write.
    #[test]
    fn saves_in_the_background() {
        let dir = std::env::temp_dir().join(format!("slicercam-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = "G1X1\n".repeat(200_000);
        let files = vec![(dir.join("a.nc"), big.clone()), (dir.join("b.nc"), "M30\n".to_string()), (dir.join("missing").join("c.nc"), "M30\n".to_string())];
        let st = start_saving(files, &egui::Context::default());
        for _ in 0..500 {
            if st.lock().unwrap().finished {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let s = st.lock().unwrap();
        assert!(s.finished, "never finished");
        assert_eq!(s.saved, vec![dir.join("a.nc"), dir.join("b.nc")]);
        assert_eq!(s.failed.len(), 1, "{:?}", s.failed);
        assert!(s.failed[0].contains("c.nc"));
        assert_eq!(std::fs::read_to_string(dir.join("a.nc")).unwrap(), big);
        assert_eq!(s.done, s.total - 4, "the failed file's bytes are not counted as written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// New names take the first number free for every file of the set.
    #[test]
    fn new_names_keep_one_number() {
        let dir = std::env::temp_dir().join(format!("slicercam-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = vec![dir.join("job_T1.nc"), dir.join("job_T2.nc")];
        assert_eq!(fresh_names(files.clone()), vec![dir.join("job_T1 (2).nc"), dir.join("job_T2 (2).nc")]);
        std::fs::write(dir.join("job_T2 (2).nc"), "").unwrap();
        assert_eq!(fresh_names(files), vec![dir.join("job_T1 (3).nc"), dir.join("job_T2 (3).nc")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Long tool names come out short and plain.
    #[test]
    fn file_names_from_tool_names() {
        assert_eq!(short("Side A: SHARPRO 1/8\" (3.175mm) O-Flute (Upcut) Single Flute End Mill, Polished Carbide"), "Side_A_SHARPRO_1_8_3_175mm_O_Flute_Upcut");
        assert_eq!(short("6mm flat"), "6mm_flat");
    }

    /// A rapid between two clear points that dips through standing stock in between is a crash.
    /// A slot cut right through shows as a hole: no surface or bottom over its cells.
    #[test]
    fn a_cut_through_is_a_hole() {
        let mut sim = Sim::new([10.0, 10.0, 2.0]);
        let full = sim.mesh().triangles.len();
        let (nx, ny) = (sim.nx, sim.ny);
        for j in 0..ny {
            for i in nx / 2 - 3..nx / 2 + 3 {
                sim.h[j * nx + i] = -2.0;
            }
        }
        let m = sim.mesh();
        assert!(m.triangles.len() < full);
        let mid = 5.0;
        let over = m.triangles.iter().any(|t| {
            let p = t.map(|k| m.positions[k as usize]);
            let (lo, hi) = (p.iter().map(|v| v.x).fold(f64::MAX, f64::min), p.iter().map(|v| v.x).fold(f64::MIN, f64::max));
            p.iter().all(|v| v.z <= -2.0 + 1e-3) && lo <= mid && hi >= mid
        });
        assert!(!over, "something still closes the slot");
    }

    #[test]
    fn flags_a_rapid_through_stock_between_its_ends() {
        let mv = |rapid, p| Move { rapid, p, layer: 0, pass: 0, feed: 1.0 };
        // cut two pockets 3 deep, then rapid from one to the other at Z -2, through the wall
        let moves = [
            mv(true, [10.0, 25.0, 5.0]),
            mv(false, [10.0, 25.0, -3.0]),
            mv(true, [10.0, 25.0, 5.0]),
            mv(true, [40.0, 25.0, 5.0]),
            mv(false, [40.0, 25.0, -3.0]),
            mv(true, [40.0, 25.0, -2.0]),
            mv(true, [10.0, 25.0, -2.0]),
        ];
        let mut s = Sim::new([50.0, 50.0, 10.0]);
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], None, moves.len());
        assert_eq!(s.crash, Some(6));
    }

    /// A 6 mm flat cutting a slot 2 deep along X leaves a 6 mm wide groove, nothing else; going
    /// back to the start puts the stock back.
    #[test]
    fn cuts_a_slot() {
        let mv = |rapid, p| Move { rapid, p, layer: 0, pass: 0, feed: 1.0 };
        let moves = [mv(true, [10.0, 25.0, 5.0]), mv(false, [10.0, 25.0, -2.0]), mv(false, [40.0, 25.0, -2.0])];
        let mut s = Sim::new([50.0, 50.0, 10.0]);
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], None, 3);
        let h = |s: &Sim, x: f64, y: f64| s.h[(y / s.res).round() as usize * s.nx + (x / s.res).round() as usize];
        assert!((h(&s, 25.0, 25.0) + 2.0).abs() < 1e-4);
        assert!((h(&s, 25.0, 27.5) + 2.0).abs() < 1e-4);
        assert_eq!(h(&s, 25.0, 30.0), 0.0);
        assert_eq!(h(&s, 45.0, 25.0), 0.0);
        assert!(s.crash.is_none());
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], None, 0);
        assert_eq!(h(&s, 25.0, 25.0), 0.0);
        // a ball leaves a round groove: shallower off the centre line
        s.advance(&moves, &[pass(ToolKind::Ball, 6.0)], None, 3);
        assert!(h(&s, 25.0, 27.0) > -2.0 + 0.5 && h(&s, 25.0, 27.0) < 0.0);
    }

    /// A second side's cut, turned back into the first side's frame, eats up into the stock from
    /// below and leaves its top alone; where the two sides' cuts meet the stock is open.
    #[test]
    fn second_side_cuts_from_below() {
        let mv = |rapid, p| Move { rapid, p, layer: 0, pass: 0, feed: 1.0 };
        // side A: a slot 4 deep along X at Y 25; side B: a slot reaching 7 up from the bottom
        // (Z -3 in side A's frame) along Y at X 10, crossing it at (10, 25)
        let moves = [mv(true, [5.0, 25.0, 5.0]), mv(false, [5.0, 25.0, -4.0]), mv(false, [40.0, 25.0, -4.0]), mv(true, [10.0, 5.0, -15.0]), mv(false, [10.0, 5.0, -3.0]), mv(false, [10.0, 45.0, -3.0]), mv(true, [10.0, 45.0, -15.0])];
        let mut s = Sim::new([50.0, 50.0, 10.0]);
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], Some(3), moves.len());
        let at = |v: &[f32], x: f64, y: f64| v[(y / s.res).round() as usize * s.nx + (x / s.res).round() as usize];
        assert_eq!(at(&s.h, 10.0, 40.0), 0.0, "side B leaves the top alone");
        assert!((at(&s.b, 10.0, 40.0) + 3.0).abs() < 1e-4, "side B raises the bottom to its cut");
        assert!((at(&s.h, 30.0, 25.0) + 4.0).abs() < 1e-4 && at(&s.b, 30.0, 25.0) == -10.0);
        assert!(at(&s.h, 10.0, 25.0) < at(&s.b, 10.0, 25.0), "the two slots cross: open there");
        assert!(s.crash.is_none(), "side B's rapids under the stock are no crash");
    }
}
