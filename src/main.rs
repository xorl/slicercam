#![cfg_attr(windows, windows_subsystem = "windows")] // no console window behind the app
//! SlicerCam: CNC CAM laid out like a 3D-printer slicer. Prepare (part, stock, vise, fixture,
//! operations) → Slice → Preview → Device (GRBL, FluidNC, or gSender).

mod cam;
mod io;
mod mcp;
mod sender;
mod tools;
mod view;

use cad_values::Vec3;
use cam::{Op, OpKind, Pass, ToolKind, Tri};
use egui::{CentralPanel, Panel};
use sender::{Firmware, Link, Target};
use solidcraft_viewport::vec::{Bounds, Vec3Ops};
use solidcraft_viewport::{Rgb, Scene, SceneLine, SceneMesh};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use tools::{Conn, Cutting, Machine, Tool};

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        mcp::serve();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1500.0, 950.0]).with_title("SlicerCam"),
        ..Default::default()
    };
    eframe::run_native(
        "SlicerCam",
        options,
        Box::new(|cc| {
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                view::install(rs);
            }
            let mut app = App::default();
            if let Some(path) = std::env::args().nth(1) {
                app.open_part(Path::new(&path));
            }
            Ok(Box::new(app))
        }),
    )
}

/// A model as loaded: from a mesh file, or DXF outlines given a depth.
pub struct Model {
    pub name: String,
    pub raw: Vec<Tri>,
    pub dxf: Option<Dxf>,
    /// The stock and fixtures, when the file holds a whole setup.
    pub setup: Option<FileSetup>,
    /// The part's round holes and countersinks, in the file's frame as `raw`.
    pub holes: Vec<cam::Hole>,
    pub cones: Vec<cam::Cone>,
}

/// A file modelled as a whole setup: a box of stock with the part inside it, and around it what
/// holds it (vise, jaws, blocks).
pub struct FileSetup {
    /// Stock corners, in the file's frame.
    pub stock: ([f64; 3], [f64; 3]),
    /// Everything else, seated where the file has the stock.
    pub holder: Holder,
    /// Which body went where, for the user to check.
    pub roles: String,
}

fn bbox(tris: &[Tri]) -> ([f64; 3], [f64; 3]) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in tris.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// Enclosed volume of a closed mesh.
fn volume(tris: &[Tri]) -> f64 {
    let v: f64 = tris.iter().map(|[a, b, c]| a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])).sum();
    (v / 6.0).abs()
}

/// Sorts a file's bodies: the stock is a box holding another body; the bodies inside it are the
/// part; the rest hold it. None when no body is such a box: then it is all part.
/// ponytail: roles by shape only; let the user reassign them if files fool it.
fn classify(bodies: Vec<io::Body>) -> Option<(Vec<io::Body>, FileSetup)> {
    let boxes: Vec<_> = bodies.iter().map(|b| bbox(&b.tris)).collect();
    let within = |a: &([f64; 3], [f64; 3]), b: &([f64; 3], [f64; 3])| (0..3).all(|k| a.0[k] >= b.0[k] - 0.05 && a.1[k] <= b.1[k] + 0.05);
    let is_box = |t: &[Tri], b: &([f64; 3], [f64; 3])| {
        let full = (0..3).map(|k| b.1[k] - b.0[k]).product::<f64>();
        full > 0.0 && (volume(t) / full - 1.0).abs() < 0.01
    };
    let s = (0..bodies.len())
        .filter(|&i| is_box(&bodies[i].tris, &boxes[i]) && (0..bodies.len()).any(|j| j != i && within(&boxes[j], &boxes[i])))
        .max_by(|&a, &b| volume(&bodies[a].tris).total_cmp(&volume(&bodies[b].tris)))?;
    let stock = boxes[s];
    let (mut part, mut fixtures, mut parts, mut held) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, b) in bodies.into_iter().enumerate() {
        if i == s {
            continue;
        }
        if within(&boxes[i], &stock) {
            parts.push(b.name.clone());
            part.push(b);
        } else {
            fixtures.extend(b.tris);
            held.push(b.name);
        }
    }
    let roles = format!("stock: body {}; part: {}; holding: {}", s + 1, parts.join(", "), if held.is_empty() { "none".into() } else { held.join(", ") });
    Some((part, FileSetup { stock, holder: Holder { name: String::new(), path: Default::default(), tris: fixtures, seat: stock.0 }, roles }))
}

pub struct Dxf {
    pub loops: Vec<Vec<[f64; 2]>>,
    pub depth: f64,
    pub pockets: bool,
    pub units_stated: bool,
}

impl Model {
    pub fn open(path: &Path) -> Result<Model, String> {
        let name = path.file_stem().map_or("part".into(), |s| s.to_string_lossy().into_owned());
        let fail = |e: String| format!("Could not open {}: {e}", path.display());
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf")) {
            let text = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
            let (loops, units_stated) = io::load_dxf(&String::from_utf8_lossy(&text)).map_err(fail)?;
            let dxf = Dxf { loops, depth: 3.0, pockets: false, units_stated };
            return Ok(Model { name, raw: io::extrude(&dxf.loops, dxf.depth, dxf.pockets, 0.1), dxf: Some(dxf), setup: None, holes: Vec::new(), cones: Vec::new() });
        }
        let bodies = io::load_bodies(path).map_err(fail)?;
        let (part, setup) = match classify(bodies.clone()) {
            Some((part, setup)) => (part, Some(setup)),
            None => (bodies, None),
        };
        Ok(Model {
            name,
            raw: part.iter().flat_map(|b| b.tris.iter().copied()).collect(),
            dxf: None,
            setup,
            holes: part.iter().flat_map(|b| b.holes.iter().cloned()).collect(),
            cones: part.iter().flat_map(|b| b.cones.iter().cloned()).collect(),
        })
    }

    /// The part placed in the stock, and what the planner needs of it.
    pub fn job(&self, stock: &Stock) -> (Vec<Tri>, cam::Setup) {
        let part = self.placed(stock.part_at);
        let (lo, hi) = self.bounds();
        let at = stock.part_at;
        let s = [at[0] - lo[0], at[1] - lo[1], -at[2] - hi[2]];
        let setup = cam::Setup {
            holes: self.holes.iter().map(|h| cam::Hole { at: [h.at[0] + s[0], h.at[1] + s[1]], d: h.d, top: h.top + s[2], bottom: h.bottom + s[2] }).collect(),
            cones: self.cones.iter().map(|c| cam::Cone { at: [c.at[0] + s[0], c.at[1] + s[1]], apex: c.apex + s[2], half_angle: c.half_angle, bottom: c.bottom + s[2], top: c.top + s[2] }).collect(),
            stock: stock.size,
            floor: floor_of(&part, stock.size[2]),
            safe_z: stock.safe_z,
            res: stock.res,
            progress: None,
        };
        (part, setup)
    }

    /// Lowest and highest corners.
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        bbox(&self.raw)
    }

    /// Stock size, and where the part sits in it, as the file models them.
    pub fn stock_from_file(&self) -> Option<([f64; 3], [f64; 3])> {
        let (slo, shi) = self.setup.as_ref()?.stock;
        let (lo, hi) = self.bounds();
        Some(([shi[0] - slo[0], shi[1] - slo[1], shi[2] - slo[2]], [lo[0] - slo[0], lo[1] - slo[1], shi[2] - hi[2]]))
    }

    pub fn size(&self) -> [f64; 3] {
        let (lo, hi) = self.bounds();
        [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
    }

    /// The part in the work frame: its lowest X/Y corner at `at[0..2]` from the stock's
    /// front-left corner, its top `at[2]` below the stock top.
    pub fn placed(&self, at: [f64; 3]) -> Vec<Tri> {
        let (lo, hi) = self.bounds();
        let shift = [at[0] - lo[0], at[1] - lo[1], -at[2] - hi[2]];
        self.raw.iter().map(|t| t.map(|p| [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]])).collect()
    }
}

/// The lowest point of `part`, never below the stock's bottom.
pub fn floor_of(part: &[Tri], stock_z: f64) -> f64 {
    part.iter().flatten().map(|p| p[2]).fold(0.0, f64::min).max(-stock_z)
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Side {
    Front,
    Back,
    Left,
    Right,
}

/// Where the part sits in the stock, and what holds the stock: everything that holds it is
/// somewhere the tool must not go.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Stock {
    pub size: [f64; 3],
    /// Part's lowest X/Y corner from the stock's front-left, and its top below the stock top.
    pub part_at: [f64; 3],
    pub jaws: Vec<Side>,
    /// How far the jaws grip up from the stock bottom, how thick they are, and how far they run
    /// past the stock at each end.
    pub grip: f64,
    pub jaw_thickness: f64,
    pub jaw_overhang: f64,
    pub safe_z: f64,
    pub res: f64,
}

impl Stock {
    pub fn jaw_tris(&self) -> Vec<Tri> {
        let [sx, sy, sz] = self.size;
        let (t, o, top, bottom) = (self.jaw_thickness, self.jaw_overhang, -sz + self.grip, -sz - 10.0);
        self.jaws
            .iter()
            .flat_map(|side| match side {
                Side::Front => cam::box_tris([-o, -t, bottom], [sx + o, 0.0, top]),
                Side::Back => cam::box_tris([-o, sy, bottom], [sx + o, sy + t, top]),
                Side::Left => cam::box_tris([-t, -o, bottom], [0.0, sy + o, top]),
                Side::Right => cam::box_tris([sx, -o, bottom], [sx + t, sy + o, top]),
            })
            .collect()
    }

