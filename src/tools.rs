//! Machines, each with its own tool library; each tool with its cutting data by material.
//! Nothing here is invented: a value the user or an imported file did not give stays empty, and
//! slicing refuses to run on it.

use crate::cam::{self, Op, OpKind, Pass, Setup, ToolKind, Tri};
use crate::sender::Firmware;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// "Any material": what a library row says when it is not tied to one.
pub const ANY: &str = "*";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cutting {
    /// A material name, or [`ANY`].
    pub material: String,
    /// The operation the row is for; none: any.
    #[serde(default)]
    pub op: Option<OpKind>,
    /// mm/min
    pub feed: f64,
    /// mm/min; none: not given.
    pub plunge: Option<f64>,
    pub rpm: f64,
    /// mm
    pub step_down: Option<f64>,
    /// mm
    pub stepover: Option<f64>,
    /// Degrees from horizontal to ramp into material at.
    #[serde(default)]
    pub ramp_angle: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub kind: ToolKind,
    /// mm
    pub diameter: f64,
    #[serde(default)]
    pub flutes: Option<u32>,
    /// Cutting length, mm: no pass may go deeper into material than this.
    #[serde(default)]
    pub flute_len: Option<f64>,
    /// V tools and drills: included point angle, degrees.
    #[serde(default)]
    pub angle: Option<f64>,
    /// V tools: the flat across the tip, mm.
    #[serde(default)]
    pub tip_d: Option<f64>,
    /// Cuts at its centre and may plunge; unknown counts as no, so it ramps in.
    #[serde(default)]
    pub center_cutting: Option<bool>,
    #[serde(default)]
    pub cutting: Vec<Cutting>,
}

/// Degrees from horizontal roughing spirals in at when the tool cuts at its centre and its data
/// gives no ramp angle: about 8% of the diameter down each turn of the helix.
pub const ROUGH_RAMP: f64 = 3.0;

impl Tool {
    /// The stepover `op` takes when it sets none itself: its cutting data's. Roughing never takes
    /// more than half the tool, and 40% of it when the data gives none.
    pub fn stepover_for(&self, op: OpKind, row: Option<&Cutting>) -> Option<f64> {
        let given = row.and_then(|r| r.stepover);
        if op == OpKind::Rough { Some(given.unwrap_or(0.4 * self.diameter).min(0.5 * self.diameter)) } else { given }
    }

    /// The angle `op` goes into material at: its cutting data's, or for roughing with a tool that
    /// cuts at its centre, [`ROUGH_RAMP`].
    pub fn ramp_for(&self, op: OpKind, row: Option<&Cutting>) -> Option<f64> {
        row.and_then(|r| r.ramp_angle).or((op == OpKind::Rough && self.center_cutting == Some(true)).then_some(ROUGH_RAMP))
    }

    /// The row for `material` and `op`: the material's own before the any-material rows, and
    /// within those, the operation's own, then its kin's (facing cuts at roughing data, a
    /// waterline at finishing data), then a row for any operation.
    pub fn cutting_for(&self, material: &str, op: OpKind) -> Option<&Cutting> {
        let m = material.trim();
        // what each operation may borrow, in order, when it has no row of its own
        let kin: &[OpKind] = match op {
            OpKind::Face | OpKind::Bore | OpKind::Contour => &[OpKind::Rough],
            OpKind::Waterline => &[OpKind::Finish, OpKind::Rough],
            OpKind::Finish => &[OpKind::Rough],
            _ => &[],
        };
        // exact names first, then a row for the same alloy under another name ("6061 Dry" for
        // "6061 Aluminium"), then the any-material rows
        let pick = |mat: &str, loose: bool| {
            let of = |c: &&Cutting| {
                if mat == ANY {
                    c.material == ANY
                } else if loose {
                    c.material != ANY && same_material(&c.material, mat)
                } else {
                    c.material.eq_ignore_ascii_case(mat)
                }
            };
            let mut own = self.cutting.iter().filter(of).find(|c| c.op == Some(op));
            for &k in kin {
                own = own.or_else(|| self.cutting.iter().filter(of).find(|c| c.op == Some(k)));
            }
            own.or_else(|| self.cutting.iter().filter(of).find(|c| c.op.is_none()))
        };
        let row = pick(m, false).or_else(|| pick(m, true)).or_else(|| pick(ANY, false))?;
        // Raster roughing meets the material like a slot (the first row is full width): an
        // adaptive row's thin stepover is the wrong fit, the tool's slotting row the right one.
        if matches!(op, OpKind::Rough | OpKind::Bore)
            && row.op == Some(OpKind::Rough)
            && row.stepover.is_some_and(|s| s < 0.25 * self.diameter)
            && let Some(slot) = self.cutting.iter().find(|c| c.op == Some(OpKind::Contour) && c.material.eq_ignore_ascii_case(&row.material))
        {
            return Some(slot);
        }
        Some(row)
    }
}

/// Whether two material names mean the same stock: the same name, or the same alloy number
/// ("6061 Dry", "6061-T6" and "Aluminium 6061" are all 6061). Cutting data from tool makers
/// and imported libraries rarely spells a material the way the job does.
pub fn same_material(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    // alloy numbers: words that start with three or more digits, read up to the first non-digit
    let codes = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .map(|w| w.chars().take_while(char::is_ascii_digit).collect::<String>())
            .filter(|d| d.len() >= 3)
            .collect()
    };
    let ca = codes(a);
    !ca.is_empty() && codes(b).iter().any(|d| ca.contains(d))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Conn {
    #[default]
    Serial,
    /// FluidNC's telnet port.
    Wifi,
    /// gSender's Remote Mode server: jobs are uploaded to it, gSender runs them.
    GSender,
    /// ncSender's remote-control API: jobs are uploaded to it, ncSender runs them.
    NcSender,
}

impl Conn {
    /// Jobs go through another sender's server rather than straight to the controller.
    pub fn through_sender(self) -> bool { matches!(self, Conn::GSender | Conn::NcSender) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Machine {
    pub name: String,
    pub firmware: Firmware,
    #[serde(default)]
    pub conn: Conn,
    #[serde(default)]
    pub port: String,
    pub baud: u32,
    /// FluidNC host, or gSender's host:port.
    #[serde(default)]
    pub host: String,
    /// Controller receive buffer, bytes (GRBL: 127).
    pub rx_buffer: usize,
    /// For time estimates, mm/min.
    pub rapid_rate: f64,
    /// Travel X, Y, Z, mm.
    pub travel: [f64; 3],
    pub max_rpm: f64,
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// The camera watching it: an RTSP address (with its login), or empty.
    #[serde(default)]
    pub camera: String,
    /// The probe plate's thickness, for zeroing Z with a touch plate, mm.
    #[serde(default)]
    pub probe_plate: Option<f64>,
}

impl Machine {
    pub fn new(name: &str) -> Machine {
        Machine {
            name: name.into(),
            firmware: Firmware::Grbl,
            conn: Conn::Serial,
            port: String::new(),
            baud: 115200,
            host: String::new(),
            rx_buffer: 127,
            rapid_rate: 3000.0,
            travel: [300.0, 300.0, 80.0],
            max_rpm: 24000.0,
            tools: Vec::new(),
            camera: String::new(),
            probe_plate: None,
        }
    }

    pub fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.name == name)
    }

