//! Models in (STL, DXF, and through SolidCraft's engine STEP, IGES, OBJ, 3MF, glTF and the
//! rest it opens), G-code out.

use crate::cam::{Cone, Hole};
use crate::cam::{Move, Pass, Tri};
use std::fmt::Write;
use std::path::Path;

/// A body of a model file, in the file's frame, mm.
#[derive(Clone, Default)]
pub struct Body {
    pub name: String,
    pub tris: Vec<Tri>,
    /// Round holes and countersinks, from the exact faces when the file has them.
    pub holes: Vec<Hole>,
    pub cones: Vec<Cone>,
    /// Rounded inside corners: part of a round wall, its axis in the open.
    pub corners: Vec<Hole>,
}

/// Each body of any model file SlicerCam opens. An STL is one body, without exact faces.
pub fn load_bodies(path: &Path) -> Result<Vec<Body>, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext == "stl" {
        return Ok(vec![Body { name: "body".into(), tris: load_stl(&std::fs::read(path).map_err(|e| e.to_string())?)?, ..Default::default() }]);
    }
    // SolidCraft reads the file and meshes it, body by body; each STL comes back through our reader.
    let tmp = std::env::temp_dir().join(format!("slicercam-{}.stl", std::process::id()));
    // The engine wants its command families installed before the first command.
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(solidcraft_engine_app::install);
    let mut s = solidcraft_engine::Session::default();
    let p = path.to_string_lossy();
    let opened = s.execute("doc.open", &serde_json::json!({"path": p})).map_err(|e| e.to_string())?;
    let names: Vec<String> = opened.pointer("/bodies").and_then(|b| b.as_array()).into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
    let export = |s: &mut solidcraft_engine::Session, bodies: Option<&str>| {
        let mut args = serde_json::json!({"path": tmp.to_string_lossy(), "chord": 0.01});
        if let Some(b) = bodies {
            args["bodies"] = serde_json::json!([b]);
        }
        let done = s.execute("file.export", &args).map_err(|e| e.to_string());
        let bytes = done.and_then(|_| std::fs::read(&tmp).map_err(|e| e.to_string()));
        let _ = std::fs::remove_file(&tmp);
        load_stl(&bytes?)
    };
    if names.len() < 2 {
        let tris = export(&mut s, None)?;
        let (holes, cones, corners) = match names.first() {
            Some(n) => features(&s.execute("model.faces", &serde_json::json!({"body": n})).unwrap_or_default(), &tris),
            None => Default::default(),
        };
        return Ok(vec![Body { name: names.into_iter().next().unwrap_or("body".into()), tris, holes, cones, corners }]);
    }
    let mut out = Vec::new();
    for n in names {
        let tris = export(&mut s, Some(&n))?;
        let (holes, cones, corners) = features(&s.execute("model.faces", &serde_json::json!({"body": &n})).unwrap_or_default(), &tris);
        out.push(Body { name: n, tris, holes, cones, corners });
    }
    Ok(out)
}

