//! The material library (families, grades, preset stock sizes) and the tool library window.
//! A grade's name is the material the tools' cutting data is looked up by.

use crate::cam::{OpKind, ToolKind};
use crate::theme::{self, Icon};
use crate::tools::{self, Cutting, Tool};
use crate::{App, op_label, opt, optional_cell};
use egui::{Color32, Rect, Stroke, StrokeKind, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grade {
    pub name: String,
    /// For the stock in the 3D view.
    pub color: [u8; 3],
    /// Stock sizes kept on hand, X × Y × Z mm.
    #[serde(default)]
    pub presets: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Family {
    pub name: String,
    pub grades: Vec<Grade>,
}

fn file() -> std::path::PathBuf {
    tools::dir().with_file_name("materials.json")
}

/// A starting list of common shop materials; no stock sizes, since those are the user's own.
fn defaults() -> Vec<Family> {
    let g = |name: &str, color: [u8; 3]| Grade { name: name.into(), color, presets: Vec::new() };
    vec![
        Family { name: "Wood".into(), grades: vec![g("Hardwood", [176, 122, 74]), g("Softwood", [214, 178, 120]), g("Plywood", [205, 165, 110]), g("MDF", [170, 140, 105])] },
        Family { name: "Plastic".into(), grades: vec![g("Acrylic", [200, 225, 235]), g("Acetal (POM)", [235, 235, 230]), g("HDPE", [240, 240, 240]), g("Polycarbonate", [215, 230, 240])] },
        Family { name: "Aluminium".into(), grades: vec![g("6061 Aluminium", [190, 195, 202]), g("7075 Aluminium", [175, 180, 188])] },
        Family { name: "Copper alloys".into(), grades: vec![g("Brass", [205, 170, 80]), g("Copper", [196, 120, 80])] },
        Family { name: "Composites".into(), grades: vec![g("FR-4 (PCB)", [80, 140, 80]), g("Carbon fibre", [60, 60, 64]), g("Tooling board", [140, 170, 190])] },
        Family { name: "Foam".into(), grades: vec![g("Foam", [230, 220, 160])] },
    ]
}

pub fn load() -> Vec<Family> {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(defaults)
}

pub fn save(m: &[Family]) -> std::io::Result<()> {
    std::fs::create_dir_all(tools::dir())?;
    std::fs::write(file(), serde_json::to_vec_pretty(m)?)
}

/// The family and grade named `material`, case ignored.
pub fn find<'a>(lib: &'a [Family], material: &str) -> Option<(&'a Family, &'a Grade)> {
    lib.iter().find_map(|f| f.grades.iter().find(|g| g.name.eq_ignore_ascii_case(material.trim())).map(|g| (f, g)))
}

pub fn colour(lib: &[Family], material: &str) -> [u8; 3] {
    find(lib, material).map_or([200, 170, 120], |(_, g)| g.color)
}

/// Editing state of the library windows.
#[derive(Default)]
pub struct LibState {
    pub materials_open: bool,
    pub family: usize,
    pub new_family: String,
    pub new_grade: String,
    /// The tool library: open, which list, which kind, which tool; picking for an operation.
    pub tools_open: bool,
    pub main_lib: bool,
    pub kind: Option<ToolKind>,
    pub tool: Option<usize>,
    pub pick_for: Option<usize>,
    pub search: String,
    /// Old G-code being read for its speeds and feeds, and what it gave.
    pub reading: Option<Reading>,
    pub found: Vec<Found>,
    pub found_material: String,
}

/// G-code files being read on their own thread.
pub struct Reading {
    pub files: usize,
    /// Bytes read so far, of `total`.
    pub done: Arc<AtomicUsize>,
    pub total: usize,
    pub stop: Arc<AtomicBool>,
    pub hidden: bool,
    pub result: mpsc::Receiver<Vec<(String, tools::Seen)>>,
}

/// One tool read back from old G-code, and where its numbers go.
pub struct Found {
    pub file: String,
    pub seen: tools::Seen,
    /// The library tool to add the row to; none: a new tool.
    pub to: Option<String>,
    pub kind: ToolKind,
    pub op: Option<OpKind>,
    pub on: bool,
}

pub fn kind_name(k: ToolKind) -> &'static str {
    match k {
        ToolKind::Flat => "Flat end mills",
        ToolKind::Ball => "Ball end mills",
        ToolKind::Drill => "Drills",
        ToolKind::Chamfer => "V bits / chamfer",
    }
}

