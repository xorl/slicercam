//! Toolpaths from a triangle mesh, slicer-style: heightmaps of the part and of what the tool must
//! avoid (vise jaws, fixtures), a drop-cutter over them, Z-level roughing layers and
//! parallel-raster finishes. A map of the stock still standing drives the rest:
//! - each pass cuts only where material is left (rest machining);
//! - the tool rapids down to just above that material, and hops over it between regions
//!   instead of going all the way up to safe Z;
//! - it enters material by plunging only if it cuts at its centre, and ramps in otherwise;
//! - each layer's regions are cut in nearest-neighbour order, linked without lifting where the
//!   way between them is clear.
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
        Op { kind, tool: tool.into(), step_down: None, stepover: None, feed: None, plunge: None, rpm: None, leave: 0.0, shallow_only: false, enabled: true }
    }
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
#[derive(Clone, Debug, PartialEq)]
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
}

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
        Cutter { kernel }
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
}

impl Path {
    fn push(&mut self, rapid: bool, p: [f64; 3], layer: u32, pass: usize) {
        let n = self.moves.len();
        if n >= 2 {
            let (a, b) = (self.moves[n - 2], self.moves[n - 1]);
            if a.rapid == rapid && b.rapid == rapid && b.layer == layer && b.pass == pass && a.pass == pass && collinear(a.p, b.p, p) {
                self.moves[n - 1].p = p;
                return;
            }
        }
        self.moves.push(Move { rapid, p, layer, pass });
    }

    fn at(&self) -> Option<[f64; 3]> {
        self.moves.last().map(|m| m.p)
    }

