//! The home screen (new, open, recent jobs) and the new-job dialog.

use crate::theme::{self, Icon};
use crate::{App, Tab};
use egui::{Stroke, vec2};

impl App {
    pub(crate) fn home(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("home nav").exact_size(230.0).resizable(false).show(ui, |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 7.0, theme::accent());
                theme::draw(ui.painter(), r.shrink(6.0), Icon::Tools, theme::on_accent());
                ui.label(egui::RichText::new("SlicerCam").size(20.0).strong());
            });
            ui.add_space(18.0);
            if theme::primary_wide(ui, true, "New job").clicked() {
                self.new_project = true;
            }
            ui.add_space(4.0);
            if theme::wide(ui, true, "Open job…").clicked() {
                self.open_project_dialog();
            }
            if theme::wide(ui, true, "Open a model…").clicked() {
                self.new_job();
                self.open_model_dialog();
            }
            if self.model.is_some() && theme::wide(ui, true, "Back to the current job").clicked() {
                self.tab = Tab::Cam;
            }
            ui.add_space(14.0);
            ui.separator();
            if theme::wide(ui, true, "Tool library").clicked() {
                self.lib.tools_open = true;
            }
            if theme::wide(ui, true, "Material library").clicked() {
                self.lib.materials_open = true;
            }
            if theme::wide(ui, true, "Machines and connection").clicked() {
                self.tab = Tab::Device;
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(14.0);
            // a job auto-saved before it had a file of its own, from a session that ended
            let recovery = crate::recovery_file();
            if self.model.is_none() && recovery.exists() {
                let when = std::fs::metadata(&recovery).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(ago);
                egui::Frame::new().fill(theme::panel()).stroke(Stroke::new(1.0, theme::accent())).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.strong("A job that was never saved");
                            ui.weak(format!("Auto-saved {}. Open it to carry on, then save it.", when.unwrap_or_else(|| "earlier".into())));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Discard").clicked() {
                                let _ = std::fs::remove_file(&recovery);
                            }
                            if ui.button("Recover").clicked() {
                                self.recover();
                            }
                        });
                    });
                });
                ui.add_space(10.0);
            }
            ui.horizontal(|ui| {
                ui.heading("Recent jobs");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.settings.recent.is_empty() && ui.button("Clear").clicked() {
                        self.settings.recent.clear();
                        self.save_settings();
                    }
                });
            });
            ui.separator();
            if self.settings.recent.is_empty() {
                ui.add_space(60.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(90.0, 90.0), egui::Sense::hover());
                    theme::draw(ui.painter(), r, Icon::Setup, theme::muted());
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("No jobs yet").size(16.0));
                    ui.weak("Start a new job, or drop a model file on the window.");
                });
                return;
            }
            let mut open = None;
            let mut forget = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (i, p) in self.settings.recent.iter().enumerate() {
                    let exists = p.exists();
                    let name = p.file_stem().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().into_owned());
                    let when = std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(ago);
                    let r = egui::Frame::new().stroke(Stroke::new(1.0, theme::line())).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
                            ui.painter().rect_filled(ir, 6.0, egui::Color32::from_rgb(30, 32, 38));
                            theme::draw(ui.painter(), ir.shrink(6.0), Icon::Setup, egui::Color32::WHITE);
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(&name).strong());
                                ui.label(egui::RichText::new(p.display().to_string()).small().color(theme::muted()));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::icon_button(ui, Icon::Trash, "Remove from the list").clicked() {
                                    forget = Some(i);
                                }
                                match (exists, when) {
                                    (false, _) => {
                                        ui.colored_label(theme::err(), "missing");
                                    }
                                    (true, Some(w)) => {
                                        ui.weak(w);
                                    }
                                    _ => {}
                                }
                            });
                        });
                    });
                    let click = ui.interact(r.response.rect, egui::Id::unique(("recent", i)), egui::Sense::click());
                    if click.hovered() {
                        ui.painter().rect_stroke(r.response.rect, 8.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
                    }
                    if click.clicked() && exists {
                        open = Some(p.clone());
                    }
                }
            });
            if let Some(i) = forget {
                self.settings.recent.remove(i);
                self.save_settings();
            }
            if let Some(p) = open {
                self.open_project(&p);
            }
        });
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.first() {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("scjob")) {
                self.open_project(p);
            } else {
                self.new_job();
                self.open_part(p);
                self.tab = Tab::Cam;
            }
        }
    }

    /// What kind of job: each card opens the right kind of file.
    pub(crate) fn new_project_window(&mut self, ctx: &egui::Context) {
        if !self.new_project {
            return;
        }
        let mut open = true;
        let mut pick: Option<(&str, &[&str])> = None;
        egui::Window::new("New job").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(egui::RichText::new("Start from").strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if theme::card(ui, Icon::Model3d, "3D model", "STL, STEP, IGES, OBJ, 3MF, glTF", false, true).clicked() {
                    pick = Some(("Models", &["stl", "step", "stp", "iges", "igs", "obj", "3mf", "glb", "gltf"]));
                }
                if theme::card(ui, Icon::Outline2d, "2D outlines", "DXF, cut to a depth", false, true).clicked() {
                    pick = Some(("DXF drawings", &["dxf"]));
                }
                if theme::card(ui, Icon::Setup, "Whole setup", "Stock, part and vise in one file", false, true).clicked() {
                    pick = Some(("Models", &["step", "stp", "iges", "igs", "3mf", "glb", "gltf", "obj"]));
                }
            });
            ui.add_space(6.0);
            ui.small("A whole-setup file holds a box of stock with the part inside it and what holds it around it: SlicerCam sorts the bodies itself.");
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Machine");
                let names: Vec<String> = self.machines.iter().map(|m| m.name.clone()).collect();
                egui::ComboBox::from_id_salt("new machine").selected_text(&names[self.current]).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut self.current, i, n);
                    }
                });
            });
        });
        if let Some((what, exts)) = pick
            && let Some(path) = rfd::FileDialog::new().add_filter(what, exts).pick_file()
        {
            self.new_job();
            self.open_part(&path);
            if self.model.is_some() {
                self.tab = Tab::Cam;
                open = false;
            }
        }
        self.new_project = open;
    }
}

fn ago(d: std::time::Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86399 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86400),
    }
}
