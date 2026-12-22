//! Preview: the stock cut away move by move (a height map swept by each cutter's profile), the
//! playback controls, and the export dialog.

use crate::cam::{Face, Move, Pass, ToolKind};
use crate::setups::Frame;
use crate::theme::{self, Icon};
use crate::{App, Up, op_label};
use cad_values::Vec3;
use egui::vec2;

/// The stock as grids of heights cut down by the moves played so far: its top, its bottom
/// (a second side's moves, kept in the stock's frame, cut it up from below), and for each side
/// setup that face's own heights, in its frame, cut down from that face.
pub struct Sim {
    stock: [f64; 3],
    nx: usize,
    ny: usize,
    res: f64,
    h: Vec<f32>,
    /// The stock's bottom, raised where the second side cut up into it.
    b: Vec<f32>,
    /// The side setups' cuts.
    sides: Vec<SideMap>,
    /// Moves applied so far.
    pub applied: usize,
    /// A cutting move went through the stock at rapid: the index of the first.
    pub crash: Option<usize>,
    /// The solid's surface last made, and how many moves in: it is slow to make.
    solid: std::cell::RefCell<Option<(usize, cad_mesh::Mesh)>>,
}

/// A side face's heights, in its setup's frame: 0 where nothing cut it.
struct SideMap {
    face: Face,
    frame: Frame,
    nx: usize,
    ny: usize,
    h: Vec<f32>,
}

impl SideMap {
    fn at(&self, res: f64, q: [f64; 3]) -> Option<usize> {
        let (i, j) = ((q[0] / res).round(), (q[1] / res).round());
        (i >= 0.0 && j >= 0.0 && (i as usize) < self.nx && (j as usize) < self.ny).then(|| j as usize * self.nx + i as usize)
    }
}

/// Cells at most this many: finer looks better, coarser plays faster.
const MAX_CELLS: f64 = 160_000.0;

/// Samples at most this many for the stock's solid once side setups cut into it.
const MAX_SAMPLES: f64 = 1_000_000.0;

impl Sim {
    pub fn new(stock: [f64; 3]) -> Sim {
        // one cell size for every face's grid, from the biggest face
        let area = (stock[0] * stock[1]).max(stock[0] * stock[2]).max(stock[1] * stock[2]);
        let res = (area / MAX_CELLS).sqrt().max(0.1);
        let (nx, ny) = ((stock[0] / res).ceil() as usize + 1, (stock[1] / res).ceil() as usize + 1);
        Sim { stock, nx, ny, res, h: vec![0.0; nx * ny], b: vec![-stock[2] as f32; nx * ny], sides: Vec::new(), applied: 0, crash: None, solid: Default::default() }
    }

    pub fn fits(&self, stock: [f64; 3]) -> bool {
        self.stock == stock
    }

