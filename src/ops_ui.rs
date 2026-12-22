//! Operations: the list in the right panel, the path-type picker and the operation editor.

use crate::cam::{Face, Op, OpKind, Rows, TabStyle, ToolKind};
use crate::setups::Stage;
use crate::theme::{self, Icon};
use crate::{App, num, op_label, opt, tools};
use egui::{Color32, Rect, Stroke, vec2};

pub fn icon_of(k: OpKind) -> Icon {
    match k {
        OpKind::Face => Icon::Face,
        OpKind::Rough => Icon::Pocket,
        OpKind::Waterline => Icon::Contour,
        OpKind::Finish => Icon::Surface,
        OpKind::Drill => Icon::Drill,
        OpKind::Bore => Icon::Bore,
        OpKind::Chamfer => Icon::Chamfer,
        OpKind::Contour => Icon::Cutout,
    }
}

pub(crate) fn blurb(k: OpKind) -> &'static str {
    match k {
        OpKind::Face => "Skim the stock flat down to the part's top",
        OpKind::Rough => "Clear material layer by layer, leaving some for a finish",
        OpKind::Waterline => "Follow the walls at each depth",
        OpKind::Finish => "Ride the surface: floors and curved shapes",
        OpKind::Drill => "Peck the holes a drill's own size",
        OpKind::Bore => "Spiral an end mill round holes bigger than it",
        OpKind::Chamfer => "Cut countersinks with a V bit of their angle",
        OpKind::Contour => "Cut the part free round its outline, over tabs",
    }
}

/// The tool kinds an operation can cut with.
fn fits(k: OpKind, t: ToolKind) -> bool {
    match k {
        OpKind::Drill => t == ToolKind::Drill,
        OpKind::Chamfer => t == ToolKind::Chamfer,
        OpKind::Bore | OpKind::Contour | OpKind::Face => t == ToolKind::Flat,
        _ => matches!(t, ToolKind::Flat | ToolKind::Ball),
    }
}

const KINDS: [OpKind; 8] = [OpKind::Face, OpKind::Rough, OpKind::Waterline, OpKind::Finish, OpKind::Contour, OpKind::Drill, OpKind::Bore, OpKind::Chamfer];

