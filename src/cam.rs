//! Toolpaths from a triangle mesh, slicer-style: heightmaps of the part and of what the tool must
//! avoid (vise jaws, fixtures), a drop-cutter over them, Z-level roughing layers and
//! parallel-raster finishes. A map of the stock still standing drives the rest:
//! - each pass cuts only where material is left (rest machining);
//! - the tool rapids down to just above that material, and hops over it between regions
//!   instead of going all the way up to safe Z;
//! - roughing enters material down a helix where one fits, else a ramp; other passes plunge if
//!   the tool cuts at its centre, and ramp in otherwise;
//! - each layer's regions are cut in nearest-neighbour order, linked without lifting where the
//!   way between them is clear;
//! - roughing goes round in rings a stepover apart, from outside in towards the walls, climb
//!   milling, so the tool takes one stepover at a time and is never buried full width (rows
//!   across the stock remain a choice); it takes one pocket down to its floor before the next,
//!   eases the feed wherever it still meets more material than the stepover, and rounds hard
//!   corners away from the walls;
//! - walls and the cut-out run climb too; finishing rows run along the part's longer side, along
//!   X or Y, or both, back and forth or one way.
//!
//! Work frame: X/Y zero at the stock's front-left corner, Z zero at the stock top.

use serde::{Deserialize, Serialize};

pub type Tri = [[f64; 3]; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    #[default]
    Flat,
    Ball,
    /// Twist drill: holes of its own diameter, pecked.
    Drill,
    /// V-shaped: chamfer mill, countersink, spot drill. Its angle is the included one.
    Chamfer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpKind {
    /// Skim the stock down to the part's top over the whole stock.
    Face,
    /// Z-level clearing, leaving `leave` on the part.
    Rough,
    /// Contours around the part at each level: walls.
    Waterline,
    /// Rows riding the surface: floors and 3D shapes.
    Finish,
    /// Peck-drill the holes of the drill's diameter.
    Drill,
    /// Helical bore, with an end mill, the holes bigger than it.
    Bore,
    /// Countersinks with a V tool of their angle.
    Chamfer,
    /// Cut the part out round its outline, down to the floor, over the tabs. Other operations
    /// then keep near the part instead of clearing the whole stock.
    Contour,
}

/// A vertical round hole, or a stretch of one between two depths, in the work frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub at: [f64; 2],
    pub d: f64,
    pub top: f64,
    pub bottom: f64,
}

/// A countersink: a cone opening upward round a vertical axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Cone {
    pub at: [f64; 2],
    pub apex: f64,
    /// From the axis, degrees.
    pub half_angle: f64,
    /// Where it ends, below and above.
    pub bottom: f64,
    pub top: f64,
}

impl Hole {
    /// Turned over front to back in the stock, as [`flip`] does the part.
    pub fn flipped(&self, stock: [f64; 3]) -> Hole {
        Hole { at: [self.at[0], stock[1] - self.at[1]], d: self.d, top: -stock[2] - self.bottom, bottom: -stock[2] - self.top }
    }
}

/// An operation as the user sets it up: numbers left empty come from the tool's cutting data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub kind: OpKind,
    pub tool: String,
    #[serde(default)]
    pub step_down: Option<f64>,
    #[serde(default)]
    pub stepover: Option<f64>,
    #[serde(default)]
    pub feed: Option<f64>,
    #[serde(default)]
    pub plunge: Option<f64>,
    #[serde(default)]
    pub rpm: Option<f64>,
    /// Roughing only: material left for a finish, mm.
    #[serde(default)]
    pub leave: f64,
    /// Finishing only: leave steep walls (over 45°) to a waterline pass.
    #[serde(default)]
    pub shallow_only: bool,
    /// Roughing only: rings at a steady distance from the walls, each taking one stepover, instead
    /// of rows across the stock.
    #[serde(default = "yes")]
    pub rings: bool,
    /// Finishing only: which way the rows run.
    #[serde(default)]
    pub rows: Rows,
    /// Finishing only: every row cut the same way, instead of back and forth.
    #[serde(default)]
    pub one_way: bool,
    /// Finishing with a ball only: the ridge height left between rows, mm; sets the stepover.
    #[serde(default)]
    pub scallop: Option<f64>,
    /// Switched off: kept in the job, but not cut.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Op {
    /// A new operation of `kind` with `tool`, every number from the tool's cutting data.
    pub fn new(kind: OpKind, tool: &str) -> Op {
        Op { kind, tool: tool.into(), step_down: None, stepover: None, feed: None, plunge: None, rpm: None, leave: 0.0, shallow_only: false, rings: true, rows: Rows::Auto, one_way: false, scallop: None, enabled: true }
    }
}

/// Which way finishing rows run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rows {
    /// Along the part's longer side: fewer turns.
    #[default]
    Auto,
    X,
    Y,
    /// Along X, then along Y over the same ground.
    Cross,
}

/// How the part is held once the cut frees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabStyle {
    /// Small bridges at the bottom of the outline.
    #[default]
    Tabs,
    /// A thin layer left over the whole stock bottom (onion skin).
    Skin,
}

/// Tab choices; each size left empty is worked out from the part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TabOpts {
    #[serde(default)]
    pub style: TabStyle,
    /// Tabs on each side of the part.
    #[serde(default)]
    pub per_side: Option<usize>,
    #[serde(default)]
    pub width: Option<f64>,
    /// Tab height, or skin thickness.
    #[serde(default)]
    pub height: Option<f64>,
}

/// An operation with every number settled, ready to cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pass {
    pub op: OpKind,
    pub tool_name: String,
    /// Controller tool number: tools are numbered in the order they cut.
    pub tool_no: usize,
    pub tool: ToolKind,
    pub d: f64,
    pub flute_len: Option<f64>,
    /// V tools: included angle, degrees, and the flat at the tip.
    pub angle: Option<f64>,
    pub tip_d: f64,
    /// Cuts at its centre, so it may plunge straight down into material.
    pub center_cutting: bool,
    /// Degrees from horizontal to ramp into material at; required when it does not cut at its centre.
    pub ramp_angle: Option<f64>,
    pub step_down: f64,
    pub stepover: f64,
    pub leave: f64,
    pub shallow_only: bool,
    pub rings: bool,
    pub rows: Rows,
    pub one_way: bool,
    pub feed: f64,
    pub plunge: f64,
    pub rpm: f64,
}

#[derive(Clone, Default)]
pub struct Setup {
    /// Round holes and countersinks of the part, found in the model.
    pub holes: Vec<Hole>,
    pub cones: Vec<Cone>,
    /// Stock size X, Y, Z.
    pub stock: [f64; 3],
    /// The lowest Z to cut (the part's bottom, never below the stock's).
    pub floor: f64,
    /// Rapid clearance above the stock top and above anything to avoid.
    pub safe_z: f64,
    /// Heightmap cell size: smaller is truer and slower.
    pub res: f64,
    /// Leave the material outside the part: every pass works only over the part and a ring a
    /// tool wide round it (the slot that frees the part), not the whole stock.
    pub keep_outside: bool,
    /// How far the tool's edge stays from the vise and jaws, sideways: nothing is cut below
    /// their top closer than this.
    pub vise_gap: f64,
    /// Tabs holding the part in the stock: obstacles like the vise, but without the gap.
    pub tabs: Vec<Tri>,
    /// Where the 2D contour cuts the part free, below the floor: the stock's bottom, when the
    /// fixture holds the stock off the spoilboard. None: at the floor, like everything else.
    pub cut_out_at: Option<f64>,
    /// Cut through the stock and add tabs even with nothing holding it off the spoilboard.
    pub force_through: bool,
    /// One side of two: the floor holds only where none of the part is below it. Over the part
    /// every pass goes on down to its surface, past the floor if need be, since from the other
    /// side the part itself is in the way.
    pub to_surface: bool,
    /// Where planning has got to, for a progress bar.
    pub progress: Option<Tracker>,
    /// Where the clearing passes may cut, if not everywhere: a side setup's openings. Drilling,
    /// boring and countersinks go by their holes alone.
    pub region: Option<Region>,
}

/// Whether a point (X, Y) is somewhere a pass may cut.
pub type Region = std::sync::Arc<dyn Fn(f64, f64) -> bool + Send + Sync>;

/// Planning progress: `done` runs from `base` to `base + span` over one plan, so a caller
/// making several plans gives each its share.
#[derive(Default)]
pub struct Progress {
    pub done: f32,
    pub what: String,
    pub base: f32,
    pub span: f32,
    /// Set to stop: planning ends with an error at its next step.
    pub stop: bool,
}
pub type Tracker = std::sync::Arc<std::sync::Mutex<Progress>>;

impl Setup {
    fn tell(&self, frac: f64, what: impl FnOnce() -> String) -> Result<(), String> {
        if let Some(t) = &self.progress
            && let Ok(mut p) = t.lock()
        {
            if p.stop {
                return Err("calculating stopped".into());
            }
            p.done = p.base + frac.clamp(0.0, 1.0) as f32 * p.span;
            p.what = what();
        }
        Ok(())
    }
}

/// How far above material the tool stops its rapids, mm.
const CLEARANCE: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub rapid: bool,
    pub p: [f64; 3],
    /// Preview layer, counted from the top across every pass.
    pub layer: u32,
    /// Index into the passes.
    pub pass: usize,
    /// Share of the pass's feed rate: below 1 where more of the tool is in material than its
    /// stepover puts there.
    pub feed: f64,
}

/// A toolpath and what the planner could not do.
pub struct Plan {
    pub moves: Vec<Move>,
    pub warnings: Vec<String>,
}

/// Heights on a grid: cell (i, j) sits at `lo + (i, j) * res`; outside it, `outside`.
pub struct Heightmap {
    lo: [f64; 2],
    nx: usize,
    ny: usize,
    res: f64,
    outside: f64,
    h: Vec<f64>,
}

impl Heightmap {
    fn filled(lo: [f64; 2], hi: [f64; 2], res: f64, value: f64, outside: f64) -> Heightmap {
        let (nx, ny) = (((hi[0] - lo[0]) / res).ceil() as usize + 1, ((hi[1] - lo[1]) / res).ceil() as usize + 1);
        Heightmap { lo, nx, ny, res, outside, h: vec![value; nx * ny] }
    }

    /// The top surface of `tris`, `outside` where none is.
    fn of(tris: &[Tri], lo: [f64; 2], hi: [f64; 2], res: f64, outside: f64) -> Heightmap {
        let mut hm = Heightmap::filled(lo, hi, res, outside, outside);
        for t in tris {
            let [a, b, c] = *t;
            let det = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if det.abs() < 1e-12 {
                continue; // vertical or degenerate: its neighbours cover its edges
            }
            let span = |k: usize| (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
            let cells = |(l, h): (f64, f64), k: usize, n: usize| {
                let f = |v: f64| (((v - lo[k]) / res).round().max(0.0) as usize).min(n - 1);
                f(l)..=f(h)
            };
            for j in cells(span(1), 1, hm.ny) {
                for i in cells(span(0), 0, hm.nx) {
                    let (x, y) = (lo[0] + i as f64 * res, lo[1] + j as f64 * res);
                    let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / det;
                    let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / det;
                    let l3 = 1.0 - l1 - l2;
                    if l1 >= -1e-9 && l2 >= -1e-9 && l3 >= -1e-9 {
                        let cur = &mut hm.h[j * hm.nx + i];
                        *cur = cur.max(l1 * a[2] + l2 * b[2] + l3 * c[2]);
                    }
                }
            }
        }
        hm
    }

    /// The top surface of `tris`, even below `floor`; `floor` where there is none of it.
    fn of_surface(tris: &[Tri], lo: [f64; 2], hi: [f64; 2], res: f64, floor: f64) -> Heightmap {
        let mut hm = Heightmap::of(tris, lo, hi, res, f64::NEG_INFINITY);
        hm.h.iter_mut().filter(|v| **v == f64::NEG_INFINITY).for_each(|v| *v = floor);
        hm.outside = floor;
        hm
    }

    fn copy(&self) -> Heightmap {
        Heightmap { h: self.h.clone(), ..*self }
    }

    /// The higher of the two at each cell (same grid).
    fn with(mut self, o: &Heightmap) -> Heightmap {
        self.h.iter_mut().zip(&o.h).for_each(|(a, b)| *a = a.max(*b));
        self
    }

    /// Every cell raised to the highest within `by` sideways (a square round it): what lies
    /// within that distance of anything counts as that thing.
    fn grown_by(&self, by: f64) -> Heightmap {
        let n = (by / self.res).ceil().max(1.0) as i64;
        // rows, then columns: a square n cells out each way
        let mut rows = Heightmap { h: self.h.clone(), ..*self };
        for j in 0..self.ny as i64 {
            for i in 0..self.nx as i64 {
                rows.h[j as usize * self.nx + i as usize] = (-n..=n).map(|d| self.at(i + d, j)).fold(f64::NEG_INFINITY, f64::max);
            }
        }
        let mut g = Heightmap { h: rows.h.clone(), ..*self };
        for j in 0..self.ny as i64 {
            for i in 0..self.nx as i64 {
                g.h[j as usize * self.nx + i as usize] = (-n..=n).map(|d| rows.at(i, j + d)).fold(f64::NEG_INFINITY, f64::max);
            }
        }
        g
    }

    /// Each cell raised to its highest neighbour: an edge between samples is not missed. For
    /// what must never be touched.
    fn grown(&self) -> Heightmap {
        let mut g = Heightmap { h: self.h.clone(), ..*self };
        for j in 0..self.ny as i64 {
            for i in 0..self.nx as i64 {
                let m = (-1..=1).flat_map(|dj| (-1..=1).map(move |di| (di, dj))).map(|(di, dj)| self.at(i + di, j + dj)).fold(f64::NEG_INFINITY, f64::max);
                g.h[j as usize * self.nx + i as usize] = m;
            }
        }
        g
    }

    /// Stock standing to its top (Z0) over `size`, nothing outside.
    fn stock(lo: [f64; 2], hi: [f64; 2], res: f64, size: [f64; 3]) -> Heightmap {
        let mut s = Heightmap::filled(lo, hi, res, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for j in 0..s.ny {
            for i in 0..s.nx {
                let (x, y) = (lo[0] + i as f64 * res, lo[1] + j as f64 * res);
                if (-1e-9..=size[0] + 1e-9).contains(&x) && (-1e-9..=size[1] + 1e-9).contains(&y) {
                    s.h[j * s.nx + i] = 0.0;
                }
            }
        }
        s
    }

    fn cell(&self, x: f64, y: f64) -> (i64, i64) {
        (((x - self.lo[0]) / self.res).round() as i64, ((y - self.lo[1]) / self.res).round() as i64)
    }

    fn at(&self, i: i64, j: i64) -> f64 {
        if i < 0 || j < 0 || i >= self.nx as i64 || j >= self.ny as i64 { self.outside } else { self.h[j as usize * self.nx + i as usize] }
    }

    fn lower(&mut self, i: i64, j: i64, z: f64) {
        if i >= 0 && j >= 0 && i < self.nx as i64 && j < self.ny as i64 {
            let c = &mut self.h[j as usize * self.nx + i as usize];
            *c = c.min(z);
        }
    }
}

/// A cutter's shape on the grid: (di, dj, how far its tip sits below its profile there).
pub struct Cutter {
    kernel: Vec<(i64, i64, f64)>,
    /// How far out from its axis the footprint goes.
    reach: f64,
}

impl Cutter {
    pub fn new(kind: ToolKind, d: f64, res: f64) -> Cutter {
        let r = d / 2.0;
        // A point is looked up at its nearest cell, up to half a diagonal off: the footprint
        // reaches that much further so the snap never lets the tool into something.
        let reach = r + res * std::f64::consts::FRAC_1_SQRT_2;
        let n = (reach / res).ceil() as i64;
        let mut kernel = Vec::new();
        for dj in -n..=n {
            for di in -n..=n {
                let dist = ((di * di + dj * dj) as f64).sqrt() * res;
                if dist <= reach {
                    let dist = dist.min(r);
                    let drop = match kind {
                        ToolKind::Ball => r - (r * r - dist * dist).sqrt(),
                        _ => 0.0,
                    };
                    kernel.push((di, dj, drop));
                }
            }
        }
        Cutter { kernel, reach }
    }

    /// A V tool: `angle` included, flat `tip_d` across at the tip.
    pub fn vee(d: f64, angle: f64, tip_d: f64, res: f64) -> Cutter {
        let mut c = Cutter::new(ToolKind::Flat, d, res);
        let k = (angle.to_radians() / 2.0).tan();
        for e in &mut c.kernel {
            let dist = ((e.0 * e.0 + e.1 * e.1) as f64).sqrt() * res;
            e.2 = (dist - tip_d / 2.0).max(0.0) / k;
        }
        c
    }

    /// Drop-cutter: the lowest tool-tip height at (x, y) that touches nothing in `hm`.
    pub fn z(&self, hm: &Heightmap, x: f64, y: f64) -> f64 {
        let (i, j) = hm.cell(x, y);
        self.kernel.iter().map(|&(di, dj, drop)| hm.at(i + di, j + dj) - drop).fold(f64::NEG_INFINITY, f64::max)
    }

    /// Cut `stock` down to the tool standing with its tip at `p`.
    fn stamp(&self, stock: &mut Heightmap, p: [f64; 3]) {
        let (i, j) = stock.cell(p[0], p[1]);
        for &(di, dj, drop) in &self.kernel {
            stock.lower(i + di, j + dj, p[2] + drop);
        }
    }
}

/// What one pass plans against.
struct Ctx<'a> {
    obstacles: &'a Heightmap,
    stock: &'a Heightmap,
    cutter: &'a Cutter,
    pass: &'a Pass,
    n: usize,
    safe: f64,
    res: f64,
}

impl Ctx<'_> {
    /// The highest the tool meets anything (material or obstacle) moving straight from a to b.
    fn top_along(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let k = (len / self.res).ceil().max(1.0) as usize;
        (0..=k)
            .map(|s| {
                let t = s as f64 / k as f64;
                let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                self.cutter.z(self.obstacles, x, y).max(self.cutter.z(self.stock, x, y))
            })
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// Whether a straight move at height `z` from a to b stays clear of the part and obstacles.
    fn clear(&self, a: [f64; 3], b: [f64; 3], z: f64) -> bool {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let k = (len / self.res).ceil().max(1.0) as usize;
        (0..=k).all(|s| {
            let t = s as f64 / k as f64;
            self.cutter.z(self.obstacles, a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t) <= z + 1e-9
        })
    }
}

/// Appends moves, folding a point into the last one when the three are collinear.
struct Path {
    moves: Vec<Move>,
    /// Share of the feed rate the next cutting moves get.
    feed: f64,
}

impl Path {
    fn new() -> Path {
        Path { moves: Vec::new(), feed: 1.0 }
    }

