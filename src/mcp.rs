//! `slicercam mcp`: an MCP server on stdio, so an agent can manage machines, their tools and
//! cutting data, and slice files. It edits the same machine files the app reads, and the app
//! picks changes up live.

use crate::cam::{self, Op};
use crate::tools::{self, Cutting, Machine, Tool};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

pub fn serve() {
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(reply) = handle(&msg) {
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
}

/// The reply to one JSON-RPC message; none for a notification.
pub fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match msg.get("method").and_then(Value::as_str).unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "slicercam", "version": env!("CARGO_PKG_VERSION")},
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": catalog()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (text, is_error) = match call(name, &args) {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": is_error})
        }
        m => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("unknown method {m}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn catalog() -> Value {
    let machine = json!({"type": "string", "description": "Machine name (list_machines), or \"Main library\" for the tools every machine shares."});
    let row = json!({"type": "object", "required": ["material", "feed", "rpm"], "properties": {
        "material": {"type": "string", "description": "Material name, or * for any material."},
        "op": {"type": "string", "enum": ["face", "rough", "waterline", "finish", "drill", "bore", "chamfer", "contour"], "description": "Leave out for any operation. Without their own row, facing, boring and cutouts use roughing rows; waterline and finishing use finishing rows, then roughing rows."},
        "feed": {"type": "number", "exclusiveMinimum": 0, "description": "mm/min"},
        "plunge": {"type": "number", "exclusiveMinimum": 0, "description": "mm/min"},
        "rpm": {"type": "number", "exclusiveMinimum": 0},
        "step_down": {"type": "number", "exclusiveMinimum": 0, "description": "mm"},
        "stepover": {"type": "number", "exclusiveMinimum": 0, "description": "mm. Roughing takes at most half the tool of this, and 40% of the tool when it is not given."},
        "ramp_angle": {"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 90, "description": "Degrees from horizontal to ramp into material at. Required for tools that are not centre cutting."},
    }});
    json!([
        {"name": "list_machines", "description": "Saved machines with their settings and tool libraries.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "add_machine", "description": "Create a machine, or update one by name. Its tools are kept.", "inputSchema": {"type": "object", "required": ["name"], "properties": {
            "name": {"type": "string"},
            "firmware": {"type": "string", "enum": ["grbl", "fluidnc"]},
            "max_rpm": {"type": "number"},
            "rapid_rate": {"type": "number", "description": "mm/min, for estimates"},
            "travel": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "X, Y, Z mm"},
        }}},
        {"name": "add_tool", "description": "Add a cutter to a machine's tool library, or replace one with the same name. Give only what the maker states; cutting data can come later with set_cutting.", "inputSchema": {"type": "object", "required": ["machine", "name", "kind", "diameter"], "properties": {
            "machine": machine,
            "name": {"type": "string"},
            "kind": {"type": "string", "enum": ["flat", "ball", "drill", "chamfer"], "description": "chamfer: any V tool (chamfer mill, countersink, spot drill); give its angle."},
            "angle": {"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 180, "description": "Drills and V tools: included point angle, degrees."},
            "tip_d": {"type": "number", "minimum": 0, "description": "V tools: the flat across the tip, mm."},
            "diameter": {"type": "number", "exclusiveMinimum": 0, "description": "mm"},
            "flutes": {"type": "integer", "minimum": 1},
            "flute_len": {"type": "number", "exclusiveMinimum": 0, "description": "Cutting length, mm"},
            "center_cutting": {"type": "boolean", "description": "Cuts at its centre, so it may plunge (roughing spirals in all the same, at 3 degrees unless its cutting data gives a ramp_angle). Unknown counts as no: it ramps, which needs a ramp_angle in its cutting data."},
            "cutting": {"type": "array", "items": row},
        }}},
        {"name": "set_cutting", "description": "Add or replace a tool's cutting data row for one material and operation on one machine.", "inputSchema": {"type": "object", "required": ["machine", "tool", "row"], "properties": {
            "machine": machine, "tool": {"type": "string"}, "row": row,
        }}},
        {"name": "remove_tool", "description": "Remove a cutter from a machine's tool library.", "inputSchema": {"type": "object", "required": ["machine", "name"], "properties": {"machine": machine, "name": {"type": "string"}}}},
        {"name": "import_tool_library", "description": "Import flat and ball end mills, with their cutting data, from a Fusion 360 library (.json) or a CamCraft library (.camtools/.json) into a machine. Same-named tools are replaced.", "inputSchema": {"type": "object", "required": ["machine", "path"], "properties": {"machine": machine, "path": {"type": "string", "description": "Absolute path."}}}},
        {"name": "slice", "description": "Turn a model (STL, STEP, IGES, OBJ, 3MF, glTF) into G-code for one machine and material. Operations run grouped by tool, each tool doing all its work before the next change. A number neither an operation nor the tool's cutting data gives is refused, never guessed. Work zero: X/Y at the stock's front-left corner, Z at the stock top.", "inputSchema": {"type": "object", "required": ["machine", "material", "model", "out"], "properties": {
            "machine": machine,
            "material": {"type": "string"},
            "model": {"type": "string", "description": "Absolute path."},
            "out": {"type": "string", "description": "Absolute path for the G-code."},
            "tool_changes": {"type": "string", "enum": ["m6", "split"], "description": "m6 (default): one file with Tn M6 (gSender). split: one file per tool, named out_T1.nc and so on."},
            "pace": {"type": "object", "description": "A job's Careful or Quick pace: feeds (and plunges) and step-downs as percentages of what the tools' data and the operations settle; step-downs never deeper than the flutes. Leave out for the data as it is.", "properties": {"feed": {"type": "number"}, "step_down": {"type": "number"}}},
            "ops": {"type": "array", "description": "Leave out to plan them from the part: face, bulk rough with the biggest flat, rest rough with smaller flats, waterline the walls, then a ball or flat finish, from the machine's tools with complete data for the material.", "items": {"type": "object", "required": ["kind", "tool"], "properties": {
                "kind": {"type": "string", "enum": ["face", "rough", "waterline", "finish", "drill", "bore", "chamfer", "contour"], "description": "drill: holes of the drill's size; bore: helical, holes bigger than the end mill; chamfer: countersinks of the V tool's angle; contour: cut out round the outline over the tabs."},
                "shallow_only": {"type": "boolean", "description": "Finish: skip walls steeper than 45° (left to a waterline)."},
                "rings": {"type": "boolean", "description": "Rough: rings at whole stepovers from the walls, cut from the outside in so each takes one stepover (default true); false for rows across the stock."},
                "rows": {"type": "string", "enum": ["auto", "x", "y", "cross"], "description": "Finish: which way the rows run. auto (default): along the part's longer side; cross: along X, then along Y."},
                "one_way": {"type": "boolean", "description": "Finish: cut every row the same way instead of back and forth."},
                "scallop": {"type": "number", "description": "Finish with a ball: ridge height left between rows, mm; sets the stepover."},
                "tool": {"type": "string"},
                "step_down": {"type": "number"}, "stepover": {"type": "number"}, "feed": {"type": "number"}, "plunge": {"type": "number"}, "rpm": {"type": "number"},
                "leave": {"type": "number", "description": "Roughing: mm left for a finish."},
            }}},
            "stock": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Stock X, Y, Z mm. Default: the stock body when the file models a whole setup (a box with the part inside), else the part plus 5 mm each side in X/Y, its height in Z."},
            "part_at": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Part's lowest X/Y corner from the stock's front-left, and its top below the stock top. Default: as the file places it in its stock body, else centred, flush with the top."},
            "jaws": {"type": "array", "items": {"type": "string", "enum": ["front", "back", "left", "right"]}, "description": "Vise jaws on these stock sides: the tool stays out of them."},
            "grip": {"type": "number", "description": "How far the jaws grip up from the stock bottom, mm. Required with jaws."},
            "safe_z": {"type": "number", "description": "Rapid clearance, mm. Default 5."},
            "res": {"type": "number", "description": "Heightmap cell, mm. Default 0.2."},
            "tabs": {"description": "Hold the part where the cut sets it free. true: tabs sized to the part. Or {style: tabs|skin, per_side, width, height}: skin leaves a thin layer (height, default 0.3 mm) over the stock bottom instead.", "oneOf": [{"type": "boolean"}, {"type": "object", "properties": {"style": {"type": "string", "enum": ["tabs", "skin"]}, "per_side": {"type": "integer", "minimum": 1}, "width": {"type": "number"}, "height": {"type": "number"}}}]},
            "force_through": {"type": "boolean", "description": "Cut through the stock (and add tabs) even when no jaws or vise hold it up off the spoilboard; otherwise 0.3 mm is left over the stock bottom and a 2D contour stops at the part's bottom."},
            "two_sided": {"type": "boolean", "description": "Cut to the part's middle, turn it over front to back (M0 pause, or a separate set of files), cut the rest."},
            "side_setups": {"type": "boolean", "description": "Scan the part for holes and openings running sideways right through it, and cut them first, each side as a setup of its own (stock stood on end, M0 pause between setups), with drills or end mills chosen from the machine's tools; then the top (and bottom)."},
        }}},
    ])
}

