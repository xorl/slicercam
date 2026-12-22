#![cfg_attr(windows, windows_subsystem = "windows")] // no console window behind the app
//! SlicerCam: CNC CAM laid out like a 3D-printer slicer. A home screen for jobs; the CAM
//! workspace (tool rail, 3D view, Setup → Operations panel, preview with a cutting simulation,
//! export); the Device page (control, setup wizard, camera, diagnostics) for GRBL, FluidNC or
//! gSender.

mod cam;
mod camera;
mod commands;
mod device;
mod home;
mod io;
mod jobs;
mod library;
mod mcp;
mod ncsender;
mod pathcache;
mod ops_ui;
mod sender;
mod settings;
mod setups;
mod sim;
mod space_mouse;
mod steps;
mod theme;
mod tools;
mod view;
mod workspace;

use cad_values::Vec3;
use cam::{Op, OpKind, Pass, Tri};
use egui::{CentralPanel, Panel};
use sender::Link;
use solidcraft_viewport::vec::{Bounds, Vec3Ops};
use solidcraft_viewport::{Rgb, Scene, SceneLine, SceneMesh};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use tools::Machine;

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        mcp::serve();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: {
            let v = egui::ViewportBuilder::default().with_inner_size([1500.0, 950.0]).with_title("SlicerCam");
            // the window and taskbar icon (packaging/icons comes from branding/slicercam-icon.svg)
            match eframe::icon_data::from_png_bytes(include_bytes!("../packaging/icons/128x128@2x.png")) {
                Ok(icon) => v.with_icon(icon),
                Err(_) => v,
            }
        },
        ..Default::default()
    };
    eframe::run_native(
        "SlicerCam",
        options,
        Box::new(|cc| {
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                view::install(rs);
            }
            theme::fonts(&cc.egui_ctx);
            let mut app = App::default();
            if let Some(path) = std::env::args().nth(1).map(std::path::PathBuf::from) {
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scjob")) {
                    app.open_project(&path);
                } else {
                    app.open_part(&path);
                    app.tab = Tab::Cam;
                }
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
    /// The part as the file has it, before the changes below.
    pub base: (Vec<Tri>, Vec<cam::Hole>, Vec<cam::Cone>),
    /// Turns, scales, mirrors and arrays made to it, in order.
    pub xforms: Vec<Xf>,
    /// Its top face, pockets, steps and outside walls, found from `raw`.
    pub areas: Vec<steps::Area>,
    /// Its rounded inside corners as the file has them, and after the changes.
    pub base_corners: Vec<cam::Hole>,
    pub corners: Vec<cam::Hole>,
    /// Only triangles (STL, OBJ, 3MF, glTF): its holes are found from them.
    pub mesh: bool,
}

/// A change made to the part, about its own centre.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Xf {
    /// Degrees about X, Y or Z (0, 1, 2), right-handed.
    Rotate { axis: usize, deg: f64 },
    Scale([f64; 3]),
    /// Across the plane square to X, Y or Z.
    Mirror(usize),
    /// Copies in a grid, `gap` apart.
    Array { nx: usize, ny: usize, gap: f64 },
}

/// The holes and countersinks a change keeps, and whether it lost some.
fn xf_features(x: Xf, c: [f64; 3], size: [f64; 3], holes: Vec<cam::Hole>, cones: Vec<cam::Cone>) -> (Vec<cam::Hole>, Vec<cam::Cone>, bool) {
    let lost = !holes.is_empty() || !cones.is_empty();
    let turned = |at: [f64; 2], deg: f64| {
        let (s, co) = deg.to_radians().sin_cos();
        let (x, y) = (at[0] - c[0], at[1] - c[1]);
        [c[0] + x * co - y * s, c[1] + x * s + y * co]
    };
    // upside down about the centre, mirrored across `k` too (or not, for None): tops become
    // bottoms, and countersinks would open downward, so they go
    let upside = |holes: Vec<cam::Hole>, k: Option<usize>| -> Vec<cam::Hole> {
        holes
            .into_iter()
            .map(|h| {
                let mut at = h.at;
                if let Some(k) = k {
                    at[k] = 2.0 * c[k] - at[k];
                }
                cam::Hole { at, d: h.d, top: 2.0 * c[2] - h.bottom, bottom: 2.0 * c[2] - h.top }
            })
            .collect()
    };
    match x {
        Xf::Rotate { axis: 2, deg } => (
            holes.into_iter().map(|h| cam::Hole { at: turned(h.at, deg), ..h }).collect(),
            cones.into_iter().map(|k| cam::Cone { at: turned(k.at, deg), ..k }).collect(),
            false,
        ),
        Xf::Rotate { axis, deg } => {
            let n = deg.rem_euclid(360.0);
            if n < 1e-6 || n > 360.0 - 1e-6 {
                (holes, cones, false)
            } else if (n - 180.0).abs() < 1e-6 {
                // half a turn about X flips Y and Z; about Y flips X and Z
                (upside(holes, Some(if axis == 0 { 1 } else { 0 })), Vec::new(), !cones.is_empty())
            } else {
                (Vec::new(), Vec::new(), lost)
            }
        }
        Xf::Mirror(2) => (upside(holes, None), Vec::new(), !cones.is_empty()),
        Xf::Mirror(k) => {
            let m = |mut at: [f64; 2]| {
                at[k] = 2.0 * c[k] - at[k];
                at
            };
            (holes.into_iter().map(|h| cam::Hole { at: m(h.at), ..h }).collect(), cones.into_iter().map(|q| cam::Cone { at: m(q.at), ..q }).collect(), false)
        }
        Xf::Scale(f) => {
            if (f[0] - f[1]).abs() > 1e-9 {
                return (Vec::new(), Vec::new(), lost);
            }
            let p = |at: [f64; 2]| [c[0] + (at[0] - c[0]) * f[0], c[1] + (at[1] - c[1]) * f[1]];
            let z = |v: f64| c[2] + (v - c[2]) * f[2];
            let h = holes.into_iter().map(|h| cam::Hole { at: p(h.at), d: h.d * f[0], top: z(h.top), bottom: z(h.bottom) }).collect();
            if (f[0] - f[2]).abs() > 1e-9 {
                return (h, Vec::new(), !cones.is_empty());
            }
            (h, cones.into_iter().map(|q| cam::Cone { at: p(q.at), apex: z(q.apex), bottom: z(q.bottom), top: z(q.top), ..q }).collect(), false)
        }
        Xf::Array { nx, ny, gap } => {
            let (mut h2, mut c2) = (Vec::new(), Vec::new());
            for j in 0..ny.max(1) {
                for i in 0..nx.max(1) {
                    let d = [i as f64 * (size[0] + gap), j as f64 * (size[1] + gap)];
                    h2.extend(holes.iter().map(|h| cam::Hole { at: [h.at[0] + d[0], h.at[1] + d[1]], ..h.clone() }));
                    c2.extend(cones.iter().map(|q| cam::Cone { at: [q.at[0] + d[0], q.at[1] + d[1]], ..q.clone() }));
                }
            }
            (h2, c2, false)
        }
    }
}

/// One change applied to triangles, about the centre `c` of a part of `size`.
fn xf_tris(x: Xf, c: [f64; 3], size: [f64; 3], tris: Vec<Tri>) -> Vec<Tri> {
    match x {
        Xf::Rotate { axis, deg } => {
            let (s, co) = deg.to_radians().sin_cos();
            let (a, b) = [(1, 2), (2, 0), (0, 1)][axis.min(2)];
            tris.into_iter()
                .map(|t| {
                    t.map(|p| {
                        let mut q = p;
                        let (u, v) = (p[a] - c[a], p[b] - c[b]);
                        q[a] = c[a] + u * co - v * s;
                        q[b] = c[b] + u * s + v * co;
                        q
                    })
                })
                .collect()
        }
        Xf::Scale(f) => {
            let flip = f[0] * f[1] * f[2] < 0.0;
            tris.into_iter()
                .map(|t| {
                    let t = t.map(|p| [c[0] + (p[0] - c[0]) * f[0], c[1] + (p[1] - c[1]) * f[1], c[2] + (p[2] - c[2]) * f[2]]);
                    if flip { [t[0], t[2], t[1]] } else { t }
                })
                .collect()
        }
        Xf::Mirror(k) => tris
            .into_iter()
            .map(|t| {
                let t = t.map(|mut p| {
                    p[k] = 2.0 * c[k] - p[k];
                    p
                });
                [t[0], t[2], t[1]] // keep the faces facing out
            })
            .collect(),
        Xf::Array { nx, ny, gap } => {
            let mut out = Vec::with_capacity(tris.len() * nx.max(1) * ny.max(1));
            for j in 0..ny.max(1) {
                for i in 0..nx.max(1) {
                    let d = [i as f64 * (size[0] + gap), j as f64 * (size[1] + gap)];
                    out.extend(tris.iter().map(|t| t.map(|p| [p[0] + d[0], p[1] + d[1], p[2]])));
                }
            }
            out
        }
    }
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
            held.push(b.name.clone());
            fixtures.push(b);
        }
    }
    let roles = format!("stock: body {}; part: {}; holding: {}", s + 1, parts.join(", "), if held.is_empty() { "none".into() } else { held.join(", ") });
    Some((part, FileSetup { stock, holder: Holder::from_bodies(String::new(), Default::default(), fixtures, stock.0), roles }))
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
            let raw = io::extrude(&dxf.loops, dxf.depth, dxf.pockets, 0.1);
            return Ok(Model { name, base: (raw.clone(), Vec::new(), Vec::new()), raw, dxf: Some(dxf), setup: None, holes: Vec::new(), cones: Vec::new(), xforms: Vec::new(), areas: Vec::new(), base_corners: Vec::new(), corners: Vec::new(), mesh: false });
        }
        let bodies = io::load_bodies(path).map_err(fail)?;
        let (part, setup) = match classify(bodies.clone()) {
            Some((part, setup)) => (part, Some(setup)),
            None => (bodies, None),
        };
        let raw: Vec<Tri> = part.iter().flat_map(|b| b.tris.iter().copied()).collect();
        let holes: Vec<cam::Hole> = part.iter().flat_map(|b| b.holes.iter().cloned()).collect();
        let cones: Vec<cam::Cone> = part.iter().flat_map(|b| b.cones.iter().cloned()).collect();
        let corners: Vec<cam::Hole> = part.iter().flat_map(|b| b.corners.iter().cloned()).collect();
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mesh = matches!(ext.as_str(), "stl" | "obj" | "3mf" | "gltf" | "glb");
        let mut m = Model { name, base: (raw.clone(), holes.clone(), cones.clone()), areas: Vec::new(), raw, dxf: None, setup, holes, cones, xforms: Vec::new(), base_corners: corners.clone(), corners, mesh };
        m.reapply();
        Ok(m)
    }

    /// Rebuilds the part from the file's with every change in `xforms`; whether some holes or
    /// countersinks could no longer be found (a turn that leaves them slanted, say).
    pub fn reapply(&mut self) -> bool {
        let (mut tris, mut holes, mut cones) = self.base.clone();
        let mut corners = self.base_corners.clone();
        let mut lost = false;
        for &x in &self.xforms {
            let (lo, hi) = bbox(&tris);
            let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
            let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            let (h, k, l) = xf_features(x, c, size, holes, cones);
            (holes, cones, lost) = (h, k, lost || l);
            corners = xf_features(x, c, size, corners, Vec::new()).0;
            tris = xf_tris(x, c, size, tris);
        }
        (self.raw, self.holes, self.cones, self.corners) = (tris, holes, cones, corners);
        if self.dxf.is_some() {
            self.areas = Vec::new();
        } else if self.mesh {
            let l = steps::look(&self.raw);
            (self.areas, self.holes, self.cones, self.corners) = (l.areas, l.holes, l.cones, l.corners);
        } else {
            self.areas = steps::areas(&self.raw);
        }
        lost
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
            keep_outside: stock.keep_outside,
            vise_gap: stock.vise_gap,
            tabs: Vec::new(),
            cut_out_at: None,
            force_through: stock.force_through,
            to_surface: false,
            progress: None,
            region: None,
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
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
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
    /// Keep the part centred in X/Y as the stock or the part changes size. Off once the part is
    /// placed anywhere else by hand (or by a setup file); off in jobs saved before this existed.
    #[serde(default)]
    pub centred: bool,
    /// Leave the material outside the part standing: cut only a slot round the part, a tool
    /// wide, instead of clearing the whole stock down to the part's floor. On in older jobs too.
    #[serde(default = "yes")]
    pub keep_outside: bool,
    /// How far the tool's edge keeps from the vise and jaws sideways: nothing is cut below
    /// their top closer than this. 3 mm in jobs saved before it existed too.
    #[serde(default = "vise_gap")]
    pub vise_gap: f64,
    /// Cut through the stock and hold the part with tabs even when the stock sits on the
    /// spoilboard (nothing holds it up off it): otherwise a cutout stops short of the bottom.
    #[serde(default)]
    pub force_through: bool,
}

fn yes() -> bool {
    true
}

fn vise_gap() -> f64 {
    3.0
}

impl Stock {
    /// Where the part's lowest X/Y corner goes to sit in the middle of the stock.
    pub fn centre_of(&self, part: [f64; 3]) -> [f64; 2] {
        [(self.size[0] - part[0]) / 2.0, (self.size[1] - part[1]) / 2.0]
    }