    /// Every material some tool has a row for.
    pub fn materials(&self) -> Vec<String> {
        let mut m: Vec<String> = self.tools.iter().flat_map(|t| &t.cutting).map(|c| c.material.clone()).filter(|m| m != ANY).collect();
        m.sort_by_key(|s| s.to_lowercase());
        m.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        m
    }

    /// Adds or replaces tools by name; returns how many changed.
    pub fn merge(&mut self, new: Vec<Tool>) -> usize {
        let mut n = 0;
        for t in new {
            match self.tools.iter_mut().find(|o| o.name == t.name) {
                Some(o) if *o == t => continue,
                Some(o) => *o = t,
                None => self.tools.push(t),
            }
            n += 1;
        }
        n
    }
}

/// Settle every number of `ops` for `material` on machine `m`, the tools in the order they first
/// appear so each one cuts all its operations before the next tool change. A number neither the
/// operation nor the tool's cutting data gives is an error, never a guess.
pub fn resolve(m: &Machine, material: &str, ops: &[Op]) -> Result<Vec<Pass>, String> {
    if ops.is_empty() {
        return Err("add an operation first".into());
    }
    let mut order: Vec<&str> = Vec::new();
    for op in ops {
        if !order.contains(&op.tool.as_str()) {
            order.push(&op.tool);
        }
    }
    // Cutouts come last whatever tool they use: after them the part hangs on its tabs.
    let last = |o: &&Op| o.kind == OpKind::Contour;
    let groups = order.iter().map(|name| (*name, ops.iter().filter(|o| o.tool == *name && !last(o)).collect::<Vec<_>>()));
    let tail = ops.iter().filter(last).map(|o| (o.tool.as_str(), vec![o]));
    let mut passes = Vec::new();
    for (name, group) in groups.chain(tail) {
        let no = order.iter().position(|n| *n == name).unwrap_or(0);
        let tool = m.tool(name).ok_or(format!("{} has no tool named {name}", m.name))?;
        for op in group {
            let row = tool.cutting_for(material, op.kind);
            let what = format!("{name}, {:?} in {}", op.kind, if material.trim().is_empty() { "(no material chosen)" } else { material });
            let need = |given: Option<f64>, from_row: Option<f64>, label: &str| {
                given.or(from_row).ok_or(format!("{what}: no {label}. Set it on the operation, or add cutting data for this tool and material."))
            };
            let pass = Pass {
                op: op.kind,
                tool_name: tool.name.clone(),
                tool_no: no + 1,
                tool: tool.kind,
                d: tool.diameter,
                flute_len: tool.flute_len,
                angle: tool.angle,
                tip_d: tool.tip_d.unwrap_or(0.0),
                center_cutting: matches!(tool.kind, ToolKind::Drill | ToolKind::Chamfer) || tool.center_cutting == Some(true),
                ramp_angle: tool.ramp_for(op.kind, row),
                shallow_only: op.shallow_only && op.kind == OpKind::Finish,
                rings: op.rings && op.kind == OpKind::Rough,
                rows: op.rows,
                one_way: op.one_way && op.kind == OpKind::Finish,
                step_down: need(op.step_down, row.and_then(|r| r.step_down), "step-down")?,
                // a waterline follows the walls: no stepover to it
                stepover: if matches!(op.kind, OpKind::Waterline | OpKind::Drill | OpKind::Chamfer | OpKind::Contour) { op.stepover.unwrap_or(tool.diameter) } else if let (OpKind::Finish, ToolKind::Ball, Some(h)) = (op.kind, tool.kind, op.scallop.filter(|h| *h > 0.0 && *h < tool.diameter / 2.0)) {
                    // rows a ball leaves ridges h high between: 2 sqrt(h (d - h)) apart
                    2.0 * (h * (tool.diameter - h)).sqrt()
                } else {
                    need(op.stepover, tool.stepover_for(op.kind, row), "stepover")?
                },
                leave: if matches!(op.kind, OpKind::Rough | OpKind::Face) { op.leave } else { 0.0 },
                feed: need(op.feed, row.map(|r| r.feed), "feed")?,
                plunge: need(op.plunge, row.and_then(|r| r.plunge), "plunge feed")?,
                rpm: need(op.rpm, row.map(|r| r.rpm), "spindle speed")?,
            };
            if pass.d <= 0.0 || pass.feed <= 0.0 || pass.plunge <= 0.0 || pass.rpm <= 0.0 {
                return Err(format!("{what}: diameter, feed, plunge and spindle speed must all be above zero"));
            }
            if pass.rpm > m.max_rpm {
                return Err(format!("{what}: {:.0} rpm is above {}'s {:.0}", pass.rpm, m.name, m.max_rpm));
            }
            passes.push(pass);
        }
    }
    Ok(passes)
}

/// Operations for `part` from the machine's own tools and their data for `material`, in the usual
/// order: face; bulk rough with the biggest flat; rest rough with smaller flats where it does not
/// reach; drill and bore the holes; countersink; waterline the walls; a ball over 3D surfaces or
/// a flat over the floors; and, when the part goes through the stock, cut it out round its
/// outline. A tool is only picked when its data for the material is complete. Also: notes on what
/// was chosen and why.
/// `t`'s cutting data for `op` in `material`, if complete enough to use: it can enter material,
/// reaches `depth`, and has the feeds and steps (a stepover too if `stepover`) on `m`.
fn ready<'a>(m: &Machine, material: &str, depth: f64, t: &'a Tool, op: OpKind, stepover: bool) -> Option<&'a Cutting> {
    let r = t.cutting_for(material, op)?;
    let enters = matches!(t.kind, ToolKind::Drill | ToolKind::Chamfer) || t.center_cutting == Some(true) || r.ramp_angle.is_some();
    let fits = t.flute_len.is_none_or(|l| l >= depth);
    let full = r.feed > 0.0 && r.rpm > 0.0 && r.rpm <= m.max_rpm && r.plunge.is_some() && r.step_down.is_some() && (!stepover || t.stepover_for(op, Some(r)).is_some());
    (enters && fits && full && t.diameter > 0.0).then_some(r)
}

/// `passes` at a pace: feeds and plunges at `by[0]` percent of the data's, step-downs at `by[1]`
/// percent but never deeper than the flutes reach.
pub fn paced(mut passes: Vec<Pass>, by: Option<[f64; 2]>) -> Vec<Pass> {
    let Some([f, d]) = by else { return passes };
    for p in &mut passes {
        (p.feed, p.plunge) = (p.feed * f / 100.0, p.plunge * f / 100.0);
        p.step_down *= d / 100.0;
        if let Some(l) = p.flute_len {
            p.step_down = p.step_down.min(l);
        }
    }
    passes
}

