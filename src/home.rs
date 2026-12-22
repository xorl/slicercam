//! The home screen (new, open, recent jobs) and the new-job dialog.

use crate::theme::{self, Icon};
use crate::{App, Tab};
use egui::{Stroke, vec2};

impl App {
    pub(crate) fn home(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_max_width(980.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| self.home_column(ui));
                });
            });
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

    /// The home page, top to bottom: the welcome strip, a job that was never saved, the three
    /// ways in, recent jobs as cards, and links to the libraries and settings.
    fn home_column(&mut self, ui: &mut egui::Ui) {
        ui.add_space(18.0);
        // the welcome strip: graphite, the mark, what SlicerCam is for
        egui::Frame::new().fill(egui::Color32::from_rgb(29, 33, 38)).corner_radius(14.0).inner_margin(egui::Margin::symmetric(22, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(52.0, 52.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 12.0, egui::Color32::from_rgb(42, 47, 55));
                theme::draw_toned(ui.painter(), r.shrink(12.0), Icon::Tools, egui::Color32::from_rgb(58, 209, 197), egui::Color32::from_rgb(154, 166, 180));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("SlicerCam").size(24.0).strong().color(egui::Color32::from_rgb(242, 245, 248)));
                    ui.label(egui::RichText::new("From a model to G-code for GRBL and FluidNC machines.").color(egui::Color32::from_rgb(154, 166, 180)));
                });
                if self.model.is_some() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::primary(ui, true, "Back to the current job").clicked() {
                            self.tab = Tab::Cam;
                        }
                    });
                }
            });
        });
        ui.add_space(14.0);
        // jobs auto-saved before they had files of their own, from a session that ended: any
        // no tab is using
        let open: Vec<std::path::PathBuf> = self.jobs.iter().flatten().filter(|j| j.model.is_some() || j.loading.is_some()).map(|j| j.recovery.clone()).collect();
        let mine = self.model.is_some() || self.loading.is_some();
        let own = self.recovery.clone();
        let left: Vec<std::path::PathBuf> = crate::recovery_files().into_iter().filter(|p| !open.contains(p) && !(mine && *p == own)).collect();
        for recovery in left {
            let when = std::fs::metadata(&recovery).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(ago);
            egui::Frame::new().fill(theme::accent_soft()).stroke(Stroke::new(1.0, theme::accent())).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.strong("A job that was never saved");
                        ui.label(format!("Auto-saved {}. Open it to carry on, then save it.", when.unwrap_or_else(|| "earlier".into())));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Discard").clicked() {
                            let _ = std::fs::remove_file(&recovery);
                        }
                        if theme::primary(ui, true, "Recover").clicked() {
                            self.recover(&recovery);
                        }
                    });
                });
            });
            ui.add_space(14.0);
        }
        // the three ways in
        let gap = 12.0;
        let w = (ui.available_width() - 2.0 * gap) / 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if way_in(ui, w, Icon::Model3d, "Start from a model", "STL, STEP, DXF and more, or drop a file on the window").clicked() {
                self.new_project = true;
            }
            if way_in(ui, w, Icon::Open, "Open a job", "Carry on with a .scjob you saved").clicked() {
                self.open_project_dialog();
            }
            if way_in(ui, w, Icon::Setup, "Set up a machine", "Connect, jog, zero and the camera").clicked() {
                self.tab = Tab::Device;
            }
        });
        ui.add_space(22.0);
        // recent jobs, as cards
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Recent jobs").size(16.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.settings.recent.is_empty() && ui.small_button("Clear the list").clicked() {
                    self.settings.recent.clear();
                    self.save_settings();
                }
            });
        });
        ui.add_space(6.0);
        if self.settings.recent.is_empty() {
            ui.weak("Jobs you open or save show up here.");
        } else {
            let (mut open, mut forget) = (None, None);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                for (i, p) in self.settings.recent.iter().enumerate() {
                    match job_card(ui, i, p) {
                        Some(CardClick::Open) => open = Some(p.clone()),
                        Some(CardClick::Forget) => forget = Some(i),
                        None => {}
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
        }
        ui.add_space(26.0);
        ui.separator();
        ui.horizontal(|ui| {
            if ui.link("Tool library").clicked() {
                self.lib.tools_open = true;
            }
            ui.weak("·");
            if ui.link("Material library").clicked() {
                self.lib.materials_open = true;
            }
            ui.weak("·");
            if ui.link("Settings").clicked() {
                self.tab = Tab::Settings;
            }
        });
        ui.add_space(12.0);
    }

    /// What kind of job: each card opens the right kind of file.
    pub(crate) fn new_project_window(&mut self, ctx: &egui::Context) {
        if !self.new_project {
            return;
        }
        let mut open = true;
        let mut pick: Option<(&str, &[&str])> = None;
        egui::Window::new("Start a job").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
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
            self.spare_tab();
            self.open_part(&path);
            if self.model.is_some() {
                self.tab = Tab::Cam;
                open = false;
            }
        }
        self.new_project = open;
    }
}