    /// Whether the part (of this size) sits in the middle of the stock in X and Y.
    pub fn is_centred(&self, part: [f64; 3]) -> bool {
        let c = self.centre_of(part);
        (self.part_at[0] - c[0]).abs() < 0.05 && (self.part_at[1] - c[1]).abs() < 0.05
    }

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

    /// How far along a ray it enters the stock block, if it does.
    fn entry(&self, (o, d): (Vec3, Vec3)) -> Option<f64> {
        let [sx, sy, sz] = self.size;
        let (mut near, mut far) = (0.0_f64, f64::INFINITY);
        for (oa, da, lo, hi) in [(o.x, d.x, 0.0, sx), (o.y, d.y, 0.0, sy), (o.z, d.z, -sz, 0.0)] {
            if da.abs() < 1e-12 {
                if oa < lo || oa > hi {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo - oa) / da, (hi - oa) / da);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far).then_some(near)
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
    /// Which parts of the vise are the fixed and moving jaws, in the file's body order.
    #[serde(default)]
    vise_roles: Vec<JawRole>,
    machine: String,
    material: String,
    ops: Vec<Op>,
    tabs: bool,
    tab_opts: cam::TabOpts,
    two_sided: bool,
    /// Changes made to the part after opening it.
    #[serde(default)]
    xforms: Vec<Xf>,
    /// Side setups, cut before the top: openings running sideways through the part.
    #[serde(default)]
    setups: Vec<setups::Stage>,
    #[serde(default)]
    pace: Pace,
    /// The pace's feed and step-down percentages when saved: toolpaths kept from then match them.
    #[serde(default)]
    pace_by: Option<[f64; 2]>,
}

/// A job being opened on a thread of its own.
pub(crate) struct Loading {
    rx: Receiver<Result<Loaded, String>>,
    name: String,
    /// Which step it is on, of [`LOAD_STEPS`], and what that is.
    step: std::sync::Arc<std::sync::Mutex<(u32, String)>>,
    recover: bool,
    path: std::path::PathBuf,
}

const LOAD_STEPS: u32 = 4;

/// A job as read from its file: the part opened (with the file it came from), the vise, and the
/// toolpaths kept from the last time it was calculated, if nothing has changed since.
pub(crate) struct Loaded {
    p: Project,
    model: Option<(Model, std::path::PathBuf)>,
    holder: Option<Holder>,
    kept: Option<Sliced>,
}

/// Reads what job `p` names, saying in `step` what it is doing. `kit`: the machine's tools, for
/// telling whether kept toolpaths still fit.
fn read_job(p: Project, kit: &Machine, step: &std::sync::Mutex<(u32, String)>) -> Result<Loaded, String> {
    let say = |n: u32, what: String| {
        if let Ok(mut s) = step.lock() {
            *s = (n, what);
        }
    };
    let model = match &p.model {
        Some(path) => {
            say(2, format!("Opening the part: {}", path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned())));
            let mut m = Model::open(path)?;
            if let (Some((depth, pockets)), Some(d)) = (p.dxf, &mut m.dxf) {
                (d.depth, d.pockets) = (depth, pockets);
                m.base.0 = io::extrude(&d.loops, depth, pockets, 0.1);
            }
            m.xforms = p.xforms.clone();
            m.reapply();
            Some((m, path.clone()))
        }
        None => None,
    };
    let holder = match &p.vise {
        Some((vise, seat)) => {
            say(3, format!("Opening the vise: {}", vise.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned())));
            let mut h = Holder { seat: *seat, ..Holder::open(vise, p.stock.size)? };
            if p.vise_roles.len() == h.roles.len() {
                h.roles = p.vise_roles.clone();
            }
            Some(h)
        }
        None => None,
    };
    say(4, "Looking for the toolpaths calculated last time".into());
    let kept = model.as_ref().and_then(|_| job_key(&p, kit)).and_then(|k| pathcache::load(&k));
    Ok(Loaded { p, model, holder, kept })
}

/// Everything toolpaths for job `p` are calculated from, as text: the job's settings, every
/// number of its cutting steps as the machine's tools settle them, the part and vise files as
/// they are on disk (size and time), and this build of the app (the planner changes with it).
/// None when the steps do not settle (then nothing is calculated either).
fn job_key(p: &Project, kit: &Machine) -> Option<String> {
    let ops: Vec<Op> = p.ops.iter().filter(|o| o.enabled).cloned().collect();
    let passes = tools::paced(tools::resolve(kit, &p.material, &ops).ok()?, p.pace_by);
    let sides: Vec<Option<Vec<Pass>>> = p.setups.iter().map(|st| tools::resolve(kit, &p.material, &st.ops.iter().filter(|o| o.enabled).cloned().collect::<Vec<_>>()).ok().map(|s| tools::paced(s, p.pace_by))).collect();
    let stamp = |path: &Path| {
        std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos())))
    };
    let exe = std::env::current_exe().ok().and_then(|e| stamp(&e));
    let job = serde_json::to_string(p).ok()?;
    Some(format!("{job}\n{passes:?}\n{sides:?}\n{:?}\n{:?}\n{exe:?}", p.model.as_deref().map(stamp), p.vise.as_ref().map(|v| stamp(&v.0))))
}

fn vises_file() -> std::path::PathBuf {
    tools::dir().with_file_name("vises.json")
}

/// What a part of a vise model does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum JawRole {
    /// Stays put: the base, the body, bolts and stops.
    #[default]
    Base,
    /// The jaw the stock is pushed against.
    Fixed,
    /// Slides in to clamp the stock: the moving jaw and whatever travels with it (its screw).
    Moving,
}

/// A vise or fixture model, and where the stock sits in it.
#[derive(Clone)]
pub struct Holder {
    pub name: String,
    /// The file it came from, for saving in a project.
    pub path: std::path::PathBuf,
    /// Every part, in the model's own frame, as the file draws them (moving jaws where drawn).
    pub tris: Vec<Tri>,
    /// Each part of the file: its name and its triangles in `tris`.
    pub bodies: Vec<(String, std::ops::Range<usize>)>,
    /// Each part's role, in `bodies` order.
    pub roles: Vec<JawRole>,
    /// The stock's front-left-bottom corner, in the model's frame.
    pub seat: [f64; 3],
}

impl Holder {
    /// One part per file body, all of them base until the user says which are jaws.
    pub fn from_bodies(name: String, path: std::path::PathBuf, bodies: Vec<io::Body>, seat: [f64; 3]) -> Holder {
        let (mut tris, mut parts) = (Vec::new(), Vec::new());
        for (i, b) in bodies.into_iter().enumerate() {
            let start = tris.len();
            tris.extend(b.tris);
            let name = if b.name.trim().is_empty() || b.name == "body" { format!("Part {}", i + 1) } else { b.name };
            parts.push((name, start..tris.len()));
        }
        let roles = vec![JawRole::Base; parts.len()];
        Holder { name, path, tris, bodies: parts, roles, seat }
    }

    /// Any model file as a vise: the holding bodies of a whole-setup file seated as it has
    /// them, else every body, the stock centred over it and set down.
    pub fn open(path: &Path, size: [f64; 3]) -> Result<Holder, String> {
        let name = path.file_stem().map_or("vise".into(), |s| s.to_string_lossy().into_owned());
        let bodies = io::load_bodies(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
        if let Some((_, s)) = classify(bodies.clone()) {
            return Ok(Holder { name, path: path.into(), ..s.holder });
        }
        let (lo, hi) = bbox(&bodies.iter().flat_map(|b| b.tris.iter().copied()).collect::<Vec<_>>());
        let mut h = Holder::from_bodies(name, path.into(), bodies, [(lo[0] + hi[0] - size[0]) / 2.0, (lo[1] + hi[1] - size[1]) / 2.0, hi[2]]);
        h.drop(size);
        Ok(h)
    }

    /// The part a triangle belongs to.
    pub fn body_of(&self, tri: usize) -> Option<usize> {
        self.bodies.iter().position(|(_, r)| r.contains(&tri))
    }

    fn role_of(&self, tri: usize) -> JawRole {
        self.body_of(tri).and_then(|b| self.roles.get(b).copied()).unwrap_or_default()
    }

    /// The corners of the parts with role `role`.
    fn points(&self, role: JawRole) -> impl Iterator<Item = [f64; 3]> + '_ {
        self.tris.iter().enumerate().filter(move |&(i, _)| self.role_of(i) == role).flat_map(|(_, t)| t.iter().copied())
    }

    /// The axis (0 X, 1 Y) the moving jaw slides along, and the side of the stock it is on
    /// (+1 or -1): from the fixed jaw towards the moving one, or from the stock without a fixed jaw.
    pub fn clamp_dir(&self, size: [f64; 3]) -> Option<(usize, f64)> {
        let centre = |role| {
            let (mut sum, mut n) = ([0.0; 3], 0.0);
            for p in self.points(role) {
                (sum[0], sum[1], n) = (sum[0] + p[0], sum[1] + p[1], n + 1.0);
            }
            (n > 0.0).then(|| [sum[0] / n, sum[1] / n])
        };
        let m = centre(JawRole::Moving)?;
        let from = centre(JawRole::Fixed).unwrap_or([self.seat[0] + size[0] / 2.0, self.seat[1] + size[1] / 2.0]);
        let d = [m[0] - from[0], m[1] - from[1]];
        let k = if d[0].abs() >= d[1].abs() { 0 } else { 1 };
        Some((k, if d[k] >= 0.0 { 1.0 } else { -1.0 }))
    }

    /// Where a role's face towards the stock is, along the clamping axis: of its corners above
    /// the stock's floor, the one nearest the stock.
    fn face(&self, role: JawRole, k: usize, nearest_low: bool) -> Option<f64> {
        let floor = self.seat[2] + 0.01;
        let it = self.points(role).filter(|p| p[2] > floor).map(|p| p[k]);
        if nearest_low { it.reduce(f64::min) } else { it.reduce(f64::max) }
    }

    /// How far the moving parts slide from where the file draws them to close on the stock. They
    /// stop at the fixed jaw's face, on whichever side of it they are: stock seated into or past
    /// the fixed jaw never pulls the moving jaw through it.
    pub fn clamp_shift(&self, size: [f64; 3]) -> [f64; 3] {
        let mut shift = [0.0; 3];
        if let Some((k, s)) = self.clamp_dir(size)
            && let Some(face) = self.face(JawRole::Moving, k, s > 0.0)
        {
            let mut to = if s > 0.0 { self.seat[k] + size[k] } else { self.seat[k] };
            if let Some(fixed) = self.face(JawRole::Fixed, k, s < 0.0) {
                to = if s > 0.0 { to.max(fixed) } else { to.min(fixed) };
            }
            shift[k] = to - face;
        }
        shift
    }

    /// Pushes the stock against the fixed jaw, along the clamping axis. False without both a
    /// fixed and a moving part.
    pub fn against_fixed(&mut self, size: [f64; 3]) -> bool {
        let Some((k, s)) = self.clamp_dir(size) else { return false };
        let Some(face) = self.face(JawRole::Fixed, k, s < 0.0) else { return false };
        self.seat[k] = if s > 0.0 { face } else { face - size[k] };
        true
    }

    /// The model with its moving parts closed on stock of `size`, in the model's frame.
    pub fn placed(&self, size: [f64; 3]) -> Vec<Tri> {
        let d = self.clamp_shift(size);
        self.tris.iter().enumerate().map(|(i, t)| if self.role_of(i) == JawRole::Moving { t.map(|p| [p[0] + d[0], p[1] + d[1], p[2] + d[2]]) } else { *t }).collect()
    }

    /// Each part with its role, closed on the stock, in the work frame: for drawing.
    pub fn work_parts(&self, size: [f64; 3]) -> Vec<(JawRole, Vec<Tri>)> {
        let all = self.work(size);
        self.bodies.iter().enumerate().map(|(b, (_, r))| (self.roles.get(b).copied().unwrap_or_default(), all[r.clone()].to_vec())).collect()
    }

    fn origin(&self, size: [f64; 3]) -> [f64; 3] {
        [self.seat[0], self.seat[1], self.seat[2] + size[2]]
    }

    /// In the work frame, for stock of `size`, the moving jaw closed on it.
    pub fn work(&self, size: [f64; 3]) -> Vec<Tri> {
        let o = self.origin(size);
        self.placed(size).iter().map(|t| t.map(|p| [p[0] - o[0], p[1] - o[1], p[2] - o[2]])).collect()
    }

    /// Sets the stock down on the highest part of the model under it: a step's ledge, or the
    /// floor between plain jaws. Not on the moving jaw: it closes on the stock's side.
    pub fn drop(&mut self, size: [f64; 3]) {
        let e = 0.01; // clear of the walls it sits against
        let r = [self.seat[0] + e, self.seat[1] + e, self.seat[0] + size[0] - e, self.seat[1] + size[1] - e];
        let top = self.tris.iter().enumerate().filter(|&(i, _)| self.role_of(i) != JawRole::Moving).filter_map(|(_, t)| top_in(t, r)).fold(f64::MIN, f64::max);
        if top > f64::MIN {
            self.seat[2] = top;
        }
    }