/// The biggest flat end mill on `m` small enough for inside corners of radius `r`, with complete
/// waterline data for `material` reaching `depth`.
pub fn corner_tool<'a>(m: &'a Machine, material: &str, depth: f64, r: f64) -> Option<&'a Tool> {
    m.tools.iter().filter(|t| t.kind == ToolKind::Flat && t.diameter / 2.0 <= r + 1e-6 && ready(m, material, depth, t, OpKind::Waterline, false).is_some()).max_by(|a, b| a.diameter.total_cmp(&b.diameter))
}

/// Steps for a side setup cutting openings `depth` deep: each round one (`round`, diameters)
/// drilled with a drill its size, else bored with the biggest flat end mill that fits it; each
/// other one (`other`, the widest tool each takes) roughed out with the biggest flat that fits
/// it, a bigger tool first. Also what nothing can cut.
pub fn side_ops(m: &Machine, material: &str, depth: f64, round: &[f64], other: &[f64]) -> (Vec<Op>, Vec<String>) {
    let mut flats: Vec<&Tool> = m.tools.iter().filter(|t| t.kind == ToolKind::Flat).collect();
    flats.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
    let drills: Vec<&Tool> = m.tools.iter().filter(|t| t.kind == ToolKind::Drill && ready(m, material, depth, t, OpKind::Drill, false).is_some()).collect();
    let (mut drill, mut bore, mut rough, mut notes) = (Vec::<&Tool>::new(), Vec::<&Tool>::new(), Vec::<&Tool>::new(), Vec::new());
    fn add<'a>(v: &mut Vec<&'a Tool>, t: &'a Tool) {
        if !v.iter().any(|u| u.name == t.name) {
            v.push(t);
        }
    }
    let long = |op| if flats.iter().any(|t| t.flute_len.is_some_and(|l| l < depth) && ready(m, material, 0.0, t, op, true).is_some()) { format!(" (none reaches {depth:.1} mm deep)") } else { String::new() };
    for &d in round {
        if let Some(t) = drills.iter().find(|t| (t.diameter - d).abs() <= 0.05) {
            add(&mut drill, t);
        } else if let Some(t) = flats.iter().find(|t| t.diameter + 0.1 <= d && ready(m, material, depth, t, OpKind::Bore, true).is_some()) {
            add(&mut bore, t);
        } else {
            notes.push(format!("no drill or end mill for the {d:.2} mm hole{}", long(OpKind::Bore)));
        }
    }
    for &w in other {
        match flats.iter().find(|t| t.diameter <= w && ready(m, material, depth, t, OpKind::Rough, true).is_some()) {
            Some(t) => add(&mut rough, t),
            None => notes.push(format!("no end mill fits an opening {w:.2} mm across{}", long(OpKind::Rough))),
        }
    }
    rough.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
    bore.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
    let op = |kind, t: &&Tool| Op { leave: 0.0, ..Op::new(kind, &t.name) };
    let ops = drill.iter().map(|t| op(OpKind::Drill, t)).chain(bore.iter().map(|t| op(OpKind::Bore, t))).chain(rough.iter().map(|t| op(OpKind::Rough, t))).collect();
    (ops, notes)
}