    /// The stock side a ray meets first.
    fn side_hit(&self, (o, d): (Vec3, Vec3)) -> Option<Side> {
        let [sx, sy, sz] = self.size;
        let mut best: Option<(f64, Side)> = None;
        for (side, axis, at) in [(Side::Left, 0, 0.0), (Side::Right, 0, sx), (Side::Front, 1, 0.0), (Side::Back, 1, sy)] {
            let (oa, da) = if axis == 0 { (o.x, d.x) } else { (o.y, d.y) };
            if da.abs() < 1e-12 {
                continue;
            }
            let t = (at - oa) / da;
            let p = o + d * t;
            let (u, span) = if axis == 0 { (p.y, sy) } else { (p.x, sx) };
            if t > 0.0 && (0.0..=span).contains(&u) && (-sz..=0.0).contains(&p.z) && best.is_none_or(|b| t < b.0) {
                best = Some((t, side));
            }
        }
        best.map(|b| b.1)
    }
}

/// A job saved as a `.scjob` file: what to open and every setting made for it.
/// ponytail: absolute file paths; make them relative to the job if jobs move between machines
#[derive(serde::Serialize, serde::Deserialize)]
struct Project {
    model: Option<std::path::PathBuf>,
    /// A DXF's depth and whether its outlines are pockets.
    dxf: Option<(f64, bool)>,
    stock: Stock,
    /// The vise file and the stock's corner in it.
    vise: Option<(std::path::PathBuf, [f64; 3])>,
    machine: String,
    material: String,
    ops: Vec<Op>,
    tabs: bool,
    tab_opts: cam::TabOpts,
    two_sided: bool,
}

fn vises_file() -> std::path::PathBuf {
    tools::dir().with_file_name("vises.json")
}

/// A vise or fixture model, and where the stock sits in it.
#[derive(Clone)]
pub struct Holder {
    pub name: String,
    /// The file it came from, for saving in a project.
    pub path: std::path::PathBuf,
    /// In the model's own frame.
    pub tris: Vec<Tri>,
    /// The stock's front-left-bottom corner, in the model's frame.
    pub seat: [f64; 3],
}

impl Holder {
    /// Any model file as a vise: the holding bodies of a whole-setup file seated as it has
    /// them, else every body, the stock centred over it and set down.
    pub fn open(path: &Path, size: [f64; 3]) -> Result<Holder, String> {
        let name = path.file_stem().map_or("vise".into(), |s| s.to_string_lossy().into_owned());
        let bodies = io::load_bodies(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
        if let Some((_, s)) = classify(bodies.clone()) {
            return Ok(Holder { name, path: path.into(), ..s.holder });
        }
        let tris: Vec<Tri> = bodies.into_iter().flat_map(|b| b.tris).collect();
        let (lo, hi) = bbox(&tris);
        let mut h = Holder { name, path: path.into(), tris, seat: [(lo[0] + hi[0] - size[0]) / 2.0, (lo[1] + hi[1] - size[1]) / 2.0, hi[2]] };
        h.drop(size);
        Ok(h)
    }

    fn origin(&self, size: [f64; 3]) -> [f64; 3] {
        [self.seat[0], self.seat[1], self.seat[2] + size[2]]
    }

    /// In the work frame, for stock of `size`.
    pub fn work(&self, size: [f64; 3]) -> Vec<Tri> {
        let o = self.origin(size);
        self.tris.iter().map(|t| t.map(|p| [p[0] - o[0], p[1] - o[1], p[2] - o[2]])).collect()
    }

    /// Sets the stock down on the highest part of the model under it: a step's ledge, or the
    /// floor between plain jaws.
    pub fn drop(&mut self, size: [f64; 3]) {
        let e = 0.01; // clear of the walls it sits against
        let r = [self.seat[0] + e, self.seat[1] + e, self.seat[0] + size[0] - e, self.seat[1] + size[1] - e];
        let top = self.tris.iter().filter_map(|t| top_in(t, r)).fold(f64::MIN, f64::max);
        if top > f64::MIN {
            self.seat[2] = top;
        }
    }

    /// Where a view ray (work frame) first meets the model: the point in the model's frame and
    /// that face's normal, turned towards the viewer.
    pub fn pick(&self, size: [f64; 3], (o, d): (Vec3, Vec3)) -> Option<([f64; 3], [f64; 3])> {
        let w = self.origin(size);
        let (o, d) = ([o.x + w[0], o.y + w[1], o.z + w[2]], [d.x, d.y, d.z]);
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let mut best: Option<(f64, [f64; 3])> = None;
        for &[a, b, c] in &self.tris {
            // Möller–Trumbore
            let (e1, e2) = (sub(b, a), sub(c, a));
            let p = cross(d, e2);
            let det = dot(e1, p);
            if det.abs() < 1e-12 {
                continue;
            }
            let t0 = sub(o, a);
            let u = dot(t0, p) / det;
            let q = cross(t0, e1);
            let v = dot(d, q) / det;
            let t = dot(e2, q) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0 && best.is_none_or(|b| t < b.0) {
                let n = cross(e1, e2);
                let (l, s) = (dot(n, n).sqrt(), if dot(n, d) > 0.0 { -1.0 } else { 1.0 });
                best = Some((t, [s * n[0] / l, s * n[1] / l, s * n[2] / l]));
            }
        }
        best.map(|(t, n)| ([o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t], n))
    }

    /// Seats the stock by a clicked face: on a face looking up it sits on it, against a wall
    /// facing along X or Y it butts that side up to it. False for a slanted face.
    pub fn seat_on(&mut self, size: [f64; 3], p: [f64; 3], n: [f64; 3]) -> bool {
        if n[2] > 0.9 {
            self.seat[2] = p[2];
        } else if let Some(k) = (0..2).find(|&k| n[k].abs() > 0.9) {
            self.seat[k] = if n[k] > 0.0 { p[k] } else { p[k] - size[k] };
        } else {
            return false;
        }
        true
    }
}

/// The highest point of a triangle over the rectangle `[x0, y0, x1, y1]`: it is flat, so the
/// highest corner of the triangle clipped to the rectangle.
fn top_in(t: &Tri, [x0, y0, x1, y1]: [f64; 4]) -> Option<f64> {
    let mut poly = t.to_vec();
    for (k, lim, keep_above) in [(0, x0, true), (0, x1, false), (1, y0, true), (1, y1, false)] {
        let inside = |p: &[f64; 3]| if keep_above { p[k] >= lim } else { p[k] <= lim };
        let mut out = Vec::new();
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if inside(&a) {
                out.push(a);
            }
            if inside(&a) != inside(&b) {
                let f = (lim - a[k]) / (b[k] - a[k]);
                out.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]);
            }
        }
        poly = out;
        if poly.is_empty() {
            return None;
        }
    }
    poly.iter().map(|p| p[2]).reduce(f64::max)
}

pub struct Sliced {
    /// Toolpaths for the preview, a second side's turned back into the first's frame.
    pub moves: Vec<cam::Move>,
    pub passes: Vec<Pass>,
    pub layers: u32,
    /// One program per tool (and side), and all in one with M6 tool changes.
    pub split: Vec<(String, String)>,
    pub m6: String,
    pub warnings: Vec<String>,
    /// The first program of the second side, if there is one: the part is turned over before it.
    pub flip_at: Option<usize>,
    /// Holding tabs, for the preview.
    pub tabs: Vec<Tri>,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Prepare,
    Preview,
    Tools,
    Device,
}

struct App {
    tab: Tab,
    machines: Vec<Machine>,
    current: usize,
    /// The machine files' newest time when last read or written here: an MCP edit moves it.
    seen: Option<std::time::SystemTime>,
    saved: Vec<u8>,
    material: String,
    ops: Vec<Op>,
    stock: Stock,
    model: Option<Model>,
    model_path: Option<std::path::PathBuf>,
    /// The vise or fixture, and the vise files used before.
    holder: Option<Holder>,
    vises: Vec<std::path::PathBuf>,
    seating: bool,
    placing_jaws: bool,
    sliced: Option<Sliced>,
    slicing: Option<Receiver<Result<Sliced, String>>>,
    progress: cam::Tracker,
    show_layers: u32,
    /// Playback: how many moves are drawn, whether they are running, and how fast (mm/s).
    shown: usize,
    playing: bool,
    play_rate: f64,
    view: view::View,
    dirty: bool,
    fit: bool,
    link: Option<Link>,
    /// The next per-tool program to stream: past the first, a tool change comes before it.
    next_program: usize,
    jog_step: f64,
    console: String,
    new_machine: String,
    tool_open: Option<usize>,
    error: Option<String>,
    note: Option<String>,
    /// The before-slicing questions are open.
    asking: bool,
    tabs: bool,
    tab_opts: cam::TabOpts,
    /// The tools every machine shares, and whether the Tools tab is editing them.
    library: Machine,
    saved_lib: Vec<u8>,
    editing_library: bool,
    two_sided: bool,
    auto_notes: Vec<String>,
    /// What happened: errors, warnings, notes. Shown docked at the bottom or in its own window.
    log: Vec<(f64, Level, String)>,
    /// Watching gSender, on the Device page in gSender mode.
    gwatch: Option<sender::GWatch>,
    log_mode: LogMode,
    started: std::time::Instant,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, PartialEq)]
enum LogMode {
    Hidden,
    Docked,
    Window,
}

