//! The Settings page: the app's own settings, apart from any job, machine or tool.

use crate::{AfterMake, App, theme};

impl App {
    pub(crate) fn settings_page(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_max_width(560.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add_space(12.0);
                        ui.heading("Settings");
                        ui.small("For SlicerCam on this computer. Machines, tools and materials have their own pages; a job keeps its own settings.");
                        ui.add_space(4.0);

                        theme::section(ui, "Look");
                        self.theme_list(ui);

                        theme::section(ui, "Making paths");
                        ui.small("Once Make paths has chosen the cutting steps:");
                        let was = self.settings.after_make;
                        ui.radio_value(&mut self.settings.after_make, AfterMake::Setup, "Stop at Setup, to check the stock, the holding and the zero");
                        ui.radio_value(&mut self.settings.after_make, AfterMake::Ask, "Ask each time");
                        ui.radio_value(&mut self.settings.after_make, AfterMake::Paths, "Make the toolpaths and show them");
                        if self.settings.after_make != was {
                            self.save_settings();
                        }

                        theme::section(ui, "Pace");
                        ui.small("A job's Careful or Quick pace scales the tool library's feeds and layer depths by these percentages. Empty: as the library has it. Layers never go deeper than the flutes.");
                        let mut changed = false;
                        egui::Grid::new("pace").num_columns(3).spacing([16.0, 6.0]).show(ui, |ui| {
                            ui.label("");
                            ui.strong("Feeds");
                            ui.strong("Layer depth");
                            ui.end_row();
                            for (name, by) in [("Careful", &mut self.settings.careful), ("Quick", &mut self.settings.quick)] {
                                ui.label(name);
                                for v in by.iter_mut() {
                                    ui.horizontal(|ui| {
                                        let mut on = v.is_some();
                                        if ui.checkbox(&mut on, "").changed() {
                                            *v = on.then_some(100.0);
                                            changed = true;
                                        }
                                        match v {
                                            Some(x) => changed |= ui.add(egui::DragValue::new(x).range(10.0..=300.0).speed(1.0).suffix(" %")).changed(),
                                            None => {
                                                ui.weak("not set");
                                            }
                                        }
                                    });
                                }
                                ui.end_row();
                            }
                        });
                        if changed {
                            self.save_settings();
                        }

                        theme::section(ui, "Saving");
                        let mut on = !self.settings.autosave_off;
                        if ui.checkbox(&mut on, "Auto-save jobs").on_hover_text("Saves the job a few seconds after each change: to its file, or to a recovery copy until it has one").changed() {
                            self.settings.autosave_off = !on;
                            self.save_settings();
                        }
                        if !self.settings.recent.is_empty() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{} recent jobs on the home page", self.settings.recent.len()));
                                if ui.small_button("Clear the list").clicked() {
                                    self.settings.recent.clear();
                                    self.save_settings();
                                }
                            });
                        }

                        theme::section(ui, "3D mouse");
                        if self.space_mouse_ui(ui) {
                            self.save_settings();
                        }

                        theme::section(ui, "Camera video");
                        ui.small("ffmpeg decodes the network camera's stream on the camera page.");
                        ui.horizontal(|ui| {
                            ui.label("ffmpeg");
                            if ui.add(egui::TextEdit::singleline(&mut self.settings.ffmpeg).hint_text("the one installed with SlicerCam, else from the PATH").desired_width(340.0)).lost_focus() {
                                self.save_settings();
                            }
                            if ui.button("Browse…").clicked()
                                && let Some(p) = rfd::FileDialog::new().pick_file()
                            {
                                self.settings.ffmpeg = p.display().to_string();
                                self.save_settings();
                            }
                        });
                        ui.add_space(12.0);
                    });
                });
            });
        });
    }
}