pub(crate) fn ago(d: std::time::Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86399 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86400),
    }
}

/// One of the three ways in: a wide tile with its picture on a graphite square and two lines.
fn way_in(ui: &mut egui::Ui, width: f32, icon: Icon, title: &str, sub: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 96.0), egui::Sense::click());
    let p = ui.painter_at(rect.expand(2.0));
    let hover = resp.hovered();
    p.rect_filled(rect, 12.0, if hover { theme::accent_soft() } else { theme::panel() });
    p.rect_stroke(rect, 12.0, Stroke::new(if hover { 1.5 } else { 1.0 }, if hover { theme::accent() } else { theme::line() }), egui::StrokeKind::Inside);
    let pic = egui::Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(68.0, 68.0));
    p.rect_filled(pic, 10.0, egui::Color32::from_rgb(29, 33, 38));
    theme::draw_toned(&p, pic.shrink(12.0), icon, egui::Color32::from_rgb(226, 231, 236), egui::Color32::from_rgb(58, 209, 197).gamma_multiply(0.8));
    let x = pic.right() + 14.0;
    let wrap = (rect.right() - x - 12.0).max(40.0);
    let t = p.layout(title.to_string(), egui::FontId::proportional(15.5), theme::ink(), wrap);
    p.galley(egui::pos2(x, rect.top() + 22.0), t, theme::ink());
    let sgal = p.layout(sub.to_string(), egui::FontId::proportional(12.0), theme::muted(), wrap);
    p.galley(egui::pos2(x, rect.top() + 46.0), sgal, theme::muted());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

enum CardClick {
    Open,
    Forget,
}

/// A recent job as a card: a picture, its name, when it was saved (or that it's missing), and a
/// button to drop it from the list.
fn job_card(ui: &mut egui::Ui, i: usize, path: &std::path::Path) -> Option<CardClick> {
    let exists = path.exists();
    let name = path.file_stem().map_or_else(|| path.display().to_string(), |s| s.to_string_lossy().into_owned());
    let when = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(ago);
    let (rect, resp) = ui.allocate_exact_size(vec2(180.0, 150.0), egui::Sense::click());
    let resp = resp.on_hover_text(path.display().to_string());
    let p = ui.painter_at(rect.expand(2.0));
    let hover = resp.hovered();
    p.rect_filled(rect, 12.0, theme::panel());
    p.rect_stroke(rect, 12.0, Stroke::new(if hover { 1.5 } else { 1.0 }, if hover { theme::accent() } else { theme::line() }), egui::StrokeKind::Inside);
    let pic = egui::Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(rect.width() - 16.0, 86.0));
    p.rect_filled(pic, 8.0, egui::Color32::from_rgb(29, 33, 38));
    theme::draw_toned(&p, egui::Rect::from_center_size(pic.center(), vec2(62.0, 62.0)), Icon::Setup, egui::Color32::from_rgb(200, 207, 215), egui::Color32::from_rgb(58, 209, 197).gamma_multiply(0.8));
    let name = p.layout(name, egui::FontId::proportional(13.5), theme::ink(), rect.width() - 20.0);
    p.galley(egui::pos2(rect.left() + 10.0, pic.bottom() + 8.0), name, theme::ink());
    let (text, colour) = if exists { (when.unwrap_or_default(), theme::muted()) } else { ("missing".to_string(), theme::err()) };
    p.text(egui::pos2(rect.left() + 10.0, rect.bottom() - 14.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(11.5), colour);
    // the remove button, over the picture's corner
    let x = egui::Rect::from_min_size(egui::pos2(pic.right() - 26.0, pic.top() + 4.0), vec2(22.0, 22.0));
    let xr = ui.interact(x, ui.scope_id().with(("forget recent", i)), egui::Sense::click());
    if hover || xr.hovered() {
        p.rect_filled(x, 5.0, if xr.hovered() { theme::err() } else { egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40) });
        theme::draw_toned(&p, x.shrink(5.0), Icon::Trash, egui::Color32::WHITE, egui::Color32::from_white_alpha(120));
    }
    if xr.on_hover_text("Remove from the list").clicked() {
        return Some(CardClick::Forget);
    }
    (resp.clicked() && exists).then_some(CardClick::Open)
}
