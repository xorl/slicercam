//! The CAM workspace: the top bar, the tool rail and its panels, the 3D view with its move
//! handles and view cube, the right-hand Setup → Operations panel and the status bar.

use crate::library;
use crate::theme::{self, Icon};
use crate::{App, Holder, JawRole, LogMode, Rail, Side, Tab, Xf, bbox, io, num, vises_file};
use egui::{Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use solidcraft_viewport::StandardView;

/// What the transform panels are set to.
pub struct XfInput {
    pub deg: f64,
    pub scale: [f64; 3],
    pub lock: bool,
    pub nx: usize,
    pub ny: usize,
    pub gap: f64,
}

impl Default for XfInput {
    fn default() -> Self {
        XfInput { deg: 90.0, scale: [100.0; 3], lock: true, nx: 2, ny: 1, gap: 5.0 }
    }
}

const AXES: [&str; 3] = ["X", "Y", "Z"];
const AXIS_COLOUR: [Color32; 3] = [Color32::from_rgb(220, 60, 60), Color32::from_rgb(40, 170, 70), Color32::from_rgb(40, 100, 230)];

impl App {
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if theme::icon_button(ui, Icon::Home, "Home").clicked() {
                (self.tab, self.overview) = (Tab::Home, false);
            }
            ui.menu_button("File", |ui| {
                if ui.button("Start a job…").clicked() {
                    self.new_project = true;
                    ui.close();
                }
                if ui.button("Open job…").clicked() {
                    self.open_project_dialog();
                    ui.close();
                }
                if ui.add_enabled(self.model.is_some(), egui::Button::new("Save job")).clicked() {
                    self.save_project_now(false);
                    ui.close();
                }
                if ui.add_enabled(self.model.is_some(), egui::Button::new("Save job as…")).clicked() {
                    self.save_project_now(true);
                    ui.close();
                }
                if let (false, Some(t)) = (self.settings.autosave_off, self.autosaved_at) {
                    let s = t.elapsed().as_secs();
                    ui.weak(if s < 60 { format!("auto-saved {s} s ago") } else { format!("auto-saved {} min ago", s / 60) });
                }
                ui.separator();
                if ui.button("Open model…").clicked() {
                    self.open_model_dialog();
                    ui.close();
                }
                if ui.add_enabled(self.sliced.is_some(), egui::Button::new("Save G-code…")).clicked() {
                    self.export.open = true;
                    ui.close();
                }
            });
            ui.add_space(8.0);
            for (tab, name) in [(Tab::Cam, "Prepare"), (Tab::Device, "Machine")] {
                let on = self.tab == tab;
                let text = egui::RichText::new(name).strong().color(if on { theme::on_accent() } else { theme::ink() });
                let b = egui::Button::new(text).fill(if on { theme::accent() } else { Color32::TRANSPARENT }).min_size(vec2(90.0, 26.0));
                if ui.add(b).clicked() {
                    (self.tab, self.overview) = (tab, false);
                    self.dirty = true;
                }
            }
            ui.add_space(12.0);
            let title = self.project_path.as_ref().and_then(|p| p.file_stem()).or_else(|| self.model_path.as_ref().and_then(|p| p.file_stem())).map_or("Untitled job".to_string(), |s| s.to_string_lossy().into_owned());
            ui.label(egui::RichText::new(title).color(theme::muted()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_button(ui, Icon::Gear, "Settings").clicked() {
                    self.tab = if self.tab == Tab::Settings && !self.overview { Tab::Cam } else { Tab::Settings };
                    self.overview = false;
                }
                let errors = self.log.iter().filter(|l| l.1 == crate::Level::Error).count();
                let r = theme::icon_button(ui, Icon::Log, if errors > 0 { "Log (has errors)" } else { "Log" });
                if errors > 0 {
                    ui.painter().circle_filled(r.rect.right_top() + vec2(-3.0, 3.0), 4.0, theme::err());
                }
                if r.clicked() {
                    self.log_mode = if self.log_mode == LogMode::Hidden { LogMode::Docked } else { LogMode::Hidden };
                }
                if theme::icon_button(ui, Icon::Material, "Material library").clicked() {
                    self.lib.materials_open = !self.lib.materials_open;
                }
                if theme::icon_button(ui, Icon::Tools, "Tool library").clicked() {
                    (self.lib.tools_open, self.lib.pick_for) = (!self.lib.tools_open, None);
                }
                ui.separator();
                let names: Vec<String> = self.machines.iter().map(|m| m.name.clone()).collect();
                // this job's machine: not while connected to it
                ui.add_enabled_ui(self.link.is_none() && self.gwatch.is_none() && self.ncwatch.is_none(), |ui| {
                    egui::ComboBox::from_id_salt("machine").selected_text(&names[self.current]).width(150.0).show_ui(ui, |ui| {
                        for (i, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut self.current, i, n);
                        }
                    });
                });
                let (dot, state) = match &self.link {
                    Some(l) => {
                        let st = l.machine.lock().map(|m| m.state().to_string()).unwrap_or_default();
                        (theme::ok(), if st.is_empty() { "connected".into() } else { st })
                    }
                    None => (theme::muted(), "not connected".to_string()),
                };
                ui.label(egui::RichText::new(state).small().color(theme::muted()));
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, dot);
            });
        });
    }

    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            let [x, y, z] = self.stock.size;
            ui.small(format!("Stock {x:.1} × {y:.1} × {z:.1} mm"));
            ui.separator();
            if let Some(m) = &self.model {
                let s = m.size();
                ui.small(format!("{}: {:.2} × {:.2} × {:.2} mm, {} triangles, {} holes", m.name, s[0], s[1], s[2], m.raw.len(), m.holes.len()));
                ui.separator();
            }
            if !self.material.trim().is_empty() {
                ui.small(format!("Material: {}", self.material));
                ui.separator();
            }
            if let Some(s) = &self.sliced {
                let (_, _, min) = crate::cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
                ui.small(format!("Estimated {}h {:02}m", (min / 60.0) as u32, (min % 60.0).ceil() as u32));
                if self.stale {
                    ui.colored_label(theme::warn(), egui::RichText::new("changed since the toolpaths were generated").small());
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.small("Left drag: orbit · Right drag: pan · Wheel: zoom · Double-click: fit");
            });
        });
    }

    /// The tools for the part, as a bar floating at the top of the 3D view: parts and open,
    /// the transforms (each opens its panel below the bar), then undo, redo and fit.
    fn tool_bar(&mut self, ui: &mut egui::Ui, view: Rect) {
        let has = self.model.is_some() && !self.previewing;
        // 10 buttons of 34, 2 apart, two dividers, the frame's margin
        let size = vec2(10.0 * 34.0 + 11.0 * 2.0 + 2.0 * 10.0 + 2.0 * 6.0, 44.0);
        let area = Rect::from_min_size(pos2(view.center().x - size.x / 2.0, view.top() + 10.0), size);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        egui::Frame::new().fill(theme::panel()).corner_radius(12.0).stroke(Stroke::new(1.0, theme::line())).inner_margin(5.0).shadow(egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(30) }).show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let toggle = |ui: &mut egui::Ui, me: &mut Self, tool: Rail, icon: Icon, hint: &str, enabled: bool| {
                    if theme::bar_button(ui, icon, hint, me.rail == Some(tool), enabled).clicked() {
                        me.rail = if me.rail == Some(tool) { None } else { Some(tool) };
                    }
                };
                toggle(ui, self, Rail::Objects, Icon::Objects, "Parts in the job", true);
                if theme::bar_button(ui, Icon::Open, "Open a model", false, !self.previewing).clicked() {
                    self.open_model_dialog();
                }
                divider(ui);
                for (tool, icon, hint) in [(Rail::Move, Icon::Move, "Move"), (Rail::Rotate, Icon::Rotate, "Rotate"), (Rail::Scale, Icon::Scale, "Scale"), (Rail::Mirror, Icon::Mirror, "Mirror"), (Rail::Array, Icon::Array, "Repeat in a grid")] {
                    toggle(ui, self, tool, icon, hint, has);
                }
                divider(ui);
                if theme::bar_button(ui, Icon::Undo, "Undo (Ctrl+Z)", false, !self.undo.is_empty()).clicked() {
                    self.undo_step();
                }
                if theme::bar_button(ui, Icon::Redo, "Redo (Ctrl+Y)", false, !self.redo.is_empty()).clicked() {
                    self.redo_step();
                }
                if theme::bar_button(ui, Icon::Fit, "Fit the view", false, true).clicked() {
                    self.view.fit();
                }
            });
        });
        let ctx = ui.ctx().clone();
        let (z, y) = ctx.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::Z), i.modifiers.command && i.key_pressed(egui::Key::Y)));
        if ctx.memory(|m| m.focused().is_none()) {
            if z && !ctx.input(|i| i.modifiers.shift) {
                self.undo_step();
            } else if y || z {
                self.redo_step();
            }
        }
    }

    /// The panel of the tool that is open, under the tool bar.
    fn rail_panel(&mut self, ui: &mut egui::Ui, view: Rect) {
        let Some(tool) = self.rail else { return };
        if self.previewing {
            return;
        }
        let area = Rect::from_min_size(view.min + vec2(10.0, 64.0), vec2(250.0, view.height() - 74.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        let mut close = false;
        egui::Frame::new().fill(theme::panel()).corner_radius(10.0).stroke(Stroke::new(1.0, theme::line())).inner_margin(12.0).shadow(egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(30) }).show(&mut child, |ui| {
            ui.set_width(226.0);
            ui.horizontal(|ui| {
                ui.strong(tool_name(tool));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        close = true;
                    }
                });
            });
            ui.separator();
            let mut xf = None;
            let size = self.model.as_ref().map_or([0.0; 3], |m| m.size());
            let mut changed = false;
            match tool {
                Rail::Objects => self.objects_panel(ui),
                Rail::Move => {
                    ui.small("Drag the arrows in the view, or type where the part sits in the stock.");
                    let s = &mut self.stock;
                    changed |= num(ui, "From stock left (X)", &mut s.part_at[0], -1000.0..=1000.0, " mm");
                    changed |= num(ui, "From stock front (Y)", &mut s.part_at[1], -1000.0..=1000.0, " mm");
                    changed |= num(ui, "Below stock top (Z)", &mut s.part_at[2], -1000.0..=1000.0, " mm");
                    ui.add_space(4.0);
                    for (k, names) in [(0, ["Left", "Centre", "Right"]), (1, ["Front", "Centre", "Back"]), (2, ["Top", "Middle", "Bottom"])] {
                        ui.horizontal(|ui| {
                            ui.label(AXES[k]);
                            for (i, n) in names.iter().enumerate() {
                                if ui.small_button(*n).clicked() {
                                    s.part_at[k] = (s.size[k] - size[k]) * i as f64 / 2.0;
                                    changed = true;
                                }
                            }
                        });
                    }
                    ui.add_space(4.0);
                    if ui.button("Fit the stock to the part (+5 mm a side)").clicked() {
                        (s.size, s.part_at, changed) = ([size[0] + 10.0, size[1] + 10.0, size[2]], [5.0, 5.0, 0.0], true);
                    }
                    if ui.button("Centre in the stock").clicked() {
                        s.part_at[0] = (s.size[0] - size[0]) / 2.0;
                        s.part_at[1] = (s.size[1] - size[1]) / 2.0;
                        changed = true;
                    }
                    if changed {
                        // placed by hand: it stays centred only if that is where it was put
                        s.centred = s.is_centred(size);
                    }
                    ui.weak(if s.centred { "Kept centred when the stock or part changes size." } else { "Stays where it is put." });
                }
                Rail::Rotate => {
                    ui.horizontal(|ui| {
                        ui.label("Angle");
                        ui.add(egui::DragValue::new(&mut self.xf_in.deg).range(-360.0..=360.0).speed(1.0).suffix("°"));
                    });
                    for axis in 0..3 {
                        ui.horizontal(|ui| {
                            ui.colored_label(AXIS_COLOUR[axis], format!("About {}", AXES[axis]));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button(format!("+{:.0}°", self.xf_in.deg)).clicked() {
                                    xf = Some(Xf::Rotate { axis, deg: self.xf_in.deg });
                                }
                                if ui.small_button(format!("−{:.0}°", self.xf_in.deg)).clicked() {
                                    xf = Some(Xf::Rotate { axis, deg: -self.xf_in.deg });
                                }
                            });
                        });
                    }
                    ui.small("Lay the part down so its widest flat face is up: turns about X or Y stand it on another face.");
                }
                Rail::Scale => {
                    for k in 0..3 {
                        ui.horizontal(|ui| {
                            ui.label(AXES[k]);
                            if ui.add(egui::DragValue::new(&mut self.xf_in.scale[k]).range(1.0..=1000.0).speed(0.5).suffix(" %")).changed() && self.xf_in.lock {
                                let v = self.xf_in.scale[k];
                                self.xf_in.scale = [v; 3];
                            }
                            ui.weak(format!("→ {:.2} mm", size[k] * self.xf_in.scale[k] / 100.0));
                        });
                    }
                    ui.checkbox(&mut self.xf_in.lock, "Keep proportions");
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            xf = Some(Xf::Scale(self.xf_in.scale.map(|v| v / 100.0)));
                            self.xf_in.scale = [100.0; 3];
                        }
                        if ui.button("mm → inch").on_hover_text("For a model drawn in inches but read as mm").clicked() {
                            xf = Some(Xf::Scale([25.4; 3]));
                        }
                    });
                }
                Rail::Mirror => {
                    for k in 0..3 {
                        if ui.button(format!("Mirror across {}", AXES[k])).clicked() {
                            xf = Some(Xf::Mirror(k));
                        }
                    }
                }
                Rail::Array => {
                    ui.horizontal(|ui| {
                        ui.label("Copies in X");
                        ui.add(egui::DragValue::new(&mut self.xf_in.nx).range(1..=50));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Copies in Y");
                        ui.add(egui::DragValue::new(&mut self.xf_in.ny).range(1..=50));
                    });
                    num(ui, "Gap between copies", &mut self.xf_in.gap, 0.0..=500.0, " mm");
                    let (nx, ny, g) = (self.xf_in.nx as f64, self.xf_in.ny as f64, self.xf_in.gap);
                    ui.weak(format!("Takes {:.1} × {:.1} mm", nx * size[0] + (nx - 1.0) * g, ny * size[1] + (ny - 1.0) * g));
                    if ui.button("Make the copies").clicked() {
                        xf = Some(Xf::Array { nx: self.xf_in.nx, ny: self.xf_in.ny, gap: self.xf_in.gap });
                    }
                }
            }
            if let Some(m) = &self.model
                && !m.xforms.is_empty()
            {
                ui.separator();
                ui.small(format!("{} change{} made to the part", m.xforms.len(), if m.xforms.len() == 1 { "" } else { "s" }));
                if ui.button("Reset the part to the file's").clicked() {
                    xf = None;
                    if let Some(m) = &mut self.model {
                        m.xforms.clear();
                        m.reapply();
                        changed = true;
                    }
                }
            }
            if let (Some(x), Some(m)) = (xf, &mut self.model) {
                m.xforms.push(x);
                if m.reapply() {
                    self.note = Some("some holes or countersinks are no longer upright after that change: drilling skips them".into());
                }
                changed = true;
            }
            if changed {
                self.dirty = true;
            }
        });
        if close {
            self.rail = None;
        }
    }

    fn objects_panel(&mut self, ui: &mut egui::Ui) {
        let Some(m) = &mut self.model else {
            ui.label("No part yet.");
            if ui.button("Open a model…").clicked() {
                self.open_model_dialog();
            }
            return;
        };
        ui.horizontal(|ui| {
            theme::draw(ui.painter(), Rect::from_min_size(ui.cursor().min, vec2(16.0, 16.0)), Icon::Model3d, theme::accent());
            ui.add_space(20.0);
            ui.strong(&m.name);
        });
        let s = m.size();
        ui.small(format!("{:.2} × {:.2} × {:.2} mm", s[0], s[1], s[2]));
        ui.small(format!("{} triangles · {} round holes · {} countersinks", m.raw.len(), m.holes.len(), m.cones.len()));
        if let Some(fs) = &m.setup {
            ui.small(format!("Whole setup from the file: {}", fs.roles));
        }
        if let Some(d) = &mut m.dxf {
            ui.separator();
            if !d.units_stated {
                ui.colored_label(theme::warn(), "The DXF states no units: read as mm.");
            }
            let mut again = num(ui, "Cut depth", &mut d.depth, 0.1..=200.0, " mm");
            again |= ui.checkbox(&mut d.pockets, "Outlines are pockets (cut inside them)").changed();
            if again {
                m.base.0 = io::extrude(&d.loops, d.depth, d.pockets, 0.1);
                m.reapply();
                self.dirty = true;
            }
        }
        ui.separator();
        if let Some(h) = &self.holder {
            ui.label(format!("Holding: {}", h.name));
        }
        if !self.stock.jaws.is_empty() {
            ui.label(format!("Jaws: {}", self.stock.jaws.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(", ")));
        }
        if ui.button("Replace the model…").clicked() {
            self.open_model_dialog();
        }
    }

    /// The 3D view with its overlays.
    pub(crate) fn viewport(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        // the simulation follows playback
        if self.previewing
            && self.display.stock
            && let Some(s) = &self.sliced
        {
            if self.sim.as_ref().is_none_or(|m| !m.fits(self.stock.size)) {
                self.sim = Some(crate::sim::Sim::new(self.stock.size));
            }
            let target = self.shown.min(s.moves.len());
            if let Some(sim) = &mut self.sim
                && sim.applied != target
            {
                sim.advance(&s.moves, &s.passes, &s.ups, target);
                self.dirty = true;
            }
        }
        let now = self.started.elapsed().as_secs_f64();
        if self.dirty && (!self.playing || now - self.built_at > 1.0 / 20.0) {
            self.rebuild_scene();
        } else if self.dirty {
            ui.ctx().request_repaint();
        }
        let ray = self.view.ui(ui);
        if let Some(ray) = ray {
            if self.placing_jaws
                && let Some(side) = self.stock.side_hit(ray)
            {
                self.toggle_jaw(side);
            } else if !self.previewing
                && let Some(role) = self.assigning
                && let Some(h) = &mut self.holder
                && let Some((_, _, _, b)) = h.pick(self.stock.size, ray)
            {
                // giving parts their roles: one click each, the stock in the way or not
                if let Some(r) = h.roles.get_mut(b) {
                    *r = if *r == role { JawRole::Base } else { role };
                }
                (self.sliced, self.dirty) = (None, true);
            } else if !self.previewing
                && let Some(h) = &mut self.holder
                && let Some((p, n, t, _)) = h.pick(self.stock.size, ray)
                // a click on the stock or part, in front of the vise, is not meant for the vise
                && self.stock.entry(ray).is_none_or(|s| t < s)
            {
                if h.seat_on(self.stock.size, p, n) {
                    (self.sliced, self.dirty) = (None, true);
                } else {
                    self.note = Some("Click a flat face or a wall facing along X or Y to seat the stock.".into());
                }
            }
        }
        if self.rail == Some(Rail::Move) && !self.previewing {
            self.move_handles(ui);
        }
        self.view_cube(ui, rect);
        self.tool_bar(ui, rect);
        self.rail_panel(ui, rect);
        if self.previewing {
            self.playback_bar(ui, rect);
        }
        if self.model.is_none() {
            let r = Rect::from_center_size(rect.center(), vec2(360.0, 150.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            egui::Frame::new().fill(theme::panel()).corner_radius(12.0).stroke(Stroke::new(1.0, theme::line())).inner_margin(18.0).show(&mut child, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("Drop a model here").size(18.0).strong());
                    ui.weak("STL, STEP, IGES, OBJ, 3MF, glTF or DXF");
                    ui.add_space(8.0);
                    if theme::primary(ui, true, "Open a model…").clicked() {
                        self.open_model_dialog();
                    }
                });
            });
        }
        // files dropped on the window
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.first() {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("scjob")) {
                self.open_project(p);
            } else {
                self.open_part(p);
            }
        }
        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            ui.painter().rect_stroke(rect.shrink(6.0), 12.0, Stroke::new(3.0, theme::accent()), egui::StrokeKind::Inside);
        }
    }

    /// Arrows from the part's centre: drag one to slide the part along its axis.
    fn move_handles(&mut self, ui: &mut egui::Ui) {
        let Some(m) = &self.model else { return };
        let size = m.size();
        let at = self.stock.part_at;
        let c = [at[0] + size[0] / 2.0, at[1] + size[1] / 2.0, -at[2] - size[2] / 2.0];
        let len = size[0].max(size[1]).max(size[2]).max(10.0) * 0.6;
        let Some(o) = self.view.project(crate::view::v(c)) else { return };
        for k in 0..3 {
            let mut tip = c;
            tip[k] += len;
            let Some(t) = self.view.project(crate::view::v(tip)) else { continue };
            let dir = t - o;
            if dir.length() < 8.0 {
                continue;
            }
            let id = egui::Id::unique(("move handle", k));
            let hit = Rect::from_two_pos(o + dir * 0.25, t).expand(10.0);
            let r = ui.interact(hit, id, egui::Sense::drag());
            let hot = r.hovered() || r.dragged();
            let colour = if hot { AXIS_COLOUR[k].gamma_multiply(1.3) } else { AXIS_COLOUR[k] };
            let p = ui.painter();
            p.line_segment([o, t], Stroke::new(if hot { 5.0 } else { 3.5 }, colour));
            let n = dir.normalized();
            let side = vec2(-n.y, n.x) * 7.0;
            p.add(egui::Shape::convex_polygon(vec![t + n * 14.0, t + side, t - side], colour, Stroke::NONE));
            p.text(t + n * 24.0, egui::Align2::CENTER_CENTER, AXES[k], egui::FontId::proportional(13.0), colour);
            if r.drag_started() {
                self.drag = Some((k, self.stock.part_at));
                self.stock.centred = false; // or it would snap back while dragged
            }
            if r.dragged()
                && let Some((axis, _)) = self.drag
                && axis == k
            {
                let d = r.drag_delta();
                let along = (d.x * dir.x + d.y * dir.y) / dir.length_sq() * len as f32;
                let along = f64::from(along);
                if k == 2 {
                    self.stock.part_at[2] -= along; // Z up is "less below the top"
                } else {
                    self.stock.part_at[k] += along;
                }
                self.dirty = true;
            }
            if r.drag_stopped() {
                // snap to 0.1 mm so typed and dragged values read cleanly
                for v in &mut self.stock.part_at {
                    *v = (*v * 10.0).round() / 10.0;
                }
                if let Some(m) = &self.model {
                    self.stock.centred = self.stock.is_centred(m.size());
                }
                (self.drag, self.dirty) = (None, true);
            }
        }
        ui.painter().circle_filled(o, 5.0, Color32::WHITE);
        ui.painter().circle_stroke(o, 5.0, Stroke::new(1.5, theme::ink()));
    }

    /// A small cube in the corner that shows which way the view looks; click a face to look at it.
    fn view_cube(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let size = 46.0;
        let centre = pos2(rect.right() - 64.0, rect.bottom() - if self.previewing { 110.0 } else { 64.0 });
        let (r, u, _) = self.view.cam.basis();
        let to2 = |x: f64, y: f64, z: f64| {
            let (sx, sy) = (x * r.x + y * r.y + z * r.z, x * u.x + y * u.y + z * u.z);
            centre + vec2(sx as f32, -sy as f32) * size * 0.5
        };
        let back = self.view.cam.back();
        // faces: normal, label, view, corners
        let faces: [([f64; 3], &str, StandardView); 6] = [
            ([0.0, 0.0, 1.0], "Top", StandardView::Top),
            ([0.0, 0.0, -1.0], "Bottom", StandardView::Bottom),
            ([0.0, -1.0, 0.0], "Front", StandardView::Front),
            ([0.0, 1.0, 0.0], "Back", StandardView::Back),
            ([1.0, 0.0, 0.0], "Right", StandardView::Right),
            ([-1.0, 0.0, 0.0], "Left", StandardView::Left),
        ];
        let p = ui.painter().clone();
        let mut clicked = None;
        // clicks only when nothing (a window, the playback bar) covers the cube
        let area = Rect::from_center_size(centre, Vec2::splat(size * 1.9));
        let resp = ui.interact(area, egui::Id::unique("view cube"), egui::Sense::click());
        let pointer = if resp.hovered() { ui.ctx().pointer_hover_pos() } else { None };
        let press = if resp.clicked() { resp.interact_pointer_pos() } else { None };
        let mut order: Vec<usize> = (0..6).collect();
        let facing = |n: [f64; 3]| n[0] * back.x + n[1] * back.y + n[2] * back.z;
        order.sort_by(|&a, &b| facing(faces[a].0).total_cmp(&facing(faces[b].0)));
        for i in order {
            let (n, label, v) = faces[i];
            let f = facing(n);
            if f <= 0.02 {
                continue;
            }
            // two axes across the face
            let (a, b) = if n[2] != 0.0 { ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]) } else if n[1] != 0.0 { ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]) } else { ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]) };
            let corner = |s: f64, t: f64| to2(n[0] + a[0] * s + b[0] * t, n[1] + a[1] * s + b[1] * t, n[2] + a[2] * s + b[2] * t);
            let quad: Vec<Pos2> = vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
            let hover = pointer.is_some_and(|q| inside(&quad, q));
            let fill = if hover { theme::accent_soft() } else { theme::or_light(Color32::from_rgb(250, 250, 252), |p| p.panel) };
            p.add(egui::Shape::convex_polygon(quad.clone(), fill, Stroke::new(1.0, theme::or_light(Color32::from_rgb(170, 174, 182), |p| p.line))));
            if f > 0.35 {
                let mid = quad.iter().fold(vec2(0.0, 0.0), |acc, q| acc + q.to_vec2()) / 4.0;
                p.text(mid.to_pos2(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(10.0), if hover { theme::accent() } else { theme::ink() });
            }
            if press.is_some_and(|q| inside(&quad, q)) {
                clicked = Some(v);
            }
        }
        let home = Rect::from_center_size(centre + vec2(-size * 0.9, size * 0.75), vec2(22.0, 22.0));
        let hr = ui.interact(home, egui::Id::unique("iso view"), egui::Sense::click());
        theme::draw(ui.painter(), home.shrink(4.0), Icon::Home, if hr.hovered() { theme::accent() } else { theme::muted() });
        if hr.on_hover_text("Isometric view").clicked() {
            clicked = Some(StandardView::Iso);
        }
        if let Some(v) = clicked {
            self.view.look(v);
        }
    }

    /// The right-hand panel: preview, an operation being edited, or Setup and Operations.
    pub(crate) fn cam_panel(&mut self, ui: &mut egui::Ui) {
        let actions = egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 8));
        egui::Panel::bottom("actions").frame(actions).show_separator_line(true).show(ui, |ui| self.action_buttons(ui));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.previewing {
                self.preview_panel(ui);
            } else if let Some(i) = self.editing.filter(|&i| i < self.ops.len()) {
                self.op_editor(ui, i);
            } else {
                self.setup_ui(ui);
                ui.add_space(8.0);
                self.operations_ui(ui);
            }
        });
    }

    fn action_buttons(&mut self, ui: &mut egui::Ui) {
        let can = self.model.is_some() && self.slicing.is_none() && self.ops.iter().any(|o| o.enabled);
        let half = (ui.available_width() - 8.0) / 2.0;
        ui.horizontal(|ui| {
            let auto = ui.add_enabled(self.model.is_some() && !self.previewing, egui::Button::new("Suggest steps").min_size(vec2(half, 30.0)));
            if auto.on_hover_text("Choose the cutting steps from the part and this machine's tools").clicked() {
                self.auto();
            }
            let label = if self.sliced.is_none() { "Generate toolpaths" } else { "Update toolpaths" };
            let b = if self.stale || self.sliced.is_none() {
                egui::Button::new(egui::RichText::new(label).color(theme::on_accent()).strong()).fill(if can { theme::accent() } else { theme::muted() })
            } else {
                egui::Button::new(label)
            };
            if ui.add_enabled(can, b.min_size(vec2(half, 30.0))).clicked() {
                self.slice();
            }
        });
        ui.horizontal(|ui| {
            let have = self.sliced.is_some();
            let label = if self.previewing { "Edit job" } else { "Simulate" };
            if ui.add_enabled(have, egui::Button::new(label).min_size(vec2(half, 30.0))).clicked() {
                if self.previewing {
                    self.exit_preview();
                } else {
                    (self.previewing, self.dirty, self.editing) = (true, true, None);
                }
            }
            let ex = egui::Button::new(egui::RichText::new("Save G-code").color(theme::or_light(Color32::WHITE, |p| p.panel)).strong()).fill(if have { theme::ink() } else { theme::muted() });
            if ui.add_enabled(have, ex.min_size(vec2(half, 30.0))).clicked() {
                self.export.open = true;
            }
        });
    }

    /// Machine, material, stock and what holds it.
    fn setup_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            theme::draw(ui.painter(), Rect::from_min_size(ui.cursor().min + vec2(0.0, 2.0), vec2(18.0, 18.0)), Icon::Setup, theme::accent());
            ui.add_space(24.0);
            ui.heading("Job setup");
        });
        let mut changed = false;
        egui::CollapsingHeader::new(egui::RichText::new("Stock").strong()).default_open(true).show(ui, |ui| {
            // material: family, then grade
            let (fam, _) = library::find(&self.materials, &self.material).map_or((None, None), |(f, g)| (Some(f.name.clone()), Some(g.name.clone())));
            ui.horizontal(|ui| {
                ui.label("Material");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::icon_button(ui, Icon::Material, "Material library").clicked() {
                        self.lib.materials_open = true;
                    }
                    let shown = if self.material.trim().is_empty() { "Choose…".to_string() } else { self.material.clone() };
                    egui::ComboBox::from_id_salt("grade").selected_text(shown).width(150.0).show_ui(ui, |ui| {
                        for f in &self.materials {
                            ui.label(egui::RichText::new(&f.name).small().color(theme::muted()));
                            for g in &f.grades {
                                let c = Color32::from_rgb(g.color[0], g.color[1], g.color[2]);
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                                    ui.painter().rect_filled(r, 2.0, c);
                                    if ui.selectable_label(self.material.eq_ignore_ascii_case(&g.name), &g.name).clicked() {
                                        self.material = g.name.clone();
                                        changed = true;
                                    }
                                });
                            }
                        }
                        let others: Vec<String> = self.kit().materials().into_iter().filter(|m| library::find(&self.materials, m).is_none()).collect();
                        if !others.is_empty() {
                            ui.label(egui::RichText::new("In your tools' cutting data").small().color(theme::muted()));
                            for m in others {
                                if ui.selectable_label(self.material == m, &m).clicked() {
                                    self.material = m;
                                    changed = true;
                                }
                            }
                        }
                    });
                });
            });
            if let Some(f) = fam {
                ui.weak(format!("{f}"));
            }
            let kit = self.kit();
            let covered = kit.tools.iter().flat_map(|t| &t.cutting).any(|c| c.material == crate::tools::ANY || crate::tools::same_material(&c.material, &self.material));
            if !self.material.trim().is_empty() && !kit.tools.is_empty() && !covered {
                ui.colored_label(theme::warn(), "No tool has cutting data for this material: cutting steps need every number set.");
            }
            // presets of the grade
            let presets = library::find(&self.materials, &self.material).map(|(_, g)| g.presets.clone()).unwrap_or_default();
            if !presets.is_empty() {
                ui.horizontal(|ui| {
                    ui.label("On hand");
                    egui::ComboBox::from_id_salt("preset").selected_text("Pick a size…").width(170.0).show_ui(ui, |ui| {
                        for p in presets {
                            if ui.selectable_label(false, format!("{} × {} × {} mm", p[0], p[1], p[2])).clicked() {
                                self.stock.size = p;
                                changed = true;
                            }
                        }
                    });
                });
            }
            ui.horizontal_top(|ui| {
                stock_picture(ui, self.stock.size, library::colour(&self.materials, &self.material));
                ui.vertical(|ui| {
                    let was = self.stock.size;
                    for k in 0..3 {
                        ui.horizontal(|ui| {
                            ui.colored_label(AXIS_COLOUR[k], ["Length X", "Width Y", "Height Z"][k]);
                            changed |= ui.add(egui::DragValue::new(&mut self.stock.size[k]).range(0.1..=3000.0).speed(0.1).suffix(" mm")).changed();
                        });
                    }
                    if was != self.stock.size
                        && let Some(h) = &mut self.holder
                    {
                        // stays centred where it was, and settles onto the vise
                        h.seat[0] -= (self.stock.size[0] - was[0]) / 2.0;
                        h.seat[1] -= (self.stock.size[1] - was[1]) / 2.0;
                        h.drop(self.stock.size);
                    }
                    if let Some(m) = &self.model {
                        let s = m.size();
                        if ui.small_button("Fit to the part (+5 mm)").clicked() {
                            (self.stock.size, self.stock.part_at, self.stock.centred, changed) = ([s[0] + 10.0, s[1] + 10.0, s[2]], [5.0, 5.0, 0.0], true, true);
                        }
                    }
                });
            });
            if let Some(m) = &self.model
                && self.stock.part_at[2] + m.size()[2] > self.stock.size[2] + 1e-9
            {
                ui.colored_label(theme::warn(), "The part runs below the stock: cutting stops at the stock bottom.");
            }
            ui.small("Work zero: X/Y at the stock's front-left corner, Z at its top.");
            ui.add_space(6.0);
            changed |= ui
                .checkbox(&mut self.stock.keep_outside, "Leave the stock round the part")
                .on_hover_text("Cut only a slot round the part, 1.5 tools wide, instead of clearing all the stock outside it. Quicker, and it leaves a frame for the vise to hold.")
                .changed();
            let contour = self.ops.iter().any(|o| o.enabled && o.kind == crate::cam::OpKind::Contour);
            let to_bottom = self.model.as_ref().is_some_and(|m| self.stock.part_at[2] + m.size()[2] >= self.stock.size[2] - 0.01);
            if self.stock.keep_outside || contour || to_bottom {
                let raised = crate::off_spoilboard(&self.avoid(), self.stock.size[2]);
                if !raised {
                    changed |= ui
                        .checkbox(&mut self.stock.force_through, "Cut through anyway")
                        .on_hover_text("Nothing holds the stock up off the spoilboard, so nothing cuts through it: a skin is left over the bottom. Tick to cut through into the spoilboard and hold the part with tabs.")
                        .changed();
                }
                if raised || self.stock.force_through {
                    ui.small(if contour { "Cut out goes through the stock, so the part comes free at the end. Hold it with:" } else { "The slot goes through the stock, so the part comes free at the end. Hold it with:" });
                    let was = (self.tabs, self.tab_opts);
                    self.holding_ui(ui);
                    changed |= was != (self.tabs, self.tab_opts);
                    if !self.tabs {
                        ui.colored_label(theme::warn(), "Nothing holds the part once the slot is through.");
                    }
                } else {
                    ui.small("The stock sits on the spoilboard, so nothing cuts through it: the part stays joined to the stock below it; cut it off after.");
                }
            }
        });
        egui::CollapsingHeader::new(egui::RichText::new("Workholding").strong()).default_open(!self.stock.jaws.is_empty() || self.holder.is_some()).show(ui, |ui| {
            changed |= self.workholding_ui(ui);
        });
        egui::CollapsingHeader::new(egui::RichText::new("Heights and accuracy").strong()).show(ui, |ui| {
            changed |= num(ui, "Safe height above the work", &mut self.stock.safe_z, 0.5..=100.0, " mm");
            changed |= num(ui, "Keep away from the vise", &mut self.stock.vise_gap, 0.0..=50.0, " mm");
            changed |= num(ui, "Resolution", &mut self.stock.res, 0.02..=2.0, " mm");
            ui.small("Height map cell size. Smaller is more accurate and slower.");
        });
        if changed {
            self.dirty = true;
        }
    }

    fn workholding_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.label("Vise jaws");
        // a framed button that stays lit while it is on: a bare toggle reads as plain text
        let label = if self.placing_jaws { "Picking jaws: click stock sides in the view (click to stop)" } else { "Pick jaws in the view" };
        if ui.add(egui::Button::new(label).selected(self.placing_jaws)).clicked() {
            self.placing_jaws = !self.placing_jaws;
        }
        let mut toggle = None;
        ui.horizontal(|ui| {
            for side in [Side::Front, Side::Back, Side::Left, Side::Right] {
                let mut on = self.stock.jaws.contains(&side);
                if ui.checkbox(&mut on, format!("{side:?}")).changed() {
                    toggle = Some(side);
                }
            }
        });
        if let Some(side) = toggle {
            self.toggle_jaw(side);
        }
        if !self.stock.jaws.is_empty() {
            let s = &mut self.stock;
            changed |= num(ui, "Grip height", &mut s.grip, 0.0..=200.0, " mm");
            changed |= num(ui, "Jaw thickness", &mut s.jaw_thickness, 1.0..=200.0, " mm");
            changed |= num(ui, "Past stock ends", &mut s.jaw_overhang, 0.0..=500.0, " mm");
        }
        ui.separator();
        ui.label("Vise or fixture model");
        let mut open = None;
        ui.horizontal(|ui| {
            let shown = self.holder.as_ref().map_or("None".into(), |h| h.name.clone());
            egui::ComboBox::from_id_salt("vise").selected_text(shown).width(170.0).show_ui(ui, |ui| {
                if ui.selectable_label(self.holder.is_none(), "None").clicked() {
                    (self.holder, changed) = (None, true);
                }
                for p in &self.vises {
                    if ui.selectable_label(false, p.file_stem().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().into_owned())).clicked() {
                        open = Some(p.clone());
                    }
                }
            });
            if ui.button("Open…").clicked() {
                open = rfd::FileDialog::new().add_filter("Models", &["stl", "step", "stp", "iges", "igs", "obj", "3mf", "glb", "gltf"]).pick_file();
            }
        });
        if let Some(path) = open {
            match Holder::open(&path, self.stock.size) {
                Ok(h) => {
                    (self.holder, changed) = (Some(h), true);
                    self.vises.retain(|p| p != &path);
                    self.vises.insert(0, path);
                    self.vises.truncate(10);
                    let _ = std::fs::write(vises_file(), serde_json::to_vec(&self.vises).unwrap_or_default());
                }
                Err(e) => self.error = Some(e),
            }
        }
        let size = self.stock.size;
        if let Some(h) = &mut self.holder {
            ui.label("Click the vise in the view to seat the stock:");
            ui.small("a ledge or floor and the stock sits on it; a jaw face and the stock butts up to it. Undo puts it back.");
            ui.horizontal(|ui| {
                if ui.button("Drop onto vise").clicked() {
                    h.drop(size);
                    changed = true;
                }
                if ui.button("Centre in vise").clicked() {
                    let (lo, hi) = bbox(&h.tris);
                    h.seat[0] = (lo[0] + hi[0] - size[0]) / 2.0;
                    h.seat[1] = (lo[1] + hi[1] - size[1]) / 2.0;
                    h.drop(size);
                    changed = true;
                }
            });
            for (k, axis) in AXES.iter().enumerate() {
                changed |= num(ui, &format!("Stock corner {axis} in vise"), &mut h.seat[k], -2000.0..=2000.0, " mm");
            }

            // the file's parts: which is the fixed jaw, which move in to clamp
            ui.add_space(6.0);
            ui.strong(format!("Parts of the vise ({})", h.bodies.len()));
            if h.bodies.len() < 2 {
                ui.small("This file is one solid. To set a fixed and a moving jaw, open a STEP file that keeps them as separate parts.");
            } else {
                ui.small("Set the fixed jaw, and the moving jaw with whatever slides with it (its screw). Moving parts close on the stock.");
                let mut assigning = self.assigning;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Click parts in the view to make them:");
                    for (role, label) in [(JawRole::Fixed, "Fixed jaw"), (JawRole::Moving, "Moving")] {
                        if ui.add(egui::Button::new(label).selected(assigning == Some(role))).clicked() {
                            assigning = if assigning == Some(role) { None } else { Some(role) };
                        }
                    }
                });
                if assigning.is_some() {
                    ui.small("Click a part again to set it back to base. Click the button again when done.");
                }
                self.assigning = assigning;
                let mut hl = None;
                egui::ScrollArea::vertical().id_salt("vise parts").max_height(180.0).show(ui, |ui| {
                    egui::Grid::new("vise parts grid").num_columns(2).striped(true).show(ui, |ui| {
                        for (b, (name, _)) in h.bodies.iter().enumerate() {
                            let row = ui.label(name);
                            let pick = ui.horizontal(|ui| {
                                let mut r = ui.selectable_value(&mut h.roles[b], JawRole::Base, "Base");
                                r |= ui.selectable_value(&mut h.roles[b], JawRole::Fixed, "Fixed jaw");
                                r |= ui.selectable_value(&mut h.roles[b], JawRole::Moving, "Moving");
                                if r.clicked() {
                                    changed = true;
                                }
                                r
                            });
                            if row.hovered() || pick.response.hovered() || pick.inner.hovered() {
                                hl = Some(b);
                            }
                            ui.end_row();
                        }
                    });
                });
                if hl != self.vise_hl {
                    (self.vise_hl, self.dirty) = (hl, true);
                }
                let (fixed, moving) = (h.roles.contains(&JawRole::Fixed), h.roles.contains(&JawRole::Moving));
                if moving {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(fixed, egui::Button::new("Push stock to the fixed jaw")).clicked() && h.against_fixed(size) {
                            changed = true;
                        }
                        if let Some((k, _)) = h.clamp_dir(size) {
                            ui.weak(format!("clamps along {}", AXES[k]));
                        }
                    });
                }
            }
        } else {
            self.assigning = None;
        }
        changed
    }
}