const KINDS: [ToolKind; 4] = [ToolKind::Flat, ToolKind::Ball, ToolKind::Drill, ToolKind::Chamfer];

/// A side view of a cutter with its diameter and flute length marked.
fn tool_picture(ui: &mut egui::Ui, t: &Tool) {
    let (rect, _) = ui.allocate_exact_size(vec2(150.0, 210.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6.0, theme::or_light(Color32::from_rgb(246, 247, 249), |p| p.field));
    let s = Stroke::new(1.5, theme::ink());
    let thin = Stroke::new(1.0, theme::muted());
    let cx = rect.center().x;
    let (w, shank_top, flute_top, tip) = (36.0, rect.top() + 18.0, rect.top() + 100.0, rect.top() + 170.0);
    p.rect_stroke(Rect::from_min_max(pos2(cx - w / 2.0, shank_top), pos2(cx + w / 2.0, flute_top)), 2.0, s, StrokeKind::Middle);
    let body = match t.kind {
        ToolKind::Flat => vec![pos2(cx - w / 2.0, flute_top), pos2(cx - w / 2.0, tip), pos2(cx + w / 2.0, tip), pos2(cx + w / 2.0, flute_top)],
        ToolKind::Ball => {
            let mut v = vec![pos2(cx - w / 2.0, flute_top), pos2(cx - w / 2.0, tip - w / 2.0)];
            v.extend((0..=12).map(|i| std::f32::consts::PI * i as f32 / 12.0).map(|a| pos2(cx - w / 2.0 * a.cos(), tip - w / 2.0 + w / 2.0 * a.sin())));
            v.push(pos2(cx + w / 2.0, flute_top));
            v
        }
        ToolKind::Drill | ToolKind::Chamfer => {
            let half = t.angle.unwrap_or(if t.kind == ToolKind::Drill { 118.0 } else { 90.0 }).to_radians() as f32 / 2.0;
            let tip_w = t.tip_d.filter(|_| t.kind == ToolKind::Chamfer).map_or(0.0, |d| (d / t.diameter.max(0.01)) as f32 * w).min(w);
            let cone = (w - tip_w) / 2.0 / half.tan().max(0.05);
            let start = (tip - cone).max(flute_top);
            vec![pos2(cx - w / 2.0, flute_top), pos2(cx - w / 2.0, start), pos2(cx - tip_w / 2.0, tip), pos2(cx + tip_w / 2.0, tip), pos2(cx + w / 2.0, start), pos2(cx + w / 2.0, flute_top)]
        }
    };
    p.add(egui::Shape::line(body, s));
    for k in 0..4 {
        let y = flute_top + 12.0 + k as f32 * 13.0;
        if y < tip - 10.0 {
            p.line_segment([pos2(cx - w / 2.0, y), pos2(cx + w / 2.0, y + 9.0)], thin);
        }
    }
    // diameter, under the tip
    let y = tip + 14.0;
    p.line_segment([pos2(cx - w / 2.0, y), pos2(cx + w / 2.0, y)], thin);
    p.text(pos2(cx, y + 9.0), egui::Align2::CENTER_CENTER, format!("{} mm", (t.diameter * 1000.0).round() / 1000.0), egui::FontId::proportional(11.0), theme::ink());
    // flute length, at the side
    let x = cx + w / 2.0 + 12.0;
    p.line_segment([pos2(x, flute_top), pos2(x, tip)], thin);
    let fl = t.flute_len.map_or("flute ?".into(), |l| format!("{l:.1}"));
    p.text(pos2(x + 4.0, (flute_top + tip) / 2.0), egui::Align2::LEFT_CENTER, fl, egui::FontId::proportional(11.0), theme::ink());
}

impl App {
    /// The material library window: families on the left, a family's grades and their preset
    /// stock sizes on the right.
    pub(crate) fn materials_window(&mut self, ctx: &egui::Context) {
        let mut open = self.lib.materials_open;
        let mut changed = false;
        egui::Window::new("Material library").open(&mut open).default_size([720.0, 440.0]).collapsible(false).show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(180.0);
                    ui.strong("Families");
                    for (i, f) in self.materials.iter().enumerate() {
                        if ui.selectable_label(self.lib.family == i, &f.name).clicked() {
                            self.lib.family = i;
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.lib.new_family).hint_text("New family").desired_width(110.0));
                        let n = self.lib.new_family.trim().to_string();
                        if ui.add_enabled(!n.is_empty(), egui::Button::new("Add")).clicked() {
                            self.materials.push(Family { name: n, grades: Vec::new() });
                            self.lib.family = self.materials.len() - 1;
                            self.lib.new_family.clear();
                            changed = true;
                        }
                    });
                    if ui.button("Restore the starting list").on_hover_text("Adds back any starting family that is missing; yours stay").clicked() {
                        for f in defaults() {
                            if !self.materials.iter().any(|m| m.name == f.name) {
                                self.materials.push(f);
                            }
                        }
                        changed = true;
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    let Some(f) = self.materials.get_mut(self.lib.family) else {
                        ui.label("Add a family.");
                        return;
                    };
                    ui.horizontal(|ui| {
                        ui.label("Family");
                        changed |= ui.text_edit_singleline(&mut f.name).changed();
                    });
                    let mut drop = None;
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for (gi, g) in f.grades.iter_mut().enumerate() {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let mut c = Color32::from_rgb(g.color[0], g.color[1], g.color[2]);
                                    if ui.color_edit_button_srgba(&mut c).changed() {
                                        g.color = [c.r(), c.g(), c.b()];
                                        changed = true;
                                    }
                                    changed |= ui.add(egui::TextEdit::singleline(&mut g.name).desired_width(200.0)).changed();
                                    if theme::icon_button(ui, Icon::Trash, "Delete this grade").clicked() {
                                        drop = Some(gi);
                                    }
                                });
                                ui.label("Stock sizes on hand (X × Y × Z mm):");
                                let mut gone = None;
                                for (pi, s) in g.presets.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        for v in s.iter_mut() {
                                            changed |= ui.add(egui::DragValue::new(v).range(0.1..=3000.0).speed(0.5).suffix(" mm")).changed();
                                        }
                                        if theme::icon_button(ui, Icon::Trash, "Remove this size").clicked() {
                                            gone = Some(pi);
                                        }
                                    });
                                }
                                if let Some(pi) = gone {
                                    g.presets.remove(pi);
                                    changed = true;
                                }
                                if ui.small_button("+ Stock size").clicked() {
                                    g.presets.push([100.0, 100.0, 10.0]);
                                    changed = true;
                                }
                            });
                        }
                    });
                    if let Some(gi) = drop {
                        f.grades.remove(gi);
                        changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.lib.new_grade).hint_text("New grade, e.g. 5083 Aluminium").desired_width(220.0));
                        let n = self.lib.new_grade.trim().to_string();
                        if ui.add_enabled(!n.is_empty(), egui::Button::new("Add grade")).clicked() {
                            f.grades.push(Grade { name: n, color: [190, 190, 190], presets: Vec::new() });
                            self.lib.new_grade.clear();
                            changed = true;
                        }
                    });
                    if theme::icon_button(ui, Icon::Trash, "Delete this family").clicked() {
                        self.materials.remove(self.lib.family);
                        self.lib.family = 0;
                        changed = true;
                    }
                    ui.small("A grade's name is the material your tools' cutting data is looked up by.");
                });
            });
        });
        self.lib.materials_open = open;
        if changed && let Err(e) = save(&self.materials) {
            self.error = Some(format!("Could not save the material library: {e}"));
        }
    }

    /// The tool library window: lists and kinds on the left, the tools of a kind in the middle,
    /// the chosen tool's picture, sizes and cutting data on the right.
    pub(crate) fn tools_window(&mut self, ctx: &egui::Context) {
        let mut open = self.lib.tools_open;
        let mut picked = None;
        egui::Window::new(if self.lib.pick_for.is_some() { "Choose a tool" } else { "Tool library" }).open(&mut open).default_size([1100.0, 600.0]).collapsible(false).show(ctx, |ui| {
            let machine_name = self.machine().name.clone();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.lib.main_lib, false, format!("{machine_name}'s tools"));
                ui.selectable_value(&mut self.lib.main_lib, true, "Main library (every machine)");
                ui.separator();
                ui.add(egui::TextEdit::singleline(&mut self.lib.search).hint_text("Search").desired_width(160.0));
                ui.separator();
                if ui.button("Import Fusion 360 / CamCraft…").clicked()
                    && let Some(path) = rfd::FileDialog::new().add_filter("Tool library", &["json", "camtools"]).pick_file()
                {
                    self.note = Some(match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| tools::import(&b)) {
                        Ok((found, skipped)) => {
                            let target = if self.lib.main_lib { &mut self.library } else { &mut self.machines[self.current] };
                            format!("{} tools added or updated in {}, {skipped} skipped (kinds SlicerCam does not cut with yet)", target.merge(found), target.name)
                        }
                        Err(e) => e,
                    });
                }
                if ui.add_enabled(self.lib.reading.is_none(), egui::Button::new("Read old G-code…")).on_hover_text("Take the speeds and feeds your old programs ran at, tool by tool").clicked()
                    && let Some(paths) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "ngc", "tap", "cnc", "gc", "txt"]).pick_files()
                {
                    self.read_gcode(paths);
                }
            });
            ui.small("A machine uses its own tools and the main library's; its own win when names match.");
            ui.separator();
            let default_material = if self.material.trim().is_empty() { tools::ANY.to_string() } else { self.material.trim().to_string() };
            let list = if self.lib.main_lib { &mut self.library } else { &mut self.machines[self.current] };
            ui.horizontal_top(|ui| {
                // kinds
                ui.vertical(|ui| {
                    ui.set_width(170.0);
                    if ui.selectable_label(self.lib.kind.is_none(), format!("All tools ({})", list.tools.len())).clicked() {
                        self.lib.kind = None;
                    }
                    for k in KINDS {
                        let n = list.tools.iter().filter(|t| t.kind == k).count();
                        if ui.selectable_label(self.lib.kind == Some(k), format!("{} ({n})", kind_name(k))).clicked() {
                            self.lib.kind = Some(k);
                        }
                    }
                    ui.add_space(8.0);
                    if ui.button("+ New tool").clicked() {
                        let kind = self.lib.kind.unwrap_or_default();
                        list.tools.push(Tool { name: format!("New tool {}", list.tools.len() + 1), kind, diameter: 3.175, ..Default::default() });
                        self.lib.tool = Some(list.tools.len() - 1);
                    }
                    if let Some(i) = self.lib.tool.filter(|&i| i < list.tools.len()) {
                        if ui.button("Duplicate").clicked() {
                            let mut t = list.tools[i].clone();
                            t.name = format!("{} copy", t.name);
                            list.tools.push(t);
                            self.lib.tool = Some(list.tools.len() - 1);
                        } else if ui.button("Delete").clicked() {
                            list.tools.remove(i);
                            self.lib.tool = None;
                        }
                    }
                });
                ui.separator();
                // tools of the kind
                ui.vertical(|ui| {
                    ui.set_width(380.0);
                    let q = self.lib.search.to_lowercase();
                    egui::ScrollArea::vertical().id_salt("tool list").max_height(480.0).show(ui, |ui| {
                        egui::Grid::new("tool grid").striped(true).num_columns(4).show(ui, |ui| {
                            for h in ["Name", "Type", "Size, mm", "Data rows"] {
                                ui.strong(h);
                            }
                            ui.end_row();
                            for (i, t) in list.tools.iter().enumerate() {
                                if self.lib.kind.is_some_and(|k| k != t.kind) || !q.is_empty() && !t.name.to_lowercase().contains(&q) {
                                    continue;
                                }
                                let r = ui.selectable_label(self.lib.tool == Some(i), &t.name);
                                if r.clicked() {
                                    self.lib.tool = Some(i);
                                }
                                if r.double_clicked() && self.lib.pick_for.is_some() {
                                    picked = Some(t.name.clone());
                                }
                                ui.label(match t.kind {
                                    ToolKind::Flat => "Flat",
                                    ToolKind::Ball => "Ball",
                                    ToolKind::Drill => "Drill",
                                    ToolKind::Chamfer => "V",
                                });
                                ui.label(format!("{:.3}", t.diameter));
                                ui.label(t.cutting.len().to_string());
                                ui.end_row();
                            }
                        });
                    });
                });
                ui.separator();
                // the tool
                ui.vertical(|ui| {
                    // keep to the room left, so the cutting table scrolls instead of widening the window
                    let room = ui.available_width().max(320.0);
                    ui.set_max_width(room);
                    let Some(t) = self.lib.tool.and_then(|i| list.tools.get_mut(i)) else {
                        ui.label("Choose a tool.");
                        return;
                    };
                    ui.horizontal_top(|ui| {
                        tool_picture(ui, t);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label("Name");
                                ui.text_edit_singleline(&mut t.name);
                            });
                            ui.horizontal(|ui| {
                                for k in KINDS {
                                    ui.selectable_value(&mut t.kind, k, kind_name(k).trim_end_matches('s'));
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Diameter");
                                ui.add(egui::DragValue::new(&mut t.diameter).range(0.0..=100.0).speed(0.01).suffix(" mm"));
                            });
                            let mut fl = t.flutes.map(f64::from);
                            opt(ui, "Flutes", &mut fl, None, "");
                            t.flutes = fl.map(|f| f.round().max(1.0) as u32);
                            opt(ui, "Flute length", &mut t.flute_len, None, " mm");
                            if matches!(t.kind, ToolKind::Drill | ToolKind::Chamfer) {
                                opt(ui, "Point angle (included)", &mut t.angle, None, "°");
                            }
                            if t.kind == ToolKind::Chamfer {
                                opt(ui, "Tip flat", &mut t.tip_d, None, " mm");
                            }
                            let mut cc = t.center_cutting == Some(true);
                            if ui.checkbox(&mut cc, "Centre cutting (may plunge straight down)").on_hover_text("Unticked: it ramps into material, at the ramp angle in its cutting data").changed() {
                                t.center_cutting = Some(cc);
                            }
                        });
                    });
                    ui.label("Cutting data by material (* = any material):");
                    egui::ScrollArea::both().id_salt("rows").max_height(220.0).max_width(room).auto_shrink([false, true]).show(ui, |ui| {
                        egui::Grid::new("rows").striped(true).show(ui, |ui| {
                            for h in ["Material", "Operation", "Feed", "Plunge", "RPM", "Step-down", "Stepover", "Ramp °", ""] {
                                ui.strong(h);
                            }
                            ui.end_row();
                            let mut drop = None;
                            for (r, c) in t.cutting.iter_mut().enumerate() {
                                ui.add(egui::TextEdit::singleline(&mut c.material).desired_width(100.0));
                                egui::ComboBox::from_id_salt(("op", r)).selected_text(c.op.map_or("any".into(), |o| op_label(o).to_string())).show_ui(ui, |ui| {
                                    ui.selectable_value(&mut c.op, None, "any");
                                    for k in [OpKind::Face, OpKind::Rough, OpKind::Waterline, OpKind::Finish, OpKind::Drill, OpKind::Bore, OpKind::Chamfer, OpKind::Contour] {
                                        ui.selectable_value(&mut c.op, Some(k), op_label(k));
                                    }
                                });
                                ui.add(egui::DragValue::new(&mut c.feed).range(0.0..=50000.0));
                                optional_cell(ui, &mut c.plunge, 50000.0);
                                ui.add(egui::DragValue::new(&mut c.rpm).range(0.0..=100000.0));
                                optional_cell(ui, &mut c.step_down, 100.0);
                                optional_cell(ui, &mut c.stepover, 100.0);
                                optional_cell(ui, &mut c.ramp_angle, 89.0);
                                if ui.small_button("×").clicked() {
                                    drop = Some(r);
                                }
                                ui.end_row();
                            }
                            if let Some(r) = drop {
                                t.cutting.remove(r);
                            }
                        });
                    });
                    if ui.button("+ Cutting row").clicked() {
                        t.cutting.push(Cutting { material: default_material.clone(), ..Default::default() });
                    }
                    ui.small("Feed and plunge in mm/min, sizes in mm. New rows start empty: fill them in from your cutter maker's numbers.");
                    if self.lib.pick_for.is_some() {
                        ui.add_space(6.0);
                        if theme::primary(ui, true, "Use this tool").clicked() {
                            picked = Some(t.name.clone());
                        }
                    }
                });
            });
        });
        if let Some(name) = picked {
            if let Some(op) = self.lib.pick_for.and_then(|i| self.ops.get_mut(i)) {
                op.tool = name;
            }
            open = false;
        }
        if !open {
            self.lib.pick_for = None;
        }
        self.lib.tools_open = open;
    }
    /// Starts reading old G-code files on a thread.
    fn read_gcode(&mut self, paths: Vec<std::path::PathBuf>) {
        let total = paths.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len() as usize).sum::<usize>().max(1);
        let (done, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (tx, result) = mpsc::channel();
        let (d, st, files) = (done.clone(), stop.clone(), paths.len());
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let mut before = 0;
            for p in paths {
                let Ok(bytes) = std::fs::read(&p) else { continue };
                let text = String::from_utf8_lossy(&bytes);
                let name = p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
                let seen = tools::from_gcode(&text, |n| {
                    d.store(before + n, Ordering::Relaxed);
                    !st.load(Ordering::Relaxed)
                });
                before += bytes.len();
                all.extend(seen.into_iter().map(|s| (name.clone(), s)));
            }
            let _ = tx.send(all);
        });
        self.lib.reading = Some(Reading { files, done, total, stop, hidden: false, result });
    }

    /// The reading window, its small reminder when sent to the background, and the results to add.
    pub(crate) fn gcode_windows(&mut self, ctx: &egui::Context) {
        if let Some(r) = &mut self.lib.reading {
            let pct = (r.done.load(Ordering::Relaxed) as f32 / r.total as f32).min(1.0);
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            let mut stop = false;
            if r.hidden {
                egui::Area::new(egui::Id::unique("gcode_reading")).anchor(egui::Align2::RIGHT_BOTTOM, vec2(-16.0, -16.0)).order(egui::Order::Foreground).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("Reading old G-code {:.0}%", pct * 100.0));
                            if ui.small_button("Show").clicked() {
                                r.hidden = false;
                            }
                        });
                    });
                });
            } else {
                egui::Window::new("Reading old G-code").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
                    ui.set_width(380.0);
                    ui.label(if r.files == 1 { "Asking your old program what worked.".to_string() } else { format!("Asking {} old programs what worked.", r.files) });
                    ui.add_space(6.0);
                    ui.add(egui::ProgressBar::new(pct).show_percentage().animate(true));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Keep working").on_hover_text("Read in the background; the results open when it is done").clicked() {
                            r.hidden = true;
                        }
                        if ui.button("Stop").clicked() {
                            stop = true;
                        }
                    });
                });
            }
            if stop {
                r.stop.store(true, Ordering::Relaxed);
                self.lib.reading = None;
            } else if let Ok(all) = r.result.try_recv() {
                self.lib.reading = None;
                if all.is_empty() {
                    self.note = Some("No cutting moves found in that G-code.".into());
                } else {
                    let list = if self.lib.main_lib { &self.library } else { &self.machines[self.current] };
                    self.lib.found = all.into_iter().map(|(file, seen)| {
                        let same = |t: &&Tool| seen.diameter.is_some_and(|d| (t.diameter - d).abs() < 0.01) && seen.kind.is_none_or(|k| k == t.kind);
                        let to = list.tools.iter().find(same).map(|t| t.name.clone());
                        let on = seen.feed.is_some() && seen.rpm.is_some() && (to.is_some() || seen.diameter.is_some());
                        Found { file, kind: seen.kind.unwrap_or_default(), to, op: None, on, seen }
                    }).collect();
                    if self.lib.found_material.trim().is_empty() {
                        self.lib.found_material = self.material.trim().to_string();
                    }
                }
            }
        }
        if self.lib.found.is_empty() {
            return;
        }
        let mut open = true;
        let mut add = false;
        let target = if self.lib.main_lib { "the main library".to_string() } else { format!("{}'s tools", self.machine().name) };
        let names: Vec<(String, f64)> = (if self.lib.main_lib { &self.library } else { &self.machines[self.current] }).tools.iter().map(|t| (t.name.clone(), t.diameter)).collect();
        egui::Window::new("Cutting data from old G-code").open(&mut open).collapsible(false).default_size([860.0, 420.0]).show(ctx, |ui| {
            ui.label("These are what the programs ran, not a maker's numbers: check them before they cut again.");
            ui.horizontal(|ui| {
                ui.label("Material they cut");
                ui.add(egui::TextEdit::singleline(&mut self.lib.found_material).hint_text("6061, oak, HDPE...").desired_width(180.0));
            });
            ui.add_space(4.0);
            egui::ScrollArea::both().max_height(300.0).show(ui, |ui| {
                egui::Grid::new("found").striped(true).show(ui, |ui| {
                    for h in ["", "Tool in the file", "RPM", "Feed", "Plunge", "Each layer", "Add to", "Operation"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    let n = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v}"));
                    for (i, f) in self.lib.found.iter_mut().enumerate() {
                        let usable = f.seen.feed.is_some() && f.seen.rpm.is_some();
                        ui.add_enabled(usable, egui::Checkbox::without_text(&mut f.on));
                        let mut what = f.seen.number.map_or(String::new(), |n| format!("T{n} "));
                        if let Some(d) = f.seen.diameter {
                            what += &format!("{d} mm ");
                        }
                        what += if f.seen.name.is_empty() { "no description" } else { &f.seen.name };
                        ui.label(what).on_hover_text(&f.file);
                        ui.label(n(f.seen.rpm));
                        ui.label(n(f.seen.feed));
                        ui.label(n(f.seen.plunge));
                        ui.label(n(f.seen.step_down));
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt(("found_to", i)).width(180.0).selected_text(f.to.clone().unwrap_or_else(|| "A new tool".into())).show_ui(ui, |ui| {
                                if f.seen.diameter.is_some() {
                                    ui.selectable_value(&mut f.to, None, "A new tool");
                                }
                                for (t, d) in &names {
                                    ui.selectable_value(&mut f.to, Some(t.clone()), format!("{t} ({d} mm)"));
                                }
                            });
                            if f.to.is_none() {
                                egui::ComboBox::from_id_salt(("found_kind", i)).selected_text(kind_name(f.kind)).show_ui(ui, |ui| {
                                    for k in [ToolKind::Flat, ToolKind::Ball, ToolKind::Drill, ToolKind::Chamfer] {
                                        ui.selectable_value(&mut f.kind, k, kind_name(k));
                                    }
                                });
                            }
                        });
                        egui::ComboBox::from_id_salt(("found_op", i)).selected_text(f.op.map_or("any".into(), |o| op_label(o).to_string())).show_ui(ui, |ui| {
                            ui.selectable_value(&mut f.op, None, "any");
                            for k in [OpKind::Face, OpKind::Rough, OpKind::Waterline, OpKind::Finish, OpKind::Drill, OpKind::Bore, OpKind::Chamfer, OpKind::Contour] {
                                ui.selectable_value(&mut f.op, Some(k), op_label(k));
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            ui.small("Feeds in mm/min. A row with no feed or spindle speed in the file can't be added. A new tool needs its size from the file's comments.");
            ui.add_space(6.0);
            let ready = !self.lib.found_material.trim().is_empty() && self.lib.found.iter().any(|f| f.on && (f.to.is_some() || f.seen.diameter.is_some()));
            if theme::primary(ui, ready, &format!("Add to {target}")).clicked() {
                add = true;
            }
        });
        if add {
            let material = self.lib.found_material.trim().to_string();
            let list = if self.lib.main_lib { &mut self.library } else { &mut self.machines[self.current] };
            let mut n = 0;
            for f in self.lib.found.drain(..).filter(|f| f.on) {
                let (Some(feed), Some(rpm)) = (f.seen.feed, f.seen.rpm) else { continue };
                let row = Cutting { material: material.clone(), op: f.op, feed, plunge: f.seen.plunge, rpm, step_down: f.seen.step_down, ..Default::default() };
                let name = match (f.to, f.seen.diameter) {
                    (Some(t), _) => t,
                    (None, Some(d)) => {
                        let mut name = format!("{}{d} mm {}", f.seen.number.map_or(String::new(), |n| format!("T{n} ")), if f.seen.name.is_empty() { kind_name(f.kind).to_lowercase() } else { f.seen.name.clone() });
                        while list.tool(&name).is_some_and(|t| (t.diameter - d).abs() > 0.01 || t.kind != f.kind) {
                            name += " (G-code)";
                        }
                        if list.tool(&name).is_none() {
                            list.tools.push(Tool { name: name.clone(), kind: f.kind, diameter: d, ..Default::default() });
                        }
                        name
                    }
                    (None, None) => continue,
                };
                let Some(t) = list.tools.iter_mut().find(|t| t.name == name) else { continue };
                match t.cutting.iter_mut().find(|c| c.material.eq_ignore_ascii_case(&material) && c.op == f.op) {
                    Some(c) => *c = row,
                    None => t.cutting.push(row),
                }
                n += 1;
            }
            self.note = Some(format!("{n} cutting rows for {material} added to {target}."));
        }
        if !open {
            self.lib.found.clear();
        }
    }
}