    /// Where a view ray (work frame) first meets the model: the point in the model's frame and
    /// that face's normal, turned towards the viewer, how far along the ray it is, and the part hit.
    pub fn pick(&self, size: [f64; 3], (o, d): (Vec3, Vec3)) -> Option<([f64; 3], [f64; 3], f64, usize)> {
        let w = self.origin(size);
        let (o, d) = ([o.x + w[0], o.y + w[1], o.z + w[2]], [d.x, d.y, d.z]);
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let mut best: Option<(f64, [f64; 3], usize)> = None;
        for (i, &[a, b, c]) in self.placed(size).iter().enumerate() {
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
                best = Some((t, [s * n[0] / l, s * n[1] / l, s * n[2] / l], i));
            }
        }
        best.map(|(t, n, i)| ([o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t], n, t, self.body_of(i).unwrap_or(0)))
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

#[derive(Clone)]
pub struct Sliced {
    /// Toolpaths for the preview, every setup's turned back into the stock's own frame.
    pub moves: Vec<cam::Move>,
    pub passes: Vec<Pass>,
    pub layers: u32,
    /// One program per tool (and side), and all in one with M6 tool changes.
    pub split: Vec<(String, String)>,
    pub m6: String,
    pub warnings: Vec<String>,
    /// The setups in order, the first starting at move and program 0: the stock is turned
    /// before each of the others.
    pub ups: Vec<Up>,
    /// Holding tabs, for the preview, trimmed to the stock.
    pub tabs: Vec<Tri>,
}

/// Where a setup starts in a job: the face up, its first move and its first program.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Up {
    pub face: cam::Face,
    pub moves: usize,
    pub program: usize,
}

impl Sliced {
    /// The setup move `i` is in.
    pub fn up_at(&self, i: usize) -> usize {
        self.ups.iter().rposition(|u| u.moves <= i).unwrap_or(0)
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub(crate) enum Tab {
    Home,
    Cam,
    Device,
    /// The app's own settings: look, saving, the 3D mouse.
    Settings,
}

/// The tool rail's tools: each opens its panel beside the rail.
#[derive(PartialEq, Clone, Copy, Debug)]
pub(crate) enum Rail {
    Objects,
    Move,
    Rotate,
    Scale,
    Mirror,
    Array,
}

/// Everything undo and redo step through.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Snap {
    stock: Stock,
    ops: Vec<Op>,
    xforms: Vec<Xf>,
    seat: Option<[f64; 3]>,
    #[serde(default)]
    roles: Vec<JawRole>,
    material: String,
    tabs: bool,
    tab_opts: cam::TabOpts,
    two_sided: bool,
    setups: Vec<setups::Stage>,
    dxf: Option<(f64, bool)>,
    #[serde(default)]
    pace: Pace,
    /// What the pace stands for in Settings, so changing a percentage there also marks paths out of date.
    #[serde(default)]
    pace_by: Option<[f64; 2]>,
}

/// App-wide choices, kept beside the machine files.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Settings {
    /// Before themes: dark mode on. Read once, to pick the theme for old settings files.
    #[serde(default, skip_serializing)]
    pub dark: bool,
    /// The theme's id, from theme::THEMES.
    #[serde(default)]
    pub theme: String,
    /// ffmpeg's path, for the camera; empty: found on the PATH.
    #[serde(default)]
    pub ffmpeg: String,
    /// Jobs opened or saved lately, newest first.
    #[serde(default)]
    pub recent: Vec<std::path::PathBuf>,
    /// Auto-save turned off (it is on unless turned off).
    #[serde(default)]
    pub autosave_off: bool,
    /// How the 3D mouse moves the view.
    #[serde(default)]
    pub space_mouse: space_mouse::Prefs,
    /// What Make paths does once it has chosen the cutting steps.
    #[serde(default)]
    pub after_make: AfterMake,
    /// Careful and Quick pace: feeds and step-downs as percentages of the library's, each
    /// empty until the user sets it.
    #[serde(default)]
    pub careful: [Option<f64>; 2],
    #[serde(default)]
    pub quick: [Option<f64>; 2],
}

/// How hard a job cuts: Normal is the library's own data; Careful and Quick scale it by the
/// percentages in Settings.
#[derive(Clone, Copy, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Pace {
    Careful,
    #[default]
    Normal,
    Quick,
}

impl Settings {
    /// Feed and step-down percentages for `pace`, none when it changes nothing.
    pub fn pace_by(&self, pace: Pace) -> Option<[f64; 2]> {
        let [f, d] = match pace {
            Pace::Normal => return None,
            Pace::Careful => self.careful,
            Pace::Quick => self.quick,
        };
        let by = [f.unwrap_or(100.0), d.unwrap_or(100.0)];
        (by != [100.0, 100.0]).then_some(by)
    }
}

/// Where Make paths goes once it has chosen the cutting steps.
#[derive(Clone, Copy, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum AfterMake {
    /// Stop at Setup, to check the stock, the holding and the zero first.
    Setup,
    /// Ask each time.
    #[default]
    Ask,
    /// Calculate the toolpaths and show them.
    Paths,
}

/// The four steps of a job in the CAM workspace, shown across the top of the view.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Step {
    Import,
    Setup,
    Paths,
    Export,
}

fn settings_file() -> std::path::PathBuf {
    tools::dir().with_file_name("settings.json")
}

/// Where a job that has no file of its own yet is auto-saved, to be recovered from.
pub(crate) fn recovery_file() -> std::path::PathBuf {
    tools::dir().with_file_name("recovery.scjob")
}

/// Another tab's auto-save file, for a job without a file of its own.
pub(crate) fn recovery_file_n(n: usize) -> std::path::PathBuf {
    tools::dir().with_file_name(format!("recovery-{n}.scjob"))
}

/// Every auto-saved job some session left without a file of its own.
pub(crate) fn recovery_files() -> Vec<std::path::PathBuf> {
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(tools::dir().parent().unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("recovery") && n.ends_with(".scjob")))
        .collect();
    found.sort();
    found
}

/// Stock for a job before a part sets it.
pub(crate) fn default_stock() -> Stock {
    Stock { size: [100.0, 100.0, 20.0], part_at: [5.0, 5.0, 0.0], jaws: Vec::new(), grip: 5.0, jaw_thickness: 15.0, jaw_overhang: 20.0, safe_z: 5.0, res: 0.2, centred: true, keep_outside: true, vise_gap: 3.0, force_through: false }
}

/// Writes through a temporary file, so a crash mid-write never leaves a half-written job.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("scjob.part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

pub(crate) struct App {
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
    /// The job file this was opened from or saved to.
    project_path: Option<std::path::PathBuf>,
    /// Where the job auto-saves while it has no file of its own: each tab its own.
    recovery: std::path::PathBuf,
    /// The vise or fixture, and the vise files used before.
    holder: Option<Holder>,
    vises: Vec<std::path::PathBuf>,
    placing_jaws: bool,
    /// The vise part lit up in the view (hovered in the parts list).
    vise_hl: Option<usize>,
    /// While set, a click on a vise part gives it this role instead of seating the stock.
    assigning: Option<JawRole>,
    sliced: Option<Sliced>,
    /// The job changed since it was calculated.
    stale: bool,
    slicing: Option<Receiver<Result<Sliced, String>>>,
    /// What the toolpaths being calculated were calculated from, to keep them by.
    slicing_key: Option<String>,
    progress: cam::Tracker,
    /// A job being opened.
    loading: Option<Loading>,
    /// New toolpaths not played yet: the play button says to press it.
    play_hint: bool,
    show_layers: u32,
    /// Playback: how many moves are drawn, whether they are running, and how fast (mm/s).
    shown: usize,
    playing: bool,
    play_rate: f64,
    /// Playback across setups: the stock on screen turns from `turn_from` to setup `turn_to`'s
    /// face up, `turned` of the way there (0 to 1). Playback stops at each setup's start to say
    /// so, once: `turn_asked` is the last setup it stopped at, `turn_note` whether that
    /// reminder is open.
    turned: f32,
    turn_from: setups::Mat,
    turn_to: usize,
    turn_asked: usize,
    turn_note: bool,
    /// The part looked at along each axis, for which way up to machine it, and what it was
    /// worked out for: triangles, changes made, size in µm.
    views: Option<((usize, usize, [i64; 3]), Option<cam::Views>)>,
    /// Advice the user put away, for this shape of part.
    advice_hidden: Option<(usize, usize, [i64; 3])>,
    view: view::View,
    /// The 3D mouse, started with the first frame (it needs the window's context).
    space_mouse: Option<space_mouse::SpaceMouse>,
    dirty: bool,
    fit: bool,
    /// When the scene was last rebuilt, to keep playback from rebuilding it every frame.
    built_at: f64,
    link: Option<Link>,
    /// The next per-tool program to stream: past the first, a tool change comes before it.
    next_program: usize,
    jog_step: f64,
    console: String,
    new_machine: String,
    error: Option<String>,
    note: Option<String>,
    tabs: bool,
    tab_opts: cam::TabOpts,
    /// The tools every machine shares.
    library: Machine,
    saved_lib: Vec<u8>,
    two_sided: bool,
    /// Side setups, cut in this order before the top (and bottom).
    setups: Vec<setups::Stage>,
    auto_notes: Vec<String>,
    /// What happened: errors, warnings, notes. Shown docked at the bottom or in its own window.
    log: Vec<(f64, Level, String)>,
    /// Watching gSender, on the Device page in gSender mode.
    gwatch: Option<sender::GWatch>,
    /// Watching ncSender, on the Machine page in ncSender mode.
    ncwatch: Option<ncsender::NcWatch>,
    log_mode: LogMode,
    started: std::time::Instant,
    /// The job as last written (saved or auto-saved), so auto-save writes only when it changed.
    autosaved: Option<Vec<u8>>,
    /// When auto-save last looked, and when it last wrote.
    autosave_check: f64,
    pub(crate) autosaved_at: Option<std::time::Instant>,
    /// An auto-save that failed, said once until one works again.
    autosave_failed: bool,
    // The workspace
    styled: bool,
    settings: Settings,
    rail: Option<Rail>,
    /// The operation open in the editor, and the path-type picker.
    editing: Option<usize>,
    picker: bool,
    new_project: bool,
    previewing: bool,
    /// The step of the job open across the top of the view.
    step: Step,
    /// The toolpaths as runs, one pass in one setup each, with their times.
    runs: Vec<cam::Run>,
    /// The run picked in the Paths list.
    path_pick: Option<usize>,
    /// Why the last Make paths, or the last calculating, failed.
    path_error: Option<String>,
    /// The feature picked on the Import card, painted on the part.
    feature_pick: Option<usize>,
    /// The inside corner radius the user chose to leave rounder than the tool cuts.
    corner_ok: Option<f64>,
    pace: Pace,
    /// The Setup step's row open in its card.
    setup_row: usize,
    /// Make paths has chosen the steps and asks whether to stop at Setup.
    ask_next: bool,
    /// The command bar under the view.
    cmd: commands::CommandBar,
    /// What each recent job holds, read from its file once: shown under its name.
    recent_about: std::collections::HashMap<std::path::PathBuf, String>,
    materials: Vec<library::Family>,
    lib: library::LibState,
    sim: Option<sim::Sim>,
    display: sim::Display,
    export: sim::ExportState,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last: Option<Snap>,
    /// A move handle being dragged: its axis and where the part was when the drag began.
    drag: Option<(usize, [f64; 3])>,
    xf_in: workspace::XfInput,
    dev: device::DevState,
    /// The job tabs: each behind holds its job, the one in front (`front`) None, its job being
    /// in the fields above.
    jobs: Vec<Option<jobs::Job>>,
    front: usize,
    /// A tab to close once the user says so: its job is connected to a machine.
    closing: Option<usize>,
    /// Quitting asked while jobs are connected: the question is open; the answer was to quit.
    quitting: bool,
    quit_ok: bool,
    /// Every job at once, in place of the job in front's page.
    overview: bool,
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
        let had_machines = !machines.is_empty();
        if machines.is_empty() {
            machines.push(Machine::new("My CNC"));
        }
        let file = std::fs::read(settings_file()).ok();
        // a new install: no settings and no machines of its own yet
        let new = file.is_none() && !had_machines;
        let mut settings: Settings = file.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if settings.theme.is_empty() {
            settings.theme = if new { "petrol" } else if settings.dark { "dark" } else { "light" }.into();
        }
        // a theme saved under the id it had before it was renamed
        settings.theme = theme::find(&settings.theme).0.into();
        if new {
            // kept, so the next start is not taken for an existing install's
            let _ = std::fs::create_dir_all(tools::dir()).and_then(|_| std::fs::write(settings_file(), serde_json::to_vec_pretty(&settings).unwrap_or_default()));
        }
        let view = view::View::default();
        App {
            tab: Tab::Home,
            machines,
            current: 0,
            seen: tools::stamp(),
            saved: Vec::new(),
            material: String::new(),
            ops: Vec::new(),
            stock: default_stock(),
            model: None,
            holder: None,
            model_path: None,
            project_path: None,
            recovery: recovery_file(),
            vises: std::fs::read(vises_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(),
            placing_jaws: false,
            vise_hl: None,
            assigning: None,
            sliced: None,
            stale: false,
            slicing: None,
            slicing_key: None,
            progress: cam::Tracker::default(),
            loading: None,
            play_hint: false,
            show_layers: 0,
            shown: usize::MAX,
            playing: false,
            play_rate: 100.0,
            turned: 1.0,
            turn_from: setups::IDENTITY,
            turn_to: 0,
            turn_asked: 0,
            turn_note: false,
            views: None,
            advice_hidden: None,
            view,
            space_mouse: None,
            dirty: true,
            fit: true,
            built_at: 0.0,
            link: None,
            next_program: 0,
            jog_step: 1.0,
            console: String::new(),
            new_machine: String::new(),
            error: None,
            note: None,
            tabs: false,
            tab_opts: cam::TabOpts::default(),
            library: tools::library(),
            saved_lib: Vec::new(),
            two_sided: false,
            setups: Vec::new(),
            auto_notes: Vec::new(),
            log: Vec::new(),
            gwatch: None,
            ncwatch: None,
            log_mode: LogMode::Hidden,
            started: std::time::Instant::now(),
            autosaved: None,
            autosave_check: 0.0,
            autosaved_at: None,
            autosave_failed: false,
            styled: false,
            settings,
            rail: None,
            editing: None,
            picker: false,
            new_project: false,
            previewing: false,
            step: Step::Import,
            runs: Vec::new(),
            path_pick: None,
            path_error: None,
            feature_pick: None,
            corner_ok: None,
            pace: Pace::Normal,
            setup_row: 0,
            ask_next: false,
            cmd: commands::CommandBar::default(),
            recent_about: Default::default(),
            materials: library::load(),
            lib: library::LibState::default(),
            sim: None,
            display: sim::Display::default(),
            export: sim::ExportState::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            drag: None,
            xf_in: workspace::XfInput::default(),
            dev: device::DevState::default(),
            jobs: vec![None],
            front: 0,
            closing: None,
            quitting: false,
            quit_ok: false,
            overview: false,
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
        if !self.styled {
            theme::apply(ui.ctx(), &self.settings.theme);
            self.styled = true;
        }
        self.drive_space_mouse(ui.ctx());
        self.sync_machines();
        self.poll_slicing(ui.ctx(), true);
        self.poll_loading(ui.ctx(), true);
        self.tabs_behind(ui.ctx());
        if self.playing
            && let Some(s) = &self.sliced
        {
            // whole moves only, so a long rapid lands in one frame
            let mut budget = self.play_rate * ui.input(|i| i.stable_dt) as f64;
            while budget > 0.0 && self.shown < s.moves.len() {
                // a setup done: stop to turn the stock, once each time playback passes here
                let k = s.up_at(self.shown);
                if k > self.turn_asked && s.ups[k].moves == self.shown {
                    (self.turn_asked, self.turn_note, self.playing) = (k, true, false);
                    break;
                }
                let (a, b) = (s.moves[self.shown.max(1) - 1].p, s.moves[self.shown].p);
                budget -= ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                self.shown += 1;
            }
            self.playing &= self.shown < s.moves.len();
            self.dirty = true;
            ui.ctx().request_repaint();
        }
        // the stock turns on screen as playback goes from one setup to the next, and back
        if let Some(s) = &self.sliced {
            let to = if self.previewing { s.up_at(self.shown) } else { 0 };
            self.turn_asked = self.turn_asked.min(to);
            if to != self.turn_to {
                self.turn_from = self.shown_turn();
                (self.turn_to, self.turned) = (to, 0.0);
            }
            if self.turned < 1.0 {
                self.turned = (self.turned + ui.input(|i| i.stable_dt) / 1.4).min(1.0);
                self.dirty = true;
                ui.ctx().request_repaint();
            }
        }
        if self.link.is_some() || self.gwatch.is_some() || self.ncwatch.is_some() || self.dev.stream.is_some() || self.dev.busy.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        }
        self.poll_alerts();
        self.drain_messages();
        let bar_frame = egui::Frame::new().fill(theme::panel()).inner_margin(egui::Margin::symmetric(8, 4)).stroke(egui::Stroke::new(1.0, theme::line()));
        Panel::top("bar").frame(bar_frame).show(ui, |ui| self.top_bar(ui));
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
        let ctx = ui.ctx().clone();
        self.materials_window(&ctx);
        self.tools_window(&ctx);
        self.gcode_windows(&ctx);
        self.export_window(&ctx);
        self.turn_over_window(&ctx);
        self.close_window(&ctx);
        self.quit_guard(&ctx);
        self.new_project_window(&ctx);
        self.picker_window(&ctx);
        match self.tab {
            _ if self.overview => {
                CentralPanel::default().show(ui, |ui| self.overview_page(ui));
            }
            Tab::Home => self.home(ui),
            Tab::Cam => {
                self.follow_step();
                self.ask_next_window(&ctx);
                CentralPanel::no_frame().show(ui, |ui| self.viewport(ui));
            }
            Tab::Device => self.device_page(ui),
            Tab::Settings => self.settings_page(ui),
        }
        self.track_undo(&ctx);
        self.autosave(&ctx);
        self.save_machine();
    }
}