fn load(name: &str) -> Result<Machine, String> {
    if name == tools::LIBRARY {
        return Ok(tools::library());
    }
    tools::load_all().into_iter().find(|m| m.name == name).ok_or(format!("no machine named {name}: list_machines"))
}

fn save(m: &Machine) -> Result<(), String> {
    tools::save(m).map_err(|e| format!("could not save {}: {e}", m.name))
}

fn call(name: &str, a: &Value) -> Result<String, String> {
    let s = |k: &str| a.get(k).and_then(Value::as_str).ok_or(format!("missing {k}"));
    let f = |k: &str| a.get(k).and_then(Value::as_f64);
    match name {
        "list_machines" => serde_json::to_string_pretty(&json!({"machines": tools::load_all(), "main_library": tools::library().tools})).map_err(|e| e.to_string()),
        "add_machine" => {
            let mut m = load(s("name")?).unwrap_or_else(|_| Machine::new(s("name").unwrap_or_default()));
            if let Some(fw) = a.get("firmware") {
                m.firmware = parse(json!(if fw == "fluidnc" { "FluidNc" } else { "Grbl" }), "firmware")?;
            }
            if let Some(v) = f("max_rpm") {
                m.max_rpm = v;
            }
            if let Some(v) = f("rapid_rate") {
                m.rapid_rate = v;
            }
            if let Some(t) = a.get("travel") {
                m.travel = parse(t.clone(), "travel")?;
            }
            save(&m)?;
            Ok(format!("saved {}", m.name))
        }
        "add_tool" => {
            let mut m = load(s("machine")?)?;
            let tool = Tool {
                name: s("name")?.into(),
                kind: parse(json!(s("kind")?), "kind")?,
                diameter: f("diameter").filter(|d| *d > 0.0).ok_or("diameter must be positive")?,
                flutes: a.get("flutes").and_then(Value::as_u64).map(|n| n as u32),
                flute_len: f("flute_len"),
                center_cutting: a.get("center_cutting").and_then(Value::as_bool),
                angle: f("angle"),
                tip_d: f("tip_d"),
                cutting: a.get("cutting").map(|c| parse(c.clone(), "cutting")).transpose()?.unwrap_or_default(),
            };
            for c in &tool.cutting {
                check(c)?;
            }
            m.merge(vec![tool]);
            save(&m)?;
            Ok(format!("saved; {} holds {} tools", m.name, m.tools.len()))
        }
        "set_cutting" => {
            let mut m = load(s("machine")?)?;
            let row: Cutting = parse(a.get("row").cloned().unwrap_or_default(), "row")?;
            check(&row)?;
            let tool = m.tools.iter_mut().find(|t| t.name == s("tool").unwrap_or_default()).ok_or("no tool by that name")?;
            tool.cutting.retain(|c| !(c.material.eq_ignore_ascii_case(&row.material) && c.op == row.op));
            tool.cutting.push(row);
            save(&m)?;
            Ok("saved".into())
        }
        "remove_tool" => {
            let mut m = load(s("machine")?)?;
            let n = m.tools.len();
            m.tools.retain(|t| t.name != s("name").unwrap_or_default());
            if m.tools.len() == n {
                return Err("no tool by that name".into());
            }
            save(&m)?;
            Ok("removed".into())
        }
        "import_tool_library" => {
            let mut m = load(s("machine")?)?;
            let bytes = std::fs::read(s("path")?).map_err(|e| e.to_string())?;
            let (found, skipped) = tools::import(&bytes)?;
            let changed = m.merge(found);
            save(&m)?;
            Ok(format!("{changed} tools added or updated, {skipped} skipped (kinds SlicerCam does not cut with yet)"))
        }
        "slice" => slice(a),
        _ => Err(format!("unknown tool {name}")),
    }
}