pub fn auto_ops(m: &Machine, material: &str, part: &[Tri], avoid: &[Tri], setup: &Setup) -> Result<(Vec<Op>, Vec<String>), String> {
    let known = m.materials();
    let listed = if known.is_empty() { "none yet: add cutting data in the tool library".to_string() } else { known.join(", ") };
    if material.trim().is_empty() {
        return Err(format!("choose a material first; {}'s tools have data for: {listed}", m.name));
    }
    if !known.iter().any(|k| same_material(k, material)) && !m.tools.iter().flat_map(|t| &t.cutting).any(|c| c.material == ANY) {
        return Err(format!("no tool on {} has data for {material}; it has data for: {listed}", m.name));
    }
    let depth = -setup.floor;
    let part_top = cam::top(part).unwrap_or(0.0);
    let ready_to = |d, t, op, stepover| ready(m, material, d, t, op, stepover);
    let ready = |t, op, stepover| ready(m, material, depth, t, op, stepover);
    fn by_size(mut v: Vec<&Tool>) -> Vec<&Tool> {
        v.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
        v
    }
    let flats = by_size(m.tools.iter().filter(|t| t.kind == ToolKind::Flat && ready(t, OpKind::Rough, true).is_some()).collect());
    let Some(&big) = flats.first() else {
        return Err(format!(
            "no flat end mill on {} has complete roughing data for {material} (feed, plunge, rpm, step-down; centre cutting or a ramp angle) and reaches {depth:.1} mm deep",
            m.name
        ));
    };
    let op = |kind, t: &Tool, leave| Op { leave, ..Op::new(kind, &t.name) };
    let (mut ops, mut notes) = (Vec::new(), Vec::new());
    // Facing skims the top; more than that is roughing's work.
    if part_top < -1.0 - 1e-9 {
        notes.push(format!("no facing: the part top is {:.2} mm down, so roughing takes it", -part_top));
    } else if part_top < -0.01 {
        // the biggest flat with data that reaches the part top: a face mill if there is one
        let facer = by_size(m.tools.iter().filter(|t| t.kind == ToolKind::Flat && ready_to(-part_top, t, OpKind::Face, true).is_some()).collect());
        let f = facer.first().copied().unwrap_or(big);
        ops.push(op(OpKind::Face, f, 0.0));
        notes.push(format!("facing {:.2} mm off the top with {}", -part_top, f.name));
    }
    ops.push(op(OpKind::Rough, big, 0.3));
    notes.push(format!("bulk roughing with {}, the biggest flat with data, leaving 0.3 mm", big.name));
    // Rest machining: each smaller flat that gets into a useful share more of the part.
    let reach = |kind, d| cam::unreached(part, avoid, setup, kind, d, 0.15);
    let (mut missed, mut smallest) = (reach(ToolKind::Flat, big.diameter), big);
    // ponytail: at most two rest tools, each well smaller than the last; more rarely pays its tool change
    let mut rests = 0;
    for &t in &flats[1..] {
        if missed < 0.01 || rests == 2 || t.diameter > 0.7 * smallest.diameter {
            continue;
        }
        let now = reach(ToolKind::Flat, t.diameter);
        if missed - now > 0.01 {
            rests += 1;
            ops.push(op(OpKind::Rough, t, 0.1));
            notes.push(format!("rest roughing with {}: reaches {:.1}% more of the stock area, leaving 0.1 mm", t.name, (missed - now) * 100.0));
            (missed, smallest) = (now, t);
        }
    }
    // Holes: a drill of their size if there is one, else bored with the biggest flat that fits.
    let drills: Vec<&Tool> = m.tools.iter().filter(|t| t.kind == ToolKind::Drill && ready(t, OpKind::Drill, false).is_some()).collect();
    let mut used_drills: Vec<&Tool> = Vec::new();
    let mut bore_with: Vec<&Tool> = Vec::new();
    let (mut drilled, mut bored) = (0, 0);
    for h in &setup.holes {
        if let Some(&d) = drills.iter().find(|d| (d.diameter - h.d).abs() <= 0.05) {
            drilled += 1;
            if !used_drills.iter().any(|u| u.name == d.name) {
                used_drills.push(d);
            }
        } else if let Some(&t) = flats.iter().find(|t| t.diameter + 0.1 <= h.d && ready(t, OpKind::Bore, true).is_some()) {
            bored += 1;
            if !bore_with.iter().any(|u| u.name == t.name) {
                bore_with.push(t);
            }
        } else {
            notes.push(format!("no drill or end mill for the {:.2} mm hole at X{:.1} Y{:.1}", h.d, h.at[0], h.at[1]));
        }
    }
    for d in &used_drills {
        ops.push(op(OpKind::Drill, d, 0.0));
    }
    // A bigger flat bores the holes it fits first; a smaller one then only what is left.
    bore_with.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
    for t in &bore_with {
        ops.push(op(OpKind::Bore, t, 0.0));
    }
    if !setup.holes.is_empty() {
        let left = setup.holes.len() - drilled - bored;
        let uncut = if left > 0 { format!(", {left} left uncut") } else { String::new() };
        notes.push(format!("{} holes: {drilled} drilled, {bored} bored{uncut}", setup.holes.len()));
    }
    // Countersinks: a V tool of their angle.
    let mut sinks: Vec<&Tool> = Vec::new();
    for c in &setup.cones {
        match m.tools.iter().find(|t| t.kind == ToolKind::Chamfer && t.angle.is_some_and(|a| (a / 2.0 - c.half_angle).abs() <= 1.0) && ready(t, OpKind::Chamfer, false).is_some()) {
            Some(t) if !sinks.iter().any(|s| s.name == t.name) => sinks.push(t),
            Some(_) => {}
            None => notes.push(format!("no {:.0}° V tool with data: the countersink at X{:.1} Y{:.1} is left", 2.0 * c.half_angle, c.at[0], c.at[1])),
        }
    }
    for t in &sinks {
        ops.push(op(OpKind::Chamfer, t, 0.0));
    }
    let walls = ready(smallest, OpKind::Waterline, false).is_some();
    if walls {
        ops.push(op(OpKind::Waterline, smallest, 0.0));
    } else {
        notes.push(format!("no waterline on the walls: {} has no finishing data for {material}", smallest.name));
    }
    let sloped = cam::shape(part).sloped;
    let balls = by_size(m.tools.iter().filter(|t| t.kind == ToolKind::Ball && ready(t, OpKind::Finish, false).is_some()).collect());
    if sloped > 0.1 && !balls.is_empty() {
        // The biggest ball that keeps (nearly) all the detail the smallest one does.
        let misses: Vec<f64> = balls.iter().map(|t| cam::unreached(part, avoid, setup, ToolKind::Ball, t.diameter, 0.05)).collect();
        let best = misses.iter().copied().fold(f64::MAX, f64::min);
        let ball = balls[misses.iter().position(|&x| x <= best + 0.005).unwrap_or(0)];
        let mut o = Op { shallow_only: walls, ..op(OpKind::Finish, ball, 0.0) };
        if ready(ball, OpKind::Finish, true).is_none() {
            o.stepover = Some(0.08 * ball.diameter);
            notes.push(format!("{} has no finishing stepover for {material}: using 8% of its diameter", ball.name));
        }
        ops.push(o);
        notes.push(format!("{:.0}% of the top surface slopes: ball finish with {}{}", sloped * 100.0, ball.name, if walls { ", shallow areas only" } else { "" }));
    } else if let Some(&t) = flats.iter().rev().find(|t| ready(t, OpKind::Finish, true).is_some()) {
        ops.push(Op { shallow_only: walls, ..op(OpKind::Finish, t, 0.0) });
        if sloped > 0.1 {
            notes.push("the part has sloped surfaces but no ball end mill has finishing data for it: flat finish only".into());
        }
    } else {
        notes.push(format!("no finishing pass: no flat has finishing data for {material}"));
    }
    // Through the stock, or with the stock round the part kept: a 2D contour round the outline
    // last, the other passes staying over the part. With a smaller flat than the bulk rougher
    // that reaches the depth: a narrower slot, and gentler on the tool buried full width. The
    // biggest such flat with slotting data, else with roughing data, else the rougher.
    let through = setup.floor <= -setup.stock[2] + 0.01;
    if through || setup.keep_outside {
        let slots = |t: &Tool| t.cutting_for(material, OpKind::Contour).is_some_and(|r| r.op == Some(OpKind::Contour));
        let smaller = || flats.iter().copied().filter(|t| t.diameter < big.diameter - 1e-9 && t.diameter >= 2.0);
        let cutter = smaller().filter(|t| slots(t)).max_by(|a, b| a.diameter.total_cmp(&b.diameter)).or_else(|| smaller().max_by(|a, b| a.diameter.total_cmp(&b.diameter))).unwrap_or(big);
        ops.push(op(OpKind::Contour, cutter, 0.0));
        notes.push(format!("cut out round the outline with {}{}", cutter.name, if through { ", over the tabs" } else { ", leaving the stock round it" }));
    }
    if !ops.iter().any(|o| o.kind == OpKind::Drill) && setup.holes.is_empty() {
        notes.push("no round holes found (they come from the exact faces of STEP and similar files)".into());
    }
    Ok((ops, notes))
}

pub fn dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or(home.join(".config"))
    };
    base.join("SlicerCam/machines")
}

pub fn file_of(name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir().join(format!("{safe}.json"))
}

/// Every saved machine, by name.
/// The tool library every machine shares, kept as a machine file of this name with tools only.
pub const LIBRARY: &str = "Main library";

/// The shared library, empty when there is none yet.
pub fn library() -> Machine {
    read_all().into_iter().find(|m| m.name == LIBRARY).unwrap_or_else(|| Machine::new(LIBRARY))
}

/// `m` with the shared library's tools added; the machine's own win on a name clash.
pub fn with_library(m: &Machine, lib: &Machine) -> Machine {
    let mut k = m.clone();
    k.tools.extend(lib.tools.iter().filter(|t| m.tool(&t.name).is_none()).cloned());
    k
}

/// Every machine; the shared library is not one.
pub fn load_all() -> Vec<Machine> {
    read_all().into_iter().filter(|m| m.name != LIBRARY).collect()
}

fn read_all() -> Vec<Machine> {
    let mut all: Vec<Machine> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| serde_json::from_slice(&b).ok())
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// The newest modification time among the machine files: the app reloads when it moves.
pub fn stamp() -> Option<std::time::SystemTime> {
    std::fs::read_dir(dir()).ok()?.flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max()
}

pub fn save(m: &Machine) -> std::io::Result<()> {
    std::fs::create_dir_all(dir())?;
    let path = file_of(&m.name);
    let tmp = path.with_extension("json.tmp"); // write then rename: a reader never sees half a file
    std::fs::write(&tmp, serde_json::to_vec_pretty(m)?)?;
    std::fs::rename(tmp, path)
}

pub fn delete(name: &str) -> std::io::Result<()> {
    std::fs::remove_file(file_of(name))
}