    /// Get to the start of `route` (cut points, tip heights) and into the material there:
    /// up from where the tool is to clear what lies between, across, rapid down to just above
    /// the material, then plunge or ramp in. False if it cannot get in (a tool that may not
    /// plunge, with no room to ramp).
    fn enter(&mut self, c: &Ctx, route: &[[f64; 3]], layer: u32) -> bool {
        let p = route[0];
        let (n, safe) = (c.n, c.safe);
        let material = c.cutter.z(c.stock, p[0], p[1]);
        let above = material.max(p[2]) + CLEARANCE;
        let in_air = material <= p[2] + 1e-3;
        let ramp = if in_air || c.pass.center_cutting { None } else { Some(ramp_down(c, route, above)) };
        if let Some(None) = ramp {
            // No room to ramp along the way: spiral down on the spot, or drop into cleared space
            // beside it and feed in from the side.
            if let Some(h) = helix_down(c, p, above) {
                self.enter(c, &h[..1], layer);
                h[1..].iter().for_each(|&q| self.push(false, q, layer, n));
                self.push(false, p, layer, n);
                return true;
            }
            let Some(q) = side_in(c, p) else { return false };
            if !self.enter(c, &[q], layer) {
                return false;
            }
            self.push(false, p, layer, n);
            return true;
        }
        // Where the rapid goes: the top of the ramp, which can be along the route from p.
        let start = ramp.as_ref().and_then(|r| r.as_ref()).map_or(p, |r| r[0]);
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
            Some(Some(r)) => r.into_iter().skip(1).for_each(|q| self.push(false, q, layer, n)),
            _ => self.push(false, p, layer, n),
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
    let drop = std::f64::consts::TAU * rho * angle.tan() / per as f64;
    // built from the bottom up, so it ends exactly on p (round[0] is p)
    let mut up = Vec::new();
    let (mut z, mut i) = (p[2], 0usize);
    while z < from_z {
        up.push([round[i % per][0], round[i % per][1], z]);
        z += drop;
        i += per - 1; // backwards round the circle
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
    // With a cutout, the slot round the outline is its work and what lies outside it scrap: the
    // rest only works over the part, as far out as its tool's radius.
    let cutout = passes.iter().any(|p| p.op == OpKind::Contour);
    let through = setup.floor <= -setup.stock[2] + 0.01;
    let safe = setup.safe_z + top(avoid).unwrap_or(0.0).max(0.0);
    let mut stock = Heightmap::stock(lo, hi, res, setup.stock);
    let xs: Vec<f64> = (0..=(sx / res).ceil() as usize).map(|i| (i as f64 * res).min(sx)).collect();
    let rows = |step: f64| -> Vec<f64> { (0..=(sy / step).ceil() as usize).map(|k| (k as f64 * step).min(sy)).collect() };

    let mut path = Path { moves: Vec::new() };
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
                OpKind::Face | OpKind::Rough => {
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
                        None => (&obstacles, &vise),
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
                    // of nothing to cut are ridden over, longer ones hopped.
                    for (r, &y) in rows(p.stepover).iter().enumerate() {
                        let row: Vec<f64> = if r % 2 == 0 { xs.clone() } else { xs.iter().rev().copied().collect() };
                        let pts: Vec<[f64; 3]> = row.iter().map(|&x| [x, y, cutter.z(&obstacles, x, y)]).collect();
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
                            let cur = path.at();
                            let near = cur.is_some_and(|c| (c[1] - y).abs() <= p.stepover + res && (c[0] - span[0][0]).abs() <= p.stepover + res);
                            if near && let Some(c) = cur {
                                // over from the last row's end, along the surface between them
                                let k = ((y - c[1]).abs() / res).ceil().max(1.0) as usize;
                                for s in 1..k {
                                    let yy = c[1] + (y - c[1]) * s as f64 / k as f64;
                                    path.push(false, [span[0][0], yy, cutter.z(&obstacles, span[0][0], yy)], layer, n);
                                }
                                path.push(false, span[0], layer, n);
                            } else if !path.enter(&c, span, layer) {
                                skipped += 1;
                                continue;
                            }
                            span[1..].iter().for_each(|&q| path.push(false, q, layer, n));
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

/// The part turned over front to back inside the stock, for its second side: X stays, Y and Z
/// mirror, so X/Y zero is again the stock's front-left corner and Z zero its (new) top.
pub fn flip(tris: &[Tri], stock: [f64; 3]) -> Vec<Tri> {
    let f = |p: [f64; 3]| [p[0], stock[1] - p[1], -stock[2] - p[2]];
    tris.iter().map(|t| [f(t[0]), f(t[2]), f(t[1])]).collect()
}

/// A face of the part as it lies now, to put up for machining.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Which way up to machine the part, from how it looks along each axis, in order of what
/// matters most: openings running sideways, which no cutter reaches from the top, go first
/// with their side up while the stock is still a block; then, two-sided, the flatter end
/// first, so it sits flat while the other end's detail is cut; one-sided, the face the cutter
/// reaches the most of from. Empty: it is fine as it lies.
pub fn advise(v: &Views, two_sided: bool) -> Vec<Advice> {
    let mut out = Vec::new();
    for k in [0, 1] {
        let a = &v.axes[k];
        let big: Vec<&(f64, [f64; 3])> = a.openings.iter().filter(|o| o.0 >= 0.8).collect();
        if let Some(o) = big.first() {
            // up the end whose other end is flatter to sit on
            let face = Face::of(k, a.flat_minus >= a.flat_plus);
            let runs = if k == 0 { "left to right" } else { "front to back" };
            let n = if big.len() > 1 { format!("{} openings run", big.len()) } else { format!("A {:.1} mm opening runs", o.0) };
            out.push(Advice {
                face: Some(face),
                why: format!(
                    "{n} {runs} through the part: no cutter reaches {} from the top. Cut {} first with the {} up, as a job of its own while the stock is still a block, then reset the part and do the rest from the top.",
                    if big.len() > 1 { "them" } else { "it" },
                    if big.len() > 1 { "them" } else { "it" },
                    face.name()
                ),
                two_sided: None,
            });
        }
    }
    out.extend(sides(v, two_sided));
    out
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
        let d = (0..3).map(|k| (w[1].p[k] - w[0].p[k]).powi(2)).sum::<f64>().sqrt();
        if w[1].rapid {
            rapid += d;
            min += d / rapid_rate;
        } else {
            cut += d;
            let vertical = (w[1].p[0] - w[0].p[0]).abs() < 1e-6 && (w[1].p[1] - w[0].p[1]).abs() < 1e-6;
            let p = &passes[w[1].pass];
            min += d / if vertical { p.plunge } else { p.feed };
        }
    }
    (cut, rapid, min)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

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
            feed: 1000.0,
            plunge: 300.0,
            rpm: 10000.0,
        }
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
        let p = Pass { center_cutting: false, ramp_angle: Some(3.0), ..pass(OpKind::Rough, 3.175, 1.27, 0.0) };
        let cutter = Cutter::new(p.tool, p.d, res);
        let c = Ctx { obstacles: &obstacles, stock: &stock, cutter: &cutter, pass: &p, n: 0, safe: 5.0, res };
        // the tool down at Z -9 left of the post; the run along Y 55 starts at its near end,
        // X 10, and goes 80 mm right through material 1 mm above the cut
        let mut path = Path { moves: vec![Move { rapid: false, p: [10.0, 30.0, -9.0], layer: 0, pass: 0 }] };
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
        let f = flip(&block, setup.stock);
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
    /// first. A square tube along X has an opening that way: its side goes up first.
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
        let a = advise(&v, false);
        assert!(matches!(a[0].face, Some(Face::Left | Face::Right)), "{a:?}");
        assert!(a[0].why.contains("left to right"));
    }
}