/// Vertical round holes and countersinks among a body's exact faces (`model.faces`). Faces
/// split in pieces are put back together by axis and radius; a whole round face with no
/// material on its axis is a hole, one with material there a boss. Depths come from the mesh.
fn features(faces: &serde_json::Value, tris: &[Tri]) -> (Vec<Hole>, Vec<Cone>, Vec<Hole>) {
    let v3 = |v: &serde_json::Value| -> Option<[f64; 3]> { Some([v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?]) };
    let key = |x: f64| (x * 100.0).round() as i64;
    let verts = || tris.iter().flatten();
    // A point on the axis just off any vertex: inside the solid if an upward ray crosses it an odd number of times.
    let solid_at = |x: f64, y: f64, z: f64| {
        let (x, y) = (x + 1.3e-4, y + 0.7e-4);
        let mut n = 0;
        for [a, b, c] in tris {
            let det = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if det.abs() < 1e-12 {
                continue;
            }
            let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / det;
            let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / det;
            let l3 = 1.0 - l1 - l2;
            if l1 >= 0.0 && l2 >= 0.0 && l3 >= 0.0 && l1 * a[2] + l2 * b[2] + l3 * c[2] > z {
                n += 1;
            }
        }
        n % 2 == 1
    };
    let mut cyl: std::collections::BTreeMap<(i64, i64, i64), ([f64; 2], f64, f64)> = Default::default();
    let mut cones = Vec::new();
    for f in faces.get("faces").and_then(|f| f.as_array()).into_iter().flatten() {
        let area = f.get("area").and_then(|a| a.as_f64()).unwrap_or(0.0);
        if let Some(c) = f.get("cylinder")
            && let (Some(o), Some(ax), Some(r)) = (c.get("origin").and_then(v3), c.get("axis").and_then(v3), c.get("radius").and_then(|r| r.as_f64()))
            && ax[2].abs() > 0.999
        {
            cyl.entry((key(o[0]), key(o[1]), key(r))).or_insert(([o[0], o[1]], r, 0.0)).2 += area;
        }
        if let Some(c) = f.get("cone")
            && let (Some(apex), Some(ax), Some(half)) = (c.get("apex").and_then(v3), c.get("axis").and_then(v3), c.get("half_angle_deg").and_then(|r| r.as_f64()))
            && ax[2].abs() > 0.999
            && half > 1.0
            && half < 89.0
        {
            let k = half.to_radians().tan();
            let on: Vec<f64> = verts().filter(|p| p[2] > apex[2] + 1e-6 && ((p[0] - apex[0]).hypot(p[1] - apex[1]) - (p[2] - apex[2]) * k).abs() < 0.02).map(|p| p[2]).collect();
            let (Some(lo), Some(hi)) = (on.iter().copied().reduce(f64::min), on.iter().copied().reduce(f64::max)) else { continue };
            if hi - lo > 0.05 && !solid_at(apex[0], apex[1], (lo + hi) / 2.0) {
                cones.push(Cone { at: [apex[0], apex[1]], apex: apex[2], half_angle: half, bottom: lo, top: hi });
            }
        }
    }
    let (mut holes, mut corners) = (Vec::new(), Vec::new());
    for (at, r, area) in cyl.into_values() {
        let on: Vec<f64> = verts().filter(|p| ((p[0] - at[0]).hypot(p[1] - at[1]) - r).abs() < 0.02_f64.max(0.005 * r)).map(|p| p[2]).collect();
        let (Some(lo), Some(hi)) = (on.iter().copied().reduce(f64::min), on.iter().copied().reduce(f64::max)) else { continue };
        let whole = area >= 0.7 * std::f64::consts::TAU * r * (hi - lo);
        if hi - lo > 0.05 && !solid_at(at[0], at[1], (lo + hi) / 2.0) {
            (if whole { &mut holes } else { &mut corners }).push(Hole { at, d: 2.0 * r, top: hi, bottom: lo });
        }
    }
    (holes, cones, corners)
}

/// Binary or ASCII STL.
pub fn load_stl(bytes: &[u8]) -> Result<Vec<Tri>, String> {
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if bytes.len() == 84 + n * 50 {
            let f = |o: usize| f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]) as f64;
            return Ok((0..n)
                .map(|t| {
                    let o = 84 + t * 50 + 12; // skip the normal
                    std::array::from_fn(|v| std::array::from_fn(|k| f(o + v * 12 + k * 4)))
                })
                .collect());
        }
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not a binary STL, and not text either")?;
    let mut verts = Vec::new();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        if w.next() == Some("vertex") {
            let v: Vec<f64> = w.filter_map(|s| s.parse().ok()).collect();
            let [x, y, z] = v[..] else { return Err(format!("bad vertex line: {line}")) };
            verts.push([x, y, z]);
        }
    }
    if verts.is_empty() || verts.len() % 3 != 0 {
        return Err("no triangles found".into());
    }
    Ok(verts.chunks(3).map(|c| [c[0], c[1], c[2]]).collect())
}