    fn push(&mut self, rapid: bool, p: [f64; 3], layer: u32, pass: usize) {
        let n = self.moves.len();
        let feed = if rapid { 1.0 } else { self.feed };
        if n >= 2 {
            let (a, b) = (self.moves[n - 2], self.moves[n - 1]);
            if a.rapid == rapid && b.rapid == rapid && b.layer == layer && b.pass == pass && a.pass == pass && b.feed == feed && collinear(a.p, b.p, p) {
                self.moves[n - 1].p = p;
                return;
            }
        }
        self.moves.push(Move { rapid, p, layer, pass, feed });
    }

    fn at(&self) -> Option<[f64; 3]> {
        self.moves.last().map(|m| m.p)
    }

    /// Get to the start of `route` (cut points, tip heights) and into the material there:
    /// up from where the tool is to clear what lies between, across, rapid down to just above
    /// the material, then spiral, ramp or plunge in. False if it cannot get in (a tool that may not
    /// plunge, with no room to ramp).
    fn enter(&mut self, c: &Ctx, route: &[[f64; 3]], layer: u32) -> bool {
        let p = route[0];
        let (n, safe) = (c.n, c.safe);
        let material = c.cutter.z(c.stock, p[0], p[1]);
        let above = material.max(p[2]) + CLEARANCE;
        let in_air = material <= p[2] + 1e-3;
        // Roughing spirals in wherever a helix fits, whatever the tool; other passes ramp along the
        // way, and only with a tool that may not plunge.
        let rough = c.pass.op == OpKind::Rough && c.pass.ramp_angle.is_some();
        let mut ramp = None;
        if !in_air && (rough || !c.pass.center_cutting) {
            if !rough {
                ramp = ramp_down(c, route, above);
            }
            if ramp.is_none()
                && let Some(h) = helix_down(c, p, above)
            {
                if !self.enter(c, &h[..1], layer) {
                    return false;
                }
                // roughing: buried full width all the way down, so at the slowest eased feed
                self.feed = if rough { 0.6 } else { 1.0 };
                h[1..].iter().for_each(|&q| self.push(false, q, layer, n));
                self.push(false, p, layer, n);
                self.feed = 1.0;
                return true;
            }
            if rough {
                ramp = ramp_down(c, route, above);
            }
            if ramp.is_none() {
                // No room for either: drop into cleared space beside it and feed in from the side.
                if let Some(q) = side_in(c, p) {
                    if !self.enter(c, &[q], layer) {
                        return false;
                    }
                    self.push(false, p, layer, n);
                    return true;
                }
                if !c.pass.center_cutting {
                    return false;
                }
            }
        }
        // Where the rapid goes: the top of the ramp, which can be along the route from p.
        let start = ramp.as_ref().map_or(p, |r| r[0]);
        // Down to just above the material there, rapid; any of the ramp still in material is fed.
        let above_start = above.max(c.cutter.z(c.stock, start[0], start[1]) + CLEARANCE);
        // Over the top of whatever lies between here and there, or safe Z from nowhere. Measured
        // along the line the rapid actually takes, to `start`, not to p.
        let hop = match self.at() {
            Some(cur) => (c.top_along([cur[0], cur[1]], [start[0], start[1]]).max(cur[2]).max(above_start) + CLEARANCE).min(safe),
            None => safe,
        };
        if let Some(cur) = self.at() {
            self.push(true, [cur[0], cur[1], hop], layer, n);
        }
        self.push(true, [start[0], start[1], hop], layer, n);
        if above_start < hop {
            self.push(true, [start[0], start[1], above_start], layer, n);
        }
        if above_start > start[2] + 1e-9 && above_start > above + 1e-9 {
            self.push(false, [start[0], start[1], start[2].max(above)], layer, n);
        }
        match ramp {
            Some(r) => r.into_iter().skip(1).for_each(|q| self.push(false, q, layer, n)),
            None => self.push(false, p, layer, n),
        }
        true
    }
}

/// A helix down to `p` at the pass's ramp angle, round a circle a quarter of the tool across
/// that clears the part there; None where the circle does not fit.
fn helix_down(c: &Ctx, p: [f64; 3], from_z: f64) -> Option<Vec<[f64; 3]>> {
    let angle = c.pass.ramp_angle?.to_radians();
    let rho = c.pass.d / 4.0;
    // the circle passes through p; try it on each side
    let fits = |r: &Vec<[f64; 3]>| r.iter().all(|q| c.cutter.z(c.obstacles, q[0], q[1]) <= p[2] - c.pass.leave + 1e-9);
    let round = (0..8)
        .map(|k| {
            let t = k as f64 * std::f64::consts::TAU / 8.0;
            let centre = [p[0] - rho * t.cos(), p[1] - rho * t.sin()];
            let mut r = circle(centre, rho, 0.0, c.res);
            // start the circle on p
            let at = r.iter().enumerate().min_by(|a, b| dist2([p[0], p[1]], *a.1).total_cmp(&dist2([p[0], p[1]], *b.1))).map_or(0, |a| a.0);
            r.pop();
            let n = r.len();
            r.rotate_left(at % n);
            r.push(r[0]);
            r[0] = [p[0], p[1], 0.0];
            r
        })
        .find(fits)?;
    let per = round.len() - 1;
    // built from the bottom up, so it ends exactly on p (round[0] is p)
    let mut up = Vec::new();
    let (mut z, mut i) = (p[2], 0usize);
    while z < from_z {
        up.push([round[i % per][0], round[i % per][1], z]);
        let from = round[i % per];
        i += per - 1; // backwards round the circle
        z += dist2([from[0], from[1]], round[i % per]).sqrt() * angle.tan();
        if up.len() > 200_000 {
            return None;
        }
    }
    up.push([round[i % per][0], round[i % per][1], from_z]);
    up.reverse();
    Some(up)
}

/// The nearest point within a diameter of `p`, at its depth, with no material left there and a
/// clear straight way in to `p`: where a tool that may not plunge can come in from the side.
fn side_in(c: &Ctx, p: [f64; 3]) -> Option<[f64; 3]> {
    (1..=(c.pass.d / c.res).ceil() as usize).find_map(|k| {
        let r = k as f64 * c.res;
        (0..16)
            .map(|a| {
                let t = a as f64 * std::f64::consts::TAU / 16.0;
                [p[0] + r * t.cos(), p[1] + r * t.sin(), p[2]]
            })
            .find(|q| c.cutter.z(c.stock, q[0], q[1]) <= p[2] + 1e-3 && c.clear(*q, p, p[2] - c.pass.leave))
    })
}

/// A zigzag down into the material along the start of `route`, ending at its first point; its
/// slope the pass's ramp angle and never below the route's own surface. None if the route has no
/// length to ramp along.
fn ramp_down(c: &Ctx, route: &[[f64; 3]], from_z: f64) -> Option<Vec<[f64; 3]>> {
    let angle = c.pass.ramp_angle?.to_radians();
    // The track: the route's start, at most a few diameters long.
    let cap = 4.0 * c.pass.d;
    let mut track = vec![route[0]];
    let mut len = 0.0;
    for q in &route[1..] {
        let last = track[track.len() - 1];
        let d = ((q[0] - last[0]).powi(2) + (q[1] - last[1]).powi(2)).sqrt();
        if d < 1e-9 {
            continue;
        }
        if len + d >= cap {
            // a long segment is cut short, so the ramp stays near the route's start
            let t = (cap - len) / d;
            track.push([last[0] + (q[0] - last[0]) * t, last[1] + (q[1] - last[1]) * t, last[2] + (q[2] - last[2]) * t]);
            len = cap;
            break;
        }
        track.push(*q);
        len += d;
    }
    if len < c.pass.d / 4.0 {
        return None;
    }
    // Walk up from the route's start, back and forth along the track, then turn it round.
    let rise = angle.tan();
    let mut up = vec![route[0]];
    let (mut i, mut dir, mut z) = (0usize, 1i64, route[0][2]);
    while z < from_z {
        let next = i as i64 + dir;
        if next < 0 || next >= track.len() as i64 {
            dir = -dir;
            continue;
        }
        let (a, b) = (track[i], track[next as usize]);
        let d = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        z = (z + d * rise).max(b[2]).min(from_z);
        up.push([b[0], b[1], z]);
        i = next as usize;
        if up.len() > 10_000 {
            return None;
        }
    }
    up.reverse();
    Some(up)
}

fn collinear(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> bool {
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - b[0], c[1] - b[1], c[2] - b[2]]);
    let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let dot = u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    dot > 0.0 && cross.iter().map(|c| c * c).sum::<f64>().sqrt() < 1e-6 * (1.0 + dot)
}

/// The top of everything in `tris`, if any.
pub fn top(tris: &[Tri]) -> Option<f64> {
    tris.iter().flatten().map(|p| p[2]).reduce(f64::max)
}

/// The grid both the planner and the strategy work on.
fn grid(stock: [f64; 3], d_max: f64, res: f64) -> ([f64; 2], [f64; 2]) {
    let pad = d_max / 2.0 + 2.0 * res;
    ([-pad, -pad], [stock[0] + pad, stock[1] + pad])
}