impl Default for App {
    fn default() -> Self {
        let mut machines = tools::load_all();
        if machines.is_empty() {
            machines.push(Machine::new("My CNC"));
        }
        App {
            tab: Tab::Prepare,
            machines,
            current: 0,
            seen: tools::stamp(),
            saved: Vec::new(),
            material: String::new(),
            ops: Vec::new(),
            stock: Stock { size: [100.0, 100.0, 20.0], part_at: [5.0, 5.0, 0.0], jaws: Vec::new(), grip: 5.0, jaw_thickness: 15.0, jaw_overhang: 20.0, safe_z: 5.0, res: 0.2 },
            model: None,
            holder: None,
            model_path: None,
            vises: std::fs::read(vises_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(),
            seating: false,
            placing_jaws: false,
            sliced: None,
            slicing: None,
            progress: cam::Tracker::default(),
            show_layers: 0,
            shown: usize::MAX,
            playing: false,
            play_rate: 100.0,
            view: view::View::default(),
            dirty: true,
            fit: true,
            link: None,
            next_program: 0,
            jog_step: 1.0,
            console: String::new(),
            new_machine: String::new(),
            tool_open: None,
            error: None,
            note: None,
            asking: false,
            tabs: false,
            tab_opts: cam::TabOpts::default(),
            library: tools::library(),
            saved_lib: Vec::new(),
            editing_library: false,
            two_sided: false,
            auto_notes: Vec::new(),
            log: Vec::new(),
            gwatch: None,
            log_mode: LogMode::Hidden,
            started: std::time::Instant::now(),
        }
    }
}

/// A labelled number on one row; whether it changed.
fn num(ui: &mut egui::Ui, label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, unit: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(egui::DragValue::new(v).range(range).speed(0.05).suffix(unit)).changed()).inner
    })
    .inner
}

/// An optional number, unchecked meaning "not given here"; `hint` shows what applies instead.
fn opt(ui: &mut egui::Ui, label: &str, v: &mut Option<f64>, hint: Option<f64>, unit: &str) -> bool {
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        let mut changed = ui.checkbox(&mut on, label).changed();
        if on != v.is_some() {
            *v = on.then(|| hint.unwrap_or(0.0));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match v {
            Some(x) => changed |= ui.add(egui::DragValue::new(x).range(0.0..=100000.0).speed(0.05).suffix(unit)).changed(),
            None => {
                ui.weak(hint.map_or("not set".into(), |h| format!("{h:.2}{unit} from tool")));
            }
        });
        changed
    })
    .inner
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.sync_machines();
        if let Some(rx) = &self.slicing {
            match rx.try_recv() {
                Ok(Ok(s)) => {
                    let (cut, _, min) = cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
                    self.say(Level::Info, format!("sliced: {} programs, cutting {:.1} m, about {:.0} min", s.split.len(), cut / 1000.0, min.ceil()));
                    for w in s.warnings.clone() {
                        self.say(Level::Warning, w);
                    }
                    (self.show_layers, self.sliced, self.slicing, self.tab, self.dirty, self.next_program) = (s.layers, Some(s), None, Tab::Preview, true, 0);
                    (self.shown, self.playing) = (usize::MAX, false);
                }
                Ok(Err(e)) => (self.error, self.slicing) = (Some(e), None),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    let (done, what) = self.progress.lock().map(|p| (p.done, p.what.clone())).unwrap_or_default();
                    egui::Modal::new(egui::Id::new("slicing")).show(ui.ctx(), |ui| {
                        ui.set_width(420.0);
                        ui.heading("Slicing");
                        ui.add(egui::ProgressBar::new(done).show_percentage());
                        ui.label(what);
                    });
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(_) => (self.error, self.slicing) = (Some("slicing failed".into()), None),
            }
        }
        if self.playing
            && let Some(s) = &self.sliced
        {
            // ponytail: whole moves only, so a long rapid lands in one frame
            let mut budget = self.play_rate * ui.input(|i| i.stable_dt) as f64;
            while budget > 0.0 && self.shown < s.moves.len() {
                let (a, b) = (s.moves[self.shown.max(1) - 1].p, s.moves[self.shown].p);
                budget -= ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                self.shown += 1;
            }
            self.playing = self.shown < s.moves.len();
            self.dirty = true;
            ui.ctx().request_repaint();
        }
        if self.link.is_some() || self.gwatch.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        // Errors and notes set anywhere land in the log.
        if let Some(e) = self.error.take() {
            self.say(Level::Error, e);
        }
        if let Some(n) = self.note.take() {
            self.say(Level::Info, n);
        }
        Panel::top("bar").show(ui, |ui| self.bar(ui));
        match self.log_mode {
            LogMode::Docked => {
                Panel::bottom("log").resizable(true).default_size(160.0).show(ui, |ui| self.log_ui(ui));
            }
            LogMode::Window => {
                let ctx = ui.ctx().clone();
                ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("slicercam-log"), egui::ViewportBuilder::default().with_title("SlicerCam log").with_inner_size([760.0, 320.0]), |ui, _| {
                    CentralPanel::default().show(ui, |ui| self.log_ui(ui));
                    if ui.ctx().input(|i| i.viewport().close_requested()) {
                        self.log_mode = LogMode::Docked;
                    }
                });
            }
            LogMode::Hidden => {}
        }
        if self.asking {
            egui::Window::new("Before slicing").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
                ui.checkbox(&mut self.tabs, "Hold the part (smart tabs)").on_hover_text("Where the cut sets the part free, keep it held to the stock; sizes left on Auto come from the part");
                if self.tabs {
                    let o = &mut self.tab_opts;
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut o.style, cam::TabStyle::Tabs, "Tabs at the bottom of the outline");
                        ui.selectable_value(&mut o.style, cam::TabStyle::Skin, "Skin over the stock bottom");
                    });
                    if o.style == cam::TabStyle::Tabs {
                        let mut per = o.per_side.map(|n| n as f64);
                        opt(ui, "Tabs per side", &mut per, None, "");
                        o.per_side = per.map(|n| n.round().max(1.0) as usize);
                        opt(ui, "Tab width", &mut o.width, None, " mm");
                    }
                    opt(ui, if o.style == cam::TabStyle::Tabs { "Tab height" } else { "Skin thickness (0.3 if unset)" }, &mut o.height, None, " mm");
                }
                ui.checkbox(&mut self.two_sided, "Two-sided job").on_hover_text("Cut the top half, turn the part over front to back, cut the bottom half");
                if self.two_sided {
                    ui.small("Half-way through, you turn the part over front to back and zero X/Y on the same corner again.");
                }
                ui.horizontal(|ui| {
                    if ui.button("Slice").clicked() {
                        self.asking = false;
                        self.slice();
                    }
                    if ui.button("Cancel").clicked() {
                        self.asking = false;
                    }
                });
            });
        }
        match self.tab {
            Tab::Prepare | Tab::Preview => {
                Panel::right("ops").default_size(340.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.operations(ui));
                });
                Panel::left("side").default_size(290.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| if self.tab == Tab::Prepare { self.prepare(ui) } else { self.preview(ui) });
                });
                CentralPanel::no_frame().show(ui, |ui| {
                    if self.dirty {
                        self.rebuild_scene();
                    }
                    if let Some(ray) = self.view.ui(ui) {
                        if self.placing_jaws
                            && let Some(side) = self.stock.side_hit(ray)
                        {
                            self.toggle_jaw(side);
                        } else if self.seating
                            && let Some(h) = &mut self.holder
                            && let Some((p, n)) = h.pick(self.stock.size, ray)
                        {
                            if h.seat_on(self.stock.size, p, n) {
                                (self.sliced, self.dirty) = (None, true);
                            } else {
                                self.note = Some("Click a flat face or a wall facing along X or Y to seat the stock.".into());
                            }
                        }
                    }
                });
            }
            Tab::Tools => {
                CentralPanel::default().show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.tools_tab(ui)));
            }
            Tab::Device => {
                Panel::left("device").default_size(310.0).show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.device(ui)));
                CentralPanel::no_frame().show(ui, |ui| self.console_ui(ui));
            }
        }
        self.save_machine();
    }
}

impl App {
    fn machine(&self) -> &Machine {
        &self.machines[self.current]
    }

    /// Pick up machine files another process (the MCP server) changed.
    fn sync_machines(&mut self) {
        let stamp = tools::stamp();
        if stamp == self.seen {
            return;
        }
        let name = self.machine().name.clone();
        let mut all = tools::load_all();
        if all.is_empty() {
            all.push(Machine::new("My CNC"));
        }
        self.current = all.iter().position(|m| m.name == name).unwrap_or(0);
        self.machines = all;
        self.saved = serde_json::to_vec(self.machine()).unwrap_or_default();
        self.library = tools::library();
        self.saved_lib = serde_json::to_vec(&self.library).unwrap_or_default();
        self.seen = stamp;
    }

    fn say(&mut self, level: Level, text: String) {
        if level == Level::Error && self.log_mode == LogMode::Hidden {
            self.log_mode = LogMode::Docked;
        }
        self.log.push((self.started.elapsed().as_secs_f64(), level, text));
    }