/// Tools from a Fusion 360 / HSM library (.json) or a CamCraft library (.camtools, .json).
/// Only flat and ball end mills come back; the second value counts the rest, skipped.
pub fn import(bytes: &[u8]) -> Result<(Vec<Tool>, usize), String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
    if let Some(data) = v.get("data").and_then(Value::as_array) {
        return Ok(collect(data.iter().map(fusion)));
    }
    let records = match (&v, v.get("format").and_then(Value::as_str)) {
        (Value::Array(a), _) => a,
        (_, Some("camcraft-tools")) => {
            if v.get("units").and_then(Value::as_str).is_some_and(|u| u != "mm") {
                return Err("CamCraft library not in mm".into());
            }
            v.get("tools").and_then(Value::as_array).ok_or("CamCraft library has no tools array")?
        }
        _ => return Err("not a Fusion 360 or CamCraft tool library".into()),
    };
    Ok(collect(records.iter().map(camcraft)))
}

fn collect(found: impl Iterator<Item = Option<Tool>>) -> (Vec<Tool>, usize) {
    let (mut ok, mut skipped) = (Vec::new(), 0);
    for t in found {
        match t {
            Some(t) => ok.push(t),
            None => skipped += 1,
        }
    }
    (ok, skipped)
}

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

/// A bull nose runs as a flat end: its rounded corners only leave material, never gouge.
fn fusion(t: &Value) -> Option<Tool> {
    let kind = match t.get("type")?.as_str()? {
        "flat end mill" | "bull nose end mill" | "face mill" => ToolKind::Flat,
        "ball end mill" => ToolKind::Ball,
        "drill" => ToolKind::Drill,
        "chamfer mill" | "counter sink" | "spot drill" => ToolKind::Chamfer,
        _ => return None,
    };
    let k = if t.get("unit").and_then(Value::as_str) == Some("inches") { 25.4 } else { 1.0 };
    let g = t.get("geometry")?;
    let diameter = num(g.get("DC"))? * k;
    // A chamfer mill states its taper from the axis; the rest their included point angle.
    let angle = match t.get("type")?.as_str()? {
        "chamfer mill" => num(g.get("TA")).map(|a| 2.0 * a),
        "drill" | "counter sink" | "spot drill" => num(g.get("SIG")),
        _ => None,
    }
    .filter(|a| *a > 0.0 && *a < 180.0);
    if kind == ToolKind::Chamfer && angle.is_none() {
        return None;
    }
    // Each preset is a row; its material is the preset's own category, "all" being any.
    let cutting = t
        .pointer("/start-values/presets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            // "Aluminum - Roughing", "6061 Dry - Adaptive/HSM (machine)": the material before the
            // dash when the preset names none itself, the purpose after it.
            let full = p.get("name").and_then(Value::as_str).unwrap_or("");
            let (before, after) = full.split_once(" - ").map_or(("", full), |(a, b)| (a.trim(), b));
            let query = p.pointer("/material/query").and_then(Value::as_str).unwrap_or("").trim();
            let material = match p.pointer("/material/category").and_then(Value::as_str) {
                _ if !query.is_empty() => query.to_string(),
                _ if !before.is_empty() => before.to_string(),
                None | Some("all") | Some("") => ANY.to_string(),
                Some(c) => c.to_string(),
            };
            let name = after.to_lowercase();
            let has = |w: &[&str]| w.iter().any(|w| name.contains(w));
            let op = if has(&["roughing", "adaptive", "hsm", "pocket"]) {
                Some(OpKind::Rough)
            } else if has(&["finishing"]) {
                Some(OpKind::Finish)
            } else if has(&["slot", "contour"]) {
                Some(OpKind::Contour)
            } else if has(&["facing", "surfacing"]) {
                Some(OpKind::Face)
            } else if has(&["drill"]) && kind == ToolKind::Drill {
                Some(OpKind::Drill)
            } else {
                None
            };
            let on = |b: bool, key: &str| if b { num(p.get(key)).map(|v| v * k) } else { None };
            Some(Cutting {
                material,
                op,
                feed: num(p.get("v_f"))? * k,
                plunge: num(p.get("v_f_plunge")).map(|v| v * k),
                rpm: num(p.get("n"))?,
                step_down: on(p.get("use-stepdown") == Some(&Value::Bool(true)), "stepdown"),
                stepover: on(p.get("use-stepover") == Some(&Value::Bool(true)), "stepover"),
                ramp_angle: num(p.get("ramp-angle")).filter(|a| *a > 0.0 && *a < 90.0),
            })
        })
        .collect();
    Some(Tool {
        name: t.get("description").and_then(Value::as_str).filter(|s| !s.is_empty()).map_or_else(|| format!("{diameter:.3} mm {kind:?}"), String::from),
        kind,
        diameter,
        flutes: num(g.get("NOF")).map(|n| n as u32),
        flute_len: num(g.get("LCF")).map(|l| l * k),
        angle,
        tip_d: num(g.get("tip-diameter")).map(|d| d * k),
        center_cutting: None,
        cutting,
    })
}

fn camcraft(r: &Value) -> Option<Tool> {
    let d = r.get("definition")?;
    let kind = match d.get("kind")?.as_str()? {
        "end_mill" => ToolKind::Flat,
        "ball_nose" => ToolKind::Ball,
        _ => return None,
    };
    let mut cutting: Vec<Cutting> = d
        .get("cutting_data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let m = c.get("material")?.as_str()?;
            Some(Cutting {
                material: if m == "unknown" { ANY.into() } else { m.into() },
                op: None,
                feed: num(c.get("feed"))?,
                plunge: None,
                rpm: num(c.get("rpm"))?,
                step_down: num(c.get("stepdown")),
                stepover: num(c.get("stepover")),
                ramp_angle: None,
            })
        })
        .collect();
    // The tool's own rpm/feed is its default row, as CamCraft reads it.
    if !cutting.iter().any(|c| c.material == ANY)
        && let (Some(feed), Some(rpm)) = (num(d.get("feed")), num(d.get("rpm")))
    {
        cutting.push(Cutting { material: ANY.into(), feed, rpm, ..Default::default() });
    }
    Some(Tool {
        name: r.get("name")?.as_str()?.to_string(),
        kind,
        diameter: num(d.get("diameter"))?,
        flutes: num(d.get("flutes")).map(|n| n as u32),
        flute_len: num(d.get("flute_len")),
        cutting,
        ..Default::default()
    })
}

/// What one tool did in a G-code program, read back so it can become cutting data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    /// The T number, when the program changes tools.
    pub number: Option<u32>,
    /// The tool's description from the program's comments, empty when it has none.
    pub name: String,
    pub kind: Option<ToolKind>,
    /// mm
    pub diameter: Option<f64>,
    pub rpm: Option<f64>,
    /// mm/min: the feed it cut the most length at.
    pub feed: Option<f64>,
    /// mm/min: the feed of its straight plunges.
    pub plunge: Option<f64>,
    /// mm: the most common gap between the levels it cut flat at.
    pub step_down: Option<f64>,
}