impl App {
    /// The toolpaths being calculated: done, or a window saying how far (`front`: the job in
    /// front; a tab behind just finishes).
    fn poll_slicing(&mut self, ctx: &egui::Context, front: bool) {
        let Some(rx) = &self.slicing else { return };
        match rx.try_recv() {
            Ok(Ok(s)) => {
                let (cut, _, min) = cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
                self.say(Level::Info, format!("toolpaths generated: {} tool runs, cutting {:.1} m, about {:.0} min", s.split.len(), cut / 1000.0, min.ceil()));
                for w in s.warnings.clone() {
                    self.say(Level::Warning, w);
                }
                // kept for the next time the job is opened, unless it changes first
                if let Some(key) = self.slicing_key.take() {
                    let s = s.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = pathcache::save(&key, &s) {
                            eprintln!("could not keep the toolpaths: {e}");
                        }
                    });
                }
                self.show_toolpaths(s);
            }
            Ok(Err(e)) => (self.error, self.path_error, self.slicing) = (Some(e.clone()), Some(e), None),
            Err(std::sync::mpsc::TryRecvError::Empty) if front => {
                let (done, what) = self.progress.lock().map(|p| (p.done, p.what.clone())).unwrap_or_default();
                egui::Modal::new(egui::Id::unique("slicing")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.heading("Calculating toolpaths");
                    ui.add(egui::ProgressBar::new(done).show_percentage());
                    ui.label(what);
                    if ui.button("Stop").clicked() {
                        if let Ok(mut p) = self.progress.lock() {
                            p.stop = true; // the calculating thread ends at its next step
                        }
                        self.slicing = None;
                        self.note = Some("calculating stopped".into());
                    }
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(_) => (self.error, self.path_error, self.slicing) = (Some("calculating failed".into()), Some("calculating failed".into()), None),
        }
    }

    /// A job's errors, alarms, holds and stops from its machine, with the line they hit.
    fn poll_alerts(&mut self) {
        let mut alerts = Vec::new();
        if let Some(l) = &self.link
            && let Ok(mut m) = l.machine.lock()
        {
            alerts.append(&mut m.alerts);
        }
        if let Some(w) = &self.gwatch
            && let Ok(mut g) = w.state.lock()
        {
            alerts.append(&mut g.alerts);
        }
        if let Some(w) = &self.ncwatch
            && let Ok(mut g) = w.state.lock()
        {
            alerts.append(&mut g.alerts);
        }
        for a in alerts {
            self.say(Level::Warning, a);
        }
    }

    /// Errors and notes set anywhere land in the log.
    fn drain_messages(&mut self) {
        if let Some(e) = self.error.take() {
            self.say(Level::Error, e);
        }
        if let Some(n) = self.note.take() {
            self.say(Level::Info, n);
        }
    }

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
        let names: Vec<String> = self.machines.iter().map(|m| m.name.clone()).collect();
        let mut all = tools::load_all();
        if all.is_empty() {
            all.push(Machine::new("My CNC"));
        }
        self.current = all.iter().position(|m| m.name == name).unwrap_or(0);
        self.machines = all;
        self.reindex_jobs(&names);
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
                    if ui.button("Detach").on_hover_text("Open the log in its own window").clicked() {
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
                    Level::Warning => theme::warn(),
                    Level::Error => theme::err(),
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

    /// Write the current machine (and the tool library) now, changed or not: the Device tab's
    /// Save, which needs no connection.
    fn save_machine_now(&mut self) {
        let name = self.machine().name.clone();
        match tools::save(self.machine()) {
            Ok(()) => {
                (self.saved, self.seen) = (serde_json::to_vec(self.machine()).unwrap_or_default(), tools::stamp());
                self.note = Some(format!("saved {name} to {}", tools::file_of(&name).display()));
            }
            Err(e) => self.error = Some(format!("Could not save {name}: {e}")),
        }
        self.saved_lib.clear(); // the library too, next frame
    }

    fn save_settings(&mut self) {
        let r = std::fs::create_dir_all(tools::dir()).and_then(|_| std::fs::write(settings_file(), serde_json::to_vec_pretty(&self.settings).unwrap_or_default()));
        if let Err(e) = r {
            self.error = Some(format!("Could not save settings: {e}"));
        }
    }

    fn remember(&mut self, path: &Path) {
        self.settings.recent.retain(|p| p != path);
        self.settings.recent.insert(0, path.into());
        self.settings.recent.truncate(12);
        self.save_settings();
    }

    fn toggle_jaw(&mut self, side: Side) {
        if let Some(i) = self.stock.jaws.iter().position(|s| *s == side) {
            self.stock.jaws.remove(i);
        } else {
            self.stock.jaws.push(side);
        }
        self.dirty = true;
    }

    fn snap(&self) -> Snap {
        Snap {
            stock: self.stock.clone(),
            ops: self.ops.clone(),
            xforms: self.model.as_ref().map_or(Vec::new(), |m| m.xforms.clone()),
            seat: self.holder.as_ref().map(|h| h.seat),
            roles: self.holder.as_ref().map_or(Vec::new(), |h| h.roles.clone()),
            material: self.material.clone(),
            tabs: self.tabs,
            tab_opts: self.tab_opts,
            two_sided: self.two_sided,
            setups: self.setups.clone(),
            dxf: self.model.as_ref().and_then(|m| m.dxf.as_ref()).map(|d| (d.depth, d.pockets)),
            pace: self.pace,
            pace_by: self.settings.pace_by(self.pace),
        }
    }

    fn restore(&mut self, s: Snap) {
        self.stock = s.stock;
        self.ops = s.ops;
        if let Some(m) = &mut self.model {
            if let (Some(d), Some((depth, pockets))) = (&mut m.dxf, s.dxf) {
                (d.depth, d.pockets) = (depth, pockets);
                m.base.0 = io::extrude(&d.loops, depth, pockets, 0.1);
            }
            m.xforms = s.xforms;
            m.reapply();
        }
        if let (Some(h), Some(seat)) = (&mut self.holder, s.seat) {
            if s.roles.len() == h.roles.len() {
                h.roles = s.roles;
            }
            h.seat = seat;
        }
        (self.material, self.tabs, self.tab_opts, self.two_sided, self.setups, self.pace) = (s.material, s.tabs, s.tab_opts, s.two_sided, s.setups, s.pace);
        self.editing = self.editing.filter(|&i| i < self.ops.len());
        self.dirty = true;
    }

    /// Notes each settled change as an undo step: when nothing is being dragged or typed into.
    fn track_undo(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_down()) || ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let now = self.snap();
        match &self.last {
            Some(l) if *l == now => {}
            Some(l) => {
                self.undo.push(l.clone());
                if self.undo.len() > 200 {
                    self.undo.remove(0);
                }
                self.redo.clear();
                if self.sliced.is_some() {
                    self.stale = true;
                }
                self.last = Some(now);
            }
            None => self.last = Some(now),
        }
    }