/// The toolpath for `passes` in order. `part` and `avoid` are in the work frame.
/// ponytail: raster paths on one heightmap; add offset-contour walls when raster scallops show.
pub fn plan(part: &[Tri], avoid: &[Tri], setup: &Setup, passes: &[Pass]) -> Result<Plan, String> {
    let [sx, sy, _] = setup.stock;
    let res = setup.res;
    // The part's lowest point, and the deepest any pass goes: the floor, or with `to_surface`
    // the part's surface where that lies lower.
    let low = part.iter().flatten().map(|p| p[2]).fold(f64::INFINITY, f64::min).max(-setup.stock[2]);
    let deepest = if setup.to_surface && low.is_finite() { setup.floor.min(low) } else { setup.floor };
    let depth = -deepest;
    for p in passes {
        // how deep into the stock this pass goes
        let depth = match p.op {
            OpKind::Face => -top(part).unwrap_or(0.0).min(0.0),
            OpKind::Chamfer => -setup.cones.iter().map(|c| c.apex).fold(0.0, f64::min),
            _ => depth,
        };
        if let Some(l) = p.flute_len
            && depth > l + 1e-9
        {
            return Err(format!("{} cuts {l:.2} mm deep at most, and this part needs {depth:.2} mm", p.tool_name));
        }
        if p.step_down <= 0.0 || p.stepover <= 0.0 || p.stepover > p.d {
            return Err(format!("{}: step-down must be positive and stepover between 0 and the diameter", p.tool_name));
        }
        let fits = match p.op {
            OpKind::Drill => p.tool == ToolKind::Drill,
            OpKind::Chamfer => p.tool == ToolKind::Chamfer && p.angle.is_some_and(|a| a > 0.0 && a < 180.0),
            OpKind::Bore | OpKind::Contour => p.tool == ToolKind::Flat,
            _ => matches!(p.tool, ToolKind::Flat | ToolKind::Ball),
        };
        if !fits {
            return Err(format!("{} ({:?}) cannot {}", p.tool_name, p.tool, crate::op_label(p.op).to_lowercase()));
        }
        if !p.center_cutting && p.ramp_angle.is_none_or(|a| a <= 0.0 || a >= 90.0) {
            return Err(format!("{} does not cut at its centre and has no ramp angle (0-90°) to enter material with", p.tool_name));
        }
    }
    setup.tell(0.0, || "Mapping the part and what holds it".into())?;
    let (lo, hi) = grid(setup.stock, passes.iter().map(|p| p.d).fold(0.0, f64::max), res);
    let part_at = |floor: f64| {
        if setup.to_surface { Heightmap::of_surface(part, lo, hi, res, floor) } else { Heightmap::of(part, lo, hi, res, floor) }
    };
    // The part's whole outline from above, at any depth: what the cutout goes round and the
    // other passes keep over, though some of it lies below the floor.
    let under = if low.is_finite() { low.min(setup.floor) - 1.0 } else { setup.floor - 1.0 };
    let outline = Heightmap::of(part, lo, hi, res, under);
    // The vise and jaws, kept `vise_gap` away from sideways (at least a cell); tabs as they are.
    // Where neither is, below everything with `to_surface`, so neither raises the part's
    // surface under the floor back up to it.
    let nothing = |floor: f64| {
        if setup.to_surface { under.min(floor) } else { floor }
    };
    let vise_at = |floor: f64| {
        let v = Heightmap::of(avoid, lo, hi, res, nothing(floor));
        if setup.vise_gap > res { v.grown_by(setup.vise_gap) } else { v.grown() }
    };
    let obstacles_at = |floor: f64, vise: &Heightmap| part_at(floor).with(vise).with(&Heightmap::of(&setup.tabs, lo, hi, res, nothing(floor)));
    let vise = vise_at(setup.floor);
    let obstacles = obstacles_at(setup.floor, &vise);
    // Outside the region the stock's top stands as if it were the part: nothing cuts below it.
    let masked = setup.region.as_ref().map(|keep| {
        let mut m = obstacles.copy();
        for j in 0..m.ny {
            for i in 0..m.nx {
                if !keep(lo[0] + i as f64 * res, lo[1] + j as f64 * res) {
                    let c = &mut m.h[j * m.nx + i];
                    *c = c.max(0.0);
                }
            }
        }
        m
    });
    // With a cutout, the slot round the outline is its work and what lies outside it scrap: the
    // rest only works over the part, as far out as its tool's radius.
    let cutout = passes.iter().any(|p| p.op == OpKind::Contour);
    let through = setup.floor <= -setup.stock[2] + 0.01;
    let safe = setup.safe_z + top(avoid).unwrap_or(0.0).max(0.0);
    let mut stock = Heightmap::stock(lo, hi, res, setup.stock);
    let xs: Vec<f64> = (0..=(sx / res).ceil() as usize).map(|i| (i as f64 * res).min(sx)).collect();
    let rows = |step: f64| -> Vec<f64> { (0..=(sy / step).ceil() as usize).map(|k| (k as f64 * step).min(sy)).collect() };

    let mut path = Path::new();
    let mut warnings = Vec::new();
    let mut layer = 0;
    // ponytail: each pass weighs the same on the bar; weigh by area x depth if it lies too much
    let of = passes.len().max(1) as f64;
    for (n, p) in passes.iter().enumerate() {
        setup.tell(n as f64 / of, || format!("{}: {}", p.tool_name, crate::op_label(p.op)))?;
        let cutter = match (p.tool, p.angle) {
            (ToolKind::Chamfer, Some(a)) => Cutter::vee(p.d, a, p.tip_d, res),
            _ => Cutter::new(p.tool, p.d, res),
        };
        let start = path.moves.len();
        let mut skipped = 0;
        let obstacles = match (p.op, &masked) {
            (OpKind::Drill | OpKind::Bore | OpKind::Chamfer, _) | (_, None) => &obstacles,
            (_, Some(m)) => m,
        };
        // With a cutout, the 2D contour cuts the outline: every other pass stays over the part
        // (its centre over the part's footprint), leaving the stock round it standing. With the
        // stock round the part kept and no contour, the passes cut the slot themselves, 1.5 tools
        // wide so chips have room and the tool isn't buried full width all the way down.
        let reach = if cutout {
            (p.op != OpKind::Contour).then(|| Cutter::new(ToolKind::Flat, 2.0 * res, res))
        } else {
            setup.keep_outside.then(|| Cutter::new(ToolKind::Flat, 2.0 * p.d + 2.0 * res, res))
        };
        let near = |x: f64, y: f64| reach.as_ref().is_none_or(|k| k.z(&outline, x, y) > under + 0.01);
        {
            let c = Ctx { obstacles: &obstacles, stock: &stock, cutter: &cutter, pass: p, n, safe, res };
            match p.op {
                OpKind::Rough => {
                    let start = path.moves.len();
                    skipped += rough(&mut path, &c, setup, &near, deepest, &mut layer, of)?;
                    // Rings: rounded corners where the path turns hard at one depth, so the machine
                    // doesn't stop dead there. Only away from the walls, where the sliver a
                    // round leaves outside it falls to the next ring in (the stepover leaves
                    // the tool reach to spare), and rows never: their ends are at the walls.
                    if p.rings && p.stepover <= 0.45 * p.d {
                        let rho = (p.stepover / 4.0).min(1.0);
                        let room = |q: [f64; 3]| (0..8).all(|k| {
                            let t = k as f64 * std::f64::consts::FRAC_PI_4;
                            let o = [q[0] + (rho + res) * t.cos(), q[1] + (rho + res) * t.sin(), q[2]];
                            c.clear(o, o, q[2] - p.leave)
                        });
                        round_corners(&mut path.moves, start, rho, res, &|a, b| c.clear(a, b, a[2] - p.leave), &room);
                    }
                }
                OpKind::Face => {
                    let ys = rows(p.stepover);
                    let cl: Vec<Vec<f64>> = ys.iter().map(|&y| xs.iter().map(|&x| cutter.z(&obstacles, x, y) + p.leave).collect()).collect();
                    let bottom = if p.op == OpKind::Face { top(part).unwrap_or(0.0).min(0.0) } else { deepest };
                    let mut z = 0.0;
                    while z > bottom + 1e-9 {
                        z = (z - p.step_down).max(bottom);
                        setup.tell((n as f64 + z / bottom.min(-1e-9)) / of, || format!("{}: {} at Z {z:.2}", p.tool_name, crate::op_label(p.op)))?;
                        // Runs: where the tool fits at this depth and stock is still there.
                        let mut runs: Vec<(usize, [f64; 3], [f64; 3])> = Vec::new();
                        for (r, &y) in ys.iter().enumerate() {
                            let mut from = None;
                            for i in 0..=xs.len() {
                                let cut = i < xs.len() && cl[r][i] <= z + 1e-9 && cutter.z(&stock, xs[i], y) > z + 1e-3 && near(xs[i], y);
                                match (cut, from) {
                                    (true, None) => from = Some(i),
                                    (false, Some(s)) => {
                                        runs.push((r, [xs[s], y, z], [xs[i - 1], y, z]));
                                        from = None;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        // Nearest-neighbour order: from where the tool is, the run it can reach
                        // without lifting if there is one, else the closest end of any.
                        let mut down = false;
                        while !runs.is_empty() {
                            let cur = path.at();
                            let dist = |q: [f64; 3]| cur.map_or(0.0, |c| ((q[0] - c[0]).powi(2) + (q[1] - c[1]).powi(2)).sqrt());
                            let mut best: Option<(bool, f64, usize, bool)> = None; // (linked, distance, index, reversed)
                            for (k, &(_, a, b)) in runs.iter().enumerate() {
                                for (end, rev) in [(a, false), (b, true)] {
                                    let d = dist(end);
                                    let linked = down && d <= p.stepover * 1.5 + res && cur.is_some_and(|q| c.clear(q, end, z - p.leave));
                                    let better = best.is_none_or(|(bl, bd, _, _)| (linked && !bl) || (linked == bl && d < bd));
                                    if better {
                                        best = Some((linked, d, k, rev));
                                    }
                                }
                            }
                            let Some((linked, _, k, rev)) = best else { break };
                            let (_, a, b) = runs.swap_remove(k);
                            let (from, to) = if rev { (b, a) } else { (a, b) };
                            if linked {
                                path.push(false, from, layer, n);
                            } else if !path.enter(&c, &[from, to], layer) {
                                skipped += 1;
                                continue;
                            }
                            path.push(false, to, layer, n);
                            down = true;
                        }
                        layer += 1;
                    }
                }
                OpKind::Waterline => {
                    // At each level, the outline where the tool just touches the part, wherever
                    // material is still on it.
                    let ys: Vec<f64> = (0..=(sy / res).ceil() as usize).map(|j| (j as f64 * res).min(sy)).collect();
                    let cl: Vec<Vec<f64>> = ys.iter().map(|&y| xs.iter().map(|&x| cutter.z(&obstacles, x, y)).collect()).collect();
                    let top_of_part = top(part).unwrap_or(0.0).min(0.0);
                    let mut z = top_of_part;
                    while z > deepest + 1e-9 {
                        z = (z - p.step_down).max(deepest);
                        let loops = contours(&cl, &xs, &ys, z, &|x, y| cutter.z(&obstacles, x, y));
                        for (k, lp) in loops.iter().enumerate() {
                            // with a cutout, the outline is its work
                            if cutout && (outer(&loops, k) || !lp.iter().any(|q| near(q[0], q[1]))) {
                                continue;
                            }
                            // climb: the wall on the right
                            let mut lp = lp.clone();
                            orient(&mut lp, &|x, y| -cutter.z(&obstacles, x, y), res);
                            let route: Vec<[f64; 3]> = lp.iter().map(|q| [q[0], q[1], z]).collect();
                            if !route.iter().any(|q| cutter.z(&stock, q[0], q[1]) > z + 0.01) {
                                continue; // nothing left on this wall at this level
                            }
                            if !path.enter(&c, &route, layer) {
                                skipped += 1;
                                continue;
                            }
                            route[1..].iter().for_each(|&q| path.push(false, q, layer, n));
                        }
                        layer += 1;
                    }
                }
                OpKind::Drill | OpKind::Bore => {
                    let r = p.d / 2.0;
                    let mine = |h: &&Hole| if p.op == OpKind::Drill { (h.d - p.d).abs() <= 0.05 } else { h.d >= p.d + 0.1 };
                    let mut todo: Vec<&Hole> = setup.holes.iter().filter(mine).collect();
                    while !todo.is_empty() {
                        let cur = path.at().unwrap_or([0.0, 0.0, 0.0]);
                        let k = (0..todo.len()).min_by(|&a, &b| dist2(todo[a].at, cur).total_cmp(&dist2(todo[b].at, cur))).unwrap_or(0);
                        let h = todo.swap_remove(k);
                        // A through hole: a drill's point goes on past the bottom so it cuts full size.
                        let past = if p.op == OpKind::Drill { 0.3 * p.d } else { 0.0 };
                        // Through the part, with the part cut free lower down (the stock under it
                        // comes out with it): on through that too.
                        let bottom = match setup.cut_out_at {
                            Some(c) if h.bottom <= setup.floor + 0.01 && c < setup.floor => c - past,
                            _ if h.bottom <= -setup.stock[2] + 0.01 && through => h.bottom - past,
                            _ => h.bottom.max(setup.floor),
                        };
                        let ring = |rho: f64| circle(h.at, rho, 0.0, res);
                        let left = |rho: f64| ring(rho).iter().any(|q| cutter.z(&stock, q[0], q[1]) > bottom + 0.01);
                        let rho_max = h.d / 2.0 - r;
                        if !left(rho_max.max(0.0)) {
                            continue; // already cut
                        }
                        let top = (h.top + CLEARANCE).min(0.0).max(cutter.z(&stock, h.at[0] + rho_max.max(0.0), h.at[1]));
                        if p.op == OpKind::Drill {
                            // Peck: down a step, out to clear the chips, back down to just above.
                            let (x, y) = (h.at[0], h.at[1]);
                            if !path.enter(&c, &[[x, y, top]], layer) {
                                skipped += 1;
                                continue;
                            }
                            let mut z = top;
                            while z > bottom + 1e-9 {
                                if z < top {
                                    path.push(true, [x, y, z + 0.5], layer, n);
                                }
                                z = (z - p.step_down).max(bottom);
                                path.push(false, [x, y, z], layer, n);
                                path.push(true, [x, y, top + CLEARANCE], layer, n);
                            }
                        } else {
                            // Rings from the middle out, each a helix down, then round once at the
                            // bottom; the innermost close enough in that the tool covers the middle.
                            let mut rhos = vec![rho_max.max(0.0)];
                            while rhos[rhos.len() - 1] > r + 1e-9 {
                                rhos.push((rhos[rhos.len() - 1] - p.stepover).max(0.0));
                            }
                            rhos.reverse();
                            for rho in rhos {
                                let pitch = match (p.center_cutting, p.ramp_angle) {
                                    (true, _) => p.step_down,
                                    (false, Some(a)) => p.step_down.min(std::f64::consts::TAU * rho * a.to_radians().tan()),
                                    _ => 0.0,
                                };
                                if pitch <= 1e-6 {
                                    skipped += 1; // no room to helix in, and it may not plunge
                                    continue;
                                }
                                let round = circle(h.at, rho, 0.0, res);
                                let top = top.max(cutter.z(&stock, round[0][0], round[0][1]));
                                let start = [round[0][0], round[0][1], top];
                                if !path.enter(&c, &[start], layer) {
                                    skipped += 1;
                                    continue;
                                }
                                let per = round.len() - 1;
                                let mut z = top;
                                let mut i = 0;
                                while z > bottom + 1e-9 {
                                    i += 1;
                                    z = (z - pitch / per as f64).max(bottom);
                                    let q = round[i % per];
                                    path.push(false, [q[0], q[1], z], layer, n);
                                }
                                for s in 1..=per {
                                    let q = round[(i + s) % per];
                                    path.push(false, [q[0], q[1], bottom], layer, n);
                                }
                                // off the wall before lifting
                                path.push(false, [h.at[0], h.at[1], bottom], layer, n);
                                path.push(true, [h.at[0], h.at[1], top + CLEARANCE], layer, n);
                            }
                        }
                    }
                    layer += 1;
                }
                OpKind::Chamfer => {
                    let (half, tip) = ((p.angle.unwrap_or(90.0) / 2.0), p.tip_d / 2.0);
                    let k = half.to_radians().tan();
                    for cone in setup.cones.iter().filter(|cn| (cn.half_angle - half).abs() <= 1.0) {
                        let r_top = (cone.top - cone.apex) * k;
                        let r_bottom = (cone.bottom - cone.apex) * k;
                        if tip > r_bottom + 0.05 {
                            warnings.push(format!("{}: its {:.2} mm tip leaves the countersink at X{:.1} Y{:.1} short of its bottom", p.tool_name, p.tip_d, cone.at[0], cone.at[1]));
                        }
                        // the tool's flank on the cone: tip height for an offset rho from the axis
                        let tip_z = |rho: f64| cone.apex + (rho + tip) / k;
                        let reach = (p.d / 2.0 - tip).max(0.1);
                        let mut rho = 0.0;
                        let last = (r_top - p.d / 2.0).max(0.0);
                        loop {
                            let round = circle(cone.at, rho, tip_z(rho), res);
                            if !path.enter(&c, &round[..1], layer) {
                                skipped += 1;
                                break;
                            }
                            round[1..].iter().for_each(|&q| path.push(false, q, layer, n));
                            if rho >= last {
                                break;
                            }
                            rho = (rho + reach / 2.0).min(last);
                        }
                        path.push(true, [cone.at[0], cone.at[1], cone.top + CLEARANCE], layer, n);
                    }
                    layer += 1;
                }
                OpKind::Contour => {
                    // The part's outline where it meets the floor, cut level by level from the
                    // top, riding up over whatever is in the way there: the tabs.
                    // Down to where it cuts the part free: the stock's bottom when that is allowed.
                    let bottom = setup.cut_out_at.unwrap_or(setup.floor).min(setup.floor);
                    let deeper = (bottom < setup.floor - 1e-9).then(|| {
                        let v = vise_at(bottom);
                        (obstacles_at(bottom, &v), v)
                    });
                    let (obstacles, vise) = match &deeper {
                        Some((o, v)) => (o, v),
                        None => (obstacles, &vise),
                    };
                    let ys: Vec<f64> = (0..=(sy / res).ceil() as usize).map(|j| (j as f64 * res).min(sy)).collect();
                    // round the whole outline, however low its widest part lies
                    let level = under + 0.01;
                    let cl: Vec<Vec<f64>> = ys.iter().map(|&y| xs.iter().map(|&x| cutter.z(&outline, x, y)).collect()).collect();
                    let loops = contours(&cl, &xs, &ys, level, &|x, y| cutter.z(&outline, x, y));
                    let mut z = 0.0;
                    // how much of the way round, at the bottom, the vise keeps it from
                    let (mut blocked, mut round) = (0usize, 0usize);
                    while z > bottom + 1e-9 {
                        z = (z - p.step_down).max(bottom);
                        for (k, lp) in loops.iter().enumerate() {
                            if !outer(&loops, k) {
                                continue;
                            }
                            // climb: the part on the right
                            let mut lp = lp.clone();
                            orient(&mut lp, &|x, y| -cutter.z(&outline, x, y), res);
                            let route: Vec<[f64; 3]> = lp.iter().map(|q| [q[0], q[1], z.max(cutter.z(obstacles, q[0], q[1]))]).collect();
                            if z <= bottom + 1e-9 {
                                round += lp.len();
                                blocked += lp.iter().filter(|q| cutter.z(vise, q[0], q[1]) > z + 0.01).count();
                            }
                            if !route.iter().any(|q| cutter.z(&stock, q[0], q[1]) > q[2] + 0.01) {
                                continue;
                            }
                            if !path.enter(&c, &route, layer) {
                                skipped += 1;
                                continue;
                            }
                            route[1..].iter().for_each(|&q| path.push(false, q, layer, n));
                        }
                        layer += 1;
                    }
                    if blocked > 0 {
                        warnings.push(format!(
                            "{}: the cut round the part stays above the vise for {:.0}% of the way round, so it doesn't go through there: the part is too close to the jaws for a {:.2} mm tool and the {:.1} mm gap. Use wider stock, a smaller tool or a smaller gap",
                            p.tool_name,
                            100.0 * blocked as f64 / round.max(1) as f64,
                            p.d,
                            setup.vise_gap
                        ));
                    }
                }
                OpKind::Finish => {
                    // Row by row along the surface, only where material is left; short stretches
                    // of nothing to cut are ridden over, longer ones hopped. Rows run along X or
                    // Y (by default along the part's longer side, so there are fewer turns), or
                    // both over the same ground; back and forth, or each the same way.
                    let along: &[bool] = match p.rows {
                        Rows::X => &[true],
                        Rows::Y => &[false],
                        Rows::Cross => &[true, false],
                        Rows::Auto => {
                            let span = |k: usize| part.iter().flatten().map(|q| q[k]).fold(f64::INFINITY, f64::min)..=part.iter().flatten().map(|q| q[k]).fold(f64::NEG_INFINITY, f64::max);
                            let (w, h) = (span(0), span(1));
                            if w.end() - w.start() >= h.end() - h.start() { &[true] } else { &[false] }
                        }
                    };
                    for &along_x in along {
                        // u runs along a row, v across the rows
                        let (ulen, vlen) = if along_x { (sx, sy) } else { (sy, sx) };
                        let us: Vec<f64> = (0..=(ulen / res).ceil() as usize).map(|i| (i as f64 * res).min(ulen)).collect();
                        let vs: Vec<f64> = (0..=(vlen / p.stepover).ceil() as usize).map(|k| (k as f64 * p.stepover).min(vlen)).collect();
                        let surf = |u: f64, v: f64| {
                            let (x, y) = if along_x { (u, v) } else { (v, u) };
                            [x, y, cutter.z(&obstacles, x, y)]
                        };
                        for (r, &v) in vs.iter().enumerate() {
                            let row: Vec<f64> = if r % 2 == 0 || p.one_way { us.clone() } else { us.iter().rev().copied().collect() };
                            let pts: Vec<[f64; 3]> = row.iter().map(|&u| surf(u, v)).collect();
                            let steep = |q: &[f64; 3]| {
                                let g = |dx: f64, dy: f64| (cutter.z(&obstacles, q[0] + dx, q[1] + dy) - q[2]).abs() / res;
                                g(res, 0.0).max(g(-res, 0.0)).max(g(0.0, res)).max(g(0.0, -res)) > 1.0
                            };
                            let work: Vec<bool> = pts.iter().map(|q| cutter.z(&stock, q[0], q[1]) > q[2] + 0.01 && !(p.shallow_only && steep(q)) && near(q[0], q[1])).collect();
                            let gap = (2.0 * p.d / res).ceil() as usize;
                            let mut spans: Vec<(usize, usize)> = Vec::new();
                            for (i, &w) in work.iter().enumerate() {
                                if !w {
                                    continue;
                                }
                                match spans.last_mut() {
                                    Some(s) if i - s.1 <= gap => s.1 = i,
                                    _ => spans.push((i, i)),
                                }
                            }
                            for (a, b) in spans {
                                let span = &pts[a..=b];
                                // where the tool is, as (u, v)
                                let at = path.at().map(|q| if along_x { [q[0], q[1]] } else { [q[1], q[0]] });
                                let su = row[a];
                                let over = !p.one_way && at.is_some_and(|q| (q[1] - v).abs() <= p.stepover + res && (q[0] - su).abs() <= p.stepover + res);
                                if over && let Some(q) = at {
                                    // over from the last row's end, along the surface between them
                                    let k = ((v - q[1]).abs() / res).ceil().max(1.0) as usize;
                                    for s in 1..k {
                                        path.push(false, surf(su, q[1] + (v - q[1]) * s as f64 / k as f64), layer, n);
                                    }
                                    path.push(false, span[0], layer, n);
                                } else if !path.enter(&c, span, layer) {
                                    skipped += 1;
                                    continue;
                                }
                                span[1..].iter().for_each(|&q| path.push(false, q, layer, n));
                            }
                        }
                    }
                    layer += 1;
                }
            }
        }
        if skipped > 0 {
            let why = if p.center_cutting { "it could not get in" } else { "too small to ramp into; tick Centre cutting on the tool if it is one" };
            warnings.push(format!("{} ({}): {skipped} places left uncut, {why}", p.tool_name, crate::op_label(p.op)));
        }
        if let Some(cur) = path.at() {
            path.push(true, [cur[0], cur[1], safe], layer.saturating_sub(1), n);
        }
        // Take what this pass cut out of the stock, for the passes after it.
        if n + 1 < passes.len() {
            let mut prev: Option<[f64; 3]> = None;
            for m in &path.moves[start..] {
                if let (false, Some(a)) = (m.rapid, prev) {
                    let len = ((m.p[0] - a[0]).powi(2) + (m.p[1] - a[1]).powi(2)).sqrt();
                    let k = (len / res).ceil().max(1.0) as usize;
                    for s in 0..=k {
                        let t = s as f64 / k as f64;
                        cutter.stamp(&mut stock, [a[0] + (m.p[0] - a[0]) * t, a[1] + (m.p[1] - a[1]) * t, a[2] + (m.p[2] - a[2]) * t]);
                    }
                }
                prev = Some(m.p);
            }
        }
    }
    setup.tell(1.0, || "Writing G-code".into())?;
    Ok(Plan { moves: path.moves, warnings })
}

/// A stretch of a roughing layer to cut: a row, or a ring (or the part of one with material by
/// it). Rings run one way only, climb, so they are `fixed`.
struct Route {
    pts: Vec<[f64; 3]>,
    /// Round on itself, its last point its first: it can start anywhere.
    closed: bool,
    /// Rings: how many stepovers out from the walls it lies; cut from the highest down.
    level: usize,
    fixed: bool,
}

/// One region of one roughing layer: what to cut there, and the region it lies under a layer up.
struct Node {
    layer: u32,
    parent: Option<usize>,
    at: [f64; 2],
    routes: Vec<Route>,
}

/// Cells over the stock and a tool's radius round it, so rings can start outside the stock.
struct Grid {
    x0: f64,
    y0: f64,
    nx: usize,
    ny: usize,
    res: f64,
}

impl Grid {
    fn x(&self, i: usize) -> f64 {
        self.x0 + i as f64 * self.res
    }

    fn y(&self, j: usize) -> f64 {
        self.y0 + j as f64 * self.res
    }

    /// The index of the cell nearest (x, y), on the grid's edge if off it.
    fn cell(&self, x: f64, y: f64) -> usize {
        let i = ((x - self.x0) / self.res).round().clamp(0.0, (self.nx - 1) as f64) as usize;
        let j = ((y - self.y0) / self.res).round().clamp(0.0, (self.ny - 1) as f64) as usize;
        j * self.nx + i
    }

    /// `v` (one value a cell, in rows of `nx`) between cells, bilinear.
    fn sample(&self, v: &[f64], x: f64, y: f64) -> f64 {
        let fx = ((x - self.x0) / self.res).clamp(0.0, (self.nx - 1) as f64);
        let fy = ((y - self.y0) / self.res).clamp(0.0, (self.ny - 1) as f64);
        let (i, j) = ((fx.floor() as usize).min(self.nx.saturating_sub(2)), (fy.floor() as usize).min(self.ny.saturating_sub(2)));
        let (tx, ty) = (fx - i as f64, fy - j as f64);
        let at = |i: usize, j: usize| v[j.min(self.ny - 1) * self.nx + i.min(self.nx - 1)];
        let a = at(i, j) * (1.0 - tx) + at(i + 1, j) * tx;
        let b = at(i, j + 1) * (1.0 - tx) + at(i + 1, j + 1) * tx;
        a * (1.0 - ty) + b * ty
    }

    /// `v` as rows, for [`contours`].
    fn rows(&self, v: &[f64]) -> Vec<Vec<f64>> {
        v.chunks(self.nx).map(|r| r.to_vec()).collect()
    }
}

/// Z-level roughing, layer by layer from the top: rows across the stock, or rings round the walls
/// (see [`rings`]). Each layer splits into the separate regions the tool can get round at its
/// depth, and these are cut depth first: a region, then all that lies under it, then the next,
/// so one pocket is taken down to its floor before the tool goes over to another. The feed eases
/// off where more of the tool is in material than the stepover puts there. Returns the places
/// left uncut.
fn rough(path: &mut Path, c: &Ctx, setup: &Setup, near: &dyn Fn(f64, f64) -> bool, deepest: f64, layer: &mut u32, of: f64) -> Result<usize, String> {
    let (p, res) = (c.pass, c.res);
    let [sx, sy, _] = setup.stock;
    let e = p.d / 2.0 + 2.0 * res;
    let g = Grid { x0: -e, y0: -e, nx: ((sx + 2.0 * e) / res).ceil() as usize + 1, ny: ((sy + 2.0 * e) / res).ceil() as usize + 1, res };
    let xy = |k: usize| (g.x(k % g.nx), g.y(k / g.nx));
    // Where the tool's tip may go at each cell, and how high the material it would touch there
    // stands (none away from the part when the passes keep near it).
    let cl: Vec<f64> = (0..g.nx * g.ny).map(|k| { let (x, y) = xy(k); c.cutter.z(c.obstacles, x, y) + p.leave }).collect();
    let material: Vec<f64> = (0..g.nx * g.ny).map(|k| { let (x, y) = xy(k); if near(x, y) { c.cutter.z(c.stock, x, y) } else { f64::NEG_INFINITY } }).collect();
    // Rows: as far apart as the stepover, on the stock's own columns.
    let xs: Vec<f64> = (0..=(sx / res).ceil() as usize).map(|i| (i as f64 * res).min(sx)).collect();
    let ys: Vec<f64> = (0..=(sy / p.stepover).ceil() as usize).map(|k| (k as f64 * p.stepover).min(sy)).collect();
    let row_cl: Vec<Vec<f64>> = if p.rings { Vec::new() } else { ys.iter().map(|&y| xs.iter().map(|&x| c.cutter.z(c.obstacles, x, y) + p.leave).collect()).collect() };

    let mut nodes: Vec<Node> = Vec::new();
    // each cell's node a layer up, usize::MAX where the tool did not fit
    let mut above: Option<Vec<usize>> = None;
    let mut z = 0.0;
    while z > deepest + 1e-9 {
        z = (z - p.step_down).max(deepest);
        setup.tell((c.n as f64 + z / deepest.min(-1e-9)) / of, || format!("{}: {} at Z {z:.2}", p.tool_name, crate::op_label(p.op)))?;
        let free: Vec<bool> = cl.iter().map(|&v| v <= z + 1e-9).collect();
        let (labels, count) = regions(&free, g.nx, g.ny);
        let base = nodes.len();
        nodes.extend((0..count).map(|_| Node { layer: *layer, parent: None, at: [0.0; 2], routes: Vec::new() }));
        let mut seen = vec![false; count];
        for (k, &l) in labels.iter().enumerate() {
            if l == usize::MAX || seen[l] {
                continue;
            }
            seen[l] = true;
            let (x, y) = xy(k);
            nodes[base + l].at = [x, y];
            // a region at this depth lies wholly inside one a layer up: the tool fitted there too
            nodes[base + l].parent = above.as_ref().map(|a| a[k]).filter(|&u| u != usize::MAX);
        }
        let routes = if p.rings {
            rings(c, &g, &cl, &material, &free, z, setup.stock)
        } else {
            // Runs: where the tool fits at this depth and stock is still there.
            let mut runs = Vec::new();
            for (r, &y) in ys.iter().enumerate() {
                let mut from = None;
                for i in 0..=xs.len() {
                    let cut = i < xs.len() && row_cl[r][i] <= z + 1e-9 && c.cutter.z(c.stock, xs[i], y) > z + 1e-3 && near(xs[i], y);
                    match (cut, from) {
                        (true, None) => from = Some(i),
                        (false, Some(s)) => {
                            runs.push(Route { pts: vec![[xs[s], y, z], [xs[i - 1], y, z]], closed: false, level: 0, fixed: false });
                            from = None;
                        }
                        _ => {}
                    }
                }
            }
            runs
        };
        for r in routes {
            // its region: where the tool fits at any of its points
            let l = r.pts.iter().map(|q| labels[g.cell(q[0], q[1])]).find(|&l| l != usize::MAX);
            if let Some(l) = l {
                nodes[base + l].routes.push(r);
            }
        }
        above = Some(labels.iter().map(|&l| if l == usize::MAX { l } else { base + l }).collect());
        *layer += 1;
    }

    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for (k, nd) in nodes.iter().enumerate() {
        match nd.parent {
            Some(u) => kids[u].push(k),
            None => roots.push(k),
        }
    }
    let mut live = c.stock.copy();
    let nominal = nominal_share(c.cutter, p.stepover, step(c), res);
    let mut upto = path.moves.len();
    let mut skipped = 0;
    // Depth first: of the regions still to do at a level, the nearest, then all under it.
    let mut todo = vec![roots];
    while let Some(top) = todo.last_mut() {
        if top.is_empty() {
            todo.pop();
            continue;
        }
        let cur = path.at().unwrap_or([0.0; 3]);
        let rep = |id: usize| nodes[id].routes.first().map_or(nodes[id].at, |r| [r.pts[0][0], r.pts[0][1]]);
        let k = (0..top.len()).min_by(|&a, &b| dist2(rep(top[a]), cur).total_cmp(&dist2(rep(top[b]), cur))).unwrap_or(0);
        let id = top.swap_remove(k);
        let routes = std::mem::take(&mut nodes[id].routes);
        skipped += cut_routes(path, c, &mut live, &mut upto, routes, nodes[id].layer, nominal);
        todo.push(std::mem::take(&mut kids[id]));
    }
    Ok(skipped)
}

/// The routes of one roughing layer at `z` as rings: lines at whole stepovers from the walls
/// (where the tool may not go at this depth), cut from the farthest in towards the walls, so each
/// takes one stepover of material and the tool is never buried. Where they run off the stock the
/// tool comes in from outside it. With no walls at this depth (above the part) the stock's edges
/// a tool's radius out stand in for them, and the rings work from the middle out. Each runs with
/// the walls on its right: climb milling, with the spindle turning clockwise.
fn rings(c: &Ctx, g: &Grid, cl: &[f64], material: &[f64], free: &[bool], z: f64, stock: [f64; 3]) -> Vec<Route> {
    let (p, res) = (c.pass, c.res);
    let r = p.d / 2.0;
    let has = |k: usize| free[k] && material[k] > z + 1e-3;
    if !(0..free.len()).any(has) {
        return Vec::new();
    }
    let mut wall: Vec<bool> = free.iter().map(|f| !f).collect();
    let open = !wall.iter().any(|w| *w);
    if open {
        for (k, w) in wall.iter_mut().enumerate() {
            let (x, y) = (g.x(k % g.nx), g.y(k / g.nx));
            *w = x < -r + 1e-9 || y < -r + 1e-9 || x > stock[0] + r - 1e-9 || y > stock[1] + r - 1e-9;
        }
    }
    let dist = edt(&wall, g.nx, g.ny, res);
    // Out to where the farthest material still lies within the tool's reach of the last ring.
    let dmax = (0..free.len()).filter(|&k| has(k)).map(|k| dist[k]).fold(0.0, f64::max);
    let top_k = ((dmax - r).max(0.0) / p.stepover).ceil() as usize;
    let xs: Vec<f64> = (0..g.nx).map(|i| g.x(i)).collect();
    let ys: Vec<f64> = (0..g.ny).map(|j| g.y(j)).collect();
    let neg = g.rows(&dist.iter().map(|d| -d).collect::<Vec<_>>());
    let wet = |q: &[f64; 2]| material[g.cell(q[0], q[1])] > z + 1e-3;
    let mut out = Vec::new();
    for k in (0..=top_k).rev() {
        let loops = if k == 0 {
            if open {
                continue;
            }
            // at the walls themselves: where the tool just touches, found on the part
            contours(&g.rows(cl), &xs, &ys, z, &|x, y| c.cutter.z(c.obstacles, x, y) + p.leave)
        } else {
            let d = k as f64 * p.stepover;
            contours(&neg, &xs, &ys, -d, &|x, y| -g.sample(&dist, x, y))
        };
        for mut lp in loops {
            orient(&mut lp, &|x, y| g.sample(&dist, x, y), res);
            let closed = lp.len() > 3 && (lp[0][0] - lp[lp.len() - 1][0]).abs() < 1e-6 && (lp[0][1] - lp[lp.len() - 1][1]).abs() < 1e-6;
            for (piece, whole) in pieces(&lp, closed, &wet) {
                out.push(Route { pts: piece.iter().map(|q| [q[0], q[1], z]).collect(), closed: whole, level: k, fixed: true });
            }
        }
    }
    out
}

/// The stretches of `lp` where `wet` holds, each with one point more at either end so the tool
/// starts and ends them clear of material; a closed loop wet all round comes back whole (true).
fn pieces(lp: &[[f64; 2]], closed: bool, wet: &dyn Fn(&[f64; 2]) -> bool) -> Vec<(Vec<[f64; 2]>, bool)> {
    let pts = if closed { &lp[..lp.len() - 1] } else { lp };
    let n = pts.len();
    let w: Vec<bool> = pts.iter().map(wet).collect();
    if n < 2 || !w.iter().any(|b| *b) {
        return Vec::new();
    }
    if closed && w.iter().all(|b| *b) {
        return vec![(lp.to_vec(), true)];
    }
    // From a dry point all the way round, or along from the start.
    let (s, len) = if closed { (w.iter().position(|b| !b).unwrap_or(0), n) } else { (0, n) };
    let at = |i: usize| if closed { (s + i) % n } else { i };
    let mut out = Vec::new();
    let mut i = 0;
    while i < len {
        if !w[at(i)] {
            i += 1;
            continue;
        }
        let a = i;
        while i < len && w[at(i)] {
            i += 1;
        }
        let from = if a > 0 || closed { a.saturating_sub(1) } else { a };
        let to = if i < len { i } else if closed { len } else { len - 1 };
        let piece: Vec<[f64; 2]> = (from..=to).map(|k| pts[at(k)]).collect();
        if piece.len() >= 2 {
            out.push((piece, false));
        }
    }
    out
}

/// Turns `lp` round if need be so that what lies nearer the walls (lower `depth`) is on its right.
fn orient(lp: &mut [[f64; 2]], depth: &dyn Fn(f64, f64) -> f64, h: f64) {
    let mut vote = 0.0;
    for w in lp.windows(2).step_by((lp.len() / 16).max(1)) {
        let t = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
        let len = (t[0] * t[0] + t[1] * t[1]).sqrt();
        if len < 1e-9 {
            continue;
        }
        let right = [t[1] / len * h, -t[0] / len * h];
        let m = [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0];
        vote += depth(m[0] + right[0], m[1] + right[1]) - depth(m[0] - right[0], m[1] - right[1]);
    }
    if vote > 0.0 {
        lp.reverse();
    }
}

/// Labels the 4-connected regions of `free` cells: each cell's region, usize::MAX where not free,
/// and how many there are.
fn regions(free: &[bool], nx: usize, ny: usize) -> (Vec<usize>, usize) {
    let mut label = vec![usize::MAX; free.len()];
    let mut count = 0;
    let mut stack = Vec::new();
    for s in 0..free.len() {
        if !free[s] || label[s] != usize::MAX {
            continue;
        }
        label[s] = count;
        stack.push(s);
        while let Some(k) = stack.pop() {
            let (i, j) = (k % nx, k / nx);
            let mut go = |m: usize| {
                if free[m] && label[m] == usize::MAX {
                    label[m] = count;
                    stack.push(m);
                }
            };
            if i > 0 {
                go(k - 1);
            }
            if i + 1 < nx {
                go(k + 1);
            }
            if j > 0 {
                go(k - nx);
            }
            if j + 1 < ny {
                go(k + nx);
            }
        }
        count += 1;
    }
    (label, count)
}

/// Each cell's distance to the nearest `wall` cell, mm: the exact Euclidean transform
/// (Felzenszwalb and Huttenlocher), by columns then rows.
fn edt(wall: &[bool], nx: usize, ny: usize, res: f64) -> Vec<f64> {
    const FAR: f64 = 1e12;
    fn pass(f: &[f64], out: &mut [f64]) {
        let n = f.len();
        let (mut v, mut zb) = (vec![0usize; n], vec![0.0f64; n + 1]);
        let mut k = 0;
        zb[0] = f64::NEG_INFINITY;
        zb[1] = f64::INFINITY;
        for q in 1..n {
            let s = loop {
                let r = v[k];
                let s = ((f[q] + (q * q) as f64) - (f[r] + (r * r) as f64)) / (2 * q - 2 * r) as f64;
                if s <= zb[k] && k > 0 {
                    k -= 1;
                } else {
                    break s;
                }
            };
            k += 1;
            v[k] = q;
            zb[k] = s;
            zb[k + 1] = f64::INFINITY;
        }
        k = 0;
        for (q, o) in out.iter_mut().enumerate() {
            while zb[k + 1] < q as f64 {
                k += 1;
            }
            let r = v[k];
            *o = (q as f64 - r as f64).powi(2) + f[r];
        }
    }
    let mut d: Vec<f64> = wall.iter().map(|&w| if w { 0.0 } else { FAR }).collect();
    let (mut col, mut out) = (vec![0.0; ny], vec![0.0; ny]);
    for i in 0..nx {
        (0..ny).for_each(|j| col[j] = d[j * nx + i]);
        pass(&col, &mut out);
        (0..ny).for_each(|j| d[j * nx + i] = out[j]);
    }
    let mut row = vec![0.0; nx];
    for j in 0..ny {
        pass(&d[j * nx..(j + 1) * nx], &mut row);
        d[j * nx..(j + 1) * nx].copy_from_slice(&row);
    }
    d.iter().map(|v| v.sqrt() * res).collect()
}

/// Cut one region's routes: rings from the outermost in, each level nearest first, linked without
/// lifting where the way to the next is short and clear.
fn cut_routes(path: &mut Path, c: &Ctx, live: &mut Heightmap, upto: &mut usize, mut routes: Vec<Route>, layer: u32, nominal: f64) -> usize {
    let p = c.pass;
    routes.sort_by_key(|r| std::cmp::Reverse(r.level));
    let mut skipped = 0;
    let mut down = false;
    while !routes.is_empty() {
        let level = routes[0].level;
        let here = routes.iter().take_while(|r| r.level == level).count();
        let cur = path.at();
        let dist = |q: [f64; 3]| cur.map_or(0.0, |c| ((q[0] - c[0]).powi(2) + (q[1] - c[1]).powi(2)).sqrt());
        let mut best: Option<(bool, f64, usize, usize, bool)> = None; // (linked, distance, route, start, reversed)
        for (k, r) in routes[..here].iter().enumerate() {
            let starts = if r.closed {
                vec![((0..r.pts.len()).min_by(|&a, &b| dist(r.pts[a]).total_cmp(&dist(r.pts[b]))).unwrap_or(0), false)]
            } else if r.fixed {
                vec![(0, false)]
            } else {
                vec![(0, false), (r.pts.len() - 1, true)]
            };
            for (i, rev) in starts {
                let q = r.pts[i];
                let d = dist(q);
                let linked = down && d <= p.stepover * 1.5 + c.res && cur.is_some_and(|a| c.clear(a, q, q[2] - p.leave));
                if best.is_none_or(|(bl, bd, ..)| (linked && !bl) || (linked == bl && d < bd)) {
                    best = Some((linked, d, k, i, rev));
                }
            }
        }
        let Some((linked, _, k, i, rev)) = best else { break };
        let r = routes.remove(k);
        let route: Vec<[f64; 3]> = if r.closed {
            let ring = &r.pts[..r.pts.len() - 1];
            let i = i % ring.len();
            let mut v: Vec<[f64; 3]> = ring[i..].iter().chain(&ring[..i]).copied().collect();
            v.push(v[0]);
            v
        } else if rev {
            r.pts.iter().rev().copied().collect()
        } else {
            r.pts
        };
        if linked {
            cut_to(path, c, live, upto, route[0], layer, nominal);
        } else {
            // in over what is really left, this pass's own cuts taken out
            let now = Ctx { stock: &*live, ..*c };
            if !path.enter(&now, &route, layer) {
                skipped += 1;
                continue;
            }
        }
        for &q in &route[1..] {
            cut_to(path, c, live, upto, q, layer, nominal);
        }
        down = true;
    }
    skipped
}

/// Cut from where the tool is to `to`, keeping `live` (the stock as this pass leaves it) up to
/// date and easing the feed wherever more of the tool's leading half meets material than the
/// pass's stepover would put there (`nominal`): a full-width slot, a corner.
fn cut_to(path: &mut Path, c: &Ctx, live: &mut Heightmap, upto: &mut usize, to: [f64; 3], layer: u32, nominal: f64) {
    // what the tool did since the last cut here (getting in), into the map first
    for k in (*upto).max(1)..path.moves.len() {
        if !path.moves[k].rapid {
            stamp_line(c.cutter, live, path.moves[k - 1].p, path.moves[k].p, c.res);
        }
    }
    let Some(from) = path.at() else {
        path.push(false, to, layer, c.n);
        *upto = path.moves.len();
        return;
    };
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        path.feed = 1.0;
        path.push(false, to, layer, c.n);
        stamp_line(c.cutter, live, from, to, c.res);
        *upto = path.moves.len();
        return;
    }
    let k = (len / step(c)).ceil() as usize;
    let mut last = from;
    for s in 1..=k {
        let t = s as f64 / k as f64;
        let q = [from[0] + dx * t, from[1] + dy * t, from[2] + (to[2] - from[2]) * t];
        path.feed = feed_for(engaged(c.cutter, live, last, q), nominal);
        path.push(false, q, layer, c.n);
        stamp_line(c.cutter, live, last, q, c.res);
        last = q;
    }
    path.feed = 1.0;
    *upto = path.moves.len();
}

/// How far apart [`cut_to`] looks at what the tool meets.
fn step(c: &Ctx) -> f64 {
    c.res.max(c.pass.d / 8.0)
}

/// Moving from a to b: of the ground the tool newly sweeps (under it at b, not at a), the share
/// with material on it in `live`: about the stepover over the diameter cutting along a wall, all
/// of it in a slot.
fn engaged(cutter: &Cutter, live: &Heightmap, a: [f64; 3], b: [f64; 3]) -> f64 {
    let (i, j) = live.cell(b[0], b[1]);
    let (mut new, mut hit) = (0usize, 0usize);
    for &(di, dj, drop) in &cutter.kernel {
        let (x, y) = (live.lo[0] + (i + di) as f64 * live.res, live.lo[1] + (j + dj) as f64 * live.res);
        if (x - a[0]).powi(2) + (y - a[1]).powi(2) <= cutter.reach * cutter.reach {
            continue;
        }
        new += 1;
        if live.at(i + di, j + dj) > b[2] + drop + 1e-3 {
            hit += 1;
        }
    }
    if new == 0 { 0.0 } else { hit as f64 / new as f64 }
}

/// The share [`engaged`] gives moving `step` along a wall of material `stepover` in.
fn nominal_share(cutter: &Cutter, stepover: f64, step: f64, res: f64) -> f64 {
    let (mut new, mut hit) = (0usize, 0usize);
    for &(di, dj, _) in &cutter.kernel {
        let (x, y) = (di as f64 * res + step, dj as f64 * res);
        if x * x + y * y <= cutter.reach * cutter.reach {
            continue;
        }
        new += 1;
        if y >= cutter.reach - stepover {
            hit += 1;
        }
    }
    hit as f64 / new.max(1) as f64
}

/// The share of the feed rate for a cut meeting `share` of material where `nominal` is what the
/// pass's numbers are for: full feed up to a little over it, then down with the square root (a
/// full slot at 40% stepover comes to about 60%), never under 60%, in steps of 5%.
fn feed_for(share: f64, nominal: f64) -> f64 {
    if share <= nominal * 1.15 + 1e-9 {
        return 1.0;
    }
    let f = (nominal / share).sqrt().max(0.6);
    (f * 20.0).floor() / 20.0
}

/// Cut `live` down along the tool going straight from a to b.
fn stamp_line(cutter: &Cutter, live: &mut Heightmap, a: [f64; 3], b: [f64; 3], res: f64) {
    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let k = (len / res).ceil().max(1.0) as usize;
    for s in 0..=k {
        let t = s as f64 / k as f64;
        cutter.stamp(live, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]);
    }
}

/// Each sharp turn (45° or more) between two cutting moves at one depth, from `from` on, cut as an
/// arc of radius `rho` tangent to both, where both are long enough for it, `room` passes the
/// corner and `ok` every piece of the arc. The arc cuts inside the corner, so it never reaches further than the corner.
fn round_corners(moves: &mut Vec<Move>, from: usize, rho: f64, res: f64, ok: &dyn Fn([f64; 3], [f64; 3]) -> bool, room: &dyn Fn([f64; 3]) -> bool) {
    if rho < res / 2.0 || moves.len() < from + 3 {
        return;
    }
    let mut out: Vec<Move> = moves[..from + 1].to_vec();
    for idx in from + 1..moves.len() {
        let m = moves[idx];
        let rounded = (|| {
            let next = moves.get(idx + 1)?;
            let prev = moves[idx - 1];
            if m.rapid || next.rapid || m.pass != next.pass || m.layer != next.layer || (prev.p[2] - m.p[2]).abs() > 1e-6 || (next.p[2] - m.p[2]).abs() > 1e-6 {
                return None;
            }
            let (a, b, q) = (prev.p, m.p, next.p);
            let (l1, l2) = (((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt(), ((q[0] - b[0]).powi(2) + (q[1] - b[1]).powi(2)).sqrt());
            if l1 < 1e-9 || l2 < 1e-9 {
                return None;
            }
            let u = [(b[0] - a[0]) / l1, (b[1] - a[1]) / l1];
            let v = [(q[0] - b[0]) / l2, (q[1] - b[1]) / l2];
            let turn = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0).acos();
            if turn < 45f64.to_radians() || turn > 179f64.to_radians() || !room(b) {
                return None;
            }
            let t = rho * (turn / 2.0).tan();
            if t > 0.45 * l1.min(l2) {
                return None;
            }
            let left = u[0] * v[1] - u[1] * v[0] > 0.0;
            let nrm = if left { [-u[1], u[0]] } else { [u[1], -u[0]] };
            let p1 = [b[0] - u[0] * t, b[1] - u[1] * t];
            let centre = [p1[0] + nrm[0] * rho, p1[1] + nrm[1] * rho];
            let a0 = (p1[1] - centre[1]).atan2(p1[0] - centre[0]);
            let steps = ((turn / 15f64.to_radians()).ceil() as usize).max(2);
            let sign = if left { 1.0 } else { -1.0 };
            let arc: Vec<[f64; 3]> = (0..=steps)
                .map(|s| {
                    let ang = a0 + sign * turn * s as f64 / steps as f64;
                    [centre[0] + rho * ang.cos(), centre[1] + rho * ang.sin(), b[2]]
                })
                .collect();
            arc.windows(2).all(|w| ok(w[0], w[1])).then_some(arc)
        })();
        match rounded {
            Some(arc) => out.extend(arc.into_iter().map(|p| Move { p, ..m })),
            None => out.push(m),
        }
    }
    *moves = out;
}

fn dist2(a: [f64; 2], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

/// A closed circle round `c` at height `z`, its first point repeated at the end.
fn circle(c: [f64; 2], rho: f64, z: f64, res: f64) -> Vec<[f64; 3]> {
    let n = if rho < 1e-9 { 1 } else { ((std::f64::consts::TAU * rho / res.min(0.5)).ceil() as usize).max(12) };
    (0..=n).map(|i| {
        let t = i as f64 / n as f64 * std::f64::consts::TAU;
        [c[0] + rho * t.cos(), c[1] + rho * t.sin(), z]
    }).collect()
}

/// Whether loop `k` lies inside none of the others.
fn outer(loops: &[Vec<[f64; 2]>], k: usize) -> bool {
    let p = loops[k][0];
    !loops.iter().enumerate().any(|(j, l)| j != k && inside(l, p))
}

/// Point in polygon, by crossings.
fn inside(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut odd = false;
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// Closed outlines where `cl` (rows at `ys`, columns at `xs`) crosses `z`: marching squares,
/// chained into polylines, each closed loop ending on its start. Each crossing is found on `f`
/// itself by bisection, ending on the side at or under `z`: a wall that rises within a cell is
/// not cut into, as straight interpolation would.
fn contours(cl: &[Vec<f64>], xs: &[f64], ys: &[f64], z: f64, f: &dyn Fn(f64, f64) -> f64) -> Vec<Vec<[f64; 2]>> {
    use std::collections::HashMap;
    let key = |p: [f64; 2]| ((p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64);
    let mut segs: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for j in 0..ys.len().saturating_sub(1) {
        for i in 0..xs.len().saturating_sub(1) {
            // corners counter-clockwise from bottom-left; above = blocked at this level
            let c = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let v: Vec<f64> = c.iter().map(|&(a, b)| cl[b][a] - z).collect();
            let pt = |k: usize| [xs[c[k].0], ys[c[k].1]];
            let cross = |a: usize, b: usize| {
                // free: at or under z; blocked: above
                let (mut free, mut blocked) = if v[a] > 0.0 { (pt(b), pt(a)) } else { (pt(a), pt(b)) };
                for _ in 0..8 {
                    let m = [(free[0] + blocked[0]) / 2.0, (free[1] + blocked[1]) / 2.0];
                    if f(m[0], m[1]) > z { blocked = m } else { free = m }
                }
                free
            };
            let edges: Vec<[f64; 2]> = (0..4).filter(|&k| (v[k] > 0.0) != (v[(k + 1) % 4] > 0.0)).map(|k| cross(k, (k + 1) % 4)).collect();
            match edges.len() {
                2 => segs.push((edges[0], edges[1])),
                4 => {
                    segs.push((edges[0], edges[1]));
                    segs.push((edges[2], edges[3]));
                }
                _ => {}
            }
        }
    }
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (k, s) in segs.iter().enumerate() {
        at.entry(key(s.0)).or_default().push(k);
        at.entry(key(s.1)).or_default().push(k);
    }
    let mut used = vec![false; segs.len()];
    let mut out = Vec::new();
    for k in 0..segs.len() {
        if used[k] {
            continue;
        }
        used[k] = true;
        let mut line = vec![segs[k].0, segs[k].1];
        loop {
            let end = line[line.len() - 1];
            let next = at.get(&key(end)).and_then(|v| v.iter().copied().find(|&m| !used[m]));
            let Some(m) = next else { break };
            used[m] = true;
            let (a, b) = segs[m];
            line.push(if key(a) == key(end) { b } else { a });
        }
        if line.len() > 2 {
            out.push(line);
        }
    }
    out
}

/// What the strategy needs to know of a part.
pub struct Shape {
    /// Share of the part's upward-facing area that slopes (neither flat nor vertical).
    pub sloped: f64,
}

pub fn shape(part: &[Tri]) -> Shape {
    let (mut up, mut sloped) = (0.0, 0.0);
    for [a, b, c] in part {
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if area < 1e-12 {
            continue;
        }
        let nz = n[2] / area;
        if nz > 0.02 {
            up += area;
            if nz < 0.995 {
                sloped += area;
            }
        }
    }
    Shape { sloped: if up > 0.0 { sloped / up } else { 0.0 } }
}

/// Share of the stock's area where a cutter of this shape cannot get within `tol` of the part's
/// surface (narrow slots, inside corners, fine detail). For a flat, only level spots count: on a
/// slope every flat leaves steps, and that is the finish's work, not a smaller flat's.
pub fn unreached(part: &[Tri], avoid: &[Tri], setup: &Setup, kind: ToolKind, d: f64, tol: f64) -> f64 {
    let res = setup.res.max(0.4);
    let (lo, hi) = grid(setup.stock, d, res);
    let surface = Heightmap::of(part, lo, hi, res, setup.floor);
    let mut solid = part.to_vec();
    solid.extend_from_slice(avoid);
    let obstacles = Heightmap::of(&solid, lo, hi, res, setup.floor);
    let cutter = Cutter::new(kind, d, res);
    let (mut total, mut missed) = (0usize, 0usize);
    let mut y = 0.0;
    while y <= setup.stock[1] {
        let mut x = 0.0;
        while x <= setup.stock[0] {
            let (i, j) = surface.cell(x, y);
            let h = surface.at(i, j);
            let level = kind != ToolKind::Flat || [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(di, dj)| (surface.at(i + di, j + dj) - h).abs() < 0.05 * res);
            if !level {
                x += res;
                continue;
            }
            total += 1;
            if cutter.z(&obstacles, x, y) > h + tol {
                missed += 1;
            }
            x += res;
        }
        y += res;
    }
    missed as f64 / total.max(1) as f64
}

/// A face of the part as it lies now, to put up for machining.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Face {
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
}

impl Face {
    /// Its name, as in "the left side up".
    pub fn name(self) -> &'static str {
        match self {
            Face::Top => "top",
            Face::Bottom => "bottom",
            Face::Front => "front",
            Face::Back => "back",
            Face::Left => "left side",
            Face::Right => "right side",
        }
    }

    /// The face up along `axis` (0 X, 1 Y, 2 Z), on its plus side or its minus side.
    fn of(axis: usize, plus: bool) -> Face {
        [[Face::Left, Face::Right], [Face::Front, Face::Back], [Face::Bottom, Face::Top]][axis][usize::from(plus)]
    }

    /// The quarter or half turn, about X or Y, that brings this face up: (axis, degrees).
    pub fn turn(self) -> Option<(usize, f64)> {
        match self {
            Face::Top => None,
            Face::Bottom => Some((0, 180.0)),
            Face::Front => Some((0, -90.0)),
            Face::Back => Some((0, 90.0)),
            Face::Left => Some((1, 90.0)),
            Face::Right => Some((1, -90.0)),
        }
    }
}

/// How the part looks along one axis, from both ends: what a cutter can't reach from each, or
/// from both, and how flat each end is to sit on.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisView {
    /// mm³ out of a cutter's reach working from the plus end only, the minus end only, and both.
    pub hidden_plus: f64,
    pub hidden_minus: f64,
    pub hidden_both: f64,
    /// Share of the part's outline lying flat on the plus end and on the minus end.
    pub flat_plus: f64,
    pub flat_minus: f64,
    /// Openings right through the part along this axis, closed round by the part: (equivalent
    /// diameter mm, centre in the part's frame).
    pub openings: Vec<(f64, [f64; 3])>,
}

/// The part looked at along X, Y and Z, for which face to put up first.
#[derive(Clone, Debug, PartialEq)]
pub struct Views {
    pub volume: f64,
    pub axes: [AxisView; 3],
}

/// Looks along each axis at the part: from each end, what a 3-axis cutter can't reach (under
/// overhangs), how flat that end is, and the openings right through it.
pub fn views(part: &[Tri]) -> Option<Views> {
    let (lo, hi) = part.iter().flatten().fold(None, |b: Option<([f64; 3], [f64; 3])>, p| {
        let (mut l, mut h) = b.unwrap_or((*p, *p));
        (0..3).for_each(|k| (l[k], h[k]) = (l[k].min(p[k]), h[k].max(p[k])));
        Some((l, h))
    })?;
    let volume = part.iter().map(|[a, b, c]| a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])).sum::<f64>().abs() / 6.0;
    let res = ((0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max) / 160.0).max(0.05);
    let axis = |k: usize| -> AxisView {
        // turned so axis k points up: a cyclic swap of the coordinates
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        let up: Vec<Tri> = part.iter().map(|t| t.map(|p| [p[u], p[v], p[k]])).collect();
        let down: Vec<Tri> = part.iter().map(|t| t.map(|p| [p[u], p[v], -p[k]])).collect();
        let (l2, h2) = ([lo[u] - res, lo[v] - res], [hi[u] + res, hi[v] + res]);
        let top = Heightmap::of(&up, l2, h2, res, f64::NEG_INFINITY);
        let under = Heightmap::of(&down, l2, h2, res, f64::NEG_INFINITY);
        let (zmin, zmax, a) = (lo[k], hi[k], res * res);
        let (mut plus, mut minus, mut both, mut fp, mut fm, mut n) = (0.0, 0.0, 0.0, 0usize, 0usize, 0usize);
        for (t, b) in top.h.iter().zip(&under.h) {
            if *t == f64::NEG_INFINITY {
                continue;
            }
            let b = -b;
            n += 1;
            plus += (t - zmin) * a;
            minus += (zmax - b) * a;
            both += (t - b) * a;
            fp += usize::from(*t >= zmax - 0.2);
            fm += usize::from(b <= zmin + 0.2);
        }
        // openings: empty cells the outside can't reach without crossing the part
        let (nx, ny) = (top.nx, top.ny);
        let empty = |i: usize, j: usize| top.h[j * nx + i] == f64::NEG_INFINITY;
        let mut seen = vec![false; nx * ny];
        let fill = |start: (usize, usize), seen: &mut Vec<bool>| -> (Vec<(usize, usize)>, bool) {
            let (mut cells, mut stack, mut open) = (Vec::new(), vec![start], false);
            seen[start.1 * nx + start.0] = true;
            while let Some((i, j)) = stack.pop() {
                cells.push((i, j));
                open |= i == 0 || j == 0 || i + 1 == nx || j + 1 == ny;
                for (di, dj) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                    let (x, y) = (i as i64 + di, j as i64 + dj);
                    if x < 0 || y < 0 || x >= nx as i64 || y >= ny as i64 {
                        continue;
                    }
                    let (x, y) = (x as usize, y as usize);
                    if empty(x, y) && !seen[y * nx + x] {
                        seen[y * nx + x] = true;
                        stack.push((x, y));
                    }
                }
            }
            (cells, open)
        };
        let mut openings = Vec::new();
        for j in 0..ny {
            for i in 0..nx {
                if !empty(i, j) || seen[j * nx + i] {
                    continue;
                }
                let (cells, open) = fill((i, j), &mut seen);
                if open || cells.len() < 3 {
                    continue;
                }
                let area = cells.len() as f64 * a;
                let (cu, cv) = cells.iter().fold((0.0, 0.0), |(x, y), &(i, j)| (x + i as f64, y + j as f64));
                let c = [l2[0] + res * cu / cells.len() as f64, l2[1] + res * cv / cells.len() as f64];
                let mut at = [0.0; 3];
                (at[u], at[v], at[k]) = (c[0], c[1], (zmin + zmax) / 2.0);
                openings.push((2.0 * (area / std::f64::consts::PI).sqrt(), at));
            }
        }
        let share = |f: usize| f as f64 / n.max(1) as f64;
        AxisView { hidden_plus: (plus - volume).max(0.0), hidden_minus: (minus - volume).max(0.0), hidden_both: (both - volume).max(0.0), flat_plus: share(fp), flat_minus: share(fm), openings }
    };
    Some(Views { volume, axes: [axis(0), axis(1), axis(2)] })
}