/// The tools a G-code program uses and the speeds and feeds it ran them at, in the order they first cut.
/// Comments such as `(T1 D=6 - flat end mill)` or `; Tool 2: 1/4" ball` name and size them.
/// `going` hears how many bytes are read now and then, and stops the reading by returning false.
pub fn from_gcode(text: &str, mut going: impl FnMut(usize) -> bool) -> Vec<Seen> {
    #[derive(Default)]
    struct Acc {
        number: Option<u32>,
        about: String,
        feed: Vec<(f64, f64)>,
        plunge: Vec<(f64, f64)>,
        rpm: Vec<(f64, f64)>,
        levels: Vec<(f64, f64)>,
    }
    // the value covering the most length; values within 0.1 count as one
    fn most(v: &[(f64, f64)]) -> Option<f64> {
        let mut by: Vec<(f64, f64)> = Vec::new();
        for &(x, len) in v {
            match by.iter_mut().find(|b| (b.0 - x).abs() < 0.1) {
                Some(b) => b.1 += len,
                None => by.push((x, len)),
            }
        }
        by.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|b| (b.0 * 1000.0).round() / 1000.0)
    }
    let mut about: Vec<(u32, String)> = Vec::new(); // tool list comments before the first change
    let mut accs: Vec<Acc> = vec![Acc::default()];
    let (mut inch, mut rel, mut motion) = (false, false, 0u32);
    let (mut pos, mut f, mut sp) = ([0.0f64; 3], 0.0, 0.0);
    let mut read = 0;
    for (n, raw) in text.lines().enumerate() {
        read += raw.len() + 1;
        if n % 4096 == 0 && !going(read) {
            return Vec::new();
        }
        let mut words = String::new();
        let mut notes: Vec<String> = Vec::new();
        let mut it = raw.chars();
        while let Some(c) = it.next() {
            match c {
                '(' => notes.push(it.by_ref().take_while(|&c| c != ')').collect()),
                ';' => {
                    notes.push(it.by_ref().collect());
                    break;
                }
                c => words.push(c.to_ascii_uppercase()),
            }
        }
        let mut w: Vec<(char, f64)> = Vec::new();
        let b: Vec<char> = words.chars().filter(|c| !c.is_whitespace()).collect();
        let mut i = 0;
        while i < b.len() {
            let l = b[i];
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_digit() || matches!(b[j], '.' | '-' | '+')) {
                j += 1;
            }
            if l.is_ascii_alphabetic() && let Ok(v) = b[i + 1..j].iter().collect::<String>().parse::<f64>() {
                w.push((l, v));
            }
            i = j.max(i + 1);
        }
        let sc = if inch { 25.4 } else { 1.0 };
        let mut next = pos;
        let mut moved = false;
        for &(l, v) in &w {
            match l {
                'G' if v == 20.0 => inch = true,
                'G' if v == 21.0 => inch = false,
                'G' if v == 90.0 => rel = false,
                'G' if v == 91.0 => rel = true,
                'G' if v <= 3.0 && v.fract() == 0.0 => motion = v as u32,
                'T' => {
                    let n = v as u32;
                    if accs.last().is_some_and(|a| a.number.is_some() || !a.feed.is_empty()) {
                        accs.push(Acc::default());
                    }
                    let a = accs.last_mut().unwrap();
                    a.number = Some(n);
                    a.about = about.iter().find(|t| t.0 == n).map(|t| t.1.clone()).unwrap_or_default();
                }
                'S' => sp = v,
                'F' => f = v * if inch || w.iter().any(|w| *w == ('G', 20.0)) { 25.4 } else { 1.0 },
                'X' | 'Y' | 'Z' => {
                    let k = (l as u8 - b'X') as usize;
                    let v = v * if w.iter().any(|w| *w == ('G', 20.0)) { 25.4 } else { sc };
                    next[k] = if rel { next[k] + v } else { v };
                    moved = true;
                }
                _ => {}
            }
        }
        for n in notes {
            let t = n.trim();
            let up = t.to_uppercase();
            let numbered = up.strip_prefix("TOOL").or_else(|| up.strip_prefix('T')).map(|r| r.trim_start_matches([' ', ':', '#']));
            if let Some(r) = numbered {
                let d: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(num) = d.parse::<u32>() {
                    let rest = t[t.len() - r.len() + d.len()..].trim_start_matches([' ', ':', '-', '=']).trim().to_string();
                    if accs.len() == 1 && accs[0].number.is_none() {
                        about.push((num, rest.clone()));
                    }
                    if let Some(a) = accs.last_mut().filter(|a| a.number == Some(num) && a.about.is_empty()) {
                        a.about = rest;
                    }
                    continue;
                }
            }
            // a plain description just after a tool change
            if let Some(a) = accs.last_mut().filter(|a| a.number.is_some() && a.about.is_empty() && a.feed.is_empty()) && (tool_kind(t).is_some() || tool_size(t).is_some()) {
                a.about = t.to_string();
            }
        }
        if moved && motion >= 1 {
            let a = accs.last_mut().unwrap();
            let xy = (next[0] - pos[0]).hypot(next[1] - pos[1]);
            let dz = next[2] - pos[2];
            if xy > 1e-6 {
                a.feed.push((f, xy));
                if sp > 0.0 {
                    a.rpm.push((sp, xy));
                }
                if dz.abs() < 1e-6 && motion == 1 {
                    a.levels.push(((next[2] * 100.0).round() / 100.0, xy));
                }
            } else if dz < -1e-6 {
                a.plunge.push((f, -dz));
            }
        }
        pos = next;
    }
    accs.into_iter()
        .filter(|a| !a.feed.is_empty())
        .map(|a| {
            // the levels it cut a real share of its length flat at: a 3D surface has none
            let mut by: Vec<(f64, f64)> = Vec::new();
            for &(z, len) in &a.levels {
                match by.iter_mut().find(|b| b.0 == z) {
                    Some(b) => b.1 += len,
                    None => by.push((z, len)),
                }
            }
            // measured against the typical busy level, so slow rapids at a clearance height don't set the bar
            let mut lens: Vec<f64> = by.iter().map(|b| b.1).collect();
            lens.sort_by(|a, b| b.total_cmp(a));
            let typical = lens.get(lens.len().min(10) / 2).copied().unwrap_or(0.0);
            let mut lv: Vec<f64> = by.iter().filter(|b| b.1 >= typical / 3.0).map(|b| b.0).collect();
            lv.sort_by(|a, b| b.total_cmp(a));
            let gaps: Vec<(f64, f64)> = lv.windows(2).map(|p| (p[0] - p[1], 1.0)).collect();
            // a gap seen once is a finishing pass, not a step-down
            let step_down = most(&gaps).filter(|g| gaps.iter().filter(|x| (x.0 - g).abs() < 0.1).count() >= 2);
            let desc = a.about.split(" - ").last().unwrap_or("").trim().to_string();
            Seen {
                number: a.number,
                kind: tool_kind(&a.about),
                diameter: tool_size(&a.about),
                name: if desc.is_empty() || desc.contains('=') { String::new() } else { desc },
                rpm: most(&a.rpm),
                feed: most(&a.feed),
                plunge: most(&a.plunge),
                step_down,
            }
        })
        .collect()
}