fn parse<T: serde::de::DeserializeOwned>(v: Value, what: &str) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("bad {what}: {e}"))
}

fn check(c: &Cutting) -> Result<(), String> {
    let bad = |v: Option<f64>| v.is_some_and(|v| v <= 0.0);
    if c.feed <= 0.0 || c.rpm <= 0.0 || bad(c.plunge) || bad(c.step_down) || bad(c.stepover) {
        return Err("feeds, speed and steps must be positive".into());
    }
    Ok(())
}

fn slice(a: &Value) -> Result<String, String> {
    let s = |k: &str| a.get(k).and_then(Value::as_str).ok_or(format!("missing {k}"));
    let triple = |k: &str| a.get(k).map(|v| serde_json::from_value::<[f64; 3]>(v.clone()).map_err(|e| format!("bad {k}: {e}"))).transpose();
    let m = tools::with_library(&load(s("machine")?)?, &tools::library());
    let model = crate::Model::open(std::path::Path::new(s("model")?))?;
    let size = model.size();
    let from_file = model.stock_from_file();
    let stock_size = triple("stock")?.or(from_file.map(|f| f.0)).unwrap_or([size[0] + 10.0, size[1] + 10.0, size[2]]);
    let part_at = triple("part_at")?.or(from_file.map(|f| f.1)).unwrap_or([(stock_size[0] - size[0]) / 2.0, (stock_size[1] - size[1]) / 2.0, 0.0]);
    let jaws: Vec<crate::Side> = a
        .get("jaws")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|j| match j.as_str() {
            Some("front") => Ok(crate::Side::Front),
            Some("back") => Ok(crate::Side::Back),
            Some("left") => Ok(crate::Side::Left),
            Some("right") => Ok(crate::Side::Right),
            _ => Err(format!("bad jaw side {j}")),
        })
        .collect::<Result<_, _>>()?;
    let grip = match (jaws.is_empty(), a.get("grip").and_then(Value::as_f64)) {
        (true, g) => g.unwrap_or(0.0),
        (false, Some(g)) => g,
        (false, None) => return Err("give grip (mm the jaws hold up from the stock bottom) with jaws".into()),
    };
    let f = |k: &str, d: f64| a.get(k).and_then(Value::as_f64).unwrap_or(d);
    let stock = crate::Stock { size: stock_size, part_at, jaws, grip, jaw_thickness: 15.0, jaw_overhang: 20.0, safe_z: f("safe_z", 5.0), res: f("res", 0.2), centred: false, keep_outside: false, vise_gap: 3.0, force_through: a.get("force_through").and_then(Value::as_bool).unwrap_or(false) };
    let (part, setup) = model.job(&stock);
    let mut avoid = stock.jaw_tris();
    if let Some(s) = &model.setup {
        avoid.extend(s.holder.work(stock.size));
    }
    let material = s("material")?;
    let (ops, notes): (Vec<Op>, Vec<String>) = match a.get("ops") {
        Some(o) => (parse(o.clone(), "ops")?, Vec::new()),
        None => tools::auto_ops(&m, material, &part, &avoid, &setup)?,
    };
    let pace = a.get("pace").map(|p| [p.get("feed").and_then(Value::as_f64).unwrap_or(100.0), p.get("step_down").and_then(Value::as_f64).unwrap_or(100.0)]);
    if pace.is_some_and(|p| p.iter().any(|v| *v <= 0.0)) {
        return Err("pace percentages must be above 0".into());
    }
    let passes = tools::paced(tools::resolve(&m, material, &ops)?, pace);
    let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
    // tabs: true for sizes from the part, or {style, per_side, width, height}
    let tabs = match a.get("tabs") {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(cam::TabOpts::default()),
        Some(o) => Some(parse(o.clone(), "tabs")?),
    };
    let mut notes = notes;
    let mut sides = Vec::new();
    if flag("side_setups") {
        let (stages, found) = crate::setups::propose(&part, stock.size, &m, material, stock.res);
        notes.extend(found);
        for st in &stages {
            notes.push(format!("{}: {}", st.face.title(), st.why));
            if st.ops.is_empty() {
                continue;
            }
            let dims = crate::setups::Frame::of(st.face, stock.size).dims;
            let mut avoid = crate::Stock { size: dims, ..stock.clone() }.jaw_tris();
            if let Some(s) = &model.setup {
                avoid.extend(s.holder.work(dims));
            }
            sides.push(crate::setups::prepare(st, &part, &setup, avoid, tools::paced(tools::resolve(&m, material, &st.ops)?, pace)));
        }
    }
    let sliced = crate::slice_job(&part, &avoid, &setup, passes, &model.name, tabs, flag("two_sided"), sides)?;
    let out = s("out")?;
    let written = if a.get("tool_changes").and_then(Value::as_str) == Some("split") {
        let stem = out.trim_end_matches(".nc");
        let mut files = Vec::new();
        for (i, (_, g)) in sliced.split.iter().enumerate() {
            let p = format!("{stem}_T{}.nc", i + 1);
            std::fs::write(&p, g).map_err(|e| e.to_string())?;
            files.push(p);
        }
        files.join(", ")
    } else {
        std::fs::write(out, &sliced.m6).map_err(|e| e.to_string())?;
        out.to_string()
    };
    let (cut, _, min) = cam::stats(&sliced.moves, &sliced.passes, m.rapid_rate);
    let order: Vec<String> = sliced.passes.iter().map(|p| format!("T{} {} {:?} ({:.0} mm/min, {:.0} rpm)", p.tool_no, p.tool_name, p.op, p.feed, p.rpm)).collect();
    let roles = model.setup.as_ref().map_or(String::new(), |f| format!("\nfrom the file: {}", f.roles));
    Ok(format!(
        "wrote {written}{roles}\nstock {:.1} x {:.1} x {:.1} mm; cutting {:.1} m, about {:.0} min\norder: {}",
        stock_size[0],
        stock_size[1],
        stock_size[2],
        cut / 1000.0,
        min.ceil(),
        order.join(" → ")
    ) + notes.iter().chain(&sliced.warnings).map(|n| format!("\n- {n}")).collect::<String>().as_str()
        + sliced.ups.iter().enumerate().skip(1).map(|(k, u)| format!("\nSetup {}, {}: {} Re-zero X/Y and Z at the M0 pause (or between its files).", k + 1, u.face.title().to_lowercase(), u.face.how())).collect::<String>().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_mcp() {
        let r = handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})).unwrap();
        assert_eq!(r["result"]["serverInfo"]["name"], "slicercam");
        assert!(handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let r = handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 7);
        let r = handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "add_tool", "arguments": {"machine": "no such machine", "name": "x", "kind": "flat", "diameter": 1}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }
}