/// Closed outlines from a DXF, in mm: LWPOLYLINE, POLYLINE, CIRCLE, and LINE/ARC chains that
/// close. Also says whether the file stated its units (unstated: read as mm).
pub fn load_dxf(text: &str) -> Result<(Vec<Vec<[f64; 2]>>, bool), String> {
    let codes: Vec<(i32, &str)> = {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        lines.chunks(2).filter(|c| c.len() == 2).filter_map(|c| Some((c[0].parse().ok()?, c[1]))).collect()
    };
    let mut scale = None;
    if let Some(i) = codes.iter().position(|&(c, v)| c == 9 && v == "$INSUNITS") {
        scale = match codes.get(i + 1).map(|c| c.1) {
            Some("1") => Some(25.4),
            Some("4") => Some(1.0),
            Some("5") => Some(10.0),
            Some("6") => Some(1000.0),
            _ => None,
        };
    }
    let k = scale.unwrap_or(1.0);
    // Entities: each a type and its codes.
    let mut ents: Vec<(&str, Vec<(i32, f64)>)> = Vec::new();
    let mut in_entities = false;
    for &(c, v) in &codes {
        if c == 2 && v == "ENTITIES" {
            in_entities = true;
        } else if c == 0 && in_entities {
            if v == "ENDSEC" {
                break;
            }
            ents.push((v, Vec::new()));
        } else if let (true, Some(e), Ok(n)) = (in_entities, ents.last_mut(), v.parse()) {
            e.1.push((c, n));
        }
    }
    let arc = |cx: f64, cy: f64, r: f64, a0: f64, a1: f64| -> Vec<[f64; 2]> {
        let sweep = (a1 - a0).rem_euclid(360.0);
        let sweep = if sweep < 1e-9 { 360.0 } else { sweep };
        let n = ((sweep / 5.0).ceil() as usize).max(2);
        (0..=n).map(|i| (a0 + sweep * i as f64 / n as f64).to_radians()).map(|t| [cx + r * t.cos(), cy + r * t.sin()]).collect()
    };
    // A polyline vertex list with bulges (arc segments) to points.
    let bulged = |v: &[([f64; 2], f64)], closed: bool| -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        let n = v.len();
        for i in 0..if closed { n } else { n - 1 } {
            let ((a, b), c) = (v[i], v[(i + 1) % n].0);
            out.push(a);
            if b.abs() > 1e-9 {
                let theta = 4.0 * b.atan();
                let chord = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2)).sqrt();
                let r = chord / (2.0 * (theta / 2.0).sin());
                let mid = [(a[0] + c[0]) / 2.0, (a[1] + c[1]) / 2.0];
                let h = r * (theta / 2.0).cos();
                let (ux, uy) = ((c[0] - a[0]) / chord, (c[1] - a[1]) / chord);
                let centre = [mid[0] - uy * h, mid[1] + ux * h];
                let start = (a[1] - centre[1]).atan2(a[0] - centre[0]);
                let steps = ((theta.abs().to_degrees() / 5.0).ceil() as usize).max(2);
                for s in 1..steps {
                    let t = start + theta * s as f64 / steps as f64;
                    out.push([centre[0] + r.abs() * t.cos(), centre[1] + r.abs() * t.sin()]);
                }
            }
        }
        if closed { out } else { out.into_iter().chain([v[n - 1].0]).collect() }
    };
    let get = |e: &[(i32, f64)], c: i32| e.iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or(0.0);
    let (mut loops, mut open): (Vec<Vec<[f64; 2]>>, Vec<Vec<[f64; 2]>>) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < ents.len() {
        let (kind, e) = (&ents[i].0, &ents[i].1);
        match *kind {
            "LWPOLYLINE" => {
                let mut v: Vec<([f64; 2], f64)> = Vec::new();
                for &(c, n) in e {
                    match c {
                        10 => v.push(([n, 0.0], 0.0)),
                        20 => {
                            if let Some(l) = v.last_mut() {
                                l.0[1] = n
                            }
                        }
                        42 => {
                            if let Some(l) = v.last_mut() {
                                l.1 = n
                            }
                        }
                        _ => {}
                    }
                }
                if v.len() >= 2 {
                    let closed = get(e, 70) as i64 & 1 == 1;
                    let pts = bulged(&v, closed);
                    if closed { loops.push(pts) } else { open.push(pts) }
                }
            }
            "POLYLINE" => {
                let closed = get(e, 70) as i64 & 1 == 1;
                let mut v = Vec::new();
                while i + 1 < ents.len() && ents[i + 1].0 == "VERTEX" {
                    i += 1;
                    v.push(([get(&ents[i].1, 10), get(&ents[i].1, 20)], get(&ents[i].1, 42)));
                }
                if v.len() >= 2 {
                    let pts = bulged(&v, closed);
                    if closed { loops.push(pts) } else { open.push(pts) }
                }
            }
            "CIRCLE" => loops.push(arc(get(e, 10), get(e, 20), get(e, 40), 0.0, 360.0)),
            "ARC" => open.push(arc(get(e, 10), get(e, 20), get(e, 40), get(e, 50), get(e, 51))),
            "LINE" => open.push(vec![[get(e, 10), get(e, 20)], [get(e, 11), get(e, 21)]]),
            _ => {}
        }
        i += 1;
    }
    // Chain open pieces end to end into loops.
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3;
    while let Some(mut chain) = open.pop() {
        loop {
            let (Some(&first), Some(&end)) = (chain.first(), chain.last()) else { break };
            if chain.len() > 2 && near(first, end) {
                chain.pop();
                loops.push(chain);
                break;
            }
            let Some(j) = open.iter().position(|p| near(p[0], end) || near(*p.last().unwrap_or(&p[0]), end)) else { break };
            let mut next = open.swap_remove(j);
            if !near(next[0], end) {
                next.reverse();
            }
            chain.extend(next.into_iter().skip(1));
        }
    }
    if loops.is_empty() {
        return Err("no closed outlines in the DXF".into());
    }
    let loops = loops.into_iter().map(|l| l.into_iter().map(|p| [p[0] * k, p[1] * k]).collect()).collect();
    Ok((loops, scale.is_some()))
}