/// The kind of cutter a description names.
fn tool_kind(s: &str) -> Option<ToolKind> {
    let s = s.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| s.contains(w));
    if has(&["ball"]) {
        Some(ToolKind::Ball)
    } else if has(&["chamfer", "v-bit", "vbit", "v bit", "v-cutter", "engrav", "spot", "countersink"]) {
        Some(ToolKind::Chamfer)
    } else if has(&["drill"]) {
        Some(ToolKind::Drill)
    } else if has(&["flat", "end mill", "endmill", "square", "face mill", "surfac"]) {
        Some(ToolKind::Flat)
    } else {
        None
    }
}

/// The diameter a description gives, in mm: `D=6`, `6mm`, `0.25in`, `1/4"`.
fn tool_size(s: &str) -> Option<f64> {
    let up = s.to_uppercase();
    if let Some(i) = up.find("D=") {
        let n: String = up[i + 2..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        return n.parse().ok();
    }
    let b = up.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() || (b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || matches!(b[i], b'.' | b'/')) {
                i += 1;
            }
            let num = &up[start..i];
            let unit = up[i..].trim_start();
            let v = match num.split_once('/') {
                Some((a, c)) => a.parse::<f64>().ok().zip(c.parse::<f64>().ok()).filter(|p| p.1 != 0.0).map(|p| p.0 / p.1),
                None => num.parse().ok(),
            };
            if let Some(v) = v {
                if unit.starts_with("MM") {
                    return Some(v);
                }
                if unit.starts_with('"') || unit.starts_with("IN") {
                    return Some((v * 25.4 * 1000.0).round() / 1000.0);
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pace_scales_feeds_and_layers_within_the_flutes() {
        let mut m = Machine::new("m");
        m.tools = vec![Tool { flute_len: Some(3.0), cutting: vec![Cutting { material: ANY.into(), feed: 1000.0, plunge: Some(200.0), rpm: 10000.0, step_down: Some(2.0), stepover: Some(2.0), ..Default::default() }], center_cutting: Some(true), name: "6mm".into(), diameter: 6.0, ..Default::default() }];
        let passes = resolve(&m, "oak", &[Op::new(OpKind::Rough, "6mm")]).unwrap();
        assert_eq!(paced(passes.clone(), None), passes);
        let p = &paced(passes.clone(), Some([80.0, 50.0]))[0];
        assert_eq!((p.feed, p.plunge, p.step_down, p.rpm), (800.0, 160.0, 1.0, passes[0].rpm));
        assert_eq!(paced(passes, Some([100.0, 300.0]))[0].step_down, 3.0, "no deeper than the flutes");
    }

    #[test]
    fn reads_speeds_and_feeds_back_from_gcode() {
        let g = "(T1 D=6. CR=0. - ZMIN=-3. - flat end mill)\n(T2 D=3.175 - ball end mill)\nG21 G90\nT1 M6\nS12000 M3\nG0 X0 Y0 Z5\nG1 Z-1 F300\nG1 X50 F1200\nG1 Y50\nG1 Z-2 F300\nG1 X0 F1200\nG1 Y0\nG1 Z-3 F300\nG1 X50 F1200\nG1 Z-3.2\nG1 X0 F1200\nT2 M6 ; second tool\nS18000 M3\nG0 Z5\nG1 Z-0.5 F200\nG2 X10 Y10 I5 J5 F800\nM30\n";
        let s = from_gcode(g, |_| true);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].number, s[0].kind, s[0].diameter, s[0].name.as_str()), (Some(1), Some(ToolKind::Flat), Some(6.0), "flat end mill"));
        assert_eq!((s[0].rpm, s[0].feed, s[0].plunge, s[0].step_down), (Some(12000.0), Some(1200.0), Some(300.0), Some(1.0)));
        assert_eq!((s[1].number, s[1].kind, s[1].diameter, s[1].rpm, s[1].feed, s[1].plunge), (Some(2), Some(ToolKind::Ball), Some(3.175), Some(18000.0), Some(800.0), Some(200.0)));
        // inches, a plain comment after the change, and no T number at all
        let s = from_gcode("G20\nT3 M6\n(1/4\" flat endmill)\nS10000\nG1 Z-0.1 F10\nG1 X2 F40\n", |_| true);
        assert_eq!((s[0].diameter, s[0].feed, s[0].plunge), (Some(6.35), Some(1016.0), Some(254.0)));
        let s = from_gcode("S9000 M3\nG1 X10 F500\n", |_| true);
        assert!(from_gcode("G1 X1 F100\n", |_| false).is_empty());
        assert_eq!((s[0].number, s[0].feed, s[0].step_down), (None, Some(500.0), None));
    }

    #[test]
    fn matches_materials_by_alloy() {
        assert!(same_material("6061 Dry", "6061 Aluminium"));
        assert!(same_material("6061-T6", "Aluminium 6061"));
        assert!(same_material("mdf", "MDF"));
        assert!(!same_material("6061 Aluminium", "7075 Aluminium"));
        assert!(!same_material("Oak", "Walnut"));
        // an exact row still wins over a same-alloy one
        let row = |m: &str, feed| Cutting { material: m.into(), op: Some(OpKind::Rough), feed, rpm: 1.0, ..Default::default() };
        let t = Tool { cutting: vec![row("6061 Dry", 1.0), row("6061 Aluminium", 2.0)], ..Default::default() };
        assert_eq!(t.cutting_for("6061 Aluminium", OpKind::Rough).map(|c| c.feed), Some(2.0));
        assert_eq!(t.cutting_for("6061-T6", OpKind::Rough).map(|c| c.feed), Some(1.0));
    }

    #[test]
    fn imports_fusion_and_camcraft() {
        let fusion = br#"{"data":[
            {"type":"flat end mill","unit":"inches","description":"1/4 flat","geometry":{"DC":0.25,"NOF":2,"LCF":0.75},
             "start-values":{"presets":[
               {"name":"Aluminum - Finishing","n":20000,"v_f":30,"material":{"category":"metal","query":"Aluminum"}},
               {"name":"Aluminum - Roughing","n":18000,"v_f":40,"v_f_plunge":10,"material":{"category":"metal","query":"Aluminum"},"use-stepdown":true,"stepdown":0.05}]}},
            {"type":"ball end mill","unit":"millimeters","description":"","geometry":{"DC":3}},
            {"type":"spot drill","unit":"millimeters","geometry":{"DC":6}}]}"#;
        let (tools, skipped) = import(fusion).unwrap();
        assert_eq!(skipped, 1);
        let t = &tools[0];
        assert_eq!((t.diameter, t.flutes), (6.35, Some(2)));
        assert!((t.flute_len.unwrap() - 19.05).abs() < 1e-9);
        let rough = t.cutting_for("aluminum", OpKind::Rough).unwrap();
        assert_eq!(*rough, Cutting { material: "Aluminum".into(), op: Some(OpKind::Rough), feed: 1016.0, plunge: Some(254.0), rpm: 18000.0, step_down: Some(1.27), ..Default::default() });
        assert_eq!(t.cutting_for("aluminum", OpKind::Finish).unwrap().rpm, 20000.0);
        assert!(t.cutting_for("oak", OpKind::Rough).is_none(), "no row for oak: nothing assumed");
        assert!(tools[1].cutting.is_empty(), "no presets: no cutting data invented");

        let camcraft = br#"{"format":"camcraft-tools","version":8,"units":"mm","tools":[
            {"name":"EM-6","definition":{"kind":"end_mill","diameter":6.0,"rpm":15000,"feed":900,"flute_len":18,
              "cutting_data":[{"material":"softwood","rpm":18000,"feed":2000,"stepdown":3}]}},
            {"name":"DR-6","definition":{"kind":"drill","diameter":6.0}}]}"#;
        let (tools, skipped) = import(camcraft).unwrap();
        assert_eq!((tools.len(), skipped), (1, 1));
        assert_eq!(tools[0].cutting_for("softwood", OpKind::Rough).unwrap().step_down, Some(3.0));
        assert_eq!(tools[0].cutting_for("oak", OpKind::Finish).unwrap().feed, 900.0, "CamCraft's own default row");
        assert!(import(br#"{"tools":[]}"#).is_err());

        // purpose and material from the preset name; raster roughing takes the slot row over a thin adaptive one
        let presets = br#"{"data":[{"type":"flat end mill","unit":"millimeters","description":"3mm","geometry":{"DC":3,"LCF":12},
             "start-values":{"presets":[
               {"name":"6061 Dry - Adaptive/HSM (M)","n":18000,"v_f":860,"v_f_plunge":220,"material":{"category":"all","query":""},"use-stepdown":true,"stepdown":0.5,"use-stepover":true,"stepover":0.2,"ramp-angle":2},
               {"name":"6061 Dry - Slot/Contour (M)","n":18000,"v_f":640,"v_f_plunge":160,"material":{"category":"all","query":""},"use-stepdown":true,"stepdown":0.3,"use-stepover":true,"stepover":1.2,"ramp-angle":2}]}}]}"#;
        let t = &import(presets).unwrap().0[0];
        assert_eq!(t.cutting[0].material, "6061 Dry");
        assert_eq!((t.cutting[0].op, t.cutting[1].op), (Some(OpKind::Rough), Some(OpKind::Contour)));
        assert_eq!(t.cutting[0].ramp_angle, Some(2.0));
        assert_eq!(t.cutting_for("6061 dry", OpKind::Rough).unwrap().feed, 640.0, "slot data for raster roughing");
        assert_eq!(t.cutting_for("6061 dry", OpKind::Finish).unwrap().feed, 860.0, "finishing borrows the adaptive row");
    }

    /// A block with a narrow slot: face, rough with the 6 mm, rest with the 2 mm in the slot,
    /// waterline the walls, flat-finish the floors.
    #[test]
    fn auto_plans_by_shape() {
        let mut m = Machine::new("router");
        let row = |op| Cutting { material: "oak".into(), op, feed: 1000.0, plunge: Some(300.0), rpm: 18000.0, step_down: Some(1.0), stepover: Some(1.0), ..Default::default() };
        let tool = |name: &str, d| Tool { name: name.into(), diameter: d, center_cutting: Some(true), cutting: vec![row(Some(OpKind::Rough)), row(Some(OpKind::Finish))], ..Default::default() };
        m.tools = vec![tool("2mm", 2.0), tool("6mm", 6.0)];
        let setup = Setup { stock: [30.0, 20.0, 8.0], floor: -6.0, safe_z: 5.0, res: 0.4, ..Default::default() };
        let mut part = cam::box_tris([2.0, 2.0, -6.0], [13.0, 18.0, -1.0]);
        part.extend(cam::box_tris([16.0, 2.0, -6.0], [28.0, 18.0, -1.0])); // a 3 mm slot between
        let (ops, notes) = auto_ops(&m, "oak", &part, &[], &setup).unwrap();
        let got: Vec<_> = ops.iter().map(|o| (o.kind, o.tool.as_str())).collect();
        assert_eq!(got, [(OpKind::Face, "6mm"), (OpKind::Rough, "6mm"), (OpKind::Rough, "2mm"), (OpKind::Waterline, "2mm"), (OpKind::Finish, "2mm")], "{notes:?}");
        assert!(resolve(&m, "oak", &ops).is_ok());
        assert!(auto_ops(&m, "walnut", &part, &[], &setup).is_err(), "no data, no plan");
    }

    #[test]
    fn resolve_groups_by_tool_and_assumes_nothing() {
        let mut m = Machine::new("router");
        let row = |op, feed| Cutting { material: "oak".into(), op, feed, plunge: Some(300.0), rpm: 18000.0, step_down: Some(2.0), stepover: Some(2.5), ..Default::default() };
        let tool = |name: &str, d| Tool { name: name.into(), kind: ToolKind::Flat, diameter: d, center_cutting: Some(true), cutting: vec![row(Some(OpKind::Rough), 1500.0), row(Some(OpKind::Finish), 1000.0)], ..Default::default() };
        m.tools = vec![tool("6mm", 6.0), tool("3mm", 3.0)];
        let op = |kind, t: &str| Op::new(kind, t);
        let ops = [op(OpKind::Rough, "6mm"), op(OpKind::Rough, "3mm"), op(OpKind::Finish, "6mm")];
        let p = resolve(&m, "Oak", &ops).unwrap();
        let got: Vec<_> = p.iter().map(|p| (p.tool_name.as_str(), p.tool_no, p.op, p.feed)).collect();
        assert_eq!(got, [("6mm", 1, OpKind::Rough, 1500.0), ("6mm", 1, OpKind::Finish, 1000.0), ("3mm", 2, OpKind::Rough, 1500.0)]);
        // a cutout stays last, even with a tool used before it
        let cut = [op(OpKind::Contour, "6mm"), op(OpKind::Rough, "6mm"), op(OpKind::Rough, "3mm")];
        let got: Vec<_> = resolve(&m, "oak", &cut).unwrap().iter().map(|p| (p.op, p.tool_no)).collect();
        assert_eq!(got, [(OpKind::Rough, 1), (OpKind::Rough, 2), (OpKind::Contour, 1)]);
        // roughing takes half the tool at most, 40% when the data says nothing, and spirals in; a
        // stepover set on the step itself stands, and finishing still needs its own
        assert_eq!((p[2].stepover, p[2].ramp_angle, p[1].ramp_angle), (1.5, Some(ROUGH_RAMP), None));
        let mut bare = m.clone();
        bare.tools[0].cutting.iter_mut().for_each(|c| c.stepover = None);
        assert!((resolve(&bare, "oak", &ops[..1]).unwrap()[0].stepover - 2.4).abs() < 1e-9);
        assert!(resolve(&bare, "oak", &ops[2..]).is_err());
        assert_eq!(resolve(&m, "oak", &[Op { stepover: Some(4.0), ..op(OpKind::Rough, "6mm") }]).unwrap()[0].stepover, 4.0);
        let e = resolve(&m, "aluminium", &ops).unwrap_err();
        assert!(e.contains("no step-down"), "{e}");
        m.max_rpm = 12000.0;
        assert!(resolve(&m, "oak", &ops).is_err(), "above the spindle's top speed");
    }
}