/// An isometric box of the stock's proportions, in its material's colour, with its axes.
fn stock_picture(ui: &mut egui::Ui, size: [f64; 3], colour: [u8; 3]) {
    let (rect, _) = ui.allocate_exact_size(vec2(96.0, 84.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let m = size[0].max(size[1]).max(size[2]).max(1e-6);
    let (x, y, z) = ((size[0] / m) as f32 * 46.0, (size[1] / m) as f32 * 30.0, (size[2] / m) as f32 * 30.0 + 4.0);
    let o = pos2(rect.left() + 18.0, rect.bottom() - 16.0);
    let iso = |a: f32, b: f32, c: f32| o + vec2(a + b * 0.7, -c - b * 0.45);
    let base = Color32::from_rgb(colour[0], colour[1], colour[2]);
    let s = Stroke::new(1.0, base.gamma_multiply(0.6));
    let shade = |f: f32| Color32::from_rgb((colour[0] as f32 * f) as u8, (colour[1] as f32 * f) as u8, (colour[2] as f32 * f) as u8);
    p.add(egui::Shape::convex_polygon(vec![iso(0.0, 0.0, 0.0), iso(x, 0.0, 0.0), iso(x, 0.0, z), iso(0.0, 0.0, z)], shade(0.85), s));
    p.add(egui::Shape::convex_polygon(vec![iso(x, 0.0, 0.0), iso(x, y, 0.0), iso(x, y, z), iso(x, 0.0, z)], shade(0.7), s));
    p.add(egui::Shape::convex_polygon(vec![iso(0.0, 0.0, z), iso(x, 0.0, z), iso(x, y, z), iso(0.0, y, z)], shade(1.0), s));
    let a = Stroke::new(1.5, AXIS_COLOUR[0]);
    p.line_segment([iso(0.0, 0.0, 0.0) + vec2(0.0, 8.0), iso(x, 0.0, 0.0) + vec2(0.0, 8.0)], a);
    p.text(iso(x / 2.0, 0.0, 0.0) + vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, "X", egui::FontId::proportional(9.0), AXIS_COLOUR[0]);
    p.line_segment([iso(x, 0.0, 0.0) + vec2(6.0, 2.0), iso(x, y, 0.0) + vec2(6.0, 2.0)], Stroke::new(1.5, AXIS_COLOUR[1]));
    p.line_segment([iso(0.0, 0.0, 0.0) - vec2(6.0, 0.0), iso(0.0, 0.0, z) - vec2(6.0, 0.0)], Stroke::new(1.5, AXIS_COLOUR[2]));
}

/// Whether `q` is inside the convex polygon `poly`.
fn inside(poly: &[Pos2], q: Pos2) -> bool {
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let c = (b - a).x * (q - a).y - (b - a).y * (q - a).x;
        if c.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if sign != c.signum() {
            return false;
        }
    }
    true
}

/// A thin upright line between groups of tool bar buttons.
fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 34.0), egui::Sense::hover());
    ui.painter().vline(r.center().x, r.y_range().shrink(6.0), Stroke::new(1.0, theme::line()));
}

/// A tool's name, for its panel's title.
fn tool_name(tool: Rail) -> &'static str {
    match tool {
        Rail::Objects => "Parts",
        Rail::Move => "Move",
        Rail::Rotate => "Rotate",
        Rail::Scale => "Scale",
        Rail::Mirror => "Mirror",
        Rail::Array => "Repeat in a grid",
    }
}

impl App {
    /// The themes, each with a swatch, the one in use marked; picking one switches to it and saves it.
    pub(crate) fn theme_list(&mut self, ui: &mut egui::Ui) {
        for &(id, name, pal) in theme::THEMES {
            let picked = ui
                .horizontal(|ui| {
                    // a swatch of the theme: its panel with the accent on it
                    let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 14.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 3.0, pal.panel);
                    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
                    ui.painter().rect_filled(egui::Rect::from_min_size(r.min + egui::vec2(12.0, 4.0), egui::vec2(6.0, 6.0)), 1.0, pal.accent);
                    ui.selectable_label(self.settings.theme == id, name).clicked()
                })
                .inner;
            if picked {
                self.settings.theme = id.into();
                theme::apply(ui.ctx(), id);
                self.dirty = true; // the 3D view's colours
                self.save_settings();
            }
        }
    }
}