/// What to put up first, and why: a face to turn up (none to leave it as it is), the reason,
/// and whether to go two-sided.
#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub face: Option<Face>,
    pub why: String,
    pub two_sided: Option<bool>,
}

/// Which way up to machine the part, from how it looks along each axis: two-sided, the flatter
/// end first, so it sits flat while the other end's detail is cut; one-sided, the face the cutter
/// reaches the most of from. Empty: it is fine as it lies. Openings running sideways are not
/// for turning the part: setups of their own cut them (see `setups`).
pub fn advise(v: &Views, two_sided: bool) -> Vec<Advice> {
    sides(v, two_sided).into_iter().collect()
}

/// Which way up for the top-down work: see [`advise`].
fn sides(v: &Views, two_sided: bool) -> Option<Advice> {
    let cc = |mm3: f64| mm3 / 1000.0;
    // what is too small to matter: some of the heightmap's own error
    let tol = (0.03 * v.volume).max(20.0);
    let z = &v.axes[2];
    if two_sided {
        let best = (0..3).min_by(|&a, &b| v.axes[a].hidden_both.total_cmp(&v.axes[b].hidden_both)).unwrap_or(2);
        if best != 2 && v.axes[best].hidden_both + tol < z.hidden_both {
            let a = &v.axes[best];
            let face = Face::of(best, a.flat_plus >= a.flat_minus);
            return Some(Advice {
                face: Some(face),
                why: format!("Two-sided with the {} up, the cutters reach {:.1} cm³ more of the part than top and bottom.", face.name(), cc(z.hidden_both - a.hidden_both)),
                two_sided: None,
            });
        }
        if z.flat_minus > z.flat_plus + 0.15 {
            return Some(Advice {
                face: Some(Face::Bottom),
                why: "Start on the bottom: it is flatter, so after side A the part sits flat on it while side B cuts the top's detail.".into(),
                two_sided: None,
            });
        }
        return None;
    }
    let faces = [(0, true), (0, false), (1, true), (1, false), (2, true), (2, false)];
    let hidden = |(k, plus): (usize, bool)| if plus { v.axes[k].hidden_plus } else { v.axes[k].hidden_minus };
    let down_flat = |(k, plus): (usize, bool)| if plus { v.axes[k].flat_minus } else { v.axes[k].flat_plus };
    let least = faces.iter().map(|&f| hidden(f)).fold(f64::MAX, f64::min);
    // of the faces leaving about the least, the one with the flattest face down to sit on
    let pick = faces.iter().copied().filter(|&f| hidden(f) <= least + tol).max_by(|&a, &b| down_flat(a).total_cmp(&down_flat(b)).then((a == (2, true)).cmp(&(b == (2, true)))))?;
    let from_top = hidden((2, true));
    let face = Face::of(pick.0, pick.1);
    let both = v.axes.iter().map(|a| a.hidden_both).fold(f64::MAX, f64::min);
    if least > tol && both + tol < least {
        return Some(Advice { face: None, why: format!("From one side the cutters can't reach {:.1} cm³ of the part; from two sides only {:.1} cm³. Choose Top, then bottom.", cc(least), cc(both)), two_sided: Some(true) });
    }
    if face != Face::Top && hidden(pick) + tol < from_top {
        return Some(Advice { face: Some(face), why: format!("Put the {} up: from there the cutters reach all but {:.1} cm³ of the part, against {:.1} cm³ from the top.", face.name(), cc(hidden(pick)), cc(from_top)), two_sided: None });
    }
    None
}