impl App {
    /// Tabs or a skin, or nothing: what keeps the part in the stock once the cut round it goes
    /// through. Shared by the cutout operation and the "leave the outside" stock setting.
    pub(crate) fn holding_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tabs, false, "Nothing");
            if ui.selectable_label(self.tabs && self.tab_opts.style == TabStyle::Tabs, "Tabs").clicked() {
                (self.tabs, self.tab_opts.style) = (true, TabStyle::Tabs);
            }
            if ui.selectable_label(self.tabs && self.tab_opts.style == TabStyle::Skin, "Skin").clicked() {
                (self.tabs, self.tab_opts.style) = (true, TabStyle::Skin);
            }
        });
        if self.tabs {
            let o = &mut self.tab_opts;
            if o.style == TabStyle::Tabs {
                ui.small("Small bridges at the bottom of the outline keep the part in the stock. Sizes left unticked are worked out from the part.");
                let mut per = o.per_side.map(|n| n as f64);
                opt(ui, "Tabs per side", &mut per, None, "");
                o.per_side = per.map(|n| n.round().max(1.0) as usize);
                opt(ui, "Tab width", &mut o.width, None, " mm");
                opt(ui, "Tab height", &mut o.height, None, " mm");
            } else {
                ui.small("A thin layer is left over the whole stock bottom; cut or sand it off after.");
                opt(ui, "Skin thickness (0.3 if unticked)", &mut o.height, None, " mm");
            }
        }
    }

    /// Which way up to machine the part, worked out from its shape: a card with the reason and
    /// a button to turn it that way, when it would do better another way up.
    fn orientation_ui(&mut self, ui: &mut egui::Ui) {
        let Some(m) = &self.model else { return };
        let size = m.size();
        let key = (m.raw.len(), m.xforms.len(), size.map(|v| (v * 1000.0).round() as i64));
        if self.views.as_ref().is_none_or(|(k, _)| *k != key) {
            self.views = Some((key, crate::cam::views(&m.raw)));
        }
        // turned already (by hand or by this advice): that is the choice made, so no more advice,
        // which would only send it round again
        let turned = m.xforms.iter().any(|x| matches!(x, crate::Xf::Rotate { axis: 0 | 1, deg } if deg.rem_euclid(360.0) > 1e-6));
        let Some((_, Some(views))) = &self.views else { return };
        if turned || self.advice_hidden == Some(key) {
            return;
        }
        let all = crate::cam::advise(views, self.two_sided);
        if all.is_empty() {
            return;
        }
        let mut act = None;
        ui.add_space(4.0);
        egui::Frame::new().fill(theme::accent_soft()).stroke(Stroke::new(1.0, theme::accent())).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.strong("Which way up");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Not now").clicked() {
                        self.advice_hidden = Some(key);
                    }
                });
            });
            for (n, advice) in all.iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                ui.label(&advice.why);
                let label = match (advice.face, advice.two_sided) {
                    (Some(f), _) => format!("Turn the {} up", f.name()),
                    (None, Some(true)) => "Top, then bottom".to_string(),
                    _ => String::new(),
                };
                if !label.is_empty() && ui.button(label).clicked() {
                    act = Some(advice.clone());
                }
            }
        });
        if let Some(advice) = act {
            if let Some(two) = advice.two_sided {
                self.two_sided = two;
            }
            if let (Some((axis, deg)), Some(m)) = (advice.face.and_then(|f| f.turn()), &mut self.model) {
                m.xforms.push(crate::Xf::Rotate { axis, deg });
                if m.reapply() {
                    self.note = Some("some holes or countersinks are no longer upright after that change: drilling skips them".into());
                }
            }
            self.dirty = true;
        }
    }

    /// The setups in order: side setups the scan found (or added by hand) with their own steps,
    /// each to move, drop or change, then the top and (two-sided) the bottom.
    fn setups_ui(&mut self, ui: &mut egui::Ui) {
        if self.model.is_none() {
            return;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.strong("Setups");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let free: Vec<Face> = [Face::Left, Face::Right, Face::Front, Face::Back].into_iter().filter(|f| !self.setups.iter().any(|s| s.face == *f)).collect();
                if !free.is_empty() {
                    ui.menu_button("Add", |ui| {
                        for f in free {
                            if ui.button(f.title()).clicked() {
                                self.setups.push(Stage { face: f, ops: Vec::new(), why: "Added by hand.".into(), depth: None });
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text("A setup with another face of the stock up, cut before the top");
                }
                if ui.small_button("Scan for side holes").on_hover_text("Find holes and openings running sideways through the part, and set up a side for each way they run").clicked() {
                    let notes = self.scan_sides();
                    if self.setups.is_empty() {
                        self.note = Some("nothing runs sideways right through the part: the top (and bottom) reach it all".into());
                    }
                    self.auto_notes = notes;
                }
            });
        });
        let machine = self.kit();
        let (mut remove, mut swap, mut changed) = (None, None, false);
        let n = self.setups.len();
        for (i, st) in self.setups.iter_mut().enumerate() {
            egui::Frame::new().fill(theme::panel()).stroke(Stroke::new(1.0, theme::line())).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong(format!("{} {}", i + 1, st.face.title()));
                    let mut part_way = st.depth.is_some();
                    if ui.checkbox(&mut part_way, "Part way").on_hover_text("Cut only this deep from this face, to meet the opposite side's setup; unticked, right through").changed() {
                        st.depth = part_way.then_some(10.0);
                        changed = true;
                    }
                    if let Some(d) = &mut st.depth {
                        changed |= ui.add(egui::DragValue::new(d).range(0.5..=500.0).speed(0.1).suffix(" mm")).changed();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, Icon::Trash, "Drop this setup").clicked() {
                            remove = Some(i);
                        }
                        if i + 1 < n && ui.small_button("v").on_hover_text("Later").clicked() {
                            swap = Some(i);
                        }
                        if i > 0 && ui.small_button("^").on_hover_text("Sooner").clicked() {
                            swap = Some(i - 1);
                        }
                    });
                });
                if !st.why.is_empty() {
                    ui.small(&st.why);
                }
                let mut drop = None;
                for (k, op) in st.ops.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        changed |= ui.checkbox(&mut op.enabled, "").on_hover_text("Cut this step").changed();
                        ui.label(op_label(op.kind));
                        egui::ComboBox::from_id_salt(("side tool", i, k)).selected_text(&op.tool).width(140.0).show_ui(ui, |ui| {
                            for t in machine.tools.iter().filter(|t| fits(op.kind, t.kind)) {
                                changed |= ui.selectable_value(&mut op.tool, t.name.clone(), format!("{} · {} mm", t.name, (t.diameter * 1000.0).round() / 1000.0)).changed();
                            }
                        });
                        if theme::icon_button(ui, Icon::Trash, "Delete").clicked() {
                            drop = Some(k);
                        }
                    });
                }
                if let Some(k) = drop {
                    st.ops.remove(k);
                    changed = true;
                }
                if st.ops.is_empty() {
                    ui.weak("No steps: nothing is cut in this setup.");
                }
                ui.horizontal(|ui| {
                    for kind in [OpKind::Drill, OpKind::Bore, OpKind::Rough] {
                        let first = machine.tools.iter().find(|t| fits(kind, t.kind));
                        if ui.add_enabled(first.is_some(), egui::Button::new(format!("+ {}", op_label(kind))).small()).clicked()
                            && let Some(t) = first
                        {
                            st.ops.push(Op { leave: 0.0, ..Op::new(kind, &t.name) });
                            changed = true;
                        }
                    }
                });
            });
        }
        if let Some(i) = remove {
            self.setups.remove(i);
            changed = true;
        }
        if let Some(i) = swap {
            self.setups.swap(i, i + 1);
            changed = true;
        }
        let top = self.setups.len() + 1;
        ui.small(if self.two_sided { format!("{top} Top up, then {} Bottom up: the cutting steps below.", top + 1) } else { format!("{top} Top up: the cutting steps below.") });
        if changed {
            self.dirty = true;
        }
    }

    /// One side or both, the side setups, and which way up the part goes.
    pub(crate) fn sides_ui(&mut self, ui: &mut egui::Ui) {
        // sides: one, or both with the part turned over between them
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 8.0) / 2.0;
            for (two, label) in [(false, "Top only"), (true, "Top, then bottom")] {
                let on = self.two_sided == two;
                let b = egui::Button::new(egui::RichText::new(label).color(if on { theme::accent() } else { theme::ink() })).fill(if on { theme::accent_soft() } else { Color32::TRANSPARENT }).min_size(vec2(w, 26.0));
                if ui.add(b).on_hover_text(if two { "Cut the top half, turn the part over front to back, cut the bottom half" } else { "Cut from the top only" }).clicked() {
                    self.two_sided = two;
                }
            }
        });
        if self.two_sided {
            ui.small("Half-way through, you turn the part over front to back and zero X/Y on the same corner again.");
        }
        self.setups_ui(ui);
        self.orientation_ui(ui);
    }

    pub(crate) fn operations_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            theme::draw(ui.painter(), Rect::from_min_size(ui.cursor().min + vec2(0.0, 2.0), vec2(18.0, 18.0)), Icon::Pocket, theme::accent());
            ui.add_space(24.0);
            ui.heading("Cutting steps");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_button(ui, Icon::Plus, "Add an operation").clicked() {
                    self.picker = true;
                }
                let can = self.model.is_some() && self.slicing.is_none();
                if ui.add_enabled(can, egui::Button::new("Suggest steps").small()).on_hover_text("Choose the cutting steps again from the part and this machine's tools").clicked() {
                    self.auto();
                }
            });
        });
        let tool_names: Vec<String> = self.kit().tools.iter().map(|t| t.name.clone()).collect();
        if tool_names.is_empty() {
            ui.colored_label(theme::warn(), "This machine has no tools yet: add or import some in the tool library.");
            if ui.button("Open the tool library").clicked() {
                self.lib.tools_open = true;
            }
        }
        if self.ops.is_empty() {
            ui.add_space(6.0);
            ui.weak("No cutting steps yet. Add one with +, or let Suggest steps choose them from the part and your tools.");
            for n in &self.auto_notes {
                ui.small(format!("• {n}"));
            }
            return;
        }
        let machine = self.kit();
        let (mut remove, mut up, mut down, mut dup, mut open) = (None, None, None, None, None);
        let n = self.ops.len();
        for (i, op) in self.ops.iter_mut().enumerate() {
            let fill = if op.enabled { theme::panel() } else { theme::or_light(Color32::from_rgb(246, 247, 249), |p| p.field) };
            let r = egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, theme::line())).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::hover());
                    ui.painter().rect_filled(ir, 6.0, Color32::from_rgb(30, 32, 38));
                    theme::draw(ui.painter(), ir.shrink(4.0), icon_of(op.kind), Color32::WHITE);
                    ui.vertical(|ui| {
                        let title = egui::RichText::new(format!("#{} {}", i + 1, op_label(op.kind))).strong();
                        ui.label(if op.enabled { title } else { title.color(theme::muted()) });
                        let tool = machine.tool(&op.tool);
                        let line = match tool {
                            Some(t) => format!("{} · {} mm", t.name, (t.diameter * 1000.0).round() / 1000.0),
                            None => format!("{} (missing)", op.tool),
                        };
                        ui.add(egui::Label::new(egui::RichText::new(line).small().color(if tool.is_some() { theme::muted() } else { theme::err() })).wrap());
                    });
                });
                // the buttons get a row of their own so a narrow list keeps the tool name readable
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::icon_button(ui, Icon::Trash, "Delete").clicked() {
                        remove = Some(i);
                    }
                    if theme::icon_button(ui, Icon::Copy, "Duplicate").clicked() {
                        dup = Some(i);
                    }
                    if theme::icon_button(ui, if op.enabled { Icon::Eye } else { Icon::EyeOff }, if op.enabled { "Switch off (kept, not cut)" } else { "Switch on" }).clicked() {
                        op.enabled = !op.enabled;
                    }
                    if i + 1 < n && theme::icon_button(ui, Icon::Down, "Later").clicked() {
                        down = Some(i);
                    }
                    if i > 0 && theme::icon_button(ui, Icon::Up, "Earlier").clicked() {
                        up = Some(i);
                    }
                });
            });
            let click = ui.interact(r.response.rect, egui::Id::unique(("op card", i)), egui::Sense::click());
            if click.hovered() {
                ui.painter().rect_stroke(r.response.rect, 8.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
            }
            if click.on_hover_text("Click to edit").clicked() {
                open = Some(i);
            }
        }
        if let Some(i) = remove {
            self.ops.remove(i);
        }
        if let Some(i) = dup {
            let o = self.ops[i].clone();
            self.ops.insert(i + 1, o);
        }
        if let Some(i) = up {
            self.ops.swap(i, i - 1);
        }
        if let Some(i) = down {
            self.ops.swap(i, i + 1);
        }
        if let Some(i) = open {
            self.editing = Some(i);
        }
        ui.add_space(6.0);
        egui::CollapsingHeader::new("Cut order and settled numbers").show(ui, |ui| match self.passes(&self.active_ops()) {
            Ok(passes) => {
                ui.small("Each tool does all its work before the next tool change.");
                let mut last = 0;
                for p in &passes {
                    if p.tool_no != last {
                        if last != 0 {
                            ui.weak("    → tool change");
                        }
                        ui.label(format!("T{} {}", p.tool_no, p.tool_name));
                        last = p.tool_no;
                    }
                    ui.weak(format!("    {}: {:.0} mm/min, {:.0} rpm, {:.2} down, {:.2} over", op_label(p.op), p.feed, p.rpm, p.step_down, p.stepover));
                }
            }
            Err(e) => {
                ui.colored_label(theme::warn(), e);
            }
        });
    }

    /// The path-type picker: a card per kind of operation.
    pub(crate) fn picker_window(&mut self, ctx: &egui::Context) {
        if !self.picker {
            return;
        }
        let mut open = true;
        let mut chosen = None;
        egui::Window::new("Choose an operation").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(egui::RichText::new("3-axis milling").strong());
            ui.add_space(4.0);
            egui::Grid::new("kinds").spacing(vec2(12.0, 12.0)).show(ui, |ui| {
                for (i, k) in KINDS.iter().enumerate() {
                    let short = blurb(*k);
                    if theme::card(ui, icon_of(*k), op_label(*k), "", false, true).on_hover_text(short).clicked() {
                        chosen = Some(*k);
                    }
                    if i % 4 == 3 {
                        ui.end_row();
                    }
                }
            });
            ui.add_space(4.0);
            ui.small("Hover a card to see what it does.");
        });
        if let Some(k) = chosen {
            let kit = self.kit();
            // the tool the last operation used if it can do this, else the first one that can
            let last = self.ops.last().map(|o| o.tool.clone()).filter(|t| kit.tool(t).is_some_and(|t| fits(k, t.kind)));
            let tool = last.or_else(|| kit.tools.iter().find(|t| fits(k, t.kind)).map(|t| t.name.clone())).or_else(|| kit.tools.first().map(|t| t.name.clone())).unwrap_or_default();
            self.ops.push(Op::new(k, &tool));
            self.editing = Some(self.ops.len() - 1);
            open = false;
        }
        self.picker = open;
    }

    /// One operation's settings, in sections.
    pub(crate) fn op_editor(&mut self, ui: &mut egui::Ui, i: usize) {
        let kit = self.kit();
        let material = self.material.clone();
        let holes = self.model.as_ref().map_or(Vec::new(), |m| m.holes.clone());
        let cones = self.model.as_ref().map_or(0, |m| m.cones.len());
        let mut close = false;
        let mut pick = false;
        ui.horizontal(|ui| {
            if theme::icon_button(ui, Icon::Up, "Back to the cutting steps").clicked() {
                close = true;
            }
            let op = &self.ops[i];
            let (ir, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
            ui.painter().rect_filled(ir, 5.0, Color32::from_rgb(30, 32, 38));
            theme::draw(ui.painter(), ir.shrink(4.0), icon_of(op.kind), Color32::WHITE);
            ui.heading(format!("#{} {}", i + 1, op_label(op.kind)));
        });
        let op = &mut self.ops[i];
        ui.weak(blurb(op.kind));
        ui.horizontal(|ui| {
            ui.label("Kind");
            egui::ComboBox::from_id_salt("kind").selected_text(op_label(op.kind)).show_ui(ui, |ui| {
                for k in KINDS {
                    ui.selectable_value(&mut op.kind, k, op_label(k));
                }
            });
            ui.checkbox(&mut op.enabled, "Cut it");
        });

        theme::section(ui, "Tool");
        let tool = kit.tool(&op.tool).cloned();
        ui.horizontal(|ui| {
            match &tool {
                Some(t) => {
                    ui.label(egui::RichText::new(&t.name).strong());
                }
                None => {
                    ui.colored_label(theme::err(), if op.tool.is_empty() { "No tool chosen".to_string() } else { format!("{} is not in this machine's tools", op.tool) });
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Choose…").clicked() {
                    pick = true;
                }
            });
        });
        if let Some(t) = &tool {
            ui.weak(format!("{} · {} mm{}", crate::library::kind_name(t.kind).trim_end_matches('s'), (t.diameter * 1000.0).round() / 1000.0, t.flute_len.map_or(String::new(), |l| format!(" · cuts {l:.1} mm deep"))));
            if !fits(op.kind, t.kind) {
                ui.colored_label(theme::warn(), format!("{} usually needs a {}.", op_label(op.kind), match op.kind {
                    OpKind::Drill => "drill",
                    OpKind::Chamfer => "V bit",
                    _ => "flat end mill",
                }));
            }
        }
        let row = tool.as_ref().and_then(|t| t.cutting_for(&material, op.kind)).cloned();
        match &row {
            Some(r) => {
                ui.small(format!(
                    "Numbers left unticked come from the tool's data for {}, {}.",
                    if r.material == tools::ANY { "any material".to_string() } else { r.material.clone() },
                    r.op.map_or("any operation".to_string(), |o| op_label(o).to_lowercase())
                ));
            }
            None => {
                ui.colored_label(theme::warn(), "The tool has no cutting data for this material: tick and set each number.");
            }
        }

        theme::section(ui, "Feeds and speeds");
        opt(ui, "Spindle speed", &mut op.rpm, row.as_ref().map(|r| r.rpm), " rpm");
        opt(ui, "Feed rate", &mut op.feed, row.as_ref().map(|r| r.feed), " mm/min");
        opt(ui, "Plunge rate", &mut op.plunge, row.as_ref().and_then(|r| r.plunge), " mm/min");

        theme::section(ui, "Depth and step");
        opt(ui, "Step down", &mut op.step_down, row.as_ref().and_then(|r| r.step_down), " mm");
        if matches!(op.kind, OpKind::Face | OpKind::Rough | OpKind::Finish | OpKind::Bore) {
            let given = tool.as_ref().and_then(|t| t.stepover_for(op.kind, row.as_ref()));
            opt(ui, "Stepover", &mut op.stepover, given, " mm");
            if let (Some(t), Some(s)) = (&tool, op.stepover.or(given)) {
                ui.weak(format!("    {:.0}% of the tool", s / t.diameter.max(1e-6) * 100.0));
            }
        }
        if let Some(t) = &tool
            && op.kind == OpKind::Rough
            && let Some(a) = t.ramp_for(op.kind, row.as_ref())
        {
            ui.small(format!("It spirals into material at {a:.1}°, or ramps in where a helix does not fit."));
        } else if let Some(t) = &tool
            && !t.center_cutting.unwrap_or(false)
        {
            let ramp = row.as_ref().and_then(|r| r.ramp_angle);
            ui.small(match ramp {
                Some(a) => format!("It does not cut at its centre, so it ramps in at {a:.1}° (from its cutting data)."),
                None => "It does not cut at its centre and its data gives no ramp angle: set one in the tool library, or mark it centre cutting.".to_string(),
            });
        }

        match op.kind {
            OpKind::Rough => {
                theme::section(ui, "Allowance");
                num(ui, "Leave on the part for finishing", &mut op.leave, 0.0..=10.0, " mm");
                theme::section(ui, "Pattern");
                ui.radio_value(&mut op.rings, true, "Rings round the walls").on_hover_text("Works in from outside a stepover at a time, so the tool is never buried full width; climb milling");
                ui.radio_value(&mut op.rings, false, "Rows across the stock");
            }
            OpKind::Finish => {
                theme::section(ui, "Strategy");
                ui.checkbox(&mut op.shallow_only, "Shallow areas only").on_hover_text("Leaves walls steeper than 45° to a wall-contour operation");
                ui.horizontal(|ui| {
                    ui.label("Rows run");
                    let name = |r: Rows| match r {
                        Rows::Auto => "along the longer side",
                        Rows::X => "along X",
                        Rows::Y => "along Y",
                        Rows::Cross => "along X, then Y",
                    };
                    egui::ComboBox::from_id_salt("rows").selected_text(name(op.rows)).show_ui(ui, |ui| {
                        for r in [Rows::Auto, Rows::X, Rows::Y, Rows::Cross] {
                            ui.selectable_value(&mut op.rows, r, name(r));
                        }
                    });
                });
                ui.checkbox(&mut op.one_way, "Cut every row the same way").on_hover_text("An even finish, at the cost of a lift between rows");
                if tool.as_ref().is_some_and(|t| t.kind == ToolKind::Ball) {
                    opt(ui, "Ridge height between rows", &mut op.scallop, None, " mm");
                    if op.scallop == Some(0.0) {
                        op.scallop = Some(0.01);
                    }
                    if let (Some(h), Some(t)) = (op.scallop, &tool) {
                        if h > 0.0 && h < t.diameter / 2.0 {
                            ui.weak(format!("    sets the stepover to {:.2} mm", 2.0 * (h * (t.diameter - h)).sqrt()));
                        }
                    }
                }
            }
            OpKind::Drill | OpKind::Bore => {
                theme::section(ui, "Holes");
                let d = tool.as_ref().map_or(0.0, |t| t.diameter);
                // the planner's own rule (cam::plan)
                let n = holes.iter().filter(|h| if op.kind == OpKind::Drill { (h.d - d).abs() <= 0.05 } else { h.d >= d + 0.1 }).count();
                ui.label(format!("{n} of the part's {} round holes fit this tool.", holes.len()));
                if holes.is_empty() {
                    ui.small("Holes are found in the exact faces of STEP and IGES files; meshes (STL) carry none.");
                }
            }
            OpKind::Chamfer => {
                theme::section(ui, "Countersinks");
                ui.label(format!("{cones} countersinks found in the part."));
            }
            OpKind::Contour => {
                theme::section(ui, "Holding the part");
                self.holding_ui(ui);
            }
            _ => {}
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Done").clicked() {
                close = true;
            }
            if theme::icon_button(ui, Icon::Copy, "Duplicate").clicked() {
                let o = self.ops[i].clone();
                self.ops.insert(i + 1, o);
                self.editing = Some(i + 1);
            }
            if theme::icon_button(ui, Icon::Trash, "Delete").clicked() {
                self.ops.remove(i);
                close = true;
            }
        });
        if pick {
            (self.lib.tools_open, self.lib.pick_for) = (true, Some(i));
        }
        if close {
            self.editing = None;
        }
    }
}
