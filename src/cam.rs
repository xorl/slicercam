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

pub struct Setup {
    /// Stock size X, Y, Z.
    pub stock: [f64; 3],
    /// The lowest Z to cut (the part's bottom, never below the stock's).
    pub floor: f64,
    /// Rapid clearance above the stock top and above anything to avoid.
    pub safe_z: f64,
    /// Heightmap cell size: smaller is truer and slower.
    pub res: f64,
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

    /// The higher of the two at each cell (same grid).
    fn with(mut self, o: &Heightmap) -> Heightmap {
        self.h.iter_mut().zip(&o.h).for_each(|(a, b)| *a = a.max(*b));
        self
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
                        ToolKind::Flat => 0.0,
                        ToolKind::Ball => r - (r * r - dist * dist).sqrt(),
                    };
                    kernel.push((di, dj, drop));
                }
            }
        }
        Cutter { kernel }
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
        // Over the top of whatever lies between here and there, or safe Z from nowhere.
        let hop = match self.at() {
            Some(cur) => (c.top_along([cur[0], cur[1]], [p[0], p[1]]).max(cur[2]).max(p[2]) + CLEARANCE).min(safe),
            None => safe,
        };
        let material = c.cutter.z(c.stock, p[0], p[1]);
        let above = material.max(p[2]) + CLEARANCE;
        let in_air = material <= p[2] + 1e-3;
        let ramp = if in_air || c.pass.center_cutting { None } else { Some(ramp_down(c, route, above)) };
        if let Some(None) = ramp {
            // No room to ramp: drop into cleared space beside it and feed in from the side.
            let Some(q) = side_in(c, p) else { return false };
            if !self.enter(c, &[q], layer) {
                return false;
            }
            self.push(false, p, layer, n);
            return true;
        }
        if let Some(cur) = self.at() {
            self.push(true, [cur[0], cur[1], hop], layer, n);
        }
        let start = ramp.as_ref().and_then(|r| r.as_ref()).map_or(p, |r| r[0]);
        self.push(true, [start[0], start[1], hop], layer, n);
        if above < hop {
            self.push(true, [start[0], start[1], above], layer, n);
        }
        match ramp {
            Some(Some(r)) => r.into_iter().skip(1).for_each(|q| self.push(false, q, layer, n)),
            _ => self.push(false, p, layer, n),
        }
        true
    }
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
        track.push(*q);
        len += d;
        if len >= cap {
            break;
        }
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
    let depth = -setup.floor;
    for p in passes {
        if let Some(l) = p.flute_len
            && depth > l + 1e-9
        {
            return Err(format!("{} cuts {l:.2} mm deep at most, and this part needs {depth:.2} mm", p.tool_name));
        }
        if p.step_down <= 0.0 || p.stepover <= 0.0 || p.stepover > p.d {
            return Err(format!("{}: step-down must be positive and stepover between 0 and the diameter", p.tool_name));
        }
        if !p.center_cutting && p.ramp_angle.is_none_or(|a| a <= 0.0 || a >= 90.0) {
            return Err(format!("{} does not cut at its centre and has no ramp angle (0-90°) to enter material with", p.tool_name));
        }
    }
    let (lo, hi) = grid(setup.stock, passes.iter().map(|p| p.d).fold(0.0, f64::max), res);
    let obstacles = Heightmap::of(part, lo, hi, res, setup.floor).with(&Heightmap::of(avoid, lo, hi, res, setup.floor).grown());
    let safe = setup.safe_z + top(avoid).unwrap_or(0.0).max(0.0);
    let mut stock = Heightmap::stock(lo, hi, res, setup.stock);
    let xs: Vec<f64> = (0..=(sx / res).ceil() as usize).map(|i| (i as f64 * res).min(sx)).collect();
    let rows = |step: f64| -> Vec<f64> { (0..=(sy / step).ceil() as usize).map(|k| (k as f64 * step).min(sy)).collect() };

    let mut path = Path { moves: Vec::new() };
    let mut warnings = Vec::new();
    let mut layer = 0;
    for (n, p) in passes.iter().enumerate() {
        let cutter = Cutter::new(p.tool, p.d, res);
        let start = path.moves.len();
        let mut skipped = 0;
        {
            let c = Ctx { obstacles: &obstacles, stock: &stock, cutter: &cutter, pass: p, n, safe, res };
            match p.op {
                OpKind::Face | OpKind::Rough => {
                    let ys = rows(p.stepover);
                    let cl: Vec<Vec<f64>> = ys.iter().map(|&y| xs.iter().map(|&x| cutter.z(&obstacles, x, y) + p.leave).collect()).collect();
                    let bottom = if p.op == OpKind::Face { top(part).unwrap_or(0.0).min(0.0) } else { setup.floor };
                    let mut z = 0.0;
                    while z > bottom + 1e-9 {
                        z = (z - p.step_down).max(bottom);
                        // Runs: where the tool fits at this depth and stock is still there.
                        let mut runs: Vec<(usize, [f64; 3], [f64; 3])> = Vec::new();
                        for (r, &y) in ys.iter().enumerate() {
                            let mut from = None;
                            for i in 0..=xs.len() {
                                let cut = i < xs.len() && cl[r][i] <= z + 1e-9 && cutter.z(&stock, xs[i], y) > z + 1e-3;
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
                    while z > setup.floor + 1e-9 {
                        z = (z - p.step_down).max(setup.floor);
                        for lp in contours(&cl, &xs, &ys, z, &|x, y| cutter.z(&obstacles, x, y)) {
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
                        let work: Vec<bool> = pts.iter().map(|q| cutter.z(&stock, q[0], q[1]) > q[2] + 0.01 && !(p.shallow_only && steep(q))).collect();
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
            warnings.push(format!("{} ({:?}): {skipped} places left uncut, too short to ramp into", p.tool_name, p.op));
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
    Ok(Plan { moves: path.moves, warnings })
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
/// surface (narrow slots, inside corners, fine detail).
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
            total += 1;
            if cutter.z(&obstacles, x, y) > surface.at(i, j) + tol {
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

/// Holding tabs for a part cut free at `setup.floor`, as boxes for the planner to leave standing.
/// Sized to the part: width a 40th of its outline (3-10 mm), height a quarter of its cut depth
/// (1-3 mm); one per side through the part's middle, two on sides over 80 mm. Each reaches from
/// 1 mm into the part out past where a `d_max` cutter runs.
/// ponytail: tabs on the centre lines only; pick spots along the real outline if parts need it.
pub fn tabs(part: &[Tri], setup: &Setup, d_max: f64) -> Vec<Tri> {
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
    let width = (2.0 * (w + l) / 40.0).clamp(3.0, 10.0);
    let height = (0.25 * (hi[2] - setup.floor)).clamp(1.0, 3.0);
    let (z0, z1, out) = (setup.floor, setup.floor + height, d_max + 2.0);
    let spots = |len: f64, from: f64| if len > 80.0 { vec![from + len / 3.0, from + 2.0 * len / 3.0] } else { vec![from + len / 2.0] };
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
mod tests {
    use super::*;

    fn pass(op: OpKind, d: f64, stepover: f64, leave: f64) -> Pass {
        Pass {
            op,
            tool_name: format!("{d}"),
            tool_no: 1,
            tool: ToolKind::Flat,
            d,
            flute_len: None,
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
        let setup = Setup { stock: [20.0, 20.0, 5.0], floor: bot, safe_z: 5.0, res: 0.2 };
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

        // a finish only rides where material is: sink the block 1 mm under the stock top
        let sunk = box_tris([lo, lo, bot], [hi, hi, top - 1.0]);
        let finish = plan(&sunk, &[], &setup, &[pass(OpKind::Finish, 3.175, 0.5, 0.0)]).unwrap().moves;
        let on_top = finish.windows(2).any(|w| {
            let (a, b) = (w[0].p, w[1].p);
            !w[1].rapid && (a[2] + 1.0).abs() < 1e-9 && (b[2] + 1.0).abs() < 1e-9 && (a[1] - 10.0).abs() < 0.5 && a[0].min(b[0]) < 10.0 && a[0].max(b[0]) > 10.0
        });
        assert!(on_top, "finish never rode the block's top");
    }

    /// A jaw along the stock's front, its top 2 mm below the stock top: no move may bring the
    /// tool over it below its top.
    #[test]
    fn jaws_are_avoided() {
        let setup = Setup { stock: [20.0, 20.0, 10.0], floor: -10.0, safe_z: 5.0, res: 0.2 };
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
        let setup = Setup { stock: [30.0, 30.0, 4.0], floor: -4.0, safe_z: 5.0, res: 0.2 };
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
        let setup = Setup { stock: [20.0, 20.0, 3.0], floor: -3.0, safe_z: 10.0, res: 0.2 };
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
        let setup = Setup { stock: [20.0, 20.0, 7.0], floor: -7.0, safe_z: 5.0, res: 0.2 };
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

    /// A part cut free keeps four tabs bridging it to the stock, at the floor.
    #[test]
    fn tabs_hold_the_part() {
        let setup = Setup { stock: [40.0, 40.0, 6.0], floor: -6.0, safe_z: 5.0, res: 0.2 };
        let block = box_tris([10.0, 10.0, -6.0], [30.0, 30.0, 0.0]);
        let t = tabs(&block, &setup, 6.0);
        assert_eq!(t.len(), 4 * 12);
        assert_eq!(top(&t), Some(-6.0 + 1.5));
        let moves = plan(&block, &t, &setup, &[pass(OpKind::Rough, 6.0, 2.0, 0.0)]).unwrap().moves;
        // cuts reach the floor, but never over the left tab (x 2..11, y 18.5..21.5) below its top
        assert!(moves.iter().any(|m| !m.rapid && m.p[2] < -5.9));
        assert!(!moves.iter().any(|m| !m.rapid && m.p[2] < -4.6 && m.p[0] > 2.0 && m.p[0] < 10.0 && (m.p[1] - 20.0).abs() < 1.5));
        let f = flip(&block, setup.stock);
        assert_eq!(top(&f), Some(0.0));
    }

    #[test]
    fn strategy_measures() {
        let setup = Setup { stock: [30.0, 20.0, 10.0], floor: -10.0, safe_z: 5.0, res: 0.2 };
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
}