/// DXF outlines as a model `depth` deep: what lies inside them (even-odd) stands at the top and
/// the rest is cut down, or with `pockets` the other way round.
/// ponytail: scanline strips `step` mm wide; exact along X, stepped along Y.
pub fn extrude(loops: &[Vec<[f64; 2]>], depth: f64, pockets: bool, step: f64) -> Vec<Tri> {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in loops.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let mut tris = Vec::new();
    let mut quad = |x0: f64, x1: f64, y0: f64, y1: f64, z: f64| {
        if x1 > x0 {
            tris.push([[x0, y0, z], [x1, y0, z], [x1, y1, z]]);
            tris.push([[x0, y0, z], [x1, y1, z], [x0, y1, z]]);
        }
    };
    let mut y = lo[1];
    while y < hi[1] {
        let mid = y + step / 2.0;
        let mut xs: Vec<f64> = Vec::new();
        for l in loops {
            for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
                if (a[1] <= mid) != (b[1] <= mid) {
                    xs.push(a[0] + (mid - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        let (top, low) = if pockets { (0.0, depth) } else { (depth, 0.0) };
        let mut x = lo[0];
        for pair in xs.chunks(2) {
            if let [a, b] = pair {
                quad(x, *a, y, y + step, low);
                quad(*a, *b, y, y + step, top);
                x = *b;
            }
        }
        quad(x, hi[0], y, y + step, low);
        y += step;
    }
    tris
}

/// How tool changes appear in the G-code.
#[derive(Clone, Copy, PartialEq)]
pub enum Changes {
    /// One program, `Tn M6` before each tool: for gSender and controllers with a tool change.
    M6,
    /// One program per tool: for plain GRBL.
    Split,
}

/// How far an arc written for a run of short moves may stray from them, mm.
const ARC_TOL: f64 = 0.01;

/// G-code in the dialect GRBL 1.1 and FluidNC share: G0/G1/G2/G3, millimetres, absolute.
/// Runs of short cutting moves that lie on a circle (or a helix) are written as one arc.
/// Returns one program per tool (Split) or a single one (M6), each with its tool's name.
pub fn post(moves: &[Move], passes: &[Pass], safe_z: f64, name: &str, changes: Changes) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let (mut last, mut mode, mut feed, mut pass) = ([f64::NAN; 3], "", 0.0, usize::MAX);
    let mut i = 0;
    while i < moves.len() {
        let m = &moves[i];
        i += 1;
        if m.pass != pass {
            let p = &passes[m.pass];
            let new_tool = pass == usize::MAX || passes[pass].tool_no != p.tool_no;
            pass = m.pass;
            let mut g = String::new();
            if new_tool && (changes == Changes::Split || out.is_empty()) {
                let _ = writeln!(g, "(SlicerCam: {name})");
                let _ = writeln!(g, "(Stock top Z0, X0 Y0 at its front-left corner)");
                let _ = writeln!(g, "G21 G90 G94 G17");
            }
            if new_tool {
                if !out.is_empty() && changes == Changes::M6 {
                    let _ = writeln!(g, "M5");
                    let _ = writeln!(g, "G0 Z{safe_z:.3}");
                }
                let _ = writeln!(g, "(T{}: {} {:?} D{:.3})", p.tool_no, p.tool_name, p.tool, p.d);
                if changes == Changes::M6 {
                    let _ = writeln!(g, "T{} M6", p.tool_no);
                }
                let _ = writeln!(g, "G0 Z{safe_z:.3}");
            }
            let _ = writeln!(g, "({:?})", p.op);
            let _ = writeln!(g, "M3 S{:.0}", p.rpm);
            let _ = writeln!(g, "G4 P3"); // spindle up to speed, seconds
            (last, mode, feed) = ([f64::NAN; 3], "", 0.0);
            if new_tool && (changes == Changes::Split || out.is_empty()) {
                out.push((p.tool_name.clone(), g));
            } else if let Some(o) = out.last_mut() {
                o.1 += &g;
                if new_tool {
                    o.0 = format!("{}, {}", o.0, p.tool_name);
                }
            }
        }
        let Some((_, g)) = out.last_mut() else { continue };
        if !m.rapid
            && !last[0].is_nan()
            && let Some((n, centre, cw)) = arc(last, &moves[i - 1..])
        {
            let end = moves[i - 2 + n].p;
            let code = if cw { "G2" } else { "G3" };
            let mut line = format!("{code}X{:.3}Y{:.3}", end[0], end[1]);
            if (end[2] - last[2]).abs() >= 0.0005 {
                let _ = write!(line, "Z{:.3}", end[2]);
            }
            let _ = write!(line, "I{:.4}J{:.4}", centre[0] - last[0], centre[1] - last[1]);
            let f = passes[pass].feed * m.feed;
            if f != feed {
                let _ = write!(line, "F{f:.0}");
                feed = f;
            }
            let _ = writeln!(g, "{line}");
            mode = code;
            last = end;
            i += n - 1;
            continue;
        }
        let code = if m.rapid { "G0" } else { "G1" };
        let mut axes = String::new();
        for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
            if last[k].is_nan() || (m.p[k] - last[k]).abs() >= 0.0005 {
                let _ = write!(axes, "{axis}{:.3}", m.p[k]);
            }
        }
        if axes.is_empty() {
            continue; // nothing moved
        }
        let mut line = if code != mode { code.to_string() } else { String::new() };
        mode = code;
        line += &axes;
        if !m.rapid {
            let plunging = m.p[2] < last[2] - 1e-6 && (m.p[0] - last[0]).abs() < 1e-6 && (m.p[1] - last[1]).abs() < 1e-6;
            let f = if plunging { passes[pass].plunge } else { passes[pass].feed * m.feed };
            if f != feed {
                let _ = write!(line, "F{f:.0}");
                feed = f;
            }
        }
        let _ = writeln!(g, "{line}");
        last = m.p;
    }
    for (_, g) in &mut out {
        let _ = writeln!(g, "M5");
        let _ = writeln!(g, "G0 Z{safe_z:.3}");
        let _ = writeln!(g, "M30");
    }
    out
}

/// The longest run from the start of `ms` (cutting moves of one pass at one feed, three or more)
/// that, from `start`, lies on one circle in XY within [`ARC_TOL`], chords included, turning one
/// way, less than all the way round, with Z changing evenly round it (flat, or a helix). The
/// number of moves, the circle's centre, and whether it runs clockwise.
fn arc(start: [f64; 3], ms: &[Move]) -> Option<(usize, [f64; 2], bool)> {
    let ok = |k: usize| -> Option<([f64; 2], bool)> {
        let (m0, mk) = (&ms[0], &ms[k - 1]);
        if ms[..k].iter().any(|m| m.rapid || m.pass != m0.pass || m.feed != m0.feed) {
            return None;
        }
        let (a, b, c) = (start, ms[k / 2 - 1 + k % 2].p, mk.p);
        // the circle through the first, middle and last points
        let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
        if d.abs() < 1e-9 {
            return None;
        }
        let sq = |p: [f64; 3]| p[0] * p[0] + p[1] * p[1];
        let centre = [(sq(a) * (b[1] - c[1]) + sq(b) * (c[1] - a[1]) + sq(c) * (a[1] - b[1])) / d, (sq(a) * (c[0] - b[0]) + sq(b) * (a[0] - c[0]) + sq(c) * (b[0] - a[0])) / d];
        let off = |p: [f64; 3]| [p[0] - centre[0], p[1] - centre[1]];
        let r = off(a)[0].hypot(off(a)[1]);
        if !(0.2..=500.0).contains(&r) {
            return None;
        }
        let pts: Vec<[f64; 3]> = std::iter::once(start).chain(ms[..k].iter().map(|m| m.p)).collect();
        let (mut sweep, mut sign, mut turned) = (0.0, 0.0, Vec::with_capacity(pts.len()));
        turned.push(0.0);
        for w in pts.windows(2) {
            let (u, v) = (off(w[0]), off(w[1]));
            let mid = [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0, 0.0];
            for q in [w[1], mid] {
                let o = off(q);
                if (o[0].hypot(o[1]) - r).abs() > ARC_TOL {
                    return None;
                }
            }
            let step = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]);
            if step.abs() < 1e-9 || step.abs() > 1.0 || (sign != 0.0 && step.signum() != sign) {
                return None;
            }
            sign = step.signum();
            sweep += step.abs();
            turned.push(sweep);
        }
        if sweep > 350f64.to_radians() {
            return None;
        }
        let rise = mk.p[2] - start[2];
        if pts.iter().zip(&turned).any(|(p, t)| (start[2] + rise * t / sweep - p[2]).abs() > ARC_TOL) {
            return None;
        }
        Some((centre, sign < 0.0))
    };
    let mut best = None;
    for k in 3..=ms.len().min(400) {
        match ok(k) {
            Some((c, cw)) => best = Some((k, c, cw)),
            None => break,
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::{OpKind, ToolKind};

    #[test]
    fn tells_inside_corners_from_holes() {
        // a block 0..40 with a 4 mm wide slot along Y at X 18..22: its round faces' axes are in the open
        let mut tris = crate::cam::box_tris([0.0, 0.0, 0.0], [18.0, 40.0, 10.0]);
        tris.extend(crate::cam::box_tris([22.0, 0.0, 0.0], [40.0, 40.0, 10.0]));
        let ring = |at: [f64; 2], r: f64| (0..36).flat_map(move |k| [0.0, 10.0].map(|z| [at[0] + r * (k as f64 * 10f64.to_radians()).cos(), at[1] + r * (k as f64 * 10f64.to_radians()).sin(), z])).collect::<Vec<_>>();
        // their vertices, so the heights are found
        for p in ring([20.0, 5.0], 2.0).into_iter().chain(ring([20.0, 30.0], 3.0)).chain(ring([5.0, 5.0], 1.0)) {
            tris.push([p, p, p]);
        }
        let faces = serde_json::json!({"faces": [
            {"area": 0.25 * std::f64::consts::TAU * 2.0 * 10.0, "cylinder": {"origin": [20.0, 5.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 2.0}},
            {"area": std::f64::consts::TAU * 3.0 * 10.0, "cylinder": {"origin": [20.0, 30.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 3.0}},
            {"area": 0.25 * std::f64::consts::TAU * 1.0 * 10.0, "cylinder": {"origin": [5.0, 5.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 1.0}},
        ]});
        let (holes, _, corners) = features(&faces, &tris);
        assert_eq!(holes.iter().map(|h| h.d).collect::<Vec<_>>(), vec![6.0]);
        // the rounded edge inside the solid block at (5, 5) is an outside round, not a corner
        assert_eq!(corners.iter().map(|c| c.d).collect::<Vec<_>>(), vec![4.0]);
    }

    #[test]
    fn stl_and_post() {
        let ascii = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";
        let tris = load_stl(ascii.as_bytes()).unwrap();
        assert_eq!(tris, vec![[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]]);

        let mut bin = vec![0u8; 84];
        bin[80] = 1;
        bin.extend([0u8; 12]);
        for v in tris[0] {
            v.iter().for_each(|c| bin.extend((*c as f32).to_le_bytes()));
        }
        bin.extend([0u8; 2]);
        assert_eq!(load_stl(&bin).unwrap(), tris);

        let p = |no, name: &str, feed| Pass { op: OpKind::Rough, tool_name: name.into(), tool_no: no, tool: ToolKind::Flat, d: 6.0, angle: None, tip_d: 0.0, center_cutting: true, ramp_angle: None, shallow_only: false, rings: false, rows: crate::cam::Rows::Auto, one_way: false, flute_len: None, step_down: 1.0, stepover: 2.0, leave: 0.0, feed, plunge: 300.0, rpm: 10000.0 };
        let passes = [p(1, "a", 1000.0), p(2, "b", 500.0)];
        let mv = |rapid, p, pass| Move { rapid, p, layer: 0, pass, feed: 1.0 };
        let moves = [mv(true, [1.0, 2.0, 5.0], 0), mv(false, [1.0, 2.0, -1.0], 0), mv(false, [4.0, 2.0, -1.0], 0), mv(false, [4.0, 2.0, -1.0], 0), mv(true, [0.0, 0.0, 5.0], 1), mv(false, [9.0, 0.0, 5.0], 1)];
        let split = post(&moves, &passes, 5.0, "t", Changes::Split);
        assert_eq!(split.len(), 2);
        let body: Vec<&str> = split[0].1.lines().skip_while(|l| !l.starts_with("G4")).skip(1).collect();
        assert_eq!(body, ["G0X1.000Y2.000Z5.000", "G1Z-1.000F300", "X4.000F1000", "M5", "G0 Z5.000", "M30"]);
        assert!(split[1].1.contains("X9.000F500") && split[1].1.starts_with("(SlicerCam"));
        let one = post(&moves, &passes, 5.0, "t", Changes::M6);
        assert_eq!(one.len(), 1);
        let g = &one[0].1;
        assert!(g.find("T1 M6").unwrap() < g.find("T2 M6").unwrap());
        assert_eq!(g.matches("M30").count(), 1);
    }

    /// Short moves round a circle come out as one arc, flat or as a helix, ending where the moves
    /// end; a straight run and a rapid stay as they are.
    #[test]
    fn circles_become_arcs() {
        let p = Pass { op: OpKind::Bore, tool_name: "t".into(), tool_no: 1, tool: ToolKind::Flat, d: 3.0, angle: None, tip_d: 0.0, center_cutting: true, ramp_angle: None, shallow_only: false, rings: false, rows: crate::cam::Rows::Auto, one_way: false, flute_len: None, step_down: 1.0, stepover: 1.0, leave: 0.0, feed: 500.0, plunge: 100.0, rpm: 10000.0 };
        let mv = |rapid, p: [f64; 3]| Move { rapid, p, layer: 0, pass: 0, feed: 1.0 };
        let mut moves = vec![mv(true, [15.0, 10.0, 1.0]), mv(false, [15.0, 10.0, -1.0])];
        // a helix down half a mm a turn for one turn, a flat turn, then a straight line
        for i in 1..=72 {
            let t = i as f64 / 72.0 * std::f64::consts::TAU;
            moves.push(mv(false, [10.0 + 5.0 * t.cos(), 10.0 + 5.0 * t.sin(), -1.0 - 0.5 * i as f64 / 72.0]));
        }
        for i in 1..=72 {
            let t = i as f64 / 72.0 * std::f64::consts::TAU;
            moves.push(mv(false, [10.0 + 5.0 * t.cos(), 10.0 + 5.0 * t.sin(), -1.5]));
        }
        moves.push(mv(false, [25.0, 10.0, -1.5]));
        let g = &post(&moves, &[p], 5.0, "t", Changes::M6)[0].1;
        let arcs: Vec<&str> = g.lines().filter(|l| l.starts_with("G3X") || l.starts_with("G2X")).collect();
        assert!((2..=6).contains(&arcs.len()), "{} arcs:\n{g}", arcs.len());
        assert!(arcs.iter().all(|l| l.starts_with("G3")), "counter-clockwise moves written clockwise:\n{g}");
        assert!(arcs.iter().any(|l| l.contains('Z')), "the helix lost its Z:\n{g}");
        assert!(g.lines().filter(|l| l.starts_with('G') || l.starts_with('X')).count() < 20, "{g}");
        assert!(g.contains("X25.000"), "the straight run is gone:\n{g}");
        // the last arc ends where the circle does
        let end = arcs.iter().rev().find(|l| !l.contains('Z')).unwrap();
        assert!(end.contains("X15.000Y10.000"), "{end}");
    }

    /// A slowed move carries its share of the feed.
    #[test]
    fn slowed_moves_carry_their_feed() {
        let p = Pass { op: OpKind::Rough, tool_name: "t".into(), tool_no: 1, tool: ToolKind::Flat, d: 3.0, angle: None, tip_d: 0.0, center_cutting: true, ramp_angle: None, shallow_only: false, rings: true, rows: crate::cam::Rows::Auto, one_way: false, flute_len: None, step_down: 1.0, stepover: 1.0, leave: 0.0, feed: 1000.0, plunge: 100.0, rpm: 10000.0 };
        let mv = |p: [f64; 3], feed| Move { rapid: false, p, layer: 0, pass: 0, feed };
        let moves = [Move { rapid: true, ..mv([0.0, 0.0, 1.0], 1.0) }, mv([0.0, 0.0, -1.0], 1.0), mv([10.0, 0.0, -1.0], 0.6), mv([20.0, 0.0, -1.0], 1.0)];
        let g = &post(&moves, &[p], 5.0, "t", Changes::M6)[0].1;
        assert!(g.contains("X10.000F600") && g.contains("X20.000F1000"), "{g}");
    }

    #[test]
    fn dxf_outlines() {
        // A 20 x 10 LWPOLYLINE in inches, a circle, and a square made of LINEs.
        let dxf = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
            0\nLWPOLYLINE\n90\n4\n70\n1\n10\n0\n20\n0\n10\n2\n20\n0\n10\n2\n20\n1\n10\n0\n20\n1\n\
            0\nCIRCLE\n10\n5\n20\n5\n40\n1\n\
            0\nLINE\n10\n10\n20\n0\n11\n11\n21\n0\n0\nLINE\n10\n11\n20\n1\n11\n11\n21\n0\n\
            0\nLINE\n10\n11\n20\n1\n11\n10\n21\n1\n0\nLINE\n10\n10\n20\n1\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
        let (loops, stated) = load_dxf(dxf).unwrap();
        assert!(stated);
        assert_eq!(loops.len(), 3, "polyline, circle and the chained square");
        assert!(loops.iter().any(|l| l.iter().any(|p| (p[0] - 50.8).abs() < 1e-9)), "inches to mm");
        let tris = extrude(&loops[..1], 3.0, false, 0.5);
        assert!(tris.iter().flatten().all(|p| p[2] == 3.0), "a lone outline is all top");
    }
}
