//! Setups: the stock machined with one face up at a time. A scan of the part finds what no
//! cutter reaches from the top or the bottom: round holes and other openings that run right
//! through it sideways. Those are cut first, each side as a setup of its own while the stock is
//! still a whole block to clamp, then the top, then (two-sided) the bottom.
//!
//! Each setup has its own work frame, X/Y zero at the front-left corner of the stock as it then
//! sits and Z zero on its top: [`Frame`] takes points there from the stock's own frame (the top
//! setup's) and back.

use crate::cam::{self, Face, Hole, Op, OpKind, Pass, Tri};
use crate::tools::{self, Machine};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type Mat = [[f64; 3]; 3];

pub const IDENTITY: Mat = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The turn that puts `face` up: the stock's frame to that setup's, about the origin.
pub fn rot(face: Face) -> Mat {
    match face {
        Face::Top => IDENTITY,
        Face::Bottom => [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
        Face::Front => [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
        Face::Back => [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
        Face::Left => [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        Face::Right => [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
    }
}

pub fn apply(a: &Mat, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i][0] * p[0] + a[i][1] * p[1] + a[i][2] * p[2])
}

fn transpose(a: &Mat) -> Mat {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}

fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// A turn of `phi` radians about the unit axis `k`.
fn axis_angle(k: [f64; 3], phi: f64) -> Mat {
    let (s, c) = phi.sin_cos();
    let v = 1.0 - c;
    [
        [c + k[0] * k[0] * v, k[0] * k[1] * v - k[2] * s, k[0] * k[2] * v + k[1] * s],
        [k[1] * k[0] * v + k[2] * s, c + k[1] * k[1] * v, k[1] * k[2] * v - k[0] * s],
        [k[2] * k[0] * v - k[1] * s, k[2] * k[1] * v + k[0] * s, c + k[2] * k[2] * v],
    ]
}

/// Part of the way, `s` from 0 to 1, from turn `a` to turn `b`, about one fixed axis: how the
/// preview turns the stock over from one setup to the next.
pub fn between(a: &Mat, b: &Mat, s: f64) -> Mat {
    let rel = mat_mul(b, &transpose(a));
    let theta = ((rel[0][0] + rel[1][1] + rel[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0).acos();
    if theta < 1e-9 {
        return *b;
    }
    let len = |k: [f64; 3]| (k[0] * k[0] + k[1] * k[1] + k[2] * k[2]).sqrt();
    let skew = [rel[2][1] - rel[1][2], rel[0][2] - rel[2][0], rel[1][0] - rel[0][1]];
    let k = if len(skew) > 1e-6 {
        skew.map(|v| v / len(skew))
    } else {
        // half a turn: R + I is twice k kᵀ, so its longest column lies along k
        let cols: Vec<[f64; 3]> = (0..3).map(|j| std::array::from_fn(|i| rel[i][j] + if i == j { 1.0 } else { 0.0 })).collect();
        let c = cols.iter().copied().max_by(|a, b| len(*a).total_cmp(&len(*b))).unwrap_or([1.0, 0.0, 0.0]);
        c.map(|v| v / len(c))
    };
    mat_mul(&axis_angle(k, theta * s), a)
}

/// A setup's work frame, from the stock's: a proper turn, then a shift that puts the stock's
/// box at X 0 to `dims[0]`, Y 0 to `dims[1]` and Z `-dims[2]` to 0 again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub r: Mat,
    pub t: [f64; 3],
    /// The stock's size as it sits in this setup.
    pub dims: [f64; 3],
}

impl Frame {
    pub fn of(face: Face, stock: [f64; 3]) -> Frame {
        let r = rot(face);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for k in 0..8 {
            let c = apply(&r, [if k & 1 == 0 { 0.0 } else { stock[0] }, if k & 2 == 0 { 0.0 } else { stock[1] }, if k & 4 == 0 { 0.0 } else { -stock[2] }]);
            for i in 0..3 {
                (lo[i], hi[i]) = (lo[i].min(c[i]), hi[i].max(c[i]));
            }
        }
        // ±0 from the turn would only be noise
        let clean = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
        Frame { r, t: [clean(-lo[0]), clean(-lo[1]), clean(-hi[2])], dims: [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]] }
    }

    /// A point of the stock's frame, in this one.
    pub fn fwd(&self, p: [f64; 3]) -> [f64; 3] {
        let q = apply(&self.r, p);
        [q[0] + self.t[0], q[1] + self.t[1], q[2] + self.t[2]]
    }

    /// A point of this frame, in the stock's.
    pub fn back(&self, q: [f64; 3]) -> [f64; 3] {
        apply(&transpose(&self.r), [q[0] - self.t[0], q[1] - self.t[1], q[2] - self.t[2]])
    }

    pub fn tris(&self, tris: &[Tri]) -> Vec<Tri> {
        tris.iter().map(|t| t.map(|p| self.fwd(p))).collect()
    }
}

impl Face {
    /// As a heading: "Left side up".
    pub fn title(self) -> String {
        let n = self.name();
        format!("{}{} up", n[..1].to_uppercase(), &n[1..])
    }

    /// How to put the stock this face up, from how it lay at the start.
    pub fn how(self) -> &'static str {
        match self {
            Face::Top => "Put it top up again, as it lay at the start: the front at the front.",
            Face::Bottom => "Turn it over front to back: the front edge goes to the back, left stays left.",
            Face::Left => "Stand it on its right side, left side up: the top goes to the right, the front stays at the front.",
            Face::Right => "Stand it on its left side, right side up: the top goes to the left, the front stays at the front.",
            Face::Front => "Stand it on its back, front up: the top goes to the back, left stays left.",
            Face::Back => "Stand it on its front, back up: the top goes to the front, left stays left.",
        }
    }

    /// The faces a setup can put up, in the order a job does them: sides, then top, then bottom.
    pub const ALL: [Face; 6] = [Face::Left, Face::Right, Face::Front, Face::Back, Face::Top, Face::Bottom];
}

/// An opening right through the part along Z (in some setup's frame), closed round by the part.
#[derive(Clone, Debug)]
pub struct Opening {
    pub at: [f64; 2],
    /// Its diameter when round; otherwise that of a circle the same area.
    pub d: f64,
    pub round: bool,
    /// The widest tool that fits in it.
    pub width: f64,
    /// Its cells on the scan's grid.
    cells: Vec<usize>,
}

/// The openings right through a part along Z, on a grid over its outline.
pub struct Openings {
    lo: [f64; 2],
    res: f64,
    nx: usize,
    ny: usize,
    pub list: Vec<Opening>,
    /// The part's lowest and highest Z.
    pub low: f64,
    pub high: f64,
}

/// Openings narrower than this are left to the model's own tolerance.
const SMALLEST: f64 = 0.8;

/// Looks down Z through `part`: the openings right through it, closed round by it. Round ones
/// get their size and centre from the mesh's own points round their edge.
pub fn openings(part: &[Tri], res: f64) -> Openings {
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in part.iter().flatten() {
        for k in 0..3 {
            (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
        }
    }
    let empty = Openings { lo: [0.0; 2], res, nx: 0, ny: 0, list: Vec::new(), low: lo[2].min(0.0), high: hi[2].min(0.0) };
    if part.is_empty() || res <= 0.0 {
        return empty;
    }
    let g = [lo[0] - res, lo[1] - res];
    let (nx, ny) = (((hi[0] - lo[0]) / res).ceil() as usize + 3, ((hi[1] - lo[1]) / res).ceil() as usize + 3);
    if nx * ny > 16_000_000 {
        return empty;
    }
    // where the part is, seen from above
    let mut full = vec![false; nx * ny];
    for [a, b, c] in part {
        let det = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
        if det.abs() < 1e-12 {
            continue; // on edge: its neighbours cover it
        }
        let cells = |k: usize, n: usize| {
            let f = |v: f64| (((v - g[k]) / res).round().max(0.0) as usize).min(n - 1);
            f(a[k].min(b[k]).min(c[k]))..=f(a[k].max(b[k]).max(c[k]))
        };
        for j in cells(1, ny) {
            for i in cells(0, nx) {
                let (x, y) = (g[0] + i as f64 * res, g[1] + j as f64 * res);
                let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / det;
                let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / det;
                if l1 >= -1e-9 && l2 >= -1e-9 && 1.0 - l1 - l2 >= -1e-9 {
                    full[j * nx + i] = true;
                }
            }
        }
    }
    let mut seen = vec![false; nx * ny];
    let mut list = Vec::new();
    for start in 0..nx * ny {
        if full[start] || seen[start] {
            continue;
        }
        // one empty region; open if it reaches the grid's edge
        let (mut cells, mut stack, mut open) = (Vec::new(), vec![start], false);
        seen[start] = true;
        while let Some(c) = stack.pop() {
            cells.push(c);
            let (i, j) = (c % nx, c / nx);
            open |= i == 0 || j == 0 || i + 1 == nx || j + 1 == ny;
            let mut go = |n: usize| {
                if !full[n] && !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            };
            if i > 0 {
                go(c - 1);
            }
            if i + 1 < nx {
                go(c + 1);
            }
            if j > 0 {
                go(c - nx);
            }
            if j + 1 < ny {
                go(c + nx);
            }
        }
        if open || cells.len() < 3 {
            continue;
        }
        let at_of = |c: usize| [g[0] + (c % nx) as f64 * res, g[1] + (c / nx) as f64 * res];
        let n = cells.len() as f64;
        let mut at = cells.iter().map(|&c| at_of(c)).fold([0.0, 0.0], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
        let mut d = 2.0 * (n * res * res / std::f64::consts::PI).sqrt();
        let dist = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
        let reach = cells.iter().map(|&c| dist(at_of(c), at)).fold(0.0, f64::max);
        let round = n >= 12.0 && reach <= d / 2.0 + res;
        if round {
            // the mesh's points round the edge: their middle and their median distance from it
            let near = |at: [f64; 2], d: f64| -> Vec<[f64; 2]> {
                part.iter().flatten().map(|p| [p[0], p[1]]).filter(|p| (dist(*p, at) - d / 2.0).abs() <= 2.0 * res).collect()
            };
            let ring = near(at, d);
            if ring.len() >= 6 {
                let m = ring.len() as f64;
                at = ring.iter().fold([0.0, 0.0], |s, p| [s[0] + p[0] / m, s[1] + p[1] / m]);
                let mut r: Vec<f64> = near(at, d).iter().map(|p| dist(*p, at)).collect();
                r.sort_by(f64::total_cmp);
                if let Some(&mid) = r.get(r.len() / 2) {
                    d = 2.0 * mid;
                }
            }
        }
        // the widest tool that fits: twice the farthest any cell lies from the part
        let inside: std::collections::HashSet<usize> = cells.iter().copied().collect();
        let edge: Vec<[f64; 2]> = cells
            .iter()
            .flat_map(|&c| [c.wrapping_sub(1), c + 1, c.wrapping_sub(nx), c + nx])
            .filter(|&c| c < nx * ny && !inside.contains(&c))
            .map(at_of)
            .collect();
        let deep = cells.iter().map(|&c| edge.iter().map(|&e| dist(at_of(c), e)).fold(f64::MAX, f64::min)).fold(0.0, f64::max);
        let width = if round { d } else { (2.0 * deep - res).max(0.0) };
        list.push(Opening { at, d, round, width, cells });
    }
    list.retain(|o| o.d >= SMALLEST);
    Openings { lo: g, res, nx, ny, list, low: lo[2], high: hi[2] }
}

/// A side setup: a face of the stock up, the steps cut with it so, and why it is there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub face: Face,
    pub ops: Vec<Op>,
    #[serde(default)]
    pub why: String,
    /// How deep it cuts from its face, if not right through: half-way, to meet the opposite
    /// side's setup, when no tool reaches through from one end.
    #[serde(default)]
    pub depth: Option<f64>,
}

/// How a list of openings reads: "a 5.20 mm hole", "2 holes and an opening".
fn describe(list: &[&Opening]) -> String {
    let holes: Vec<f64> = list.iter().filter(|o| o.round).map(|o| o.d).collect();
    let other = list.len() - holes.len();
    let mut parts = Vec::new();
    match holes.len() {
        0 => {}
        1 => parts.push(format!("a {:.2} mm hole", holes[0])),
        n => {
            let (lo, hi) = (holes.iter().copied().fold(f64::MAX, f64::min), holes.iter().copied().fold(0.0, f64::max));
            parts.push(if hi - lo < 0.01 { format!("{n} holes of {lo:.2} mm") } else { format!("{n} holes of {lo:.2} to {hi:.2} mm") });
        }
    }
    match other {
        0 => {}
        1 => parts.push("an opening".into()),
        n => parts.push(format!("{n} openings")),
    }
    parts.join(" and ")
}

/// The side setups a scan of `part` (placed in `stock`, in the stock's frame) calls for: along
/// X, then along Y, the openings right through the part, each axis cut from the end where the
/// part comes nearest the stock's face (less to go through first), with steps from `kit`'s
/// tools. Where no tool reaches right through from one end, from both ends instead, each to a
/// little past the part's middle. Also notes on what nothing in the kit can cut.
pub fn propose(part: &[Tri], stock: [f64; 3], kit: &Machine, material: &str, res: f64) -> (Vec<Stage>, Vec<String>) {
    let (mut stages, mut notes) = (Vec::new(), Vec::new());
    for (a, b, runs) in [(Face::Left, Face::Right, "left to right"), (Face::Front, Face::Back, "front to back")] {
        let look = |f: Face| {
            let fr = Frame::of(f, stock);
            openings(&fr.tris(part), res)
        };
        let (oa, ob) = (look(a), look(b));
        let ((face, o), (other, oo)) = if ob.high > oa.high + 1e-6 { ((b, ob), (a, oa)) } else { ((a, oa), (b, ob)) };
        if o.list.is_empty() {
            continue;
        }
        let round: Vec<f64> = o.list.iter().filter(|x| x.round).map(|x| x.d).collect();
        let other_w: Vec<f64> = o.list.iter().filter(|x| !x.round).map(|x| x.width).collect();
        let what = capital(&describe(&o.list.iter().collect::<Vec<_>>()));
        let it = if o.list.len() > 1 { "them" } else { "it" };
        let depth = -o.low;
        let (ops, missing) = tools::side_ops(kit, material, depth, &round, &other_w);
        if missing.is_empty() {
            let why = format!("{what} {runs} through the part, {depth:.1} mm: no cutter reaches {it} from the top or the bottom. Cut first, with the {} up, while the stock is still a block to clamp.", face.name());
            stages.push(Stage { face, ops, why, depth: None });
            continue;
        }
        // from both ends, each a little past the part's middle
        let half = |o: &Openings| -(o.high + o.low) / 2.0 + 0.5;
        let (da, db) = (half(&o), half(&oo));
        let (ops_a, miss_a) = tools::side_ops(kit, material, da, &round, &other_w);
        let (ops_b, miss_b) = tools::side_ops(kit, material, db, &round, &other_w);
        if miss_a.len() + miss_b.len() < 2 * missing.len() {
            let why = |f: Face, d: f64, n: usize| {
                format!("{what} {runs} through the part, {depth:.1} mm: no cutter reaches {it} from the top or the bottom, and no tool reaches right through from one end. Half {n} of 2: {d:.1} mm in with the {} up, to meet the other half in the middle; both before the top, while the stock is still a block.", f.name())
            };
            notes.extend(miss_a.into_iter().map(|n| format!("{}: {n}", face.title())));
            notes.extend(miss_b.into_iter().map(|n| format!("{}: {n}", other.title())));
            stages.push(Stage { face, ops: ops_a, why: why(face, da, 1), depth: Some(da) });
            stages.push(Stage { face: other, ops: ops_b, why: why(other, db, 2), depth: Some(db) });
            continue;
        }
        notes.extend(missing.into_iter().map(|n| format!("{}: {n}", face.title())));
        let why = format!("{what} {runs} through the part, {depth:.1} mm: no cutter reaches {it} from the top or the bottom. Cut first, with the {} up, while the stock is still a block to clamp.", face.name());
        stages.push(Stage { face, ops, why, depth: None });
    }
    (stages, notes)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// A side setup ready to plan: its part, the vise and jaws round the stock as it then sits, the
/// planner's settings and the passes, all in its own frame.
pub struct SidePlan {
    pub face: Face,
    pub part: Vec<Tri>,
    pub avoid: Vec<Tri>,
    pub setup: cam::Setup,
    pub passes: Vec<Pass>,
}

/// Sets up `stage` to plan: its round openings drilled or bored where `passes` have a drill or
/// end mill for them, every other opening roughed out, and nothing else cut.
pub fn prepare(stage: &Stage, part: &[Tri], base: &cam::Setup, avoid: Vec<Tri>, passes: Vec<Pass>) -> SidePlan {
    let fr = Frame::of(stage.face, base.stock);
    let p = fr.tris(part);
    let o = openings(&p, base.res);
    let floor = o.low.max(-fr.dims[2]).max(stage.depth.map_or(f64::MIN, |d| -d));
    let mut holes = Vec::new();
    let mut rough = vec![false; o.nx * o.ny];
    for x in &o.list {
        let drilled = x.round
            && passes.iter().any(|q| match q.op {
                OpKind::Drill => (x.d - q.d).abs() <= 0.05,
                OpKind::Bore => x.d >= q.d + 0.1,
                _ => false,
            });
        if drilled {
            holes.push(Hole { at: x.at, d: x.d, top: o.high, bottom: floor });
        } else {
            x.cells.iter().for_each(|&c| rough[c] = true);
        }
    }
    let (lo, res, nx, ny) = (o.lo, o.res, o.nx, o.ny);
    let region = move |x: f64, y: f64| {
        let (i, j) = (((x - lo[0]) / res).round(), ((y - lo[1]) / res).round());
        i >= 0.0 && j >= 0.0 && (i as usize) < nx && (j as usize) < ny && rough[j as usize * nx + i as usize]
    };
    let setup = cam::Setup {
        holes,
        cones: Vec::new(),
        stock: fr.dims,
        floor,
        safe_z: base.safe_z,
        res: base.res,
        keep_outside: false,
        vise_gap: base.vise_gap,
        tabs: Vec::new(),
        cut_out_at: None,
        force_through: false,
        to_surface: false,
        progress: None,
        region: Some(Arc::new(region)),
    };
    SidePlan { face: stage.face, part: p, avoid, setup, passes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-9)
    }

    /// Every face's frame puts the stock's box back at the origin, that face on top, and takes
    /// points back where they came from.
    #[test]
    fn frames_put_each_face_up() {
        let stock = [40.0, 30.0, 10.0];
        for f in Face::ALL {
            let fr = Frame::of(f, stock);
            let mut lo = [f64::MAX; 3];
            let mut hi = [f64::MIN; 3];
            for k in 0..8 {
                let p = [if k & 1 == 0 { 0.0 } else { 40.0 }, if k & 2 == 0 { 0.0 } else { 30.0 }, if k & 4 == 0 { 0.0 } else { -10.0 }];
                let q = fr.fwd(p);
                assert!(close(fr.back(q), p), "{f:?} takes points back");
                for i in 0..3 {
                    (lo[i], hi[i]) = (lo[i].min(q[i]), hi[i].max(q[i]));
                }
            }
            assert!(close(lo, [0.0, 0.0, -fr.dims[2]]) && close(hi, [fr.dims[0], fr.dims[1], 0.0]), "{f:?}: {lo:?} {hi:?}");
            // the face's middle lands on top
            let mid = match f {
                Face::Top => [20.0, 15.0, 0.0],
                Face::Bottom => [20.0, 15.0, -10.0],
                Face::Front => [20.0, 0.0, -5.0],
                Face::Back => [20.0, 30.0, -5.0],
                Face::Left => [0.0, 15.0, -5.0],
                Face::Right => [40.0, 15.0, -5.0],
            };
            assert!(fr.fwd(mid)[2].abs() < 1e-9, "{f:?} up");
        }
        assert_eq!(Frame::of(Face::Left, stock).dims, [10.0, 30.0, 40.0]);
        // the bottom's frame is the turn over front to back two-sided jobs always made
        let p = [3.0, 4.0, -2.0];
        assert!(close(Frame::of(Face::Bottom, stock).fwd(p), [3.0, 26.0, -8.0]));
    }

    /// The preview's turn from one face to the next ends on the next, by way of a real turn.
    #[test]
    fn turns_run_between_faces() {
        for (a, b) in [(Face::Top, Face::Bottom), (Face::Left, Face::Top), (Face::Front, Face::Right), (Face::Top, Face::Top)] {
            let (ra, rb) = (rot(a), rot(b));
            let end = between(&ra, &rb, 1.0);
            assert!((0..3).all(|i| close(end[i], rb[i])), "{a:?} to {b:?}");
            let start = between(&ra, &rb, 0.0);
            assert!((0..3).all(|i| close(start[i], ra[i])));
            // half-way it is still a turn: columns of unit length
            let half = between(&ra, &rb, 0.5);
            for j in 0..3 {
                let l: f64 = (0..3).map(|i| half[i][j] * half[i][j]).sum();
                assert!((l - 1.0).abs() < 1e-9);
            }
        }
    }

    /// A block with a round hole along X and a square one along Y: seen from the left, one
    /// round opening the size of the hole; from the front, one square opening.
    #[test]
    fn finds_holes_through_the_side() {
        // a 20 x 20 x 20 block at the stock's middle, a 6 mm hole along X at Y 10, Z -10, and a
        // 4 mm square hole along Y at X 10, Z -4 (in the block's own frame)
        let stock = [30.0, 30.0, 25.0];
        let mut part = Vec::new();
        let (r, cy, cz) = (3.0, 15.0, -12.5);
        // the block as slabs round the holes is fiddly: build it from a solid of voxels instead
        let res = 0.5;
        let solid = |x: f64, y: f64, z: f64| {
            let inb = (5.0..25.0).contains(&x) && (5.0..25.0).contains(&y) && (-22.5..-2.5).contains(&z);
            let round = (y - cy).hypot(z - cz) < r;
            let square = (x - 15.0).abs() < 2.0 && (z + 6.5).abs() < 2.0;
            inb && !round && !square
        };
        let m = (30.0 / res) as i64;
        for i in 0..m {
            for j in 0..m {
                for k in 0..(25.0 / res) as i64 {
                    let (x, y, z) = ((i as f64 + 0.5) * res, (j as f64 + 0.5) * res, -(k as f64 + 0.5) * res);
                    if !solid(x, y, z) {
                        continue;
                    }
                    // faces only where the neighbour is empty
                    let lo = [i as f64 * res, j as f64 * res, -(k as f64 + 1.0) * res];
                    let hi = [lo[0] + res, lo[1] + res, lo[2] + res];
                    let nb = [(-1.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, -1.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, -1.0), (0.0, 0.0, 1.0)];
                    if nb.iter().any(|d| !solid(x + d.0 * res, y + d.1 * res, z + d.2 * res)) {
                        part.extend(cam::box_tris(lo, hi));
                    }
                }
            }
        }
        let left = Frame::of(Face::Left, stock);
        let o = openings(&left.tris(&part), 0.25);
        assert_eq!(o.list.len(), 1, "one opening along X: {:?}", o.list.iter().map(|x| (x.at, x.d, x.round)).collect::<Vec<_>>());
        let h = &o.list[0];
        assert!(h.round, "the X hole is round");
        assert!((h.d - 6.0).abs() < 1.0, "about 6 mm: {}", h.d);
        let c = left.back([h.at[0], h.at[1], 0.0]);
        assert!((c[1] - cy).abs() < 0.6 && (c[2] - cz).abs() < 0.6, "at Y {} Z {}", c[1], c[2]);
        let front = Frame::of(Face::Front, stock);
        let o = openings(&front.tris(&part), 0.25);
        assert_eq!(o.list.len(), 1);
        assert!(!o.list[0].round, "the Y hole is square");
        assert!(o.list[0].width > 3.0 && o.list[0].width < 4.6, "a 4 mm tool fits it: {}", o.list[0].width);
        // from the top nothing goes right through
        assert!(openings(&part, 0.25).list.is_empty());
    }
}
