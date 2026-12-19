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
    /// Cuts at its centre and may plunge; unknown counts as no, so it ramps in.
    #[serde(default)]
    pub center_cutting: Option<bool>,
    #[serde(default)]
    pub cutting: Vec<Cutting>,
}

impl Tool {
    /// The row for `material` and `op`: the material's own before the any-material rows, and
    /// within those, the operation's own, then its kin's (facing cuts at roughing data, a
    /// waterline at finishing data), then a row for any operation.
    pub fn cutting_for(&self, material: &str, op: OpKind) -> Option<&Cutting> {
        let m = material.trim();
        let kin = match op {
            OpKind::Face => OpKind::Rough,
            OpKind::Waterline => OpKind::Finish,
            o => o,
        };
        let pick = |mat: &str| {
            let of = |c: &&Cutting| if mat == ANY { c.material == ANY } else { c.material.eq_ignore_ascii_case(mat) };
            let own = self.cutting.iter().filter(of).find(|c| c.op == Some(op));
            let own = own.or_else(|| self.cutting.iter().filter(of).find(|c| c.op == Some(kin)));
            own.or_else(|| self.cutting.iter().filter(of).find(|c| c.op.is_none()))
        };
        pick(m).or_else(|| pick(ANY))
    }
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
    let mut passes = Vec::new();
    for (no, name) in order.iter().enumerate() {
        let tool = m.tool(name).ok_or(format!("{} has no tool named {name}", m.name))?;
        for op in ops.iter().filter(|o| o.tool == *name) {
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
                center_cutting: tool.center_cutting == Some(true),
                ramp_angle: row.and_then(|r| r.ramp_angle),
                shallow_only: op.shallow_only && op.kind == OpKind::Finish,
                step_down: need(op.step_down, row.and_then(|r| r.step_down), "step-down")?,
                // a waterline follows the walls: no stepover to it
                stepover: if op.kind == OpKind::Waterline { op.stepover.unwrap_or(tool.diameter) } else { need(op.stepover, row.and_then(|r| r.stepover), "stepover")? },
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
/// reach; waterline the walls; then a ball over 3D surfaces, or a flat over the floors. A tool is
/// only picked when its data for the material is complete. Also: notes on what was chosen and why.
pub fn auto_ops(m: &Machine, material: &str, part: &[Tri], avoid: &[Tri], setup: &Setup) -> Result<(Vec<Op>, Vec<String>), String> {
    let depth = -setup.floor;
    fn ready<'a>(m: &Machine, material: &str, depth: f64, t: &'a Tool, op: OpKind, stepover: bool) -> Option<&'a Cutting> {
        let r = t.cutting_for(material, op)?;
        let enters = t.center_cutting == Some(true) || r.ramp_angle.is_some();
        let fits = t.flute_len.is_none_or(|l| l >= depth);
        let full = r.feed > 0.0 && r.rpm > 0.0 && r.rpm <= m.max_rpm && r.plunge.is_some() && r.step_down.is_some() && (!stepover || r.stepover.is_some());
        (enters && fits && full && t.diameter > 0.0).then_some(r)
    }
    let ready = |t, op, stepover| ready(m, material, depth, t, op, stepover);
    let mut flats: Vec<&Tool> = m.tools.iter().filter(|t| t.kind == ToolKind::Flat && ready(t, OpKind::Rough, true).is_some()).collect();
    flats.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
    let Some(&big) = flats.first() else {
        return Err(format!(
            "no flat end mill on {} has complete roughing data for {material} (feed, plunge, rpm, step-down, stepover; centre cutting or a ramp angle) and reaches {depth:.1} mm deep",
            m.name
        ));
    };
    let op = |kind, t: &Tool, leave| Op { kind, tool: t.name.clone(), step_down: None, stepover: None, feed: None, plunge: None, rpm: None, leave, shallow_only: false };
    let (mut ops, mut notes) = (Vec::new(), Vec::new());
    if cam::top(part).is_some_and(|t| t < -0.01) {
        ops.push(op(OpKind::Face, big, 0.0));
    }
    ops.push(op(OpKind::Rough, big, 0.3));
    notes.push(format!("bulk roughing with {}, the biggest flat with data, leaving 0.3 mm", big.name));
    // Rest machining: each smaller flat that gets into a useful share more of the part.
    let reach = |kind, d| cam::unreached(part, avoid, setup, kind, d, 0.15);
    let (mut missed, mut smallest) = (reach(ToolKind::Flat, big.diameter), big);
    for &t in &flats[1..] {
        if missed < 0.005 {
            break;
        }
        let now = reach(ToolKind::Flat, t.diameter);
        if missed - now > 0.005 {
            ops.push(op(OpKind::Rough, t, 0.1));
            notes.push(format!("rest roughing with {}: reaches {:.1}% more of the stock area, leaving 0.1 mm", t.name, (missed - now) * 100.0));
            (missed, smallest) = (now, t);
        }
    }
    let walls = ready(smallest, OpKind::Waterline, false).is_some();
    if walls {
        ops.push(op(OpKind::Waterline, smallest, 0.0));
    } else {
        notes.push(format!("no waterline on the walls: {} has no finishing data for {material}", smallest.name));
    }
    let sloped = cam::shape(part).sloped;
    let mut balls: Vec<&Tool> = m.tools.iter().filter(|t| t.kind == ToolKind::Ball && ready(t, OpKind::Finish, false).is_some()).collect();
    balls.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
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
    notes.push("drilling, boring and chamfers are not generated yet".into());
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

fn file_of(name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir().join(format!("{safe}.json"))
}

/// Every saved machine, by name.
pub fn load_all() -> Vec<Machine> {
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
        "flat end mill" | "bull nose end mill" => ToolKind::Flat,
        "ball end mill" => ToolKind::Ball,
        _ => return None,
    };
    let k = if t.get("unit").and_then(Value::as_str) == Some("inches") { 25.4 } else { 1.0 };
    let g = t.get("geometry")?;
    let diameter = num(g.get("DC"))? * k;
    // Each preset is a row; its material is the preset's own category, "all" being any.
    let cutting = t
        .pointer("/start-values/presets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let query = p.pointer("/material/query").and_then(Value::as_str).unwrap_or("").trim();
            let material = match p.pointer("/material/category").and_then(Value::as_str) {
                _ if !query.is_empty() => query.to_string(),
                None | Some("all") | Some("") => ANY.to_string(),
                Some(c) => c.to_string(),
            };
            // "Aluminum - Roughing": the purpose after the dash; slotting serves any operation.
            let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
            let op = if name.ends_with("roughing") { Some(OpKind::Rough) } else if name.ends_with("finishing") { Some(OpKind::Finish) } else { None };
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
        center_cutting: None,
        cutting,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    /// A block with a narrow slot: face, rough with the 6 mm, rest with the 2 mm in the slot,
    /// waterline the walls, flat-finish the floors.
    #[test]
    fn auto_plans_by_shape() {
        let mut m = Machine::new("router");
        let row = |op| Cutting { material: "oak".into(), op, feed: 1000.0, plunge: Some(300.0), rpm: 18000.0, step_down: Some(1.0), stepover: Some(1.0), ..Default::default() };
        let tool = |name: &str, d| Tool { name: name.into(), diameter: d, center_cutting: Some(true), cutting: vec![row(Some(OpKind::Rough)), row(Some(OpKind::Finish))], ..Default::default() };
        m.tools = vec![tool("2mm", 2.0), tool("6mm", 6.0)];
        let setup = Setup { stock: [30.0, 20.0, 8.0], floor: -6.0, safe_z: 5.0, res: 0.4 };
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
        let op = |kind, t: &str| Op { kind, tool: t.into(), step_down: None, stepover: None, feed: None, plunge: None, rpm: None, leave: 0.0, shallow_only: false };
        let ops = [op(OpKind::Rough, "6mm"), op(OpKind::Rough, "3mm"), op(OpKind::Finish, "6mm")];
        let p = resolve(&m, "Oak", &ops).unwrap();
        let got: Vec<_> = p.iter().map(|p| (p.tool_name.as_str(), p.tool_no, p.op, p.feed)).collect();
        assert_eq!(got, [("6mm", 1, OpKind::Rough, 1500.0), ("6mm", 1, OpKind::Finish, 1000.0), ("3mm", 2, OpKind::Rough, 1500.0)]);
        let e = resolve(&m, "aluminium", &ops).unwrap_err();
        assert!(e.contains("no step-down"), "{e}");
        m.max_rpm = 12000.0;
        assert!(resolve(&m, "oak", &ops).is_err(), "above the spindle's top speed");
    }
}