    /// Plays `moves` up to `upto`: onward from where it got to, or from the start when going back.
    /// Each setup in `ups` cuts from its own face: the bottom's tool points up, a side's in from
    /// that side.
    pub fn advance(&mut self, moves: &[Move], passes: &[Pass], ups: &[Up], upto: usize) {
        let upto = upto.min(moves.len());
        if upto < self.applied {
            self.h.fill(0.0);
            self.b.fill(-self.stock[2] as f32);
            self.sides.clear();
            (self.applied, self.crash) = (0, None);
        }
        let mut kernels: Vec<Option<Vec<(isize, isize, f32)>>> = vec![None; passes.len()];
        for i in self.applied.max(1)..upto {
            let (a, b) = (moves[i - 1], moves[i]);
            if ups.iter().any(|u| u.moves == i) {
                // turning the stock: no move joins two setups
                continue;
            }
            let face = ups.iter().rev().find(|u| u.moves <= i).map_or(Face::Top, |u| u.face);
            let k = kernels[b.pass].get_or_insert_with(|| kernel(&passes[b.pass], self.res));
            if b.rapid {
                // a rapid through the stock still standing is a crash: note it, but cut anyway
                if self.crash.is_none() && self.inside(a.p, b.p) {
                    self.crash = Some(i);
                }
            }
            if matches!(face, Face::Top | Face::Bottom) {
                let up = face == Face::Bottom;
                let len = ((b.p[0] - a.p[0]).powi(2) + (b.p[1] - a.p[1]).powi(2)).sqrt();
                let n = (len / (self.res * 0.7)).ceil().max(1.0) as usize;
                for s in 0..=n {
                    let t = s as f64 / n as f64;
                    let p = [a.p[0] + (b.p[0] - a.p[0]) * t, a.p[1] + (b.p[1] - a.p[1]) * t, a.p[2] + (b.p[2] - a.p[2]) * t];
                    self.stamp(p, k, up);
                }
                continue;
            }
            // a side: in its own frame, cut down from its face
            let m = match self.sides.iter().position(|m| m.face == face) {
                Some(m) => m,
                None => {
                    let frame = Frame::of(face, self.stock);
                    let (nx, ny) = ((frame.dims[0] / self.res).ceil() as usize + 1, (frame.dims[1] / self.res).ceil() as usize + 1);
                    self.sides.push(SideMap { face, frame, nx, ny, h: vec![0.0; nx * ny] });
                    self.sides.len() - 1
                }
            };
            let res = self.res;
            let side = &mut self.sides[m];
            let (fa, fb) = (side.frame.fwd(a.p), side.frame.fwd(b.p));
            let len = ((fb[0] - fa[0]).powi(2) + (fb[1] - fa[1]).powi(2)).sqrt();
            let n = (len / (res * 0.7)).ceil().max(1.0) as usize;
            let bottom = -side.frame.dims[2] as f32;
            for s in 0..=n {
                let t = s as f64 / n as f64;
                let q = [fa[0] + (fb[0] - fa[0]) * t, fa[1] + (fb[1] - fa[1]) * t, fa[2] + (fb[2] - fa[2]) * t];
                let (ci, cj) = ((q[0] / res).round() as isize, (q[1] / res).round() as isize);
                for &(di, dj, dz) in k.iter() {
                    let (i, j) = (ci + di, cj + dj);
                    if i < 0 || j < 0 || i as usize >= side.nx || j as usize >= side.ny {
                        continue;
                    }
                    let c = &mut side.h[j as usize * side.nx + i as usize];
                    *c = c.min(q[2] as f32 + dz).max(bottom);
                }
            }
        }
        self.applied = upto.max(self.applied);
    }

    /// Whether stock still stands at `p`, clear of its cut surfaces by a little.
    fn solid(&self, p: [f64; 3]) -> bool {
        let (i, j) = ((p[0] / self.res).round(), (p[1] / self.res).round());
        if i < 0.0 || j < 0.0 || i as usize >= self.nx || j as usize >= self.ny {
            return false;
        }
        let c = j as usize * self.nx + i as usize;
        let z = p[2] as f32;
        if !(z < self.h[c] - 0.05 && z > self.b[c] + 0.05) {
            return false;
        }
        self.sides.iter().all(|m| {
            let q = m.frame.fwd(p);
            m.at(self.res, q).is_none_or(|c| (q[2] as f32) < m.h[c] - 0.05)
        })
    }