    fn log_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Log");
            match self.log_mode {
                LogMode::Window => {
                    if ui.button("Dock").clicked() {
                        self.log_mode = LogMode::Docked;
                    }
                }
                _ => {
                    if ui.button("Detach ⧉").on_hover_text("Open the log in its own window").clicked() {
                        self.log_mode = LogMode::Window;
                    }
                    if ui.button("Hide").clicked() {
                        self.log_mode = LogMode::Hidden;
                    }
                }
            }
            if ui.button("Copy").clicked() {
                let text: String = self.log.iter().map(|(t, l, m)| format!("{:02}:{:02} {l:?}: {m}\n", (*t / 60.0) as u32, (*t % 60.0) as u32)).collect();
                ui.ctx().copy_text(text);
            }
            if ui.button("Clear").clicked() {
                self.log.clear();
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for (t, level, msg) in &self.log {
                let colour = match level {
                    Level::Info => ui.visuals().text_color(),
                    Level::Warning => egui::Color32::YELLOW,
                    Level::Error => egui::Color32::LIGHT_RED,
                };
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{:02}:{:02}", (*t / 60.0) as u32, (*t % 60.0) as u32));
                    ui.colored_label(colour, msg);
                });
            }
        });
    }

    /// This machine's tools with the shared library's.
    fn kit(&self) -> Machine {
        tools::with_library(self.machine(), &self.library)
    }

    /// Save the current machine when it changed here.
    fn save_machine(&mut self) {
        let now = serde_json::to_vec(self.machine()).unwrap_or_default();
        if now != self.saved {
            match tools::save(self.machine()) {
                Ok(()) => (self.saved, self.seen) = (now, tools::stamp()),
                Err(e) => self.error = Some(format!("Could not save {}: {e}", self.machine().name)),
            }
        }
        let lib = serde_json::to_vec(&self.library).unwrap_or_default();
        if lib != self.saved_lib && !self.library.tools.is_empty() {
            match tools::save(&self.library) {
                Ok(()) => (self.saved_lib, self.seen) = (lib, tools::stamp()),
                Err(e) => self.error = Some(format!("Could not save the main library: {e}")),
            }
        }
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("SlicerCam");
            ui.separator();
            for (tab, name) in [(Tab::Prepare, "Prepare"), (Tab::Preview, "Preview"), (Tab::Tools, "Tools"), (Tab::Device, "Device")] {
                if ui.selectable_value(&mut self.tab, tab, name).changed() {
                    self.dirty = true;
                }
            }
            ui.separator();
            ui.label("Machine");
            let names: Vec<String> = self.machines.iter().map(|m| m.name.clone()).collect();
            egui::ComboBox::from_id_salt("machine").selected_text(&names[self.current]).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.selectable_value(&mut self.current, i, n);
                }
            });
            ui.label("Material");
            ui.add(egui::TextEdit::singleline(&mut self.material).desired_width(130.0).hint_text("e.g. Aluminum"));
            let materials = self.kit().materials();
            if self.material.trim().is_empty() && materials.len() == 1 {
                self.material = materials[0].clone();
            }
            egui::ComboBox::from_id_salt("materials").selected_text("").width(20.0).show_ui(ui, |ui| {
                for m in materials {
                    let label = m.clone();
                    ui.selectable_value(&mut self.material, m, label);
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can = self.model.is_some() && self.slicing.is_none();
                if ui.add_enabled(can, egui::Button::new(if self.slicing.is_some() { "Slicing…" } else { "Slice" })).clicked() {
                    self.asking = true;
                }
                let errors = self.log.iter().filter(|l| l.1 == Level::Error).count();
                let label = if errors > 0 { format!("Log ⚠ {errors}") } else { "Log".into() };
                if ui.selectable_label(self.log_mode != LogMode::Hidden, label).clicked() {
                    self.log_mode = if self.log_mode == LogMode::Hidden { LogMode::Docked } else { LogMode::Hidden };
                }
            });
        });
    }

    fn prepare(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Open project…").clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("SlicerCam job", &["scjob"]).pick_file()
                && let Err(e) = self.load_project(&path)
            {
                self.error = Some(e);
            }
            if ui.add_enabled(self.model_path.is_some(), egui::Button::new("Save project…")).clicked() {
                let name = self.model.as_ref().map_or("job".to_string(), |m| m.name.clone());
                if let Some(path) = rfd::FileDialog::new().add_filter("SlicerCam job", &["scjob"]).set_file_name(format!("{name}.scjob")).save_file() {
                    match self.save_project(&path) {
                        Ok(()) => self.note = Some(format!("saved {}", path.display())),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
        });
        ui.heading("Part");
        if ui.button("Open model…").clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter("Models", &["stl", "step", "stp", "iges", "igs", "obj", "3mf", "glb", "gltf", "dxf"]).pick_file()
        {
            self.open_part(&path);
        }
        let Some(m) = &mut self.model else {
            ui.label("Open an STL, STEP, IGES, OBJ, 3MF, glTF or DXF file.");
            return;
        };
        let mut changed = false;
        ui.label(format!("{}: {} triangles", m.name, m.raw.len()));
        if let Some(s) = &m.setup {
            ui.small(format!("Setup from the file: {}. Stock and part position come from it; what holds the stock is avoided.", s.roles));
        }
        if let Some(d) = &mut m.dxf {
            if !d.units_stated {
                ui.colored_label(egui::Color32::YELLOW, "The DXF states no units: read as mm.");
            }
            let mut again = num(ui, "Depth", &mut d.depth, 0.1..=200.0, " mm");
            again |= ui.checkbox(&mut d.pockets, "Outlines are pockets (cut inside them)").changed();
            if again {
                m.raw = io::extrude(&d.loops, d.depth, d.pockets, 0.1);
                changed = true;
            }
        }
        let size = m.size();
        ui.label(format!("{:.2} × {:.2} × {:.2} mm", size[0], size[1], size[2]));
        ui.separator();

        ui.heading("Stock");
        let s = &mut self.stock;
        let was = s.size;
        for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
            changed |= num(ui, &format!("Size {axis}"), &mut s.size[k], 0.1..=2000.0, " mm");
        }
        if was != s.size
            && let Some(h) = &mut self.holder
        {
            // stays centred where it was, and settles onto the vise
            h.seat[0] -= (s.size[0] - was[0]) / 2.0;
            h.seat[1] -= (s.size[1] - was[1]) / 2.0;
            h.drop(s.size);
        }
        ui.horizontal(|ui| {
            if ui.button("Fit to part + 5 mm").clicked() {
                (s.size, s.part_at, changed) = ([size[0] + 10.0, size[1] + 10.0, size[2]], [5.0, 5.0, 0.0], true);
            }
        });
        // Align the part in the stock: per axis, to the low side, the middle or the high side.
        for (k, label, names) in [(0, "Align X", ["Left", "Centre", "Right"]), (1, "Align Y", ["Front", "Centre", "Back"]), (2, "Align Z", ["Top", "Middle", "Bottom"])] {
            ui.horizontal(|ui| {
                ui.label(label);
                for (i, n) in names.iter().enumerate() {
                    if ui.button(*n).clicked() {
                        s.part_at[k] = (s.size[k] - size[k]) * i as f64 / 2.0;
                        changed = true;
                    }
                }
            });
        }
        changed |= num(ui, "Part X from stock left", &mut s.part_at[0], -1000.0..=1000.0, " mm");
        changed |= num(ui, "Part Y from stock front", &mut s.part_at[1], -1000.0..=1000.0, " mm");
        changed |= num(ui, "Part top below stock top", &mut s.part_at[2], 0.0..=1000.0, " mm");
        if s.part_at[2] + size[2] > s.size[2] + 1e-9 {
            ui.colored_label(egui::Color32::YELLOW, "The part runs below the stock: cutting stops at the stock bottom.");
        }
        ui.small("Work zero: X/Y at the stock's front-left corner, Z at its top.");
        ui.separator();

        ui.heading("Vise jaws");
        ui.toggle_value(&mut self.placing_jaws, "Click stock sides to add/remove jaws");
        let mut toggle = None;
        ui.horizontal(|ui| {
            for side in [Side::Front, Side::Back, Side::Left, Side::Right] {
                let mut on = self.stock.jaws.contains(&side);
                if ui.checkbox(&mut on, format!("{side:?}")).changed() {
                    toggle = Some(side);
                }
            }
        });
        if let Some(side) = toggle {
            self.toggle_jaw(side);
        }
        let s = &mut self.stock;
        changed |= num(ui, "Grip height", &mut s.grip, 0.0..=200.0, " mm");
        changed |= num(ui, "Jaw thickness", &mut s.jaw_thickness, 1.0..=200.0, " mm");
        changed |= num(ui, "Past stock ends", &mut s.jaw_overhang, 0.0..=500.0, " mm");
        ui.separator();

        ui.heading("Vise / fixture");
        let mut open = None;
        ui.horizontal(|ui| {
            let shown = self.holder.as_ref().map_or("None".into(), |h| h.name.clone());
            egui::ComboBox::from_id_salt("vise").selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(self.holder.is_none(), "None").clicked() {
                    (self.holder, changed) = (None, true);
                }
                for p in &self.vises {
                    if ui.selectable_label(false, p.file_stem().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().into_owned())).clicked() {
                        open = Some(p.clone());
                    }
                }
            });
            if ui.button("Open vise model…").clicked() {
                open = rfd::FileDialog::new().add_filter("Models", &["stl", "step", "stp", "iges", "igs", "obj", "3mf", "glb", "gltf"]).pick_file();
            }
        });
        if let Some(path) = open {
            match Holder::open(&path, self.stock.size) {
                Ok(h) => {
                    (self.holder, changed) = (Some(h), true);
                    self.vises.retain(|p| p != &path);
                    self.vises.insert(0, path);
                    self.vises.truncate(10);
                    let _ = std::fs::write(vises_file(), serde_json::to_vec(&self.vises).unwrap_or_default());
                }
                Err(e) => self.error = Some(e),
            }
        }
        let size = self.stock.size;
        if let Some(h) = &mut self.holder {
            ui.toggle_value(&mut self.seating, "Click the vise to seat the stock");
            ui.small("A ledge or floor: the stock sits on it. A jaw face: the stock butts up to it.");
            ui.horizontal(|ui| {
                if ui.button("Drop onto vise").clicked() {
                    h.drop(size);
                    changed = true;
                }
                if ui.button("Centre in vise").clicked() {
                    let (lo, hi) = bbox(&h.tris);
                    h.seat[0] = (lo[0] + hi[0] - size[0]) / 2.0;
                    h.seat[1] = (lo[1] + hi[1] - size[1]) / 2.0;
                    h.drop(size);
                    changed = true;
                }
            });
            for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                changed |= num(ui, &format!("Stock corner {axis} in vise"), &mut h.seat[k], -2000.0..=2000.0, " mm");
            }
        } else {
            self.seating = false;
        }
        ui.separator();
        ui.collapsing("Advanced", |ui| {
            num(ui, "Safe Z", &mut self.stock.safe_z, 0.5..=100.0, " mm");
            num(ui, "Resolution", &mut self.stock.res, 0.02..=2.0, " mm");
            ui.small("Heightmap cell size. Smaller is more accurate and slower.");
        });
        if changed {
            self.dirty = true;
        }
    }

    fn toggle_jaw(&mut self, side: Side) {
        if let Some(i) = self.stock.jaws.iter().position(|s| *s == side) {
            self.stock.jaws.remove(i);
        } else {
            self.stock.jaws.push(side);
        }
        self.dirty = true;
    }

    fn operations(&mut self, ui: &mut egui::Ui) {
        ui.heading("Operations");
        let tool_names: Vec<String> = self.kit().tools.iter().map(|t| t.name.clone()).collect();
        if tool_names.is_empty() {
            ui.label("This machine has no tools yet: add or import them on the Tools tab.");
        }
        if ui
            .add_enabled(self.model.is_some() && !tool_names.is_empty(), egui::Button::new("Auto: plan operations from the part"))
            .on_hover_text("Face, rough with the biggest flat, rest-rough with smaller ones, waterline the walls, then finish, from this machine's tools and their data for the material")
            .clicked()
        {
            self.auto();
        }
        for n in &self.auto_notes {
            ui.small(format!("• {n}"));
        }
        ui.horizontal_wrapped(|ui| {
            for kind in [OpKind::Face, OpKind::Rough, OpKind::Waterline, OpKind::Finish, OpKind::Drill, OpKind::Bore, OpKind::Chamfer, OpKind::Contour] {
                if ui.add_enabled(!tool_names.is_empty(), egui::Button::new(format!("+ {}", op_label(kind)))).clicked() {
                    let tool = self.ops.last().map_or(tool_names[0].clone(), |o| o.tool.clone());
                    self.ops.push(Op { kind, tool, step_down: None, stepover: None, feed: None, plunge: None, rpm: None, leave: 0.0, shallow_only: false });
                }
            }
        });
        let machine = self.kit();
        let (mut remove, mut up) = (None, None);
        for (i, op) in self.ops.iter_mut().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(format!("{}. {}", i + 1, op_label(op.kind)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✕").clicked() {
                            remove = Some(i);
                        }
                        if i > 0 && ui.small_button("↑").clicked() {
                            up = Some(i);
                        }
                    });
                });
                egui::ComboBox::from_id_salt(("tool", i)).selected_text(&op.tool).width(260.0).show_ui(ui, |ui| {
                    for n in &tool_names {
                        ui.selectable_value(&mut op.tool, n.clone(), n);
                    }
                });
                let row = machine.tool(&op.tool).and_then(|t| t.cutting_for(&self.material, op.kind)).cloned();
                match &row {
                    Some(r) => ui.weak(format!(
                        "Cutting data: {}, {}",
                        if r.material == tools::ANY { "any material" } else { &r.material },
                        r.op.map_or("any operation".into(), |o| format!("{o:?}"))
                    )),
                    None => ui.colored_label(egui::Color32::YELLOW, "No cutting data for this material: set each value"),
                };
                opt(ui, "Step-down", &mut op.step_down, row.as_ref().and_then(|r| r.step_down), " mm");
                if matches!(op.kind, OpKind::Face | OpKind::Rough | OpKind::Finish | OpKind::Bore) {
                    opt(ui, "Stepover", &mut op.stepover, row.as_ref().and_then(|r| r.stepover), " mm");
                }
                opt(ui, "Feed", &mut op.feed, row.as_ref().map(|r| r.feed), " mm/min");
                opt(ui, "Plunge", &mut op.plunge, row.as_ref().and_then(|r| r.plunge), " mm/min");
                opt(ui, "Spindle", &mut op.rpm, row.as_ref().map(|r| r.rpm), " rpm");
                if op.kind == OpKind::Rough {
                    num(ui, "Leave for finish", &mut op.leave, 0.0..=10.0, " mm");
                }
                if op.kind == OpKind::Finish {
                    ui.checkbox(&mut op.shallow_only, "Shallow areas only (walls left to a waterline)");
                }
            });
        }
        if let Some(i) = remove {
            self.ops.remove(i);
        }
        if let Some(i) = up {
            self.ops.swap(i, i - 1);
        }
        if self.ops.is_empty() {
            return;
        }
        ui.separator();
        match tools::resolve(&self.kit(), &self.material, &self.ops) {
            Ok(passes) => {
                ui.label("Cut order (each tool does all its work before the next):");
                let mut last = 0;
                for p in &passes {
                    if p.tool_no != last {
                        if last != 0 {
                            ui.weak("    ↳ tool change");
                        }
                        ui.label(format!("T{} {}", p.tool_no, p.tool_name));
                        last = p.tool_no;
                    }
                    ui.weak(format!("    {:?}: {:.0} mm/min, {:.0} rpm, {:.2} down, {:.2} over", p.op, p.feed, p.rpm, p.step_down, p.stepover));
                }
            }
            Err(e) => {
                ui.colored_label(egui::Color32::YELLOW, e);
            }
        }
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.sliced else {
            ui.label("Slice to see toolpaths.");
            return;
        };
        ui.heading("Layers");
        if ui.add(egui::Slider::new(&mut self.show_layers, 0..=s.layers).text("shown")).changed() {
            self.dirty = true;
        }
        ui.separator();
        ui.heading("Play");
        let n = s.moves.len();
        ui.horizontal(|ui| {
            if ui.button(if self.playing { "Pause" } else { "Play" }).clicked() {
                if !self.playing && self.shown >= n {
                    self.shown = 0;
                }
                self.playing = !self.playing;
            }
            if ui.button("Show all").clicked() {
                (self.playing, self.shown, self.dirty) = (false, usize::MAX, true);
            }
        });
        let mut at = self.shown.min(n);
        if ui.add(egui::Slider::new(&mut at, 0..=n).text("moves")).changed() {
            (self.shown, self.playing, self.dirty) = (at, false, true);
        }
        ui.add(egui::Slider::new(&mut self.play_rate, 5.0..=5000.0).logarithmic(true).text("mm/s"));
        if let Some(m) = s.moves.get(at.max(1) - 1).filter(|_| at < n) {
            let p = &s.passes[m.pass];
            ui.small(format!("{}: {}, Z {:.2}", p.tool_name, op_label(p.op), m.p[2]));
        }
        ui.separator();
        let (cut, rapid, min) = cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
        ui.label(format!("Estimated time: {}h {:02}m", (min / 60.0) as u32, (min % 60.0) as u32));
        ui.label(format!("Cutting {:.1} m, rapids {:.1} m", cut / 1000.0, rapid / 1000.0));
        ui.label(format!("{} tool{}", s.split.len(), if s.split.len() == 1 { "" } else { "s" }));
        ui.small("At programmed feeds; acceleration makes it longer.");
        for w in &s.warnings {
            ui.colored_label(egui::Color32::YELLOW, w);
        }
        if s.flip_at.is_some() {
            ui.label("Two-sided: the part is turned over front to back half-way (M0 pause in the one-file export).");
        }
        ui.separator();
        let name = self.model.as_ref().map_or("job".to_string(), |m| m.name.clone());
        if ui.button("Export one file (M6 tool changes)…").on_hover_text("For gSender, and controllers set up for tool changes").clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "ngc"]).set_file_name(format!("{name}.nc")).save_file()
            && let Err(e) = std::fs::write(&path, &s.m6)
        {
            self.error = Some(format!("Could not save: {e}"));
        }
        if ui.button("Export one file per tool…").on_hover_text("For GRBL senders without tool changes").clicked()
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            for (i, (tool, g)) in s.split.iter().enumerate() {
                let safe: String = tool.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
                if let Err(e) = std::fs::write(dir.join(format!("{name}_T{}_{safe}.nc", i + 1)), g) {
                    self.error = Some(format!("Could not save: {e}"));
                }
            }
        }
        if ui.button("Send to machine →").clicked() {
            self.tab = Tab::Device;
        }
    }

    fn tools_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let name = self.machine().name.clone();
            ui.selectable_value(&mut self.editing_library, false, format!("{name}'s own tools"));
            ui.selectable_value(&mut self.editing_library, true, "Main library (every machine)");
        });
        ui.small("A machine uses its own tools and the main library's; its own win when names match. Imports go to the list shown.");
        ui.horizontal(|ui| {
            if ui.button("Import Fusion 360 / CamCraft library…").clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("Tool library", &["json", "camtools"]).pick_file()
            {
                self.note = Some(match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| tools::import(&b)) {
                    Ok((found, skipped)) => {
                        let target = if self.editing_library { &mut self.library } else { &mut self.machines[self.current] };
                        format!("{} tools added or updated in {}, {skipped} skipped (kinds SlicerCam does not cut with yet)", target.merge(found), target.name)
                    }
                    Err(e) => e,
                });
            }
            if ui.button("+ Tool").clicked() {
                let m = if self.editing_library { &mut self.library } else { &mut self.machines[self.current] };
                m.tools.push(Tool { name: format!("Tool {}", m.tools.len() + 1), ..Default::default() });
                self.tool_open = Some(m.tools.len() - 1);
            }
        });
        ui.separator();
        let default_material = if self.material.trim().is_empty() { tools::ANY.to_string() } else { self.material.trim().to_string() };
        let m = if self.editing_library { &mut self.library } else { &mut self.machines[self.current] };
        let mut remove = None;
        for (i, t) in m.tools.iter_mut().enumerate() {
            let open = self.tool_open == Some(i);
            if ui.selectable_label(open, format!("{}  —  {:?} Ø{:.3} mm, {} cutting rows", t.name, t.kind, t.diameter, t.cutting.len())).clicked() {
                self.tool_open = if open { None } else { Some(i) };
            }
            if !open {
                continue;
            }
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut t.name);
                    ui.selectable_value(&mut t.kind, ToolKind::Flat, "Flat end");
                    ui.selectable_value(&mut t.kind, ToolKind::Ball, "Ball end");
                    ui.selectable_value(&mut t.kind, ToolKind::Drill, "Drill");
                    ui.selectable_value(&mut t.kind, ToolKind::Chamfer, "V / chamfer");
                    if ui.button("Delete tool").clicked() {
                        remove = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Diameter");
                    ui.add(egui::DragValue::new(&mut t.diameter).range(0.0..=100.0).speed(0.01).suffix(" mm"));
                });
                opt(ui, "Flute length", &mut t.flute_len, None, " mm");
                if matches!(t.kind, ToolKind::Drill | ToolKind::Chamfer) {
                    opt(ui, "Point angle (included)", &mut t.angle, None, "°");
                }
                if t.kind == ToolKind::Chamfer {
                    opt(ui, "Tip flat", &mut t.tip_d, None, " mm");
                }
                let mut cc = t.center_cutting == Some(true);
                if ui.checkbox(&mut cc, "Centre cutting (may plunge straight down)").on_hover_text("Unticked: it ramps into material, at the ramp angle in its cutting data").changed() {
                    t.center_cutting = Some(cc);
                }
                ui.label("Cutting data (material * = any material):");
                egui::Grid::new(("rows", i)).striped(true).show(ui, |ui| {
                    for h in ["Material", "Operation", "Feed mm/min", "Plunge mm/min", "RPM", "Step-down mm", "Stepover mm", "Ramp °", ""] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    let mut drop = None;
                    for (r, c) in t.cutting.iter_mut().enumerate() {
                        ui.add(egui::TextEdit::singleline(&mut c.material).desired_width(110.0));
                        egui::ComboBox::from_id_salt(("op", i, r)).selected_text(c.op.map_or("any".into(), |o| format!("{o:?}"))).show_ui(ui, |ui| {
                            ui.selectable_value(&mut c.op, None, "any");
                            for k in [OpKind::Face, OpKind::Rough, OpKind::Waterline, OpKind::Finish, OpKind::Drill, OpKind::Bore, OpKind::Chamfer, OpKind::Contour] {
                                ui.selectable_value(&mut c.op, Some(k), op_label(k));
                            }
                        });
                        ui.add(egui::DragValue::new(&mut c.feed).range(0.0..=50000.0));
                        for v in [&mut c.plunge] {
                            optional_cell(ui, v, 50000.0);
                        }
                        ui.add(egui::DragValue::new(&mut c.rpm).range(0.0..=100000.0));
                        for v in [&mut c.step_down, &mut c.stepover] {
                            optional_cell(ui, v, 100.0);
                        }
                        optional_cell(ui, &mut c.ramp_angle, 89.0);
                        if ui.small_button("✕").clicked() {
                            drop = Some(r);
                        }
                        ui.end_row();
                    }
                    if let Some(r) = drop {
                        t.cutting.remove(r);
                    }
                });
                if ui.button("+ Cutting row").clicked() {
                    t.cutting.push(Cutting { material: default_material.clone(), ..Default::default() });
                }
                ui.small("New rows start empty: fill them in from your cutter maker's numbers.");
            });
        }
        if let Some(i) = remove {
            m.tools.remove(i);
            self.tool_open = None;
        }
    }

    fn device(&mut self, ui: &mut egui::Ui) {
        ui.heading("Machine");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_machine).hint_text("New machine name").desired_width(160.0));
            let name = self.new_machine.trim().to_string();
            if ui.add_enabled(!name.is_empty() && !self.machines.iter().any(|m| m.name == name), egui::Button::new("Add")).clicked() {
                self.machines.push(Machine::new(&name));
                self.current = self.machines.len() - 1;
                self.new_machine.clear();
            }
        });
        if self.machines.len() > 1 && ui.button(format!("Delete {}", self.machine().name)).clicked() {
            let gone = self.machines.remove(self.current);
            let _ = tools::delete(&gone.name);
            self.current = 0;
            self.saved = serde_json::to_vec(self.machine()).unwrap_or_default();
        }
        let connected = self.link.is_some();
        let m = &mut self.machines[self.current];
        ui.add_enabled_ui(!connected, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut m.firmware, Firmware::Grbl, "GRBL");
                ui.selectable_value(&mut m.firmware, Firmware::FluidNc, "FluidNC");
            });
            num(ui, "Travel X", &mut m.travel[0], 1.0..=5000.0, " mm");
            num(ui, "Travel Y", &mut m.travel[1], 1.0..=5000.0, " mm");
            num(ui, "Travel Z", &mut m.travel[2], 1.0..=1000.0, " mm");
            num(ui, "Max spindle", &mut m.max_rpm, 0.0..=100000.0, " rpm");
            num(ui, "Rapid rate", &mut m.rapid_rate, 10.0..=50000.0, " mm/min");
            ui.separator();
            ui.heading("Connection");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut m.conn, Conn::Serial, "USB");
                if m.firmware == Firmware::FluidNc {
                    ui.selectable_value(&mut m.conn, Conn::Wifi, "WiFi");
                }
                ui.selectable_value(&mut m.conn, Conn::GSender, "gSender");
            });
            if m.conn == Conn::Wifi && m.firmware != Firmware::FluidNc {
                m.conn = Conn::Serial;
            }
            match m.conn {
                Conn::Serial => {
                    let ports: Vec<String> = serialport::available_ports().unwrap_or_default().into_iter().map(|p| p.port_name).collect();
                    egui::ComboBox::from_label("Port").selected_text(if m.port.is_empty() { "choose…" } else { &m.port }).show_ui(ui, |ui| {
                        for p in ports {
                            ui.selectable_value(&mut m.port, p.clone(), p);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Baud");
                        ui.add(egui::DragValue::new(&mut m.baud));
                    });
                }
                Conn::Wifi | Conn::GSender => {
                    ui.horizontal(|ui| {
                        ui.label(if m.conn == Conn::Wifi { "Host" } else { "gSender at" });
                        ui.add(egui::TextEdit::singleline(&mut m.host).hint_text(if m.conn == Conn::Wifi { "fluidnc.local" } else { "192.168.1.20:8000" }));
                    });
                }
            }
            if m.conn != Conn::GSender {
                ui.horizontal(|ui| {
                    ui.label("RX buffer");
                    ui.add(egui::DragValue::new(&mut m.rx_buffer).range(16..=4096).suffix(" B"));
                });
            }
        });
        let m = self.machines[self.current].clone();
        ui.separator();
        if m.conn == Conn::GSender {
            ui.small("In gSender: turn on Remote Mode and connect to the machine. The job goes over with M6 tool changes, and you run it from gSender.");
            let g = self.gwatch.as_ref().map(|w| w.state());
            match &g {
                None => {
                    if ui.add_enabled(!m.host.trim().is_empty(), egui::Button::new("Connect to gSender")).clicked() {
                        self.gwatch = Some(sender::GWatch::start(m.host.trim()));
                    }
                }
                Some(g) => {
                    if !g.connected {
                        match &g.error {
                            Some(e) => {
                                ui.colored_label(egui::Color32::LIGHT_RED, e);
                            }
                            None => {
                                ui.label("Connecting to gSender…");
                            }
                        }
                    } else if let Some(port) = &g.port {
                        ui.label(format!("gSender has the machine on {port}"));
                        ui.label(format!("Job: {}   Machine: {}", g.workflow, if g.active.is_empty() { "?" } else { &g.active }));
                    } else {
                        ui.colored_label(egui::Color32::YELLOW, "gSender is up but has no machine connected: connect it in gSender");
                    }
                    if ui.button(if g.connected { "Disconnect" } else { "Retry" }).clicked() {
                        self.gwatch = (!g.connected).then(|| sender::GWatch::start(m.host.trim()));
                    }
                }
            }
            let idle = g.as_ref().is_some_and(|g| g.idle());
            let send = ui.add_enabled(self.sliced.is_some() && idle, egui::Button::new("Send job to gSender"));
            let send = if !idle { send.on_disabled_hover_text("Connect to gSender first; it must have the machine connected, with no job running or paused") } else { send };
            if send.clicked()
                && let (Some(s), Some(g)) = (&self.sliced, &g)
            {
                let name = format!("{}.nc", self.model.as_ref().map_or("job", |m| &m.name));
                self.note = Some(match sender::gsender_upload(m.host.trim(), &name, &s.m6, g.port.as_deref()) {
                    Ok(port) => format!("Loaded {name} into gSender ({port})"),
                    Err(e) => e,
                });
            }
            return;
        }
        let alive = self.link.as_ref().is_some_and(|l| l.machine.lock().is_ok_and(|m| m.connected));
        if self.link.is_some() && !alive {
            self.link = None;
        }
        let Some(link) = &self.link else {
            if ui.button("Connect").clicked() {
                let target = if m.conn == Conn::Wifi { Target::Tcp(m.host.clone()) } else { Target::Serial { port: m.port.clone(), baud: m.baud } };
                match Link::open(&target, m.rx_buffer) {
                    Ok(l) => (self.link, self.error) = (Some(l), None),
                    Err(e) => self.error = Some(format!("Could not connect: {e}")),
                }
            }
            return;
        };
        if ui.button("Disconnect").clicked() {
            self.link = None;
            return;
        }
        let (state, status, progress) = {
            let st = link.machine.lock().unwrap_or_else(|e| e.into_inner());
            (st.state().to_string(), st.status.clone(), st.progress)
        };
        ui.heading(if state.is_empty() { "…" } else { &state });
        for field in status.trim_matches(['<', '>']).split('|').skip(1) {
            ui.monospace(field);
        }
        ui.separator();
        ui.heading("Jog");
        ui.horizontal(|ui| {
            for s in [0.1, 1.0, 10.0] {
                ui.selectable_value(&mut self.jog_step, s, format!("{s}"));
            }
            ui.label("mm");
        });
        let step = self.jog_step;
        egui::Grid::new("jog").show(ui, |ui| {
            for row in [[("", 0.0), ("Y", 1.0), ("Z", 1.0)], [("X", -1.0), ("", 0.0), ("X", 1.0)], [("", 0.0), ("Y", -1.0), ("Z", -1.0)]] {
                for (axis, sign) in row {
                    if axis.is_empty() {
                        ui.label("");
                    } else if ui.button(format!("{axis}{}", if sign > 0.0 { "+" } else { "−" })).clicked() {
                        link.send(format!("$J=G91 G21 {axis}{:.3} F1000", sign * step));
                    }
                }
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            for (label, cmd) in [("Home", "$H"), ("Unlock", "$X"), ("Zero XY", "G10 L20 P1 X0 Y0"), ("Zero Z", "G10 L20 P1 Z0")] {
                if ui.button(label).clicked() {
                    link.send(cmd);
                }
            }
        });
        ui.separator();
        ui.heading("Job");
        match (progress, &self.sliced) {
            (Some((done, total)), _) => {
                ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!("{done} / {total}")));
            }
            (None, Some(s)) if self.next_program < s.split.len() => {
                let (tool, g) = &s.split[self.next_program];
                let n = self.next_program + 1;
                if s.flip_at == Some(self.next_program) {
                    ui.colored_label(egui::Color32::YELLOW, format!("Turn the part over front to back, zero X/Y on the front-left corner and Z on top; put in {tool}."));
                } else if n > 1 {
                    ui.colored_label(egui::Color32::YELLOW, format!("Tool change: put in {tool}, then zero Z."));
                }
                if ui.button(if n == 1 { format!("Start with {tool}") } else { format!("Continue with {tool}") }).clicked() {
                    link.stream(g);
                    self.next_program += 1;
                }
            }
            (None, Some(_)) => {
                ui.label("Job done.");
                if ui.button("Run again").clicked() {
                    self.next_program = 0;
                }
            }
            (None, None) => {
                ui.label("Slice a part first.");
            }
        }
        ui.horizontal(|ui| {
            for (label, byte) in [("Pause", b'!'), ("Resume", b'~'), ("Stop", 0x18)] {
                if ui.button(label).clicked() {
                    link.realtime(byte);
                }
            }
        });
    }

    fn console_ui(&mut self, ui: &mut egui::Ui) {
        let Some(link) = &self.link else {
            ui.centered_and_justified(|ui| ui.label("Not connected"));
            return;
        };
        egui::Frame::new().inner_margin(8.0).show(ui, |ui| {
            let input = ui.text_edit_singleline(&mut self.console);
            if input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.console.trim().is_empty() {
                link.send(std::mem::take(&mut self.console).trim());
                input.request_focus();
            }
            egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                let st = link.machine.lock().unwrap_or_else(|e| e.into_inner());
                for l in &st.log {
                    ui.monospace(l);
                }
            });
        });
    }

    fn project(&self) -> Project {
        Project {
            model: self.model_path.clone(),
            dxf: self.model.as_ref().and_then(|m| m.dxf.as_ref()).map(|d| (d.depth, d.pockets)),
            stock: self.stock.clone(),
            vise: self.holder.as_ref().map(|h| (h.path.clone(), h.seat)),
            machine: self.machine().name.clone(),
            material: self.material.clone(),
            ops: self.ops.clone(),
            tabs: self.tabs,
            tab_opts: self.tab_opts,
            two_sided: self.two_sided,
        }
    }

    fn save_project(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(&self.project()).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("Could not save {}: {e}", path.display()))
    }

    /// Opens the model, then puts back every setting the project saved over what the model set.
    fn load_project(&mut self, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
        let p: Project = serde_json::from_slice(&bytes).map_err(|e| format!("{} is not a SlicerCam job: {e}", path.display()))?;
        if let Some(model) = &p.model {
            self.open_part(model);
            self.error.take().map_or(Ok(()), Err)?;
        }
        if let (Some(m), Some((depth, pockets))) = (&mut self.model, p.dxf)
            && let Some(d) = &mut m.dxf
        {
            (d.depth, d.pockets) = (depth, pockets);
            m.raw = io::extrude(&d.loops, depth, pockets, 0.1);
        }
        self.stock = p.stock;
        self.holder = match p.vise {
            Some((vise, seat)) => Some(Holder { seat, ..Holder::open(&vise, self.stock.size)? }),
            None => None,
        };
        match self.machines.iter().position(|m| m.name == p.machine) {
            Some(i) => self.current = i,
            None => self.note = Some(format!("the job was set up for machine {}, which is not here: using {}", p.machine, self.machine().name)),
        }
        (self.material, self.ops, self.tabs, self.tab_opts, self.two_sided) = (p.material, p.ops, p.tabs, p.tab_opts, p.two_sided);
        (self.sliced, self.dirty, self.fit) = (None, true, true);
        Ok(())
    }

    fn open_part(&mut self, path: &Path) {
        match Model::open(path) {
            Ok(m) => {
                let size = m.size();
                (self.stock.size, self.stock.part_at) = m.stock_from_file().unwrap_or(([size[0] + 10.0, size[1] + 10.0, size[2]], [5.0, 5.0, 0.0]));
                if let Some(s) = &m.setup {
                    self.stock.jaws.clear(); // the file's own vise holds it
                    self.holder = Some(Holder { name: format!("{} (from the file)", m.name), path: path.into(), ..s.holder.clone() });
                }
                self.model = Some(m);
                self.model_path = Some(path.into());
                (self.sliced, self.error, self.dirty, self.fit) = (None, None, true, true);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// What the cutter must stay out of: the jaws and the vise.
    fn avoid(&self) -> Vec<Tri> {
        let mut avoid = self.stock.jaw_tris();
        if let Some(h) = &self.holder {
            avoid.extend(h.work(self.stock.size));
        }
        avoid
    }

    fn slice(&mut self) {
        let Some(m) = &self.model else { return };
        let passes = match tools::resolve(&self.kit(), &self.material, &self.ops) {
            Ok(p) => p,
            Err(e) => return self.error = Some(e),
        };
        let (part, mut setup) = m.job(&self.stock);
        self.progress = cam::Tracker::default();
        setup.progress = Some(self.progress.clone());
        let avoid = self.avoid();
        let name = m.name.clone();
        let (tabs, two) = (self.tabs.then_some(self.tab_opts), self.two_sided);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(slice_job(&part, &avoid, &setup, passes, &name, tabs, two));
        });
        self.slicing = Some(rx);
        self.error = None;
    }

    fn auto(&mut self) {
        let Some(m) = &self.model else { return };
        let (part, setup) = m.job(&self.stock);
        match tools::auto_ops(&self.kit(), &self.material, &part, &self.avoid(), &setup) {
            Ok((ops, notes)) => {
                for n in &notes {
                    self.log.push((self.started.elapsed().as_secs_f64(), Level::Info, format!("auto: {n}")));
                }
                (self.ops, self.auto_notes, self.error) = (ops, notes, None);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn rebuild_scene(&mut self) {
        self.dirty = false;
        let mut scene = Scene::default();
        let Some(m) = &self.model else {
            self.view.set_scene(&scene, Bounds::default(), false);
            return;
        };
        let mesh = |tris: &[Tri]| {
            let mut mesh = cad_mesh::Mesh::default();
            for t in tris {
                let (a, b, c) = (view::v(t[0]), view::v(t[1]), view::v(t[2]));
                let n = (b - a).cross(c - a).normalized().unwrap_or(Vec3::Z);
                let i = mesh.positions.len() as u32;
                mesh.positions.extend([a, b, c]);
                mesh.normals.extend([n; 3]);
                mesh.triangles.push([i, i + 1, i + 2]);
                mesh.tri_face.push(0);
            }
            Arc::new(mesh)
        };
        let previewing = self.tab == Tab::Preview && self.sliced.is_some();
        let mut part = SceneMesh::solid(mesh(&m.placed(self.stock.part_at)), Rgb(200, 200, 205));
        if previewing {
            part.opacity = 0.25;
        }
        scene.meshes.push(part);
        let jaws = self.stock.jaw_tris();
        if !jaws.is_empty() {
            scene.meshes.push(SceneMesh::solid(mesh(&jaws), Rgb(90, 110, 140)));
        }
        if let Some(h) = &self.holder {
            scene.meshes.push(SceneMesh::solid(mesh(&h.work(self.stock.size)), Rgb(120, 140, 110)));
        }
        if let (true, Some(s)) = (previewing, &self.sliced)
            && !s.tabs.is_empty()
        {
            scene.meshes.push(SceneMesh::solid(mesh(&s.tabs), Rgb(220, 170, 60)));
        }
        let line = |points, color, width| SceneLine { points, color, alpha: 1.0, width, on_top: false, motion_slot: 0 };
        let [sx, sy, sz] = self.stock.size;
        for l in view::box_lines([0.0, 0.0, -sz], [sx, sy, 0.0]) {
            scene.lines.push(line(l, Rgb(190, 150, 90), 1.5));
        }
        let step = 10.0;
        for k in 0..=(sx / step) as usize {
            let x = k as f64 * step;
            scene.grid.push(SceneLine { alpha: 0.4, ..line(vec![view::v([x, 0.0, -sz]), view::v([x, sy, -sz])], Rgb(90, 90, 100), 1.0) });
        }
        for k in 0..=(sy / step) as usize {
            let y = k as f64 * step;
            scene.grid.push(SceneLine { alpha: 0.4, ..line(vec![view::v([0.0, y, -sz]), view::v([sx, y, -sz])], Rgb(90, 90, 100), 1.0) });
        }
        if let (true, Some(s)) = (previewing, &self.sliced) {
            // One polyline per run of rapids, or of cuts in one layer.
            let colour = |rapid: bool, layer| if rapid { (Rgb(220, 60, 60), 1.0) } else { (view::layer_color(layer, s.layers), 1.5) };
            let (mut run, mut kind): (Vec<Vec3>, Option<(bool, u32)>) = (Vec::new(), None);
            let mut run_len = 1; // moves drawn so far
            if let Some(m) = s.moves.get(self.shown.max(1) - 1).filter(|_| self.shown < s.moves.len()) {
                // the tool, as a line up from its tip
                let p = m.p;
                scene.lines.push(line(vec![view::v(p), view::v([p[0], p[1], p[2] + 15.0])], Rgb(255, 255, 255), 3.0));
            }
            for w in s.moves.windows(2) {
                let (a, b) = (w[0], w[1]);
                if b.layer > self.show_layers || run_len >= self.shown {
                    break;
                }
                run_len += 1;
                if kind != Some((b.rapid, b.layer)) {
                    if let Some((rapid, layer)) = kind {
                        let (c, wd) = colour(rapid, layer);
                        scene.lines.push(line(std::mem::take(&mut run), c, wd));
                    }
                    run.push(view::v(a.p));
                    kind = Some((b.rapid, b.layer));
                }
                run.push(view::v(b.p));
            }
            if let Some((rapid, layer)) = kind {
                let (c, wd) = colour(rapid, layer);
                scene.lines.push(line(run, c, wd));
            }
        }
        let bounds = Bounds { min: view::v([0.0, 0.0, -sz]), max: view::v([sx, sy, 0.0]) };
        self.view.set_scene(&scene, bounds, std::mem::take(&mut self.fit));
    }
}

fn op_label(k: OpKind) -> &'static str {
    match k {
        OpKind::Face => "Facing",
        OpKind::Rough => "Roughing",
        OpKind::Waterline => "Waterline (walls)",
        OpKind::Finish => "Finishing",
        OpKind::Drill => "Drilling",
        OpKind::Bore => "Boring (helical)",
        OpKind::Chamfer => "Countersinks",
        OpKind::Contour => "Cutout (outline, tabs)",
    }
}

/// Plan and post a job, on one side or two, with holding tabs or not: the app's Slice and the MCP
/// server's `slice` both run this. Two-sided: the first side is cut down to the part's middle,
/// then the part is turned over front to back and the second side cut down to the same middle.
fn slice_job(part: &[Tri], avoid: &[Tri], setup: &cam::Setup, passes: Vec<Pass>, name: &str, tabs: Option<cam::TabOpts>, two_sided: bool) -> Result<Sliced, String> {
    let [_, sy, sz] = setup.stock;
    let d_max = passes.iter().map(|p| p.d).fold(0.0, f64::max);
    let safe = setup.safe_z + cam::top(avoid).unwrap_or(0.0).max(0.0);
    let low = part.iter().flatten().map(|p| p[2]).fold(0.0, f64::min).max(-sz);
    let mid = (low + cam::top(part).unwrap_or(0.0)) / 2.0;
    // Each side's part and floor, in its own work frame.
    let sides = if two_sided { vec![(part.to_vec(), mid), (cam::flip(part, setup.stock), -sz - mid)] } else { vec![(part.to_vec(), setup.floor)] };
    let mut s = Sliced { moves: Vec::new(), passes: Vec::new(), layers: 0, split: Vec::new(), m6: String::new(), warnings: Vec::new(), flip_at: None, tabs: Vec::new() };
    for (k, (part, floor)) in sides.iter().enumerate() {
        // The second side's holes turned over with the part; its countersinks open downward then.
        let holes = if k == 1 { setup.holes.iter().map(|h| h.flipped(setup.stock)).collect() } else { setup.holes.clone() };
        let cones = if k == 1 { Vec::new() } else { setup.cones.clone() };
        let mut setup = cam::Setup { floor: *floor, holes, cones, ..setup.clone() };
        if let Some(Ok(mut p)) = setup.progress.as_ref().map(|t| t.lock()) {
            (p.span, p.base) = (1.0 / sides.len() as f32, k as f32 / sides.len() as f32);
        }
        let label = if two_sided { ["Side A: ", "Side B: "][k] } else { "" };
        let mut avoid = avoid.to_vec();
        if let Some(opts) = tabs
            && k + 1 == sides.len()
        {
            // Holding only where the last cut sets the part free.
            if two_sided || *floor <= -sz + 0.01 {
                match opts.style {
                    cam::TabStyle::Tabs => {
                        let t = cam::tabs(part, &setup, d_max, &opts);
                        s.tabs = if k == 1 { cam::flip(&t, setup.stock) } else { t.clone() };
                        avoid.extend(t);
                    }
                    cam::TabStyle::Skin => {
                        let skin = opts.height.unwrap_or(0.3);
                        setup.floor += skin;
                        s.warnings.push(format!("a {skin:.2} mm skin is left over the stock bottom: cut or sand it off to free the part"));
                    }
                }
            } else {
                s.warnings.push("no tabs: the part does not go through the stock, so the stock below holds it".into());
            }
        }
        let plan = cam::plan(part, &avoid, &setup, &passes)?;
        s.warnings.extend(plan.warnings.iter().map(|w| format!("{label}{w}")));
        let back = |p: [f64; 3]| if k == 1 { [p[0], sy - p[1], -sz - p[2]] } else { p };
        let (pass_off, layer_off) = (s.passes.len(), if k == 1 { s.layers + 1 } else { 0 });
        s.moves.extend(plan.moves.iter().map(|m| cam::Move { p: back(m.p), pass: m.pass + pass_off, layer: m.layer + layer_off, ..*m }));
        s.layers = s.moves.iter().map(|m| m.layer).max().unwrap_or(0);
        s.passes.extend(passes.iter().cloned());
        if k == 1 {
            s.flip_at = Some(s.split.len());
            let first = s.m6.strip_suffix("M30\n").unwrap_or(&s.m6).to_string();
            s.m6 = first + "(Turn the part over front to back. Zero X/Y on the stock's front-left corner and Z on its top again.)\nM0\n";
        }
        s.split.extend(io::post(&plan.moves, &passes, safe, name, io::Changes::Split).into_iter().map(|(t, g)| (format!("{label}{t}"), g)));
        s.m6 += &io::post(&plan.moves, &passes, safe, name, io::Changes::M6).pop().map(|p| p.1).unwrap_or_default();
    }
    Ok(s)
}

/// A cell for an optional number: unticked is "not given".
fn optional_cell(ui: &mut egui::Ui, v: &mut Option<f64>, max: f64) {
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *v = on.then_some(0.0);
        }
        if let Some(x) = v {
            ui.add(egui::DragValue::new(x).range(0.0..=max).speed(0.01));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stock box with a part inside and a jaw beside it: each body gets its role, and the
    /// jaw lands in the work frame.
    #[test]
    fn sorts_a_setup_file() {
        let stock = cam::box_tris([10.0, 10.0, 20.0], [60.0, 40.0, 30.0]);
        let part = cam::box_tris([15.0, 15.0, 20.0], [55.0, 35.0, 28.0]);
        let jaw = cam::box_tris([0.0, 10.0, 15.0], [11.0, 40.0, 23.0]);
        let body = |n: &str, tris| io::Body { name: n.into(), tris, ..Default::default() };
        let (p, s) = classify(vec![body("jaw", jaw), body("stock", stock), body("part", part.clone())]).unwrap();
        let p: Vec<Tri> = p.into_iter().flat_map(|b| b.tris).collect();
        assert_eq!(p, part);
        assert_eq!(s.stock, ([10.0, 10.0, 20.0], [60.0, 40.0, 30.0]));
        assert_eq!(bbox(&s.holder.work([50.0, 30.0, 10.0])), ([-10.0, 0.0, -15.0], [1.0, 30.0, -7.0]));
        let m = Model { name: "t".into(), raw: p, dxf: None, setup: Some(s), holes: Vec::new(), cones: Vec::new() };
        assert_eq!(m.stock_from_file(), Some(([50.0, 30.0, 10.0], [5.0, 5.0, 2.0])));
        assert!(classify(vec![body("part", part)]).is_none());
    }

    /// A step-jaw vise: narrow stock drops to the floor, wide stock onto the ledges; a click
    /// on a ledge seats it there, a click on a jaw face butts it up to it.
    #[test]
    fn seats_stock_in_a_vise() {
        let mut tris = cam::box_tris([0.0, 0.0, -20.0], [100.0, 50.0, -10.0]); // floor
        tris.extend(cam::box_tris([0.0, 0.0, -10.0], [10.0, 50.0, 20.0])); // left jaw
        tris.extend(cam::box_tris([10.0, 0.0, -10.0], [15.0, 50.0, 0.0])); // its ledge
        let mut h = Holder { name: "v".into(), path: Default::default(), tris, seat: [20.0, 10.0, 99.0] };
        h.drop([60.0, 30.0, 15.0]);
        assert_eq!(h.seat[2], -10.0);
        let wide = [80.0, 30.0, 15.0];
        h.seat[0] = 12.0;
        h.drop(wide);
        assert_eq!(h.seat[2], 0.0);
        // looking down at the ledge, at x 12.5 in the vise: work x 0.5
        let (p, n) = h.pick(wide, (Vec3::new(0.5, 5.0, 50.0), Vec3::new(0.0, 0.0, -1.0))).unwrap();
        assert!((p[2] - 0.0).abs() < 1e-9 && n[2] > 0.99);
        // looking at the jaw's inner face from the right, below its top
        let (p, n) = h.pick(wide, (Vec3::new(50.0, 5.0, -10.0), Vec3::new(-1.0, 0.0, 0.0))).unwrap();
        assert!(h.seat_on(wide, p, n));
        assert!((h.seat[0] - 10.0).abs() < 1e-9);
    }
}