/// Holding tabs for a part cut free at `setup.floor`, as boxes for the planner to leave standing.
/// Sized to the part: width a 40th of its outline (3-10 mm), height a quarter of its cut depth
/// (1-3 mm); one per side through the part's middle, two on sides over 80 mm. Each reaches from
/// 1 mm into the part out past where a `d_max` cutter runs.
/// ponytail: tabs on the centre lines only; pick spots along the real outline if parts need it.
pub fn tabs(part: &[Tri], setup: &Setup, d_max: f64, opts: &TabOpts) -> Vec<Tri> {
    let Some((lo, hi)) = part.iter().flatten().fold(None, |b: Option<([f64; 3], [f64; 3])>, p| {
        let (mut l, mut h) = b.unwrap_or((*p, *p));
        (0..3).for_each(|k| (l[k], h[k]) = (l[k].min(p[k]), h[k].max(p[k])));
        Some((l, h))
    }) else {
        return Vec::new();
    };
    let res = setup.res.max(0.2);
    let pad = d_max + 4.0;
    let map = Heightmap::of(part, [lo[0] - pad, lo[1] - pad], [hi[0] + pad, hi[1] + pad], res, setup.floor);
    let inside = |x: f64, y: f64| {
        let (i, j) = map.cell(x, y);
        map.at(i, j) > setup.floor + 0.01
    };
    let (w, l) = (hi[0] - lo[0], hi[1] - lo[1]);
    let width = opts.width.unwrap_or((2.0 * (w + l) / 40.0).clamp(3.0, 10.0));
    let height = opts.height.unwrap_or((0.25 * (hi[2] - setup.floor)).clamp(1.0, 3.0));
    let (z0, z1, out) = (setup.floor, setup.floor + height, d_max + 2.0);
    let spots = |len: f64, from: f64| {
        // a tab every 40 mm or so, at least two a side, so the part can't rock or flex
        let n = opts.per_side.unwrap_or(((len / 40.0).round() as usize).max(2));
        (1..=n).map(|i| from + len * i as f64 / (n + 1) as f64).collect::<Vec<_>>()
    };
    // March in from outside along a line to the first point inside the part.
    let edge = |start: [f64; 2], dir: [f64; 2], len: f64| {
        let n = (len / res).ceil() as usize;
        (0..=n).map(|k| [start[0] + dir[0] * k as f64 * res, start[1] + dir[1] * k as f64 * res]).find(|q| inside(q[0], q[1]))
    };
    let mut out_tris = Vec::new();
    for y in spots(l, lo[1]) {
        if let Some(q) = edge([lo[0], y], [1.0, 0.0], w) {
            out_tris.extend(box_tris([q[0] - out, y - width / 2.0, z0], [q[0] + 1.0, y + width / 2.0, z1]));
        }
        if let Some(q) = edge([hi[0], y], [-1.0, 0.0], w) {
            out_tris.extend(box_tris([q[0] - 1.0, y - width / 2.0, z0], [q[0] + out, y + width / 2.0, z1]));
        }
    }
    for x in spots(w, lo[0]) {
        if let Some(q) = edge([x, lo[1]], [0.0, 1.0], l) {
            out_tris.extend(box_tris([x - width / 2.0, q[1] - out, z0], [x + width / 2.0, q[1] + 1.0, z1]));
        }
        if let Some(q) = edge([x, hi[1]], [0.0, -1.0], l) {
            out_tris.extend(box_tris([x - width / 2.0, q[1] - 1.0, z0], [x + width / 2.0, q[1] + out, z1]));
        }
    }
    out_tris
}