    fn undo_step(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snap());
            self.last = Some(s.clone());
            self.restore(s);
            self.stale = self.sliced.is_some();
        }
    }

    fn redo_step(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snap());
            self.last = Some(s.clone());
            self.restore(s);
            self.stale = self.sliced.is_some();
        }
    }

    fn project(&self) -> Project {
        Project {
            model: self.model_path.clone(),
            dxf: self.model.as_ref().and_then(|m| m.dxf.as_ref()).map(|d| (d.depth, d.pockets)),
            stock: self.stock.clone(),
            vise: self.holder.as_ref().map(|h| (h.path.clone(), h.seat)),
            vise_roles: self.holder.as_ref().map_or(Vec::new(), |h| h.roles.clone()),
            machine: self.machine().name.clone(),
            material: self.material.clone(),
            ops: self.ops.clone(),
            tabs: self.tabs,
            tab_opts: self.tab_opts,
            two_sided: self.two_sided,
            xforms: self.model.as_ref().map_or(Vec::new(), |m| m.xforms.clone()),
            setups: self.setups.clone(),
            pace: self.pace,
            pace_by: self.settings.pace_by(self.pace),
        }
    }

    fn save_project(&mut self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(&self.project()).map_err(|e| e.to_string())?;
        write_whole(path, &json).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
        self.project_path = Some(path.into());
        self.remember(path);
        // it has a file of its own now: nothing left to recover
        if self.autosaved.is_some() || self.recovery.exists() {
            let _ = std::fs::remove_file(&self.recovery);
        }
        self.autosaved = Some(json);
        Ok(())
    }

    /// Writes the job a few seconds after it changes, once nothing is being dragged or typed:
    /// to its own file, or to the recovery file while it has none.
    fn autosave(&mut self, ctx: &egui::Context) {
        if self.settings.autosave_off || self.model.is_none() {
            return;
        }
        let now = self.started.elapsed().as_secs_f64();
        if now < self.autosave_check + 3.0 || ctx.input(|i| i.pointer.any_down()) || ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        self.autosave_check = now;
        let Ok(json) = serde_json::to_vec_pretty(&self.project()) else { return };
        if self.autosaved.as_ref() == Some(&json) {
            return;
        }
        let path = self.project_path.clone().unwrap_or_else(|| self.recovery.clone());
        match write_whole(&path, &json) {
            Ok(()) => {
                (self.autosaved, self.autosaved_at, self.autosave_failed) = (Some(json), Some(std::time::Instant::now()), false);
            }
            Err(e) if !self.autosave_failed => {
                self.autosave_failed = true;
                self.say(Level::Warning, format!("auto-save could not write {}: {e}", path.display()));
            }
            Err(_) => {}
        }
    }

    /// Opens an auto-saved job that never got a file of its own, in a tab of its own if the one
    /// in front has a job. It stays without a file (saving asks where), auto-saving where it was.
    pub(crate) fn recover(&mut self, path: &Path) {
        self.spare_tab();
        self.recovery = path.into();
        self.start_loading(path, true);
    }

    /// Save to the job's own file, or ask where.
    fn save_project_now(&mut self, ask: bool) {
        let path = match (&self.project_path, ask) {
            (Some(p), false) => Some(p.clone()),
            _ => {
                let name = self.model.as_ref().map_or("job".to_string(), |m| m.name.clone());
                rfd::FileDialog::new().add_filter("SlicerCam job", &["scjob"]).set_file_name(format!("{name}.scjob")).save_file()
            }
        };
        if let Some(path) = path {
            match self.save_project(&path) {
                Ok(()) => self.note = Some(format!("saved {}", path.display())),
                Err(e) => self.error = Some(e),
            }
        }
    }

    fn open_project_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new().add_filter("SlicerCam job", &["scjob"]).pick_file() {
            self.open_project(&path);
        }
    }

    fn open_project(&mut self, path: &Path) {
        self.spare_tab();
        self.start_loading(path, false);
    }

    /// Open a job: its file here, then the part, the vise and the toolpaths kept from last time
    /// on a thread of their own, with a window saying how far it has got (a big STEP file takes
    /// a while). `recover`: the auto-saved job that never got a file, which stays without one.
    fn start_loading(&mut self, path: &Path, recover: bool) {
        let p = match std::fs::read(path).map_err(|e| format!("Could not open {}: {e}", path.display())).and_then(|b| serde_json::from_slice::<Project>(&b).map_err(|e| format!("{} is not a SlicerCam job: {e}", path.display()))) {
            Ok(p) => p,
            Err(e) => return self.error = Some(e),
        };
        let machine = self.machines.iter().find(|m| m.name == p.machine).unwrap_or(self.machine()).clone();
        let kit = tools::with_library(&machine, &self.library);
        let step = std::sync::Arc::new(std::sync::Mutex::new((1u32, "Reading the job".to_string())));
        let (tx, rx) = std::sync::mpsc::channel();
        let st = step.clone();
        std::thread::spawn(move || {
            let _ = tx.send(read_job(p, &kit, &st));
        });
        let name = path.file_stem().map_or("the job".into(), |s| s.to_string_lossy().into_owned());
        self.loading = Some(Loading { rx, name: if recover { "the recovered job".into() } else { name }, step, recover, path: path.into() });
    }

    /// The loading window, and the job once it is read (`front`: the job in front; a tab behind
    /// just finishes).
    fn poll_loading(&mut self, ctx: &egui::Context, front: bool) {
        let Some(l) = &self.loading else { return };
        match l.rx.try_recv() {
            Ok(Ok(job)) => {
                let Some(l) = self.loading.take() else { return };
                self.finish_loading(l, job);
            }
            Ok(Err(e)) => (self.error, self.loading) = (Some(e), None),
            Err(std::sync::mpsc::TryRecvError::Empty) if !front => {}
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                let (n, what) = l.step.lock().map(|s| s.clone()).unwrap_or_default();
                let name = l.name.clone();
                let mut cancel = false;
                egui::Modal::new(egui::Id::unique("loading job")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.heading(format!("Opening {name}"));
                    ui.add(egui::ProgressBar::new(n as f32 / LOAD_STEPS as f32).text(format!("step {n} of {LOAD_STEPS}")).animate(true));
                    ui.label(what);
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
                if cancel {
                    // the thread finishes on its own; what it reads is dropped
                    (self.loading, self.note) = (None, Some("opening the job cancelled".into()));
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(_) => (self.error, self.loading) = (Some("opening the job failed".into()), None),
        }
    }

    /// Puts the job just read in place: the part, then every setting the job saved over what the
    /// part set, and its toolpaths if they were kept.
    fn finish_loading(&mut self, l: Loading, job: Loaded) {
        let Loaded { p, model, holder, kept } = job;
        if let Some((m, path)) = model {
            self.adopt_part(m, &path);
        }
        self.stock = p.stock;
        self.holder = holder;
        match self.machines.iter().position(|m| m.name == p.machine) {
            Some(i) => self.current = i,
            None => self.note = Some(format!("the job was set up for machine {}, which is not here: using {}", p.machine, self.machine().name)),
        }
        (self.material, self.ops, self.tabs, self.tab_opts, self.two_sided, self.setups, self.pace) = (p.material, p.ops, p.tabs, p.tab_opts, p.two_sided, p.setups, p.pace);
        (self.sliced, self.dirty, self.fit, self.previewing, self.editing, self.stale) = (None, true, true, false, None, false);
        self.step = if self.ops.is_empty() { Step::Import } else { Step::Setup };
        (self.undo, self.redo, self.last) = (Vec::new(), Vec::new(), None);
        self.tab = Tab::Cam;
        if l.recover {
            self.project_path = None;
            self.note = Some("recovered the job that was not saved: save it to keep it".into());
        } else {
            self.project_path = Some(l.path.clone());
            self.remember(&l.path);
        }
        // as opened: auto-save writes it back only once something changes
        self.autosaved = serde_json::to_vec_pretty(&self.project()).ok();
        if let Some(s) = kept {
            self.say(Level::Info, format!("toolpaths as calculated last time: {} tool runs (nothing in the job has changed since)", s.split.len()));
            self.show_toolpaths(s);
        }
    }

    /// New toolpaths into the preview, stopped at the start with the play button saying to
    /// press it.
    fn show_toolpaths(&mut self, s: Sliced) {
        let starts: Vec<usize> = s.ups.iter().map(|u| u.moves).collect();
        (self.runs, self.path_pick, self.path_error) = (cam::runs(&s.moves, &s.passes, self.machine().rapid_rate, &starts), None, None);
        (self.show_layers, self.sliced, self.slicing, self.dirty, self.next_program, self.stale) = (s.layers, Some(s), None, true, 0, false);
        (self.shown, self.playing, self.previewing, self.sim, self.editing, self.play_hint) = (0, false, true, None, None, true);
        self.step = Step::Paths;
    }

    /// What toolpaths for the job as it stands are calculated from: kept toolpaths are used again
    /// only when this is the same.
    fn job_key_now(&self) -> Option<String> {
        job_key(&self.project(), &self.kit())
    }

    /// A fresh job: everything about the part, the stock and the operations cleared.
    fn new_job(&mut self) {
        (self.model, self.model_path, self.project_path, self.holder, self.autosaved) = (None, None, None, None, None);
        (self.ops, self.sliced, self.previewing, self.editing, self.auto_notes, self.feature_pick, self.corner_ok) = (Vec::new(), None, false, None, Vec::new(), None, None);
        self.step = Step::Import;
        self.stock.jaws.clear();
        (self.undo, self.redo, self.last, self.dirty, self.fit) = (Vec::new(), Vec::new(), None, true, true);
    }

    fn open_model_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new().add_filter("Models", &["stl", "step", "stp", "iges", "igs", "obj", "3mf", "glb", "gltf", "dxf"]).pick_file() {
            self.open_part(&path);
            self.tab = Tab::Cam;
        }
    }

    fn open_part(&mut self, path: &Path) {
        match Model::open(path) {
            Ok(m) => self.adopt_part(m, path),
            Err(e) => self.error = Some(e),
        }
    }

    /// A part just opened becomes the job's: in stock round it, or the file's own.
    fn adopt_part(&mut self, m: Model, path: &Path) {
        let size = m.size();
        // a setup file places the part in its own stock; otherwise it goes in the middle
        // of stock 5 mm bigger a side, and stays centred until moved by hand
        let from_file = m.stock_from_file();
        self.stock.centred = from_file.is_none();
        (self.stock.size, self.stock.part_at) = from_file.unwrap_or(([size[0] + 10.0, size[1] + 10.0, size[2]], [5.0, 5.0, 0.0]));
        if let Some(s) = &m.setup {
            self.stock.jaws.clear(); // the file's own vise holds it
            self.holder = Some(Holder { name: format!("{} (from the file)", m.name), path: path.into(), ..s.holder.clone() });
        }
        self.model = Some(m);
        self.model_path = Some(path.into());
        // another part: its own scan
        self.setups.clear();
        (self.sliced, self.error, self.dirty, self.fit, self.previewing, self.feature_pick, self.corner_ok) = (None, None, true, true, false, None, None);
        self.step = Step::Import;
    }

    /// What the cutter must stay out of: the jaws and the vise.
    fn avoid(&self) -> Vec<Tri> {
        self.avoid_for(self.stock.size)
    }

    /// The jaws and the vise round the stock standing `size` (a side setup's: turned on end).
    fn avoid_for(&self, size: [f64; 3]) -> Vec<Tri> {
        let mut avoid = Stock { size, ..self.stock.clone() }.jaw_tris();
        if let Some(h) = &self.holder {
            avoid.extend(h.work(size));
        }
        avoid
    }

    /// The side setups with steps switched on, ready to plan, or what stops one.
    fn side_plans(&self, part: &[Tri], base: &cam::Setup) -> Result<Vec<setups::SidePlan>, String> {
        self.setups
            .iter()
            .filter(|st| st.ops.iter().any(|o| o.enabled))
            .map(|st| {
                let ops: Vec<Op> = st.ops.iter().filter(|o| o.enabled).cloned().collect();
                let passes = self.passes(&ops).map_err(|e| format!("{}: {e}", st.face.title()))?;
                let dims = setups::Frame::of(st.face, self.stock.size).dims;
                Ok(setups::prepare(st, part, base, self.avoid_for(dims), passes))
            })
            .collect()
    }

    /// Scans the part for openings running sideways through it and sets up a side setup for
    /// each way they run, with steps from the machine's tools; notes what can't be cut.
    fn scan_sides(&mut self) -> Vec<String> {
        let Some(m) = &self.model else { return Vec::new() };
        let part = m.placed(self.stock.part_at);
        let (stages, mut notes) = setups::propose(&part, self.stock.size, &self.kit(), &self.material, self.stock.res);
        for st in &stages {
            notes.insert(0, format!("{}: {}", st.face.title(), st.why));
        }
        self.setups = stages;
        self.dirty = true;
        notes
    }

    /// `ops` as passes with this machine's tools for the job's material, at the job's pace.
    fn passes(&self, ops: &[Op]) -> Result<Vec<Pass>, String> {
        tools::resolve(&self.kit(), &self.material, ops).map(|p| tools::paced(p, self.settings.pace_by(self.pace)))
    }

    /// The operations that are switched on.
    fn active_ops(&self) -> Vec<Op> {
        self.ops.iter().filter(|o| o.enabled).cloned().collect()
    }

    fn slice(&mut self) {
        let Some(m) = &self.model else { return };
        let ops = self.active_ops();
        if ops.is_empty() {
            return self.error = Some("No cutting steps are switched on: add one, or turn one on with its eye.".into());
        }
        let passes = match self.passes(&ops) {
            Ok(p) => p,
            Err(e) => return self.error = Some(e),
        };
        let (part, mut setup) = m.job(&self.stock);
        self.progress = cam::Tracker::default();
        setup.progress = Some(self.progress.clone());
        let avoid = self.avoid();
        let name = m.name.clone();
        // tabs hold the part where the last cut round it frees it: a cutout, or the slot left
        // round it with the material outside kept
        let tabs = (self.tabs && (self.stock.keep_outside || ops.iter().any(|o| o.kind == OpKind::Contour))).then_some(self.tab_opts);
        let two = self.two_sided;
        let sides = match self.side_plans(&part, &setup) {
            Ok(s) => s,
            Err(e) => return self.error = Some(e),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(slice_job(&part, &avoid, &setup, passes, &name, tabs, two, sides));
        });
        self.slicing = Some(rx);
        self.slicing_key = self.job_key_now();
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
                (self.ops, self.auto_notes, self.error, self.editing) = (ops, notes, None, None);
                let sides = self.scan_sides();
                self.auto_notes.extend(sides);
                // the contour cuts through the stock: something has to hold the part
                if self.ops.iter().any(|o| o.kind == OpKind::Contour) && !self.tabs {
                    (self.tabs, self.tab_opts.style) = (true, cam::TabStyle::Tabs);
                    self.auto_notes.push("tabs switched on: they hold the part once the contour cuts through".into());
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// How the stock is turned on screen now, in the preview.
    fn shown_turn(&self) -> setups::Mat {
        let to = self.sliced.as_ref().and_then(|s| s.ups.get(self.turn_to)).map_or(setups::IDENTITY, |u| setups::rot(u.face));
        let t = f64::from(self.turned.clamp(0.0, 1.0));
        setups::between(&self.turn_from, &to, t * t * (3.0 - 2.0 * t))
    }

    /// With the part to stay centred, put it back in the middle of the stock in X/Y: after the
    /// stock is resized, or the part turned, scaled or swapped. Runs whenever the scene changes.
    fn keep_centred(&mut self) {
        if let (true, Some(m)) = (self.stock.centred, &self.model) {
            let c = self.stock.centre_of(m.size());
            if (self.stock.part_at[0] - c[0]).abs() > 1e-9 || (self.stock.part_at[1] - c[1]).abs() > 1e-9 {
                (self.stock.part_at[0], self.stock.part_at[1]) = (c[0], c[1]);
                self.stale = self.sliced.is_some();
            }
        }
    }

    fn rebuild_scene(&mut self) {
        self.keep_centred();
        self.dirty = false;
        self.built_at = self.started.elapsed().as_secs_f64();
        let mut scene = Scene::default();
        let line = |points, color, width| SceneLine { points, color, alpha: 1.0, width, on_top: false, motion_slot: 0 };
        let [sx, sy, sz] = self.stock.size;
        let previewing = self.previewing && self.sliced.is_some();
        let d = self.display;
        // Turned over front to back for side B: half a turn about X through the stock's middle,
        // eased, so side B's moves (kept in side A's frame) land on top as they run.
        let r = if previewing { self.shown_turn() } else { setups::IDENTITY };
        let turned = r != setups::IDENTITY;
        let c = [sx / 2.0, sy / 2.0, -sz / 2.0];
        let turn = |p: [f64; 3]| {
            if !turned {
                return p;
            }
            let q = setups::apply(&r, [p[0] - c[0], p[1] - c[1], p[2] - c[2]]);
            [q[0] + c[0], q[1] + c[1], q[2] + c[2]]
        };
        let turn_tris = |tris: &[Tri]| -> Vec<Tri> { tris.iter().map(|t| [turn(t[0]), turn(t[1]), turn(t[2])]).collect() };
        let turning = previewing && self.turned < 1.0;
        let mut mat = library::colour(&self.materials, &self.material);
        let rgb = |c: egui::Color32| Rgb(c.r(), c.g(), c.b());
        // the theme's own part and vise colours; the material left takes the part's
        let (part_c, vise_c) = theme::scene_colours().map_or((Rgb(52, 150, 142), Rgb(90, 110, 140)), |(p, v)| (rgb(p), rgb(v)));
        if let Some((p, _)) = theme::scene_colours() {
            mat = [p.r(), p.g(), p.b()];
        }
        if let Some(m) = &self.model {
            if !previewing || d.part {
                let mut part = SceneMesh::solid(mesh(&turn_tris(&m.placed(self.stock.part_at))), part_c);
                // the feature picked on the Import card, painted over the part
                if let (false, Step::Import, Some(i)) = (previewing, self.step, self.feature_pick)
                    && let Some((f, _)) = steps::features(&m.holes, &m.cones, &m.areas).get(i)
                {
                    let (placed, setup) = m.job(&self.stock);
                    scene.meshes.push(SceneMesh::solid(mesh(&steps::feature_tris(&placed, &setup, f, &m.areas)), rgb(theme::accent())));
                }
                if previewing {
                    part.opacity = 0.35;
                }
                scene.meshes.push(part);
            }
        }
        if !previewing || d.fixtures {
            let jaws = self.stock.jaw_tris();
            if !jaws.is_empty() {
                scene.meshes.push(SceneMesh::solid(mesh(&jaws), vise_c));
            }
            if let Some(h) = &self.holder {
                // the base in the vise colour, the fixed jaw violet and moving parts amber, both in
                // every theme so they stand out from the base and the part; the part named in the list
                // under the pointer lit up
                let (mut base, mut lit) = (Vec::new(), Vec::new());
                for (b, (role, tris)) in h.work_parts(self.stock.size).into_iter().enumerate() {
                    if self.vise_hl == Some(b) {
                        lit.extend(tris);
                        continue;
                    }
                    match role {
                        JawRole::Base => base.extend(tris),
                        JawRole::Fixed => scene.meshes.push(SceneMesh::solid(mesh(&tris), Rgb(146, 112, 200))),
                        JawRole::Moving => scene.meshes.push(SceneMesh::solid(mesh(&tris), Rgb(196, 150, 72))),
                    }
                }
                if !base.is_empty() {
                    scene.meshes.push(SceneMesh::solid(mesh(&base), if theme::scene_colours().is_some() { vise_c } else { Rgb(120, 140, 110) }));
                }
                if !lit.is_empty() {
                    scene.meshes.push(SceneMesh::solid(mesh(&lit), Rgb(90, 220, 210)));
                }
            }
        }
        if let (true, Some(s)) = (previewing, &self.sliced)
            && !s.tabs.is_empty()
        {
            scene.meshes.push(SceneMesh::solid(mesh(&turn_tris(&s.tabs)), Rgb(220, 170, 60)));
        }
        if let (true, true, Some(sim)) = (previewing, d.stock, &self.sim) {
            let mut m = sim.mesh();
            if turned {
                for p in &mut m.positions {
                    let q = turn([p.x, p.y, p.z]);
                    *p = Vec3::new(q[0], q[1], q[2]);
                }
                for n in &mut m.normals {
                    let q = setups::apply(&r, [n.x, n.y, n.z]);
                    *n = Vec3::new(q[0], q[1], q[2]);
                }
            }
            scene.meshes.push(SceneMesh::solid(Arc::new(m), Rgb(mat[0], mat[1], mat[2])));
        } else {
            let c = if previewing { Rgb(150, 150, 160) } else { Rgb(mat[0].saturating_sub(30), mat[1].saturating_sub(30), mat[2].saturating_sub(30)) };
            for l in view::box_lines([0.0, 0.0, -sz], [sx, sy, 0.0]) {
                scene.lines.push(line(l, c, 1.5));
            }
        }
        // a floor under the stock and whatever holds it, reaching well past them
        let step = 10.0;
        let grid = if theme::scene_colours().is_some() { rgb(theme::line()) } else if theme::p().dark { Rgb(90, 90, 100) } else { Rgb(200, 202, 208) };
        let floor = self.avoid().iter().flatten().map(|p| p[2]).fold(-sz, f64::min);
        let reach = (sx.max(sy) * 2.0).max(100.0);
        let (x0, x1) = (((-reach) / step).floor() * step, ((sx + reach) / step).ceil() * step);
        let (y0, y1) = (((-reach) / step).floor() * step, ((sy + reach) / step).ceil() * step);
        for k in 0..=((x1 - x0) / step) as usize {
            let x = x0 + k as f64 * step;
            scene.grid.push(SceneLine { alpha: 0.5, ..line(vec![view::v([x, y0, floor]), view::v([x, y1, floor])], grid, 1.0) });
        }
        for k in 0..=((y1 - y0) / step) as usize {
            let y = y0 + k as f64 * step;
            scene.grid.push(SceneLine { alpha: 0.5, ..line(vec![view::v([x0, y, floor]), view::v([x1, y, floor])], grid, 1.0) });
        }
        // work zero: a small axis triad at the stock's front-left top corner
        let tri = sx.min(sy).clamp(10.0, 40.0) * 0.4;
        scene.lines.push(SceneLine { on_top: true, ..line(vec![view::v([0.0, 0.0, 0.0]), view::v([tri, 0.0, 0.0])], Rgb(220, 60, 60), 2.5) });
        scene.lines.push(SceneLine { on_top: true, ..line(vec![view::v([0.0, 0.0, 0.0]), view::v([0.0, tri, 0.0])], Rgb(40, 170, 70), 2.5) });
        scene.lines.push(SceneLine { on_top: true, ..line(vec![view::v([0.0, 0.0, 0.0]), view::v([0.0, 0.0, tri])], Rgb(40, 100, 230), 2.5) });
        if let (true, Some(s)) = (previewing, &self.sliced) {
            let at = s.moves.get(self.shown.max(1) - 1).filter(|_| self.shown < s.moves.len());
            if let (true, false, Some(m)) = (d.tool, turning, at) {
                let p = &s.passes[m.pass];
                let len = p.flute_len.unwrap_or(p.d * 4.0).max(10.0) + 15.0;
                scene.meshes.push(SceneMesh::solid(Arc::new(sim::tool_mesh(turn(m.p), p.d, len)), Rgb(214, 168, 64)));
            }
            if d.paths {
                // One polyline per run of rapids, or of cuts in one layer.
                let colour = |rapid: bool, layer| if rapid { (Rgb(220, 60, 60), 1.0) } else { (view::layer_color(layer, s.layers), 1.5) };
                let (mut run, mut kind): (Vec<Vec3>, Option<(bool, u32)>) = (Vec::new(), None);
                let mut run_len = 1; // moves drawn so far
                for w in s.moves.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if b.layer > self.show_layers || run_len >= self.shown {
                        break;
                    }
                    run_len += 1;
                    if kind != Some((b.rapid, b.layer)) {
                        if let Some((rapid, layer)) = kind {
                            let (c, wd) = colour(rapid, layer);
                            let pts = std::mem::take(&mut run);
                            if !rapid || d.rapids {
                                scene.lines.push(line(pts, c, wd));
                            }
                        }
                        run.push(view::v(turn(a.p)));
                        kind = Some((b.rapid, b.layer));
                    }
                    run.push(view::v(turn(b.p)));
                }
                if let Some((rapid, layer)) = kind
                    && (!rapid || d.rapids)
                {
                    let (c, wd) = colour(rapid, layer);
                    scene.lines.push(line(run, c, wd));
                }
            }
        }
        let bounds = Bounds { min: view::v([0.0, 0.0, -sz]), max: view::v([sx, sy, 0.0]) };
        self.view.set_scene(&scene, bounds, std::mem::take(&mut self.fit));
    }
}