    /// Whether the straight line from a to b passes through the stock still standing anywhere
    /// along it (not just at its ends: a long rapid can cross the part between two clear points).
    fn inside(&self, a: [f64; 3], b: [f64; 3]) -> bool {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        let n = (len / self.res).ceil().max(1.0) as usize;
        (0..=n).any(|s| {
            let t = s as f64 / n as f64;
            self.solid([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t])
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

    /// The stock as it stands. Cut from the top and bottom only: its two surfaces as height
    /// grids. Cut from the sides too: the surface of its solid, sampled on a grid.
    pub fn mesh(&self) -> cad_mesh::Mesh {
        if self.sides.is_empty() {
            return self.heights_mesh();
        }
        let mut kept = self.solid.borrow_mut();
        match &*kept {
            Some((n, m)) if *n == self.applied => m.clone(),
            _ => {
                let m = self.solid_mesh();
                *kept = Some((self.applied, m.clone()));
                m
            }
        }
    }

    /// How deep inside the stock still standing `p` is, about: below 0 outside it.
    fn depth(&self, p: [f64; 3]) -> f32 {
        let [sx, sy, sz] = self.stock;
        let mut v = p[0].min(sx - p[0]).min(p[1]).min(sy - p[1]).min(-p[2]).min(p[2] + sz) as f32;
        let (i, j) = (((p[0] / self.res).round().max(0.0) as usize).min(self.nx - 1), ((p[1] / self.res).round().max(0.0) as usize).min(self.ny - 1));
        let c = j * self.nx + i;
        let z = p[2] as f32;
        v = v.min(self.h[c] - z).min(z - self.b[c]);
        for m in &self.sides {
            let q = m.frame.fwd(p);
            let (i, j) = (((q[0] / self.res).round().max(0.0) as usize).min(m.nx - 1), ((q[1] / self.res).round().max(0.0) as usize).min(m.ny - 1));
            v = v.min(m.h[j * m.nx + i] - q[2] as f32);
        }
        v
    }

    /// The solid's surface by surface nets: a point in each grid cell the surface crosses, at
    /// the middle of where it crosses the cell's edges, and a quad round each edge it crosses.
    fn solid_mesh(&self) -> cad_mesh::Mesh {
        let [sx, sy, sz] = self.stock;
        let g = (sx * sy * sz / MAX_SAMPLES).cbrt().max(self.res);
        let lo = [-g, -g, -sz - g];
        let n = [((sx + 2.0 * g) / g).ceil() as usize + 1, ((sy + 2.0 * g) / g).ceil() as usize + 1, ((sz + 2.0 * g) / g).ceil() as usize + 1];
        let at = |i: usize, j: usize, k: usize| [lo[0] + i as f64 * g, lo[1] + j as f64 * g, lo[2] + k as f64 * g];
        let idx = |i: usize, j: usize, k: usize| (k * n[1] + j) * n[0] + i;
        let mut f = vec![0f32; n[0] * n[1] * n[2]];
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    f[idx(i, j, k)] = self.depth(at(i, j, k));
                }
            }
        }
        let mut m = cad_mesh::Mesh::default();
        let mut vert = vec![u32::MAX; n[0] * n[1] * n[2]];
        const CORNERS: [[usize; 3]; 8] = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0], [0, 0, 1], [1, 0, 1], [0, 1, 1], [1, 1, 1]];
        const EDGES: [[usize; 2]; 12] = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
        for k in 0..n[2] - 1 {
            for j in 0..n[1] - 1 {
                for i in 0..n[0] - 1 {
                    let v: [f32; 8] = std::array::from_fn(|c| f[idx(i + CORNERS[c][0], j + CORNERS[c][1], k + CORNERS[c][2])]);
                    let inside = v.iter().filter(|x| **x > 0.0).count();
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let (mut sum, mut cnt) = ([0.0f64; 3], 0.0);
                    for [a, b] in EDGES {
                        if (v[a] > 0.0) == (v[b] > 0.0) {
                            continue;
                        }
                        let t = f64::from(v[a] / (v[a] - v[b]));
                        for d in 0..3 {
                            sum[d] += CORNERS[a][d] as f64 + (CORNERS[b][d] as f64 - CORNERS[a][d] as f64) * t;
                        }
                        cnt += 1.0;
                    }
                    let p = at(i, j, k);
                    let q = [p[0] + g * sum[0] / cnt, p[1] + g * sum[1] / cnt, p[2] + g * sum[2] / cnt];
                    // outward: down the depth's slope across the cell
                    let grad = |d: usize| -> f64 { (0..8).map(|c| if CORNERS[c][d] == 1 { f64::from(v[c]) } else { -f64::from(v[c]) }).sum() };
                    let nv = [-grad(0), -grad(1), -grad(2)];
                    let len = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt().max(1e-12);
                    vert[idx(i, j, k)] = m.positions.len() as u32;
                    m.positions.push(Vec3::new(q[0], q[1], q[2]));
                    m.normals.push(Vec3::new(nv[0] / len, nv[1] / len, nv[2] / len));
                }
            }
        }
        // a quad round each crossed edge, from the four cells sharing it, facing outward
        for k in 1..n[2] - 1 {
            for j in 1..n[1] - 1 {
                for i in 1..n[0] - 1 {
                    let here = f[idx(i, j, k)] > 0.0;
                    for axis in 0..3 {
                        let (a, b) = match axis {
                            0 => (idx(i + 1, j, k), [idx(i, j - 1, k - 1), idx(i, j, k - 1), idx(i, j, k), idx(i, j - 1, k)]),
                            1 => (idx(i, j + 1, k), [idx(i - 1, j, k - 1), idx(i - 1, j, k), idx(i, j, k), idx(i, j, k - 1)]),
                            _ => (idx(i, j, k + 1), [idx(i - 1, j - 1, k), idx(i, j - 1, k), idx(i, j, k), idx(i - 1, j, k)]),
                        };
                        if a >= f.len() || here == (f[a] > 0.0) {
                            continue;
                        }
                        let q = b.map(|c| vert[c]);
                        if q.contains(&u32::MAX) {
                            continue;
                        }
                        // inside at the low end: the surface faces up the axis
                        if here {
                            m.triangles.push([q[0], q[1], q[2]]);
                            m.triangles.push([q[0], q[2], q[3]]);
                        } else {
                            m.triangles.push([q[0], q[2], q[1]]);
                            m.triangles.push([q[0], q[3], q[2]]);
                        }
                    }
                }
            }
        }
        m.tri_face = vec![0; m.triangles.len()];
        m
    }

    /// The stock cut from the top and bottom only: both surfaces with smooth normals, and the walls round
    /// its edge. Where the two surfaces meet the stock is cut right through: nothing is drawn.
    fn heights_mesh(&self) -> cad_mesh::Mesh {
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

/// The export step's choices.
pub struct ExportState {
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
        ExportState { one_file: true, chosen: Vec::new(), saving: None, confirm: None }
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

/// Minutes as a clock: 6:32, or 1:04:10 from an hour.
pub(crate) fn clock(min: f64) -> String {
    let s = (min * 60.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// How far into the job move `at` is, in minutes: through its run in proportion to its moves.
pub(crate) fn elapsed(runs: &[crate::cam::Run], at: usize) -> f64 {
    // ponytail: linear in moves within a run, not in time; per-move times if the clock must be exact
    runs.iter().find(|r| at < r.to).map_or_else(|| runs.last().map_or(0.0, |r| r.before + r.min), |r| r.before + r.min * at.saturating_sub(r.from) as f64 / (r.to - r.from) as f64)
}

/// The playback track: a segment per run, as long as its time, filled as far as move `at`,
/// with `pick` outlined. Gives the move clicked or dragged to.
fn track(ui: &mut egui::Ui, runs: &[crate::cam::Run], at: usize, pick: Option<usize>, w: f32) -> Option<usize> {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), egui::Sense::click_and_drag());
    let total = runs.iter().map(|r| r.min).sum::<f64>().max(1e-9);
    let gap = 2.0;
    let usable = w - gap * runs.len().saturating_sub(1) as f32;
    let p = ui.painter();
    // each run's left edge and width; at least 3 wide, so a very short run still shows
    let mut spans = Vec::with_capacity(runs.len());
    let mut x = r.left();
    let mut head = None;
    for (i, run) in runs.iter().enumerate() {
        let sw = ((run.min / total) as f32 * usable).max(3.0);
        let seg = egui::Rect::from_min_size(egui::pos2(x, r.center().y - 4.0), vec2(sw, 8.0));
        p.rect_filled(seg, 3.0, theme::line());
        let f = if at >= run.to { 1.0 } else if at <= run.from { 0.0 } else { (at - run.from) as f32 / (run.to - run.from) as f32 };
        if f > 0.0 {
            p.rect_filled(egui::Rect::from_min_size(seg.min, vec2(sw * f, 8.0)), 3.0, theme::accent());
        }
        if pick == Some(i) {
            p.rect_stroke(seg.expand(2.0), 4.0, egui::Stroke::new(1.0, theme::accent()), egui::StrokeKind::Outside);
        }
        if (run.from..run.to).contains(&at) {
            head = Some(x + sw * f);
        }
        spans.push((x, sw));
        x += sw + gap;
    }
    p.circle_filled(egui::pos2(head.unwrap_or(x - gap), r.center().y), 8.0, theme::accent());
    let pos = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.dragged())?;
    let i = spans.iter().rposition(|(sx, _)| pos.x >= *sx).unwrap_or(0);
    let (sx, sw) = spans.get(i)?;
    let f = ((pos.x - sx) / sw).clamp(0.0, 1.0) as f64;
    let run = &runs[i];
    Some(if pos.x > x - gap { usize::MAX } else { run.from + (f * (run.to - run.from) as f64) as usize })
}

impl App {
    /// The right panel while previewing: what is shown, the job's numbers, the warnings.
    pub(crate) fn preview_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Simulation").size(17.0).family(theme::bold()).color(theme::accent()));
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
        if s.ups.len() > 1 {
            let list: Vec<String> = s.ups.iter().enumerate().map(|(n, u)| format!("{} {}", n + 1, u.face.title().to_lowercase())).collect();
            ui.colored_label(theme::warn(), format!("{} setups: {}. The stock is turned and zeroed again between them.", s.ups.len(), list.join(", ")));
        }
        for w in &s.warnings {
            ui.colored_label(theme::warn(), format!("• {w}"));
        }
    }

    /// Play, pause, scrub and speed, over the bottom of the 3D view.
    pub(crate) fn playback_bar(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let Some(s) = &self.sliced else { return };
        let n = s.moves.len();
        // over the command bar
        let bar = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 24.0 - 56.0 - 36.0), vec2((rect.width() - 40.0).min(760.0), 52.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 4)).show(&mut ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let text = egui::RichText::new(if self.playing { "Pause" } else { "Play" }).size(17.0).family(theme::bold()).color(theme::on_accent());
                let play = ui.add_sized(vec2(96.0, 44.0), egui::Button::new(text).fill(theme::accent()).corner_radius(8.0));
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
                    (self.playing, self.shown, self.dirty, self.play_hint, self.path_pick) = (false, usize::MAX, true, false, None);
                }
                let at = self.shown.min(n);
                let w = (ui.available_width() - 360.0).max(80.0);
                if let Some(to) = track(ui, &self.runs, at, self.path_pick, w) {
                    (self.shown, self.playing, self.dirty, self.play_hint) = (to, false, true, false);
                }
                // the run picked follows playback and scrubbing
                if self.playing || self.shown.min(n) != at {
                    self.path_pick = self.runs.iter().position(|r| (r.from..r.to).contains(&self.shown));
                }
                let total = self.runs.last().map_or(0.0, |r| r.before + r.min);
                ui.label(egui::RichText::new(format!("{} of {}", clock(elapsed(&self.runs, self.shown.min(n))), clock(total))).size(16.0));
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

    /// Playback stopped where the stock is turned for the next setup: what to do on the machine.
    pub(crate) fn turn_over_window(&mut self, ctx: &egui::Context) {
        let up = self.sliced.as_ref().and_then(|s| Some((s.ups.get(self.turn_asked)?.face, s.ups.len())));
        let (true, true, Some((face, count))) = (self.turn_note, self.previewing, up) else {
            self.turn_note = false;
            return;
        };
        let k = self.turn_asked;
        let mut open = true;
        egui::Window::new(format!("Setup {} of {count}: {}", k + 1, face.title().to_lowercase())).id(egui::Id::unique("turn the stock")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, [0.0, 70.0]).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(format!("Setup {k} is done. On the machine, before setup {}:", k + 1));
            ui.add_space(6.0);
            let steps = [face.how(), "Clamp it again, square in the vise.", "Re-zero (index) X and Y on the stock's front-left corner as it now sits.", "Re-zero Z on its new top."];
            for (n, step) in steps.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{}.", n + 1));
                    ui.label(*step);
                });
            }
            ui.add_space(4.0);
            ui.weak("The job pauses here (M0) so you can, or this setup comes as its own files.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, &format!("Carry on with setup {}", k + 1)).clicked() {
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

    /// The windows of a save in progress, and of files already there.
    pub(crate) fn export_window(&mut self, ctx: &egui::Context) {
        self.saving_window(ctx);
        self.overwrite_window(ctx);
    }

    /// The Export step's list: the programs, one per tool run, and which of them to save.
    pub(crate) fn export_list(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.sliced else {
            ui.label(egui::RichText::new("No toolpaths yet.").color(theme::muted()));
            return;
        };
        if self.export.chosen.len() != s.split.len() {
            self.export.chosen = vec![true; s.split.len()];
        }
        ui.label(egui::RichText::new(if self.export.one_file { "One file with M6 tool changes, holding every tool run:" } else { "One file per tool run: tick the ones to save." }).small().color(theme::muted()));
        ui.add_space(4.0);
        for (i, (name, _)) in s.split.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_enabled(!self.export.one_file, egui::Checkbox::without_text(&mut self.export.chosen[i]));
                ui.vertical(|ui| {
                    ui.label(format!("{} {name}", i + 1));
                    let tool = name.rsplit(": ").next().unwrap_or(name);
                    let ops: Vec<&str> = s.passes.iter().filter(|p| p.tool_name == tool).map(|p| op_label(p.op)).collect();
                    ui.label(egui::RichText::new(ops.join(", ")).small().color(theme::muted()));
                });
            });
            ui.add_space(4.0);
        }
    }

    /// The Export step's card: one file or one per tool, save, or go to the machine.
    pub(crate) fn export_card(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(s) = &self.sliced else {
            ui.label(egui::RichText::new("Nothing to save yet").size(17.0).family(theme::bold()).color(theme::accent()));
            ui.label("Make the toolpaths in Paths first.");
            if ui.button("Go to Paths").clicked() {
                self.go(crate::Step::Paths);
            }
            return;
        };
        ui.label(egui::RichText::new("Save G-code").size(17.0).family(theme::bold()).color(theme::accent()));
        ui.selectable_value(&mut self.export.one_file, true, "One file, M6 tool changes");
        ui.selectable_value(&mut self.export.one_file, false, "One file per tool");
        ui.small(if self.export.one_file { "For gSender and controllers set up for tool changes." } else { "For GRBL senders without tool changes: pick which programs to save." });
        if self.stale {
            ui.colored_label(theme::warn(), "Changed since the toolpaths were generated.");
        }
        let (_, _, min) = crate::cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
        ui.label(format!("Estimated time {}", time(min)));
        ui.add_space(8.0);
        let (mut save, mut send) = (false, false);
        let b = egui::Button::new(egui::RichText::new("Save…").color(theme::on_accent()).strong().size(14.0)).fill(theme::accent()).corner_radius(8.0);
        if ui.add_sized(vec2(ui.available_width(), 52.0), b).clicked() {
            save = true;
        }
        if ui.add(egui::Button::new("Go to Machine").min_size(vec2(ui.available_width(), 32.0))).clicked() {
            send = true;
        }
        let name = self.model.as_ref().map_or("job".to_string(), |m| m.name.clone());
        if save {
            if self.export.one_file {
                if let Some(path) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "ngc"]).set_file_name(format!("{name}.nc")).save_file() {
                    self.export.saving = Some(start_saving(vec![(path, s.m6.clone())], &ctx));
                }
            } else if !self.export.chosen.iter().any(|c| *c) {
                self.error = Some("Tick at least one tool run to save".into());
            } else if let Some(path) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "ngc"]).set_file_name(format!("{name}.nc")).save_file() {
                // A file name, not a folder: Windows' folder picker gives nothing back for some
                // places (libraries, some Quick access entries). Each program goes beside it.
                let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                let stem = path.file_stem().map_or(name.clone(), |s| s.to_string_lossy().into_owned());
                let ext = path.extension().map_or("nc".to_string(), |e| e.to_string_lossy().into_owned());
                let files: Vec<(std::path::PathBuf, String)> = s.split.iter().enumerate().filter(|(i, _)| self.export.chosen.get(*i).copied().unwrap_or(true)).map(|(i, (tool, g))| (dir.join(format!("{stem}_T{}_{}.{ext}", i + 1, short(tool))), g.clone())).collect();
                // the save dialog asked about the name given, not the files made from it
                if files.iter().any(|f| f.0.exists()) {
                    self.export.confirm = Some(files);
                } else {
                    self.export.saving = Some(start_saving(files, &ctx));
                }
            }
        }
        if send {
            self.tab = crate::Tab::Device;
        }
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
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], &[], moves.len());
        assert_eq!(s.crash, Some(6));
    }

    /// A 6 mm flat cutting a slot 2 deep along X leaves a 6 mm wide groove, nothing else; going
    /// back to the start puts the stock back.
    #[test]
    fn cuts_a_slot() {
        let mv = |rapid, p| Move { rapid, p, layer: 0, pass: 0, feed: 1.0 };
        let moves = [mv(true, [10.0, 25.0, 5.0]), mv(false, [10.0, 25.0, -2.0]), mv(false, [40.0, 25.0, -2.0])];
        let mut s = Sim::new([50.0, 50.0, 10.0]);
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], &[], 3);
        let h = |s: &Sim, x: f64, y: f64| s.h[(y / s.res).round() as usize * s.nx + (x / s.res).round() as usize];
        assert!((h(&s, 25.0, 25.0) + 2.0).abs() < 1e-4);
        assert!((h(&s, 25.0, 27.5) + 2.0).abs() < 1e-4);
        assert_eq!(h(&s, 25.0, 30.0), 0.0);
        assert_eq!(h(&s, 45.0, 25.0), 0.0);
        assert!(s.crash.is_none());
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], &[], 0);
        assert_eq!(h(&s, 25.0, 25.0), 0.0);
        // a ball leaves a round groove: shallower off the centre line
        s.advance(&moves, &[pass(ToolKind::Ball, 6.0)], &[], 3);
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
        let ups = [Up { face: Face::Top, moves: 0, program: 0 }, Up { face: Face::Bottom, moves: 3, program: 1 }];
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], &ups, moves.len());
        let at = |v: &[f32], x: f64, y: f64| v[(y / s.res).round() as usize * s.nx + (x / s.res).round() as usize];
        assert_eq!(at(&s.h, 10.0, 40.0), 0.0, "side B leaves the top alone");
        assert!((at(&s.b, 10.0, 40.0) + 3.0).abs() < 1e-4, "side B raises the bottom to its cut");
        assert!((at(&s.h, 30.0, 25.0) + 4.0).abs() < 1e-4 && at(&s.b, 30.0, 25.0) == -10.0);
        assert!(at(&s.h, 10.0, 25.0) < at(&s.b, 10.0, 25.0), "the two slots cross: open there");
        assert!(s.crash.is_none(), "side B's rapids under the stock are no crash");
    }

    /// A side setup's moves, kept in the stock's frame, cut in from that side: a hole drilled
    /// from the left goes through along X, leaving the top alone, and the solid's surface has
    /// it.
    #[test]
    fn a_side_cuts_in_from_its_face() {
        let mv = |rapid, p| Move { rapid, p, layer: 0, pass: 0, feed: 1.0 };
        let stock = [50.0, 40.0, 20.0];
        let left = Frame::of(Face::Left, stock);
        // in the left setup's frame: down 30 at (Z 10 of the stock, Y 20)
        let at = left.fwd([0.0, 20.0, -10.0]);
        let moves: Vec<Move> = [mv(true, [at[0], at[1], 5.0]), mv(false, [at[0], at[1], -30.0]), mv(true, [at[0], at[1], 5.0])].iter().map(|m| Move { p: left.back(m.p), ..*m }).collect();
        let mut s = Sim::new(stock);
        let ups = [Up { face: Face::Left, moves: 0, program: 0 }];
        s.advance(&moves, &[pass(ToolKind::Flat, 6.0)], &ups, moves.len());
        assert!(!s.solid([10.0, 20.0, -10.0]), "the hole runs in along X");
        assert!(!s.solid([29.0, 20.0, -10.0]));
        assert!(s.solid([35.0, 20.0, -10.0]), "but only 30 deep");
        assert!(s.solid([10.0, 20.0, -15.0]), "and only 6 across");
        assert!(s.crash.is_none());
        let m = s.mesh();
        assert!(!m.triangles.is_empty());
        // some of the surface lies inside the stock's box: the hole's wall
        assert!(m.positions.iter().any(|p| p.x > 5.0 && p.x < 25.0 && (p.z + 10.0).abs() < 3.5 && (p.y - 20.0).abs() < 3.5));
    }
}