/// A closed box, as triangles.
pub fn box_tris(lo: [f64; 3], hi: [f64; 3]) -> Vec<Tri> {
    let c = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
    let quad = |a, b, cc, d| [[a, b, cc], [a, cc, d]];
    [
        quad(c(0, 0, 1), c(1, 0, 1), c(1, 1, 1), c(0, 1, 1)),
        quad(c(0, 0, 0), c(0, 1, 0), c(1, 1, 0), c(1, 0, 0)),
        quad(c(0, 0, 0), c(1, 0, 0), c(1, 0, 1), c(0, 0, 1)),
        quad(c(0, 1, 0), c(0, 1, 1), c(1, 1, 1), c(1, 1, 0)),
        quad(c(0, 0, 0), c(0, 0, 1), c(0, 1, 1), c(0, 1, 0)),
        quad(c(1, 0, 0), c(1, 1, 0), c(1, 1, 1), c(1, 0, 1)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// (cutting length mm, rapid length mm, minutes) at each pass's feeds.
pub fn stats(moves: &[Move], passes: &[Pass], rapid_rate: f64) -> (f64, f64, f64) {
    let (mut cut, mut rapid, mut min) = (0.0, 0.0, 0.0);
    for w in moves.windows(2) {
        let (d, m) = move_min(&w[0], &w[1], passes, rapid_rate);
        if w[1].rapid {
            rapid += d;
        } else {
            cut += d;
        }
        min += m;
    }
    (cut, rapid, min)
}

/// The length of the move from `a` to `b`, and its minutes at programmed feeds.
fn move_min(a: &Move, b: &Move, passes: &[Pass], rapid_rate: f64) -> (f64, f64) {
    let d = (0..3).map(|k| (b.p[k] - a.p[k]).powi(2)).sum::<f64>().sqrt();
    if b.rapid {
        return (d, d / rapid_rate);
    }
    let vertical = (b.p[0] - a.p[0]).abs() < 1e-6 && (b.p[1] - a.p[1]).abs() < 1e-6;
    let p = &passes[b.pass];
    (d, d / if vertical { p.plunge } else { p.feed * b.feed })
}

/// A stretch of the toolpaths cut by one pass in one setup: moves `from..to`, the minutes it
/// takes at programmed feeds, and the minutes before it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub pass: usize,
    pub from: usize,
    pub to: usize,
    pub min: f64,
    pub before: f64,
}

/// The toolpaths as runs, in the order they cut: a new run where the pass changes or a setup
/// starts (`starts`: the first move of each setup).
pub fn runs(moves: &[Move], passes: &[Pass], rapid_rate: f64, starts: &[usize]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut total = 0.0;
    for (i, m) in moves.iter().enumerate() {
        let t = if i == 0 { 0.0 } else { move_min(&moves[i - 1], m, passes, rapid_rate).1 };
        match out.last_mut() {
            Some(r) if r.pass == m.pass && !starts.contains(&i) => (r.to, r.min) = (i + 1, r.min + t),
            _ => out.push(Run { pass: m.pass, from: i, to: i + 1, min: t, before: total }),
        }
        total += t;
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn runs_split_by_pass_and_setup_and_add_up() {
        let passes = vec![pass(OpKind::Rough, 6.0, 3.0, 0.0), pass(OpKind::Finish, 3.0, 1.0, 0.0)];
        let mv = |pass, x: f64, rapid| Move { rapid, p: [x, 0.0, 0.0], layer: 0, pass, feed: 1.0 };
        let moves = vec![mv(0, 0.0, true), mv(0, 10.0, false), mv(0, 20.0, false), mv(1, 30.0, false), mv(1, 40.0, true), mv(1, 50.0, false)];
        let r = runs(&moves, &passes, 1000.0, &[0, 4]);
        assert_eq!(r.iter().map(|r| (r.pass, r.from, r.to)).collect::<Vec<_>>(), vec![(0, 0, 3), (1, 3, 4), (1, 4, 6)]);
        let (_, _, min) = stats(&moves, &passes, 1000.0);
        assert!((r.iter().map(|r| r.min).sum::<f64>() - min).abs() < 1e-9);
        assert!((r[2].before - r[0].min - r[1].min).abs() < 1e-9);
    }

    pub(crate) fn pass(op: OpKind, d: f64, stepover: f64, leave: f64) -> Pass {
        Pass {
            op,
            tool_name: format!("{d}"),
            tool_no: 1,
            tool: ToolKind::Flat,
            d,
            flute_len: None,
            angle: None,
            tip_d: 0.0,
            center_cutting: true,
            ramp_angle: None,
            step_down: 1.0,
            stepover,
            leave,
            shallow_only: false,
            rings: false,
            rows: Rows::Auto,
            one_way: false,
            feed: 1000.0,
            plunge: 300.0,
            rpm: 10000.0,
        }
    }

    /// Rings: the same block, roughed in rings, is left standing, roughed to the floor, and a
    /// second pass finds nothing left; every ring runs climb, the block on its right.
    #[test]
    fn rings_leave_the_block_standing() {
        let (lo, hi, top, bot) = (5.0, 15.0, 0.0, -5.0);
        let tris = box_tris([lo, lo, bot], [hi, hi, top]);
        let setup = Setup { stock: [20.0, 20.0, 5.0], floor: bot, safe_z: 5.0, res: 0.2, ..Default::default() };
        let rough = Pass { rings: true, ..pass(OpKind::Rough, 3.175, 1.27, 0.0) };
        let moves = plan(&tris, &[], &setup, std::slice::from_ref(&rough)).unwrap().moves;
        let r = rough.d / 2.0;
        let mut deepest = 0.0f64;
        for m in moves.iter().filter(|m| m.p[2] < top - 1e-6) {
            let dx = (lo - m.p[0]).max(m.p[0] - hi).max(0.0);
            let dy = (lo - m.p[1]).max(m.p[1] - hi).max(0.0);
            assert!((dx * dx + dy * dy).sqrt() >= r - setup.res, "gouge at {:?}", m.p);
            deepest = deepest.min(m.p[2]);
        }
        assert!((deepest - bot).abs() < 1e-9, "roughing stopped at {deepest}");
        // round the block clockwise: turning right, seen from above
        let (mut cw, mut ccw) = (0, 0);
        for w in moves.windows(2).filter(|w| !w[1].rapid && w[0].p[2] < -1e-6 && (w[0].p[2] - w[1].p[2]).abs() < 1e-9) {
            let o = [w[0].p[0] - 10.0, w[0].p[1] - 10.0];
            let t = [w[1].p[0] - w[0].p[0], w[1].p[1] - w[0].p[1]];
            if o[0] * t[1] - o[1] * t[0] < 0.0 { cw += 1 } else { ccw += 1 }
        }
        assert!(cw > 4 * ccw, "rings not climb: {cw} clockwise, {ccw} the other way");
        let twice = plan(&tris, &[], &setup, &[rough.clone(), rough.clone()]).unwrap().moves;
        let again: Vec<_> = twice.iter().filter(|m| m.pass == 1 && !m.rapid && m.p[2] < -1e-6).collect();
        assert!(again.is_empty(), "second pass recut cleared stock: {} moves, first {:?}", again.len(), again.first());
    }

    /// Two pockets in a plate: each is roughed to its floor before the tool goes to the other.
    #[test]
    fn pockets_are_cut_one_at_a_time() {
        let boxes = [
            ([0.0, 0.0, -5.0], [40.0, 5.0, 0.0]),
            ([0.0, 15.0, -5.0], [40.0, 20.0, 0.0]),
            ([0.0, 5.0, -5.0], [5.0, 15.0, 0.0]),
            ([15.0, 5.0, -5.0], [25.0, 15.0, 0.0]),
            ([35.0, 5.0, -5.0], [40.0, 15.0, 0.0]),
            ([5.0, 5.0, -5.0], [15.0, 15.0, -3.0]),
            ([25.0, 5.0, -5.0], [35.0, 15.0, -3.0]),
        ];
        let tris: Vec<Tri> = boxes.iter().flat_map(|(a, b)| box_tris(*a, *b)).collect();
        let setup = Setup { stock: [40.0, 20.0, 5.0], floor: -5.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        for rings in [true, false] {
            let rough = Pass { rings, ..pass(OpKind::Rough, 3.0, 1.2, 0.0) };
            let moves = plan(&tris, &[], &setup, &[rough]).unwrap().moves;
            let sides: Vec<bool> = moves.iter().filter(|m| !m.rapid && m.p[2] < -1e-6).map(|m| m.p[0] < 20.0).collect();
            assert!(sides.iter().any(|s| *s) && sides.iter().any(|s| !*s), "rings {rings}: not both pockets");
            let switches = sides.windows(2).filter(|w| w[0] != w[1]).count();
            assert_eq!(switches, 1, "rings {rings}: went between the pockets {switches} times");
            assert!(moves.iter().filter(|m| !m.rapid).all(|m| m.p[2] >= -3.0 - 1e-9), "rings {rings}: below a pocket floor");
        }
    }

    /// The feed eases where the tool is buried: rows slot the first row of each layer at full
    /// width, so some of their cutting is slowed; rings take a stepover at a time and slow far less.
    #[test]
    fn feed_eases_where_the_tool_is_buried() {
        let tris = box_tris([8.0, 8.0, -4.0], [12.0, 12.0, 0.0]);
        let setup = Setup { stock: [20.0, 20.0, 4.0], floor: -4.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let slowed = |rings: bool| {
            let rough = Pass { rings, ..pass(OpKind::Rough, 4.0, 1.6, 0.0) };
            let moves = plan(&tris, &[], &setup, &[rough]).unwrap().moves;
            let (mut slow, mut all) = (0.0, 0.0);
            for w in moves.windows(2).filter(|w| !w[1].rapid && (w[0].p[2] - w[1].p[2]).abs() < 1e-9) {
                let d = ((w[1].p[0] - w[0].p[0]).powi(2) + (w[1].p[1] - w[0].p[1]).powi(2)).sqrt();
                all += d;
                if w[1].feed < 0.99 {
                    assert!(w[1].feed >= 0.6 - 1e-9, "feed share {} under 60%", w[1].feed);
                    slow += d;
                }
            }
            slow / all
        };
        let (rows, rings) = (slowed(false), slowed(true));
        assert!(rows > 0.05, "rows: only {rows:.3} of the cut slowed, though each layer starts with a slot");
        assert!(rings < rows / 2.0, "rings slowed {rings:.3} of the cut, rows {rows:.3}");
    }

    /// Finishing rows run the way asked: along Y, the cutting is mostly along Y.
    #[test]
    fn finish_rows_run_the_way_asked() {
        let tris = box_tris([2.0, 2.0, -3.0], [18.0, 8.0, -1.0]);
        let setup = Setup { stock: [20.0, 10.0, 3.0], floor: -3.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let along = |rows: Rows| {
            let fin = Pass { rows, ..pass(OpKind::Finish, 2.0, 1.0, 0.0) };
            let moves = plan(&tris, &[], &setup, &[fin]).unwrap().moves;
            let (mut x, mut y) = (0.0, 0.0);
            for w in moves.windows(2).filter(|w| !w[1].rapid) {
                x += (w[1].p[0] - w[0].p[0]).abs();
                y += (w[1].p[1] - w[0].p[1]).abs();
            }
            (x, y)
        };
        let (x, y) = along(Rows::Y);
        assert!(y > 3.0 * x, "along Y: {x:.0} mm in X, {y:.0} in Y");
        let (x, y) = along(Rows::Auto);
        assert!(x > 3.0 * y, "auto, the part longer in X: {x:.0} mm in X, {y:.0} in Y");
        let (cx, cy) = along(Rows::Cross);
        assert!(cx > 0.8 * x && cy > 0.8 * along(Rows::Y).1, "cross: {cx:.0} in X, {cy:.0} in Y");
    }

    /// A 10 x 10 x 5 block in 20 x 20 stock: no cut below the top may come within the tool's
    /// radius of it, roughing must reach the floor, the finish must ride the block's top, and a
    /// second roughing pass with the same tool finds nothing left to cut.
    #[test]
    fn block_is_left_standing() {
        let (lo, hi, top, bot) = (5.0, 15.0, 0.0, -5.0);
        let tris = box_tris([lo, lo, bot], [hi, hi, top]);
        let setup = Setup { stock: [20.0, 20.0, 5.0], floor: bot, safe_z: 5.0, res: 0.2, ..Default::default() };
        let rough = pass(OpKind::Rough, 3.175, 1.27, 0.0);
        let moves = plan(&tris, &[], &setup, std::slice::from_ref(&rough)).unwrap().moves;
        let r = rough.d / 2.0;
        let mut deepest = 0.0f64;
        for m in moves.iter().filter(|m| m.p[2] < top - 1e-6) {
            let dx = (lo - m.p[0]).max(m.p[0] - hi).max(0.0);
            let dy = (lo - m.p[1]).max(m.p[1] - hi).max(0.0);
            assert!((dx * dx + dy * dy).sqrt() >= r - setup.res, "gouge at {:?}", m.p);
            deepest = deepest.min(m.p[2]);
        }
        assert!((deepest - bot).abs() < 1e-9, "roughing stopped at {deepest}");

        let twice = plan(&tris, &[], &setup, &[rough.clone(), rough.clone()]).unwrap().moves;
        assert!(!twice.iter().any(|m| m.pass == 1 && !m.rapid && m.p[2] < -1e-6), "second pass recut cleared stock");

        // stopping ends it with an error
        let t = Tracker::default();
        t.lock().unwrap().stop = true;
        let stopped = Setup { progress: Some(t), ..setup.clone() };
        assert!(plan(&tris, &[], &stopped, std::slice::from_ref(&rough)).is_err());

        // a finish only rides where material is: sink the block 1 mm under the stock top
        let sunk = box_tris([lo, lo, bot], [hi, hi, top - 1.0]);
        let finish = plan(&sunk, &[], &setup, &[pass(OpKind::Finish, 3.175, 0.5, 0.0)]).unwrap().moves;
        let on_top = finish.windows(2).any(|w| {
            let (a, b) = (w[0].p, w[1].p);
            !w[1].rapid && (a[2] + 1.0).abs() < 1e-9 && (b[2] + 1.0).abs() < 1e-9 && (a[1] - 10.0).abs() < 0.5 && a[0].min(b[0]) < 10.0 && a[0].max(b[0]) > 10.0
        });
        assert!(on_top, "finish never rode the block's top");
    }

    /// Entering a long run with a tool that must ramp in: the ramp starts away from the run's
    /// near end, so the rapid there must clear what lies on the line to the ramp's start, not
    /// the line to the near end. Here a post stands between the tool and the run's far end; the
    /// way to the near end is clear. (The bug: a rapid straight across the part, at the height
    /// that was only clear along the other line.)
    #[test]
    fn rapid_to_a_ramp_clears_what_lies_on_its_way() {
        let (lo, hi) = ([-5.0, -5.0], [105.0, 65.0]);
        let res = 0.2;
        let stock_size = [100.0, 60.0, 10.0];
        let post = box_tris([30.0, 20.0, -10.0], [50.0, 40.0, 0.0]);
        let obstacles = Heightmap::of(&post, lo, hi, res, -10.0);
        // everything but the post already cut down to Z -8
        let mut stock = Heightmap::stock(lo, hi, res, stock_size);
        for j in 0..stock.ny as i64 {
            for i in 0..stock.nx as i64 {
                stock.lower(i, j, -8.0);
            }
        }
        let stock = stock.with(&obstacles);
        let p = Pass { center_cutting: false, ramp_angle: Some(3.0), ..pass(OpKind::Finish, 3.175, 1.27, 0.0) };
        let cutter = Cutter::new(p.tool, p.d, res);
        let c = Ctx { obstacles: &obstacles, stock: &stock, cutter: &cutter, pass: &p, n: 0, safe: 5.0, res };
        // the tool down at Z -9 left of the post; the run along Y 55 starts at its near end,
        // X 10, and goes 80 mm right through material 1 mm above the cut
        let mut path = Path { moves: vec![Move { rapid: false, p: [10.0, 30.0, -9.0], layer: 0, pass: 0, feed: 1.0 }], feed: 1.0 };
        let route = [[10.0, 55.0, -9.0], [90.0, 55.0, -9.0]];
        assert!(path.enter(&c, &route, 0));
        let r = p.d / 2.0;
        for w in path.moves.windows(2) {
            let (a, b) = (w[0].p, w[1].p);
            let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            let n = (len / 0.1).ceil().max(1.0) as usize;
            for k in 0..=n {
                let t = k as f64 / n as f64;
                let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
                let dx = (30.0 - q[0]).max(q[0] - 50.0).max(0.0);
                let dy = (20.0 - q[1]).max(q[1] - 40.0).max(0.0);
                if (dx * dx + dy * dy).sqrt() < r - res {
                    assert!(q[2] >= -1e-6, "{} through the post at {q:?}, from {a:?} to {b:?}", if w[1].rapid { "rapid" } else { "cut" });
                }
            }
        }
    }

    /// A jaw along the stock's front, its top 2 mm below the stock top: no move may bring the
    /// tool over it below its top.
    #[test]
    fn jaws_are_avoided() {
        let setup = Setup { stock: [20.0, 20.0, 10.0], floor: -10.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let jaw = box_tris([-10.0, -15.0, -20.0], [30.0, 0.0, -2.0]);
        let p = pass(OpKind::Rough, 6.0, 2.4, 0.0);
        let moves = plan(&[], &jaw, &setup, std::slice::from_ref(&p)).unwrap().moves;
        for m in &moves {
            if m.p[1] < p.d / 2.0 - setup.res {
                assert!(m.p[2] >= -2.0 - 1e-9, "tool in the jaw at {:?}", m.p);
            }
        }
        assert!(moves.iter().any(|m| m.p[2] < -9.9), "did not rough the rest");
        let deep = Pass { flute_len: Some(8.0), ..p };
        assert!(plan(&[], &jaw, &setup, &[deep]).is_err(), "an 8 mm flute cannot cut 10 mm deep");
    }

    /// A tool that does not cut at its centre never moves straight down into material: it ramps
    /// at its angle, and without an angle the plan is refused.
    #[test]
    fn ramps_when_it_cannot_plunge() {
        let setup = Setup { stock: [30.0, 30.0, 4.0], floor: -4.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let p = Pass { center_cutting: false, ramp_angle: Some(3.0), ..pass(OpKind::Rough, 6.0, 2.4, 0.0) };
        let moves = plan(&[], &[], &setup, std::slice::from_ref(&p)).unwrap().moves;
        let mut stock_top = 0.0f64; // the deepest cut so far bounds what is still standing
        for w in moves.windows(2) {
            let (a, b) = (w[0].p, w[1].p);
            let vertical = (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
            if !w[1].rapid && vertical && b[2] < a[2] {
                assert!(b[2] >= stock_top - 1e-9 || a[2] <= stock_top, "plunged from {a:?} to {b:?}");
            }
            if !w[1].rapid && !vertical && b[2] < a[2] - 1e-9 {
                let run = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                assert!((a[2] - b[2]) / run <= 3.0f64.to_radians().tan() + 1e-6, "ramp too steep {a:?} -> {b:?}");
            }
            if !w[1].rapid {
                stock_top = stock_top.min(b[2]);
            }
        }
        assert!(moves.iter().any(|m| m.p[2] < -3.9), "never got down");
        let no_angle = Pass { ramp_angle: None, ..p };
        assert!(plan(&[], &[], &setup, &[no_angle]).is_err());
    }

    /// Roughing a closed pocket spirals in, even with a tool that may plunge, and keeps off the
    /// walls; in a slot too narrow for the helix it ramps along instead.
    #[test]
    fn roughing_spirals_in() {
        for (w, spirals) in [(20.0, true), (7.6, false)] {
            let (y0, y1) = (15.0 - w / 2.0, 15.0 + w / 2.0);
            let boxes = [([0.0, 0.0, -4.0], [30.0, y0, 0.0]), ([0.0, y1, -4.0], [30.0, 30.0, 0.0]), ([0.0, y0, -4.0], [5.0, y1, 0.0]), ([25.0, y0, -4.0], [30.0, y1, 0.0])];
            let tris: Vec<Tri> = boxes.iter().flat_map(|(a, b)| box_tris(*a, *b)).collect();
            let setup = Setup { stock: [30.0, 30.0, 4.0], floor: -4.0, safe_z: 5.0, res: 0.2, ..Default::default() };
            for rings in [true, false] {
                let p = Pass { rings, ramp_angle: Some(3.0), ..pass(OpKind::Rough, 6.0, 2.4, 0.0) };
                let moves = plan(&tris, &[], &setup, std::slice::from_ref(&p)).unwrap().moves;
                let (mut low, mut turned) = (0.0f64, false);
                for m in moves.windows(2).filter(|m| !m[1].rapid) {
                    let (a, b) = (m[0].p, m[1].p);
                    let run = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                    // straight down only through what is already cut
                    assert!(b[2] >= a[2] - 1e-9 || b[2] >= low - 1e-9 || (a[2] - b[2]) / run.max(1e-9) <= 3.0f64.to_radians().tan() + 1e-6, "too steep {a:?} -> {b:?}");
                    turned |= b[2] < a[2] - 1e-9 && (b[0] - a[0]).abs() > 1e-3 && (b[1] - a[1]).abs() > 1e-3;
                    low = low.min(b[2]);
                    if b[2] < -1e-6 {
                        assert!(b[0] >= 8.0 - 0.2 && b[0] <= 22.0 + 0.2 && b[1] >= y0 + 3.0 - 0.2 && b[1] <= y1 - 3.0 + 0.2, "into a wall at {b:?}");
                    }
                }
                assert!((low + 4.0).abs() < 1e-9, "width {w}, rings {rings}: stopped at {low}");
                assert!(turned || !spirals, "width {w}, rings {rings}: no helix");
            }
        }
    }

    /// Rapids stop just above the material rather than feeding all the way from safe Z, and an
    /// island-free pocket needs no full retract between rows.
    #[test]
    fn rapids_down_and_stays_down() {
        let setup = Setup { stock: [20.0, 20.0, 3.0], floor: -3.0, safe_z: 10.0, res: 0.2, ..Default::default() };
        let p = pass(OpKind::Rough, 6.0, 2.4, 0.0);
        let moves = plan(&[], &[], &setup, std::slice::from_ref(&p)).unwrap().moves;
        let feed_from_safe = moves.windows(2).any(|w| !w[1].rapid && w[0].p[2] >= 10.0 - 1e-9 && w[1].p[2] < 0.0);
        assert!(!feed_from_safe, "fed down from safe Z");
        let to_safe = moves.iter().filter(|m| m.rapid && (m.p[2] - 10.0).abs() < 1e-9).count();
        assert!(to_safe <= 4, "{to_safe} rapids to safe Z for one open pocket");
    }

    /// Facing takes the stock down to the part top and no further; a waterline pass traces the
    /// block's walls a tool radius out.
    #[test]
    fn faces_and_traces_walls() {
        let setup = Setup { stock: [20.0, 20.0, 7.0], floor: -7.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let block = box_tris([5.0, 5.0, -7.0], [15.0, 15.0, -2.0]);
        let face = plan(&block, &[], &setup, &[pass(OpKind::Face, 6.0, 4.0, 0.0)]).unwrap().moves;
        let deepest = face.iter().map(|m| m.p[2]).fold(0.0, f64::min);
        assert!((deepest + 2.0).abs() < 1e-9, "faced to {deepest}");
        let wall = plan(&block, &[], &setup, &[pass(OpKind::Waterline, 6.0, 1.0, 0.0)]).unwrap().moves;
        let cuts: Vec<_> = wall.iter().filter(|m| !m.rapid && m.p[2] < -2.5).collect();
        assert!(!cuts.is_empty());
        for m in cuts {
            let dx = (5.0 - m.p[0]).max(m.p[0] - 15.0).max(0.0);
            let dy = (5.0 - m.p[1]).max(m.p[1] - 15.0).max(0.0);
            let off = (dx * dx + dy * dy).sqrt();
            assert!(off > 3.0 - 0.3 && off < 3.0 + 0.5, "{:?} is {off} from the wall", m.p);
        }
    }

    /// With the stock round the part kept, roughing cuts only a slot round it, about 1.5 tools
    /// wide, down to the floor; the rest of the stock is left standing for the vise.
    #[test]
    fn keeping_the_outside_cuts_only_a_slot() {
        let (lo, hi) = (30.0, 50.0);
        let part = box_tris([lo, lo, -6.0], [hi, hi, 0.0]);
        let mut setup = Setup { stock: [80.0, 80.0, 6.0], floor: -6.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let p = pass(OpKind::Rough, 3.175, 1.27, 0.0);
        let all = plan(&part, &[], &setup, std::slice::from_ref(&p)).unwrap().moves;
        setup.keep_outside = true;
        let slot = plan(&part, &[], &setup, std::slice::from_ref(&p)).unwrap().moves;
        let out = |m: &Move| {
            let dx = (lo - m.p[0]).max(m.p[0] - hi).max(0.0);
            let dy = (lo - m.p[1]).max(m.p[1] - hi).max(0.0);
            (dx * dx + dy * dy).sqrt()
        };
        // the tool's centre never goes further out than a tool diameter: the slot is 1.5 wide
        for m in slot.iter().filter(|m| !m.rapid && m.p[2] < -1e-6) {
            assert!(out(m) <= p.d + 2.0 * setup.res + 1e-9, "cut out in the stock at {:?}", m.p);
        }
        assert!(slot.iter().any(|m| !m.rapid && m.p[2] < -5.9 && out(m) > 0.0), "the slot does not reach the floor");
        assert!(all.iter().any(|m| !m.rapid && out(m) > 10.0), "without it, the stock is cleared");
        assert!(slot.len() < all.len() / 2, "slot {} moves, clearing {}", slot.len(), all.len());
    }

    /// Tabs left to their defaults: one every 40 mm or so, at least two a side.
    #[test]
    fn tabs_default_to_two_a_side_or_more() {
        let part = box_tris([10.0, 10.0, -10.0], [98.0, 121.0, 0.0]);
        let setup = Setup { stock: [108.0, 131.0, 10.0], floor: -10.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let t = tabs(&part, &setup, 3.175, &TabOpts::default());
        // 88 mm sides get 2, 111 mm sides 3: 10 tabs, each a box of 12 triangles
        assert_eq!(t.len() / 12, 10);
        let small = box_tris([10.0, 10.0, -10.0], [30.0, 30.0, 0.0]);
        assert_eq!(tabs(&small, &setup, 3.175, &TabOpts::default()).len() / 12, 8);
    }

    /// The tool's edge keeps `vise_gap` from the jaws sideways below their top.
    #[test]
    fn keeps_away_from_the_vise() {
        // a jaw along the stock's left side, its top 4 below the stock top
        let jaw = box_tris([-15.0, -10.0, -20.0], [0.0, 50.0, -4.0]);
        let setup = Setup { stock: [40.0, 40.0, 10.0], floor: -10.0, safe_z: 5.0, res: 0.2, vise_gap: 3.0, ..Default::default() };
        let p = pass(OpKind::Rough, 6.0, 2.4, 0.0);
        let moves = plan(&[], &jaw, &setup, std::slice::from_ref(&p)).unwrap().moves;
        for m in moves.iter().filter(|m| m.p[2] < -4.0 - 1e-6) {
            // tool edge at x - r: at least the gap from the jaw face at x 0
            assert!(m.p[0] - p.d / 2.0 >= 3.0 - setup.res - 1e-9, "cut {:?} is within the gap", m.p);
        }
        assert!(moves.iter().any(|m| m.p[2] < -9.9 && m.p[0] < 10.0), "did not cut down beside the gap");
    }

    /// With a 2D contour, roughing stays over the part (tool centre over its footprint) and the
    /// contour alone cuts round it; the stock further out is left.
    #[test]
    fn with_a_contour_roughing_stays_over_the_part() {
        let (lo, hi) = (20.0, 40.0);
        // a raised boss on a plate, the plate's top 3 below the stock top
        let mut part = box_tris([lo, lo, -6.0], [hi, hi, -3.0]);
        part.extend(box_tris([25.0, 25.0, -3.0], [35.0, 35.0, 0.0]));
        let setup = Setup { stock: [60.0, 60.0, 8.0], floor: -6.0, safe_z: 5.0, res: 0.2, keep_outside: true, ..Default::default() };
        let rough = pass(OpKind::Rough, 6.0, 2.4, 0.0);
        let contour = Pass { stepover: 3.175, ..pass(OpKind::Contour, 3.175, 3.175, 0.0) };
        let moves = plan(&part, &[], &setup, &[rough, contour.clone()]).unwrap().moves;
        let out = |m: &Move| {
            let dx = (lo - m.p[0]).max(m.p[0] - hi).max(0.0);
            let dy = (lo - m.p[1]).max(m.p[1] - hi).max(0.0);
            (dx * dx + dy * dy).sqrt()
        };
        for m in moves.iter().filter(|m| m.pass == 0 && !m.rapid && m.p[2] < -1e-6) {
            assert!(out(m) <= setup.res + 1e-9, "roughing cut outside the part at {:?}", m.p);
        }
        assert!(moves.iter().any(|m| m.pass == 0 && !m.rapid && m.p[2] < -2.9), "roughing left the plate top");
        let ring: Vec<_> = moves.iter().filter(|m| m.pass == 1 && !m.rapid && m.p[2] < -5.9).collect();
        assert!(!ring.is_empty(), "the contour did not reach the floor");
        assert!(ring.iter().all(|m| (out(m) - contour.d / 2.0).abs() < 0.5), "the contour is off the outline");
    }

    /// A hole through a part that is cut free below its bottom (the stock under it comes out
    /// with it) goes on through that stock too; without the cutout it stops at the part's bottom.
    #[test]
    fn holes_go_through_with_the_cutout() {
        let mut setup = Setup { stock: [40.0, 40.0, 8.0], floor: -4.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        setup.holes = vec![Hole { at: [20.0, 20.0], d: 8.0, top: 0.0, bottom: -4.0 }];
        let block = box_tris([10.0, 10.0, -4.0], [30.0, 30.0, 0.0]);
        let bore = [pass(OpKind::Bore, 3.0, 1.0, 0.0)];
        let deepest = |s: &Setup| plan(&block, &[], s, &bore).unwrap().moves.iter().filter(|m| !m.rapid).map(|m| m.p[2]).fold(f64::MAX, f64::min);
        assert!((deepest(&setup) + 4.0).abs() < 1e-6);
        setup.cut_out_at = Some(-8.0);
        assert!((deepest(&setup) + 8.0).abs() < 1e-6, "bored to {}", deepest(&setup));
    }

    /// A part cut free keeps its tabs (one a side here) bridging it to the stock, at the floor.
    #[test]
    fn tabs_hold_the_part() {
        let setup = Setup { stock: [40.0, 40.0, 6.0], floor: -6.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let block = box_tris([10.0, 10.0, -6.0], [30.0, 30.0, 0.0]);
        let t = tabs(&block, &setup, 6.0, &TabOpts { per_side: Some(1), ..TabOpts::default() });
        assert_eq!(t.len(), 4 * 12);
        assert_eq!(top(&t), Some(-6.0 + 1.5));
        let moves = plan(&block, &t, &setup, &[pass(OpKind::Rough, 6.0, 2.0, 0.0)]).unwrap().moves;
        // cuts reach the floor, but never over the left tab (x 2..11, y 18.5..21.5) below its top
        assert!(moves.iter().any(|m| !m.rapid && m.p[2] < -5.9));
        assert!(!moves.iter().any(|m| !m.rapid && m.p[2] < -4.6 && m.p[0] > 2.0 && m.p[0] < 10.0 && (m.p[1] - 20.0).abs() < 1.5));
        let f = crate::setups::Frame::of(Face::Bottom, setup.stock).tris(&block);
        assert_eq!(top(&f), Some(0.0));
    }

    /// A through hole drilled with its point past the bottom in pecks; a bigger one bored by
    /// helix inside its wall; a countersink cut by a V tool sitting in it; nothing else touched.
    #[test]
    fn holes_drilled_bored_and_countersunk() {
        let mut setup = Setup { stock: [40.0, 20.0, 6.0], floor: -6.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        setup.holes = vec![Hole { at: [10.0, 10.0], d: 4.0, top: 0.0, bottom: -6.0 }, Hole { at: [30.0, 10.0], d: 8.0, top: 0.0, bottom: -4.0 }];
        setup.cones = vec![Cone { at: [10.0, 10.0], apex: -2.0, half_angle: 45.0, bottom: -2.0 + 2.0, top: 0.0 }];
        let drill = Pass { tool: ToolKind::Drill, ..pass(OpKind::Drill, 4.0, 1.5, 0.0) };
        let mv = plan(&[], &[], &setup, std::slice::from_ref(&drill)).unwrap().moves;
        let cuts: Vec<_> = mv.iter().filter(|m| !m.rapid).collect();
        assert!(cuts.iter().all(|m| (m.p[0] - 10.0).abs() < 1e-9 && (m.p[1] - 10.0).abs() < 1e-9), "drill only at the 4 mm hole");
        assert!((cuts.iter().map(|m| m.p[2]).fold(0.0, f64::min) - (-6.0 - 1.2)).abs() < 1e-9, "point past the bottom");
        assert!(cuts.len() >= 4, "pecked: {}", cuts.len());

        let bore = plan(&[], &[], &setup, &[pass(OpKind::Bore, 3.0, 1.0, 0.0)]).unwrap().moves;
        // the 3 mm also bores the 4 mm hole; look at the 8 mm one
        let cuts: Vec<_> = bore.iter().filter(|m| !m.rapid && m.p[2] < 0.0 && m.p[0] > 20.0).collect();
        assert!(!cuts.is_empty());
        for m in &cuts {
            let r = (m.p[0] - 30.0).hypot(m.p[1] - 10.0);
            assert!(r <= 4.0 - 1.5 + 1e-6, "{:?} past the wall", m.p);
            assert!(m.p[2] >= -4.0 - 1e-9);
        }
        assert!(cuts.iter().any(|m| (m.p[2] + 4.0).abs() < 1e-9), "bored to the bottom");

        let vee = Pass { tool: ToolKind::Chamfer, angle: Some(90.0), ..pass(OpKind::Chamfer, 6.0, 1.0, 0.0) };
        let cs = plan(&[], &[], &setup, &[vee]).unwrap().moves;
        let deepest = cs.iter().filter(|m| !m.rapid).map(|m| m.p).fold([0.0, 0.0, 0.0], |a, p| if p[2] < a[2] { p } else { a });
        assert_eq!(deepest, [10.0, 10.0, -2.0], "tip down at the apex, the flank on the cone");
    }

    /// A cutout follows the outline a radius out, down to the floor, and rides over the tabs.
    #[test]
    fn cutout_rides_over_tabs() {
        let setup = Setup { stock: [40.0, 40.0, 6.0], floor: -6.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        let block = box_tris([10.0, 10.0, -6.0], [30.0, 30.0, 0.0]);
        let t = tabs(&block, &setup, 3.0, &TabOpts::default());
        let mv = plan(&block, &t, &setup, &[pass(OpKind::Contour, 3.0, 2.0, 0.0)]).unwrap().moves;
        let cuts: Vec<_> = mv.iter().filter(|m| !m.rapid && m.p[2] < -0.5).collect();
        assert!(cuts.iter().any(|m| (m.p[2] + 6.0).abs() < 1e-9), "down to the floor");
        for m in &cuts {
            let dx = (10.0 - m.p[0]).max(m.p[0] - 30.0).max(0.0);
            let dy = (10.0 - m.p[1]).max(m.p[1] - 30.0).max(0.0);
            let off = dx.hypot(dy);
            // ponytail: the part is sampled at cell centres, so corners may be off by half a cell
            assert!(off > 1.5 - setup.res / 2.0 && off < 1.5 + 0.5, "{:?} is {off} off the outline", m.p);
            // over the left tab (y 18.5..21.5), never below its top
            if m.p[0] < 10.0 && (m.p[1] - 20.0).abs() < 1.0 {
                assert!(m.p[2] >= -6.0 + 1.5 - 1e-9, "{:?} through the tab", m.p);
            }
        }
    }

    #[test]
    fn strategy_measures() {
        let setup = Setup { stock: [30.0, 20.0, 10.0], floor: -10.0, safe_z: 5.0, res: 0.2, ..Default::default() };
        // Two blocks with a 4 mm slot between them: a 6 mm tool cannot reach its floor.
        let mut part = box_tris([2.0, 2.0, -10.0], [13.0, 18.0, 0.0]);
        part.extend(box_tris([17.0, 2.0, -10.0], [28.0, 18.0, 0.0]));
        let big = unreached(&part, &[], &setup, ToolKind::Flat, 6.0, 0.5);
        let small = unreached(&part, &[], &setup, ToolKind::Flat, 3.0, 0.5);
        assert!(big > small + 0.02, "6 mm misses {big}, 3 mm misses {small}");
        assert!(shape(&part).sloped < 0.01);
        let wedge = vec![[[0.0, 0.0, 0.0], [10.0, 0.0, 5.0], [10.0, 10.0, 5.0]]];
        assert!(shape(&wedge).sloped > 0.99);
    }

    /// A plate with a block on it is fine top up on one side; on two, the flat bottom goes
    /// first. A square tube along X has an opening that way, which is no reason to turn it.
    #[test]
    fn advises_which_way_up() {
        let mut part = box_tris([0.0, 0.0, -12.0], [40.0, 30.0, -8.0]);
        part.extend(box_tris([15.0, 10.0, -8.0], [25.0, 20.0, 0.0]));
        let v = views(&part).unwrap();
        assert!((v.volume - (40.0 * 30.0 * 4.0 + 10.0 * 10.0 * 8.0)).abs() < 1.0, "volume {}", v.volume);
        assert!(advise(&v, false).is_empty(), "{:?}", advise(&v, false));
        let two = advise(&v, true);
        assert_eq!(two.len(), 1);
        assert_eq!(two[0].face, Some(Face::Bottom));
        // a tube 20 mm long in X, 10 x 10 outside with walls 2 thick: open along X
        let mut tube = box_tris([0.0, 0.0, -10.0], [20.0, 10.0, -8.0]);
        tube.extend(box_tris([0.0, 0.0, -2.0], [20.0, 10.0, 0.0]));
        tube.extend(box_tris([0.0, 0.0, -8.0], [20.0, 2.0, -2.0]));
        tube.extend(box_tris([0.0, 8.0, -8.0], [20.0, 10.0, -2.0]));
        let v = views(&tube).unwrap();
        assert_eq!(v.axes[0].openings.len(), 1);
        assert!((v.axes[0].openings[0].0 - 2.0 * (36.0 / std::f64::consts::PI).sqrt()).abs() < 0.5);
        // but turning it is not the answer: a side setup cuts it (see setups)
        assert!(advise(&v, false).iter().all(|a| !a.why.contains("left to right")));
    }
}