/// Triangles as a flat-shaded mesh.
pub(crate) fn mesh(tris: &[Tri]) -> Arc<cad_mesh::Mesh> {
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
}

fn op_label(k: OpKind) -> &'static str {
    match k {
        OpKind::Face => "Face the top",
        OpKind::Rough => "Rough out",
        OpKind::Waterline => "Finish walls",
        OpKind::Finish => "Finish surfaces",
        OpKind::Drill => "Drill holes",
        OpKind::Bore => "Bore holes",
        OpKind::Chamfer => "Countersink",
        OpKind::Contour => "Cut out",
    }
}

/// Whether the fixture holds the stock up off the spoilboard: some of it reaches below the
/// stock's bottom (a vise, jaws), so a cut through the stock meets air, not the spoilboard.
pub fn off_spoilboard(avoid: &[Tri], sz: f64) -> bool {
    avoid.iter().flatten().any(|p| p[2] < -sz - 0.5)
}

/// What is left over the stock's bottom where nothing may cut through it, and a skin's default.
const SKIN: f64 = 0.3;

/// Plan and post a job: its side setups first, each in its own frame, then the top, then
/// (two-sided) the bottom, with holding tabs or not. The app's Slice and the MCP server's
/// `slice` both run this. Two-sided: the top is cut down to the part's middle, then the part is
/// turned over front to back and the bottom cut up to the same middle.
#[allow(clippy::too_many_arguments)]
fn slice_job(part: &[Tri], avoid: &[Tri], setup: &cam::Setup, passes: Vec<Pass>, name: &str, tabs: Option<cam::TabOpts>, two_sided: bool, sides: Vec<setups::SidePlan>) -> Result<Sliced, String> {
    let [_, _, sz] = setup.stock;
    let d_max = passes.iter().map(|p| p.d).fold(0.0, f64::max);
    let safe = setup.safe_z + cam::top(avoid).unwrap_or(0.0).max(0.0);
    let low = part.iter().flatten().map(|p| p[2]).fold(0.0, f64::min).max(-sz);
    let mid = (low + cam::top(part).unwrap_or(0.0)) / 2.0;
    let mut s = Sliced { moves: Vec::new(), passes: Vec::new(), layers: 0, split: Vec::new(), m6: String::new(), warnings: Vec::new(), ups: Vec::new(), tabs: Vec::new() };
    // Cutting through the stock is only safe when the fixture holds it up off the spoilboard
    // (some of it reaches below the stock), unless forced: then a 2D contour cuts the part free
    // at the stock's bottom, where the tabs hold it. Otherwise nothing goes all the way through.
    let raised = off_spoilboard(avoid, sz);
    let may_go_through = raised || setup.force_through;
    let contour = passes.iter().any(|p| p.op == OpKind::Contour);
    let mut floor = setup.floor;
    if !two_sided && !may_go_through && floor < -sz + SKIN {
        floor = -sz + SKIN;
        s.warnings.push(format!("the stock sits on the spoilboard: {SKIN} mm is left over its bottom, no tabs. Untick it or tick Cut through anyway under Stock to cut through"));
    } else if !two_sided && contour && !may_go_through {
        s.warnings.push("the stock sits on the spoilboard: Cut out stops at the part's bottom, so the part stays joined to the stock below it. Hold the stock up off the spoilboard, or tick Cut through anyway under Stock".into());
    }
    let cut_out_at = (contour && may_go_through && !two_sided).then_some(-sz);
    if !two_sided && !contour && floor > -sz + 0.01 {
        s.warnings.push("no Cut out step: nothing cuts the part out of the stock. Tick Leave the stock round the part and press Suggest steps, or add a Cut out step, to cut it out with tabs".into());
    }
    let faces = if two_sided { vec![cam::Face::Top, cam::Face::Bottom] } else { vec![cam::Face::Top] };
    let count = sides.len() + faces.len();
    let share = |k: usize| {
        if let Some(Ok(mut p)) = setup.progress.as_ref().map(|t| t.lock()) {
            (p.span, p.base) = (1.0 / count as f32, k as f32 / count as f32);
        }
    };
    // Each setup's toolpaths, turned back into the stock's frame, after those before it.
    let add = |s: &mut Sliced, face: cam::Face, plan: cam::Plan, passes: &[Pass], safe: f64| {
        let n = s.ups.len();
        let label = if count > 1 { format!("{} {}: ", n + 1, face.title()) } else { String::new() };
        s.warnings.extend(plan.warnings.iter().map(|w| format!("{label}{w}")));
        let frame = setups::Frame::of(face, setup.stock);
        let (pass_off, layer_off) = (s.passes.len(), if s.moves.is_empty() { 0 } else { s.layers + 1 });
        s.ups.push(Up { face, moves: s.moves.len(), program: s.split.len() });
        s.moves.extend(plan.moves.iter().map(|m| cam::Move { p: frame.back(m.p), pass: m.pass + pass_off, layer: m.layer + layer_off, ..*m }));
        s.layers = s.moves.iter().map(|m| m.layer).max().unwrap_or(0);
        s.passes.extend(passes.iter().cloned());
        if n > 0 {
            let before = s.m6.strip_suffix("M30\n").unwrap_or(&s.m6).to_string();
            s.m6 = before + format!("(Setup {}, {}: {} Zero X/Y on the stock's front-left corner as it now sits, and Z on its top.)\nM0\n", n + 1, face.title().to_lowercase(), face.how()).as_str();
        }
        s.split.extend(io::post(&plan.moves, passes, safe, name, io::Changes::Split).into_iter().map(|(t, g)| (format!("{label}{t}"), g)));
        s.m6 += &io::post(&plan.moves, passes, safe, name, io::Changes::M6).pop().map(|p| p.1).unwrap_or_default();
    };
    for (k, side) in sides.into_iter().enumerate() {
        share(k);
        let setup = cam::Setup { progress: setup.progress.clone(), ..side.setup };
        let plan = cam::plan(&side.part, &side.avoid, &setup, &side.passes)?;
        let safe = setup.safe_z + cam::top(&side.avoid).unwrap_or(0.0).max(0.0);
        add(&mut s, side.face, plan, &side.passes, safe);
    }
    let flip = setups::Frame::of(cam::Face::Bottom, setup.stock);
    for (k, &face) in faces.iter().enumerate() {
        // Each side's part and floor, in its own work frame; the bottom's holes turned over with
        // the part, its countersinks opening downward then.
        let (part, floor) = if face == cam::Face::Bottom { (flip.tris(part), -sz - mid) } else { (part.to_vec(), if two_sided { mid } else { floor }) };
        let holes = if face == cam::Face::Bottom { setup.holes.iter().map(|h| h.flipped(setup.stock)).collect() } else { setup.holes.clone() };
        let cones = if face == cam::Face::Bottom { Vec::new() } else { setup.cones.clone() };
        let mut setup = cam::Setup { floor, holes, cones, cut_out_at, to_surface: two_sided, ..setup.clone() };
        share(count - faces.len() + k);
        let avoid = avoid.to_vec();
        if let Some(opts) = tabs
            && k + 1 == faces.len()
        {
            // holding only where the last cut sets the part free
            let free_at = setup.cut_out_at.unwrap_or(floor);
            if two_sided || free_at <= -sz + 0.01 {
                match opts.style {
                    cam::TabStyle::Tabs => {
                        let t = cam::tabs(&part, &cam::Setup { floor: free_at, progress: None, ..setup.clone() }, d_max, &opts);
                        // the boxes reach out past the cutter's path, beyond the stock: shown trimmed to it
                        let shown: Vec<Tri> = if face == cam::Face::Bottom { t.iter().map(|q| q.map(|p| flip.back(p))).collect() } else { t.clone() };
                        let trim = |p: [f64; 3]| [p[0].clamp(0.0, setup.stock[0]), p[1].clamp(0.0, setup.stock[1]), p[2].clamp(-sz, 0.0)];
                        s.tabs = shown.iter().map(|t| [trim(t[0]), trim(t[1]), trim(t[2])]).collect();
                        setup.tabs = t;
                    }
                    cam::TabStyle::Skin => {
                        let skin = opts.height.unwrap_or(SKIN);
                        match &mut setup.cut_out_at {
                            Some(z) => *z += skin,
                            None => setup.floor += skin,
                        }
                        s.warnings.push(format!("a {skin:.2} mm skin is left over the stock bottom: cut or sand it off to free the part"));
                    }
                }
            } else if may_go_through {
                s.warnings.push("no tabs: the part does not go through the stock, so the stock below holds it".into());
            }
        }
        let plan = cam::plan(&part, &avoid, &setup, &passes)?;
        add(&mut s, face, plan, &passes, safe);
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

    /// The part's place in the middle of the stock, and whether it is there.
    #[test]
    fn centres_the_part_in_the_stock() {
        let mut s = Stock { size: [100.0, 60.0, 12.0], part_at: [0.0; 3], jaws: Vec::new(), grip: 5.0, jaw_thickness: 15.0, jaw_overhang: 20.0, safe_z: 5.0, res: 0.2, centred: true, keep_outside: false, vise_gap: 3.0, force_through: false };
        let part = [80.0, 50.0, 10.0];
        assert_eq!(s.centre_of(part), [10.0, 5.0]);
        assert!(!s.is_centred(part));
        s.part_at = [10.0, 5.0, 2.0];
        assert!(s.is_centred(part));
        s.size[0] = 120.0;
        assert!(!s.is_centred(part));
    }

    /// Jobs saved before these settings open as they were: not re-centred, stock cleared.
    #[test]
    fn old_jobs_keep_their_placement() {
        let old = r#"{"size":[98.0,121.0,12.0],"part_at":[3.0,7.0,0.0],"jaws":[],"grip":5.0,"jaw_thickness":15.0,"jaw_overhang":20.0,"safe_z":5.0,"res":0.2}"#;
        let s: Stock = serde_json::from_str(old).unwrap();
        assert!(!s.centred && s.keep_outside, "old jobs leave the stock round the part, as new ones do");
        assert_eq!(s.vise_gap, 3.0, "old jobs keep clear of the vise too");
    }

    /// Kept toolpaths are found again only for the job as it was: a changed cutting step, a
    /// changed tool, or a changed part file all give another key; steps that do not settle, none.
    #[test]
    fn toolpaths_are_kept_for_the_job_as_it_was() {
        use tools::{Cutting, Tool};
        let dir = std::env::temp_dir().join(format!("slicercam-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.stl");
        std::fs::write(&part, "solid a").unwrap();
        let row = Cutting { material: "oak".into(), op: Some(OpKind::Rough), feed: 1500.0, plunge: Some(300.0), rpm: 18000.0, step_down: Some(2.0), stepover: Some(2.5), ..Default::default() };
        let mut kit = Machine::new("router");
        kit.tools = vec![Tool { name: "6mm".into(), kind: cam::ToolKind::Flat, diameter: 6.0, center_cutting: Some(true), cutting: vec![row], ..Default::default() }];
        let job = || Project { model: Some(part.clone()), dxf: None, stock: serde_json::from_str(r#"{"size":[50.0,50.0,10.0],"part_at":[5.0,5.0,0.0],"jaws":[],"grip":5.0,"jaw_thickness":15.0,"jaw_overhang":20.0,"safe_z":5.0,"res":0.2}"#).unwrap(), vise: None, vise_roles: Vec::new(), machine: "router".into(), material: "oak".into(), ops: vec![Op::new(OpKind::Rough, "6mm")], tabs: false, tab_opts: cam::TabOpts::default(), two_sided: false, xforms: Vec::new(), setups: Vec::new(), pace: Pace::Normal, pace_by: None };
        let key = job_key(&job(), &kit).expect("no key");
        let quick = Project { pace: Pace::Quick, pace_by: Some([120.0, 100.0]), ..job() };
        assert_ne!(job_key(&quick, &kit).as_ref(), Some(&key), "another pace kept the key");
        assert_eq!(job_key(&job(), &kit).as_ref(), Some(&key), "the same job, another key");
        let mut deeper = job();
        deeper.ops[0].step_down = Some(1.0);
        assert_ne!(job_key(&deeper, &kit).as_ref(), Some(&key), "a changed step kept the key");
        let mut faster = kit.clone();
        faster.tools[0].cutting[0].feed = 2000.0;
        assert_ne!(job_key(&job(), &faster).as_ref(), Some(&key), "a changed tool kept the key");
        let mut no_tool = job();
        no_tool.ops[0].tool = "missing".into();
        assert!(job_key(&no_tool, &kit).is_none());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&part, "solid a, edited").unwrap();
        assert_ne!(job_key(&job(), &kit).as_ref(), Some(&key), "a changed part file kept the key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A whole write lands the bytes and leaves no temporary file behind.
    #[test]
    fn writes_a_job_whole() {
        let dir = std::env::temp_dir().join(format!("slicercam-test-{}", std::process::id()));
        let path = dir.join("job.scjob");
        write_whole(&path, b"one").unwrap();
        write_whole(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert!(!path.with_extension("scjob.part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A cutout goes through the stock, held by tabs, only where the fixture holds the stock up
    /// off the spoilboard, or when forced; sitting on the spoilboard, nothing cuts through it.
    #[test]
    fn cuts_through_only_off_the_spoilboard() {
        use cam::tests::pass;
        // a 20 mm block 4 mm thick in 8 mm stock, top flush, the rest of the stock under it
        let block = cam::box_tris([10.0, 10.0, -4.0], [30.0, 30.0, 0.0]);
        let setup = cam::Setup { stock: [40.0, 40.0, 8.0], floor: -4.0, safe_z: 5.0, res: 0.2, keep_outside: true, ..Default::default() };
        let passes = || vec![pass(OpKind::Rough, 6.0, 2.0, 0.0), pass(OpKind::Contour, 3.0, 1.0, 0.0)];
        let deepest = |s: &Sliced, op: OpKind| s.moves.iter().filter(|m| !m.rapid && s.passes[m.pass].op == op).map(|m| m.p[2]).fold(f64::MAX, f64::min);
        let tabs = Some(cam::TabOpts::default());
        // on the spoilboard: the contour stops at the part's bottom, no tabs, and a warning
        let s = slice_job(&block, &[], &setup, passes(), "t", tabs, false, Vec::new()).unwrap();
        assert!((deepest(&s, OpKind::Contour) + 4.0).abs() < 1e-6, "cut {}", deepest(&s, OpKind::Contour));
        assert!(s.tabs.is_empty() && s.warnings.iter().any(|w| w.contains("spoilboard")));
        // a part as thick as the stock still leaves a skin over the spoilboard
        let thick = cam::box_tris([10.0, 10.0, -8.0], [30.0, 30.0, 0.0]);
        let s = slice_job(&thick, &[], &cam::Setup { floor: -8.0, ..setup.clone() }, passes(), "t", tabs, false, Vec::new()).unwrap();
        assert!(s.moves.iter().all(|m| m.p[2] >= -8.0 + SKIN - 1e-6) && s.tabs.is_empty());
        // held up by jaws reaching below the stock: through to its bottom, with tabs; roughing
        // stays at the part's bottom
        let jaws = cam::box_tris([-15.0, -20.0, -18.0], [0.0, 60.0, -3.0]);
        let s = slice_job(&block, &jaws, &setup, passes(), "t", tabs, false, Vec::new()).unwrap();
        assert!((deepest(&s, OpKind::Contour) + 8.0).abs() < 1e-6, "cut {}", deepest(&s, OpKind::Contour));
        assert!(deepest(&s, OpKind::Rough) >= -4.0 - 1e-6);
        assert!(!s.tabs.is_empty() && cam::top(&s.tabs).unwrap() < -4.0);
        // forced, on the spoilboard: through as well
        let s = slice_job(&block, &[], &cam::Setup { force_through: true, ..setup.clone() }, passes(), "t", tabs, false, Vec::new()).unwrap();
        assert!((deepest(&s, OpKind::Contour) + 8.0).abs() < 1e-6 && !s.tabs.is_empty());
    }

    /// A block with a square hole along X: a left-side setup roughs the hole out first, its
    /// moves turned back into the stock's frame and staying in the hole, then the top.
    #[test]
    fn a_side_setup_cuts_its_opening_first() {
        use cam::tests::pass;
        let mut part = cam::box_tris([10.0, 10.0, -20.0], [30.0, 30.0, -13.0]);
        part.extend(cam::box_tris([10.0, 10.0, -7.0], [30.0, 30.0, 0.0]));
        part.extend(cam::box_tris([10.0, 10.0, -13.0], [30.0, 17.0, -7.0]));
        part.extend(cam::box_tris([10.0, 23.0, -13.0], [30.0, 30.0, -7.0]));
        let setup = cam::Setup { stock: [40.0, 40.0, 20.0], floor: -20.0, safe_z: 5.0, res: 0.2, keep_outside: true, ..Default::default() };
        let stage = setups::Stage { face: cam::Face::Left, ops: Vec::new(), why: String::new(), depth: None };
        let side = setups::prepare(&stage, &part, &setup, Vec::new(), vec![pass(OpKind::Rough, 3.0, 2.0, 0.0)]);
        let s = slice_job(&part, &[], &setup, vec![pass(OpKind::Rough, 3.0, 2.0, 0.0)], "t", None, false, vec![side]).unwrap();
        assert_eq!(s.ups.iter().map(|u| u.face).collect::<Vec<_>>(), [cam::Face::Left, cam::Face::Top]);
        let side_cuts: Vec<_> = s.moves[..s.ups[1].moves].iter().filter(|m| !m.rapid).collect();
        assert!(!side_cuts.is_empty());
        // in the hole, never in the part round it, and right through to its far side
        for m in side_cuts.iter().filter(|m| m.p[0] > 10.0) {
            assert!(m.p[1] > 18.0 && m.p[1] < 22.0 && m.p[2] > -12.0 && m.p[2] < -8.0, "side cut at {:?}", m.p);
        }
        assert!(side_cuts.iter().any(|m| m.p[0] > 29.9), "through to X {}", side_cuts.iter().map(|m| m.p[0]).fold(0.0, f64::max));
        assert_eq!(s.split.len(), 2);
        assert!(s.split[0].0.starts_with("1 Left side up: ") && s.split[1].0.starts_with("2 Top up: "));
        assert!(s.m6.contains("(Setup 2, top up: ") && s.m6.contains("M0"), "the pause names the next setup");
    }

    /// Two-sided, a thin plate under a tall block: side A clears down to the plate's top though
    /// that is below the middle (side B can't reach it, under the plate), and both sides cut
    /// round the plate's outline, not just the block's, so the cuts meet.
    #[test]
    fn two_sided_cuts_down_to_a_low_plate() {
        use cam::tests::pass;
        let mut part = cam::box_tris([5.0, 5.0, -16.0], [35.0, 35.0, -12.0]);
        part.extend(cam::box_tris([15.0, 15.0, -12.0], [25.0, 25.0, 0.0]));
        let setup = cam::Setup { stock: [40.0, 40.0, 16.0], floor: -16.0, safe_z: 5.0, res: 0.2, keep_outside: true, ..Default::default() };
        let passes = vec![pass(OpKind::Rough, 3.0, 2.0, 0.0), pass(OpKind::Contour, 3.0, 2.0, 0.0)];
        let s = slice_job(&part, &[], &setup, passes, "t", Some(cam::TabOpts::default()), true, Vec::new()).unwrap();
        assert_eq!(s.ups.len(), 2, "two sides");
        let b = s.ups[1].moves;
        let side_a = &s.moves[..b];
        // beside the block, over the plate: rows run there end to end, so look at their ends' Y
        let over_plate = |m: &&cam::Move| !m.rapid && m.p[1] > 6.0 && m.p[1] < 13.0;
        let rough = side_a.iter().filter(|m| s.passes[m.pass].op == OpKind::Rough).filter(over_plate).map(|m| m.p[2]).fold(0.0, f64::min);
        assert!((rough + 12.0).abs() < 1e-6, "side A roughs over the plate down to {rough}");
        // the cutout runs round the plate's outline on both sides, down to the middle
        for (moves, name) in [(side_a, "A"), (&s.moves[b..], "B")] {
            let cut: Vec<_> = moves.iter().filter(|m| !m.rapid && s.passes[m.pass].op == OpKind::Contour).collect();
            let x_min = cut.iter().map(|m| m.p[0]).fold(f64::MAX, f64::min);
            assert!(x_min < 5.0, "side {name}'s cutout goes round the plate, from X {x_min}");
        }
        assert!(!s.tabs.is_empty());
    }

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
        let m = Model { name: "t".into(), base: (p.clone(), Vec::new(), Vec::new()), raw: p, dxf: None, setup: Some(s), holes: Vec::new(), cones: Vec::new(), xforms: Vec::new(), areas: Vec::new(), base_corners: Vec::new(), corners: Vec::new(), mesh: false };
        assert_eq!(m.stock_from_file(), Some(([50.0, 30.0, 10.0], [5.0, 5.0, 2.0])));
        assert!(classify(vec![body("part", part)]).is_none());
    }

    /// Turns, mirrors, scales and arrays move the part and carry its holes along, or drop the
    /// ones that would no longer be upright.
    #[test]
    fn transforms_carry_holes() {
        let tris = cam::box_tris([0.0, 0.0, 0.0], [40.0, 20.0, 10.0]);
        let hole = cam::Hole { at: [10.0, 10.0], d: 5.0, top: 10.0, bottom: 0.0 };
        let mut m = Model { name: "t".into(), base: (tris.clone(), vec![hole], Vec::new()), raw: tris.clone(), dxf: None, setup: None, holes: Vec::new(), cones: Vec::new(), xforms: Vec::new(), areas: Vec::new(), base_corners: Vec::new(), corners: Vec::new(), mesh: false };
        let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        // a quarter turn about Z: 40 × 20 becomes 20 × 40, the hole goes round the centre (20, 10)
        m.xforms = vec![Xf::Rotate { axis: 2, deg: 90.0 }];
        assert!(!m.reapply());
        let s = m.size();
        assert!((s[0] - 20.0).abs() < 1e-9 && (s[1] - 40.0).abs() < 1e-9);
        assert!(close(m.holes[0].at, [20.0, 0.0]));
        // half a turn about X: upside down, hole kept, mirrored in Y about the centre
        m.xforms = vec![Xf::Rotate { axis: 0, deg: 180.0 }];
        assert!(!m.reapply());
        assert!(close(m.holes[0].at, [10.0, 10.0]) && m.holes[0].top == 10.0);
        // a slanting turn loses the hole
        m.xforms = vec![Xf::Rotate { axis: 1, deg: 30.0 }];
        assert!(m.reapply() && m.holes.is_empty());
        // a mirror keeps the volume (faces still point out) and moves the hole across
        m.xforms = vec![Xf::Mirror(0)];
        m.reapply();
        assert!((volume(&m.raw) - 8000.0).abs() < 1e-6);
        assert!(close(m.holes[0].at, [30.0, 10.0]));
        // two by one, 5 apart: twice the part, two holes
        m.xforms = vec![Xf::Array { nx: 2, ny: 1, gap: 5.0 }];
        m.reapply();
        assert_eq!(m.raw.len(), 2 * tris.len());
        assert!((m.size()[0] - 85.0).abs() < 1e-9);
        assert_eq!(m.holes.len(), 2);
        // a uniform scale scales the hole too
        m.xforms = vec![Xf::Scale([2.0; 3])];
        m.reapply();
        assert!((m.holes[0].d - 10.0).abs() < 1e-9);
    }

    /// A step-jaw vise: narrow stock drops to the floor, wide stock onto the ledges; a click
    /// on a ledge seats it there, a click on a jaw face butts it up to it.
    #[test]
    fn rays_enter_the_stock() {
        let s = Stock { size: [50.0, 20.0, 10.0], part_at: [0.0; 3], jaws: Vec::new(), grip: 5.0, jaw_thickness: 15.0, jaw_overhang: 20.0, safe_z: 5.0, res: 0.2, centred: false, keep_outside: false, vise_gap: 3.0, force_through: false };
        let down = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(s.entry((Vec3::new(10.0, 10.0, 30.0), down)), Some(30.0));
        assert_eq!(s.entry((Vec3::new(60.0, 10.0, 30.0), down)), None);
        // from the side, level with the stock: enters at x 0
        assert_eq!(s.entry((Vec3::new(-5.0, 10.0, -5.0), Vec3::new(1.0, 0.0, 0.0))), Some(5.0));
    }

    /// Parts of a vise file with roles: the stock goes against the fixed jaw and the moving
    /// jaw, with its screw, slides in to touch the stock's far side.
    #[test]
    fn moving_jaw_closes_on_the_stock() {
        let body = |lo, hi| io::Body { tris: cam::box_tris(lo, hi), ..Default::default() };
        let parts = vec![
            body([0.0, 0.0, 0.0], [200.0, 60.0, 20.0]),    // base
            body([0.0, 0.0, 20.0], [20.0, 60.0, 50.0]),    // fixed jaw, face at x 20
            body([150.0, 0.0, 20.0], [170.0, 60.0, 50.0]), // moving jaw, drawn open, face at x 150
            body([170.0, 25.0, 30.0], [220.0, 35.0, 40.0]), // its screw
        ];
        let mut h = Holder::from_bodies("v".into(), Default::default(), parts, [40.0, 10.0, 20.0]);
        let size = [60.0, 40.0, 25.0];
        assert_eq!(h.clamp_shift(size), [0.0; 3], "all base: nothing moves");
        h.roles = vec![JawRole::Base, JawRole::Fixed, JawRole::Moving, JawRole::Moving];
        assert_eq!(h.clamp_dir(size), Some((0, 1.0)));
        assert!(h.against_fixed(size));
        assert_eq!(h.seat[0], 20.0);
        // stock spans x 20..80, so the jaw face comes from 150 to 80, the screw with it
        assert_eq!(h.clamp_shift(size), [-70.0, 0.0, 0.0]);
        let (lo, hi) = bbox(&h.placed(size)[h.bodies[3].1.clone()]);
        assert_eq!((lo[0], hi[0]), (100.0, 150.0));
        // stock seated into the fixed jaw still closes on its far side; seated past it, the moving
        // jaw stops at the fixed jaw's face at x 20 instead of passing through
        h.seat[0] = 0.0;
        assert_eq!(h.clamp_shift(size), [-90.0, 0.0, 0.0]);
        h.seat[0] = -100.0;
        assert_eq!(h.clamp_shift(size), [-130.0, 0.0, 0.0]);
        // and from the other side, the moving jaw drawn left of the fixed one
        let mut m = h.clone();
        for t in &mut m.tris {
            for p in t.iter_mut() {
                p[0] = 200.0 - p[0];
            }
        }
        // fixed jaw face at x 180, moving jaw face at x 50: stock against the fixed jaw, x 120..180
        m.seat[0] = 120.0;
        assert_eq!(m.clamp_dir(size), Some((0, -1.0)));
        assert_eq!(m.clamp_shift(size), [70.0, 0.0, 0.0]);
        // stock past the fixed jaw: the moving jaw stops at x 180
        m.seat[0] = 200.0;
        assert_eq!(m.clamp_shift(size), [130.0, 0.0, 0.0]);
        h.seat[0] = 20.0;
        // the moving jaw is not a ledge to drop onto
        h.seat[2] = 99.0;
        h.drop(size);
        assert_eq!(h.seat[2], 20.0);
    }

    #[test]
    fn seats_stock_in_a_vise() {
        let mut tris = cam::box_tris([0.0, 0.0, -20.0], [100.0, 50.0, -10.0]); // floor
        tris.extend(cam::box_tris([0.0, 0.0, -10.0], [10.0, 50.0, 20.0])); // left jaw
        tris.extend(cam::box_tris([10.0, 0.0, -10.0], [15.0, 50.0, 0.0])); // its ledge
        let mut h = Holder::from_bodies("v".into(), Default::default(), vec![io::Body { tris, ..Default::default() }], [20.0, 10.0, 99.0]);
        h.drop([60.0, 30.0, 15.0]);
        assert_eq!(h.seat[2], -10.0);
        let wide = [80.0, 30.0, 15.0];
        h.seat[0] = 12.0;
        h.drop(wide);
        assert_eq!(h.seat[2], 0.0);
        // looking down at the ledge, at x 12.5 in the vise: work x 0.5
        let (p, n, _, _) = h.pick(wide, (Vec3::new(0.5, 5.0, 50.0), Vec3::new(0.0, 0.0, -1.0))).unwrap();
        assert!((p[2] - 0.0).abs() < 1e-9 && n[2] > 0.99);
        // looking at the jaw's inner face from the right, below its top
        let (p, n, _, _) = h.pick(wide, (Vec3::new(50.0, 5.0, -10.0), Vec3::new(-1.0, 0.0, 0.0))).unwrap();
        assert!(h.seat_on(wide, p, n));
        assert!((h.seat[0] - 10.0).abs() < 1e-9);
    }
}
