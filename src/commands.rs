//! The command bar under the 3D view: type what to do, pick a match with the arrows or the
//! pointer, and Enter runs it. Ctrl+K (Cmd+K on a Mac) goes to it; Escape leaves it.

use crate::theme;
use crate::{App, LogMode, Step, Tab};
use egui::{Align2, FontId, Key, Modifiers, Rect, Sense, pos2, vec2};
use solidcraft_viewport::StandardView;

/// Something the command bar can do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Cmd {
    Go(Step),
    MakePaths,
    Suggest,
    AddStep,
    Play,
    Finished,
    OpenModel,
    OpenJob,
    SaveJob,
    NewJob,
    View(StandardView),
    Fit,
    Undo,
    Redo,
    Tools,
    Materials,
    Machine,
    Settings,
    Home,
    Log,
}

/// What is typed in the command bar, the match picked, and whether the pointer is over the
/// matches (so a click on one lands before the bar lets go of the keyboard).
#[derive(Default)]
pub(crate) struct CommandBar {
    pub text: String,
    pub sel: usize,
    pub over_list: bool,
}

const W: f32 = 520.0;
const H: f32 = 56.0;
const ROW: f32 = 40.0;
/// Matches shown at once.
const SHOWN: usize = 8;

/// Whether `query`'s words are all in `name` or `words`, and how well: a match in the name
/// comes before one only in the other words.
fn score(query: &str, name: &str, words: &str) -> Option<u8> {
    let (q, name) = (query.to_lowercase(), name.to_lowercase());
    let hay = format!("{name} {words}");
    q.split_whitespace().all(|w| hay.contains(w)).then_some(if name.starts_with(q.trim()) { 0 } else if name.contains(q.trim()) { 1 } else { 2 })
}

impl App {
    /// The commands on offer now, with their names and the other words they are found by.
    fn commands(&self) -> Vec<(Cmd, &'static str, &'static str)> {
        let mut c = vec![
            (Cmd::Go(Step::Import), "Go to Import", "part model file step"),
            (Cmd::Go(Step::Setup), "Go to Setup", "stock vise jaws holding zero material sides"),
            (Cmd::Go(Step::Paths), "Go to Paths", "toolpaths cutting steps simulation"),
            (Cmd::Go(Step::Export), "Go to Export", "save g-code gcode files programs"),
        ];
        if self.model.is_some() && self.slicing.is_none() {
            c.push((Cmd::MakePaths, "Make paths", "toolpaths generate calculate update"));
            c.push((Cmd::Suggest, "Suggest cutting steps", "auto choose operations again"));
            c.push((Cmd::AddStep, "Add a cutting step", "operation new pocket drill contour"));
        }
        if self.sliced.is_some() {
            c.push((Cmd::Play, if self.playing && self.previewing { "Pause the simulation" } else { "Play the simulation" }, "simulate run playback"));
            c.push((Cmd::Finished, "Show the finished job", "end simulation stop"));
        }
        c.extend([
            (Cmd::OpenModel, "Open a model", "part import stl step dxf file"),
            (Cmd::OpenJob, "Open a job", "project scjob file"),
            (Cmd::NewJob, "New job tab", "start tab"),
        ]);
        if self.model.is_some() {
            c.push((Cmd::SaveJob, "Save the job", "project scjob file"));
        }
        c.extend([
            (Cmd::View(StandardView::Iso), "3D view", "iso isometric camera look"),
            (Cmd::View(StandardView::Front), "Front view", "camera look"),
            (Cmd::View(StandardView::Top), "Top view", "camera look plan"),
            (Cmd::View(StandardView::Right), "Right view", "camera look side"),
            (Cmd::Fit, "Fit the view", "zoom all camera"),
        ]);
        if !self.undo.is_empty() {
            c.push((Cmd::Undo, "Undo", "back"));
        }
        if !self.redo.is_empty() {
            c.push((Cmd::Redo, "Redo", "again"));
        }
        c.extend([
            (Cmd::Tools, "Tool library", "tools end mills cutting data feeds speeds"),
            (Cmd::Materials, "Material library", "materials aluminium aluminum wood"),
            (Cmd::Machine, "Machine page", "connect jog run send controller"),
            (Cmd::Settings, "Settings", "preferences theme look 3d mouse"),
            (Cmd::Home, "Home", "recent jobs start"),
            (Cmd::Log, if self.log_mode == LogMode::Hidden { "Show the log" } else { "Hide the log" }, "messages errors warnings"),
        ]);
        c
    }

    /// The commands matching what is typed, best first.
    fn matches(&self) -> Vec<(Cmd, &'static str)> {
        let mut m: Vec<(u8, Cmd, &'static str)> = self.commands().into_iter().filter_map(|(c, name, words)| score(&self.cmd.text, name, words).map(|s| (s, c, name))).collect();
        m.sort_by_key(|x| x.0);
        m.into_iter().map(|(_, c, n)| (c, n)).collect()
    }

    fn run_command(&mut self, c: Cmd) {
        match c {
            Cmd::Go(s) => self.go(s),
            Cmd::MakePaths => self.make_paths(),
            Cmd::Suggest => self.auto(),
            Cmd::AddStep => {
                self.go(Step::Paths);
                self.picker = true;
            }
            Cmd::Play | Cmd::Finished => {
                self.go(Step::Paths);
                self.follow_step();
                if c == Cmd::Finished {
                    (self.playing, self.shown, self.path_pick) = (false, usize::MAX, None);
                } else {
                    if !self.playing && self.sliced.as_ref().is_some_and(|s| self.shown >= s.moves.len()) {
                        self.shown = 0;
                    }
                    self.playing = !self.playing;
                }
                (self.dirty, self.play_hint) = (true, false);
            }
            Cmd::OpenModel => self.open_model_dialog(),
            Cmd::OpenJob => self.open_project_dialog(),
            Cmd::SaveJob => self.save_project_now(false),
            Cmd::NewJob => self.new_tab(),
            Cmd::View(v) => self.view.look(v),
            Cmd::Fit => self.view.fit(),
            Cmd::Undo => self.undo_step(),
            Cmd::Redo => self.redo_step(),
            Cmd::Tools => (self.lib.tools_open, self.lib.pick_for) = (true, None),
            Cmd::Materials => self.lib.materials_open = true,
            Cmd::Machine => self.tab = Tab::Device,
            Cmd::Settings => self.tab = Tab::Settings,
            Cmd::Home => self.tab = Tab::Home,
            Cmd::Log => self.log_mode = if self.log_mode == LogMode::Hidden { LogMode::Docked } else { LogMode::Hidden },
        }
    }

    /// The command bar at the bottom of the view, and its matches above it while it is in use.
    pub(crate) fn command_bar(&mut self, ctx: &egui::Context, view: Rect) {
        let id = egui::Id::unique("command bar");
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let focused = ctx.memory(|m| m.has_focus(id));
        let found = self.matches();
        if focused {
            let (down, up) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp)));
            if down {
                self.cmd.sel += 1;
            }
            if up {
                self.cmd.sel = self.cmd.sel.saturating_sub(1);
            }
        }
        self.cmd.sel = self.cmd.sel.min(found.len().saturating_sub(1));
        let at = pos2(view.center().x - W / 2.0, view.bottom() - 24.0 - H);
        let mut run = None;
        egui::Area::new(egui::Id::unique("command bar area")).fixed_pos(at).order(egui::Order::Middle).show(ctx, |ui| {
            egui::Frame::new().fill(theme::panel()).corner_radius(10.0).stroke(egui::Stroke::new(1.0, theme::line())).inner_margin(egui::Margin::symmetric(18, 0)).show(ui, |ui| {
                ui.set_min_size(vec2(W - 36.0, H));
                ui.horizontal_centered(|ui| {
                    let key = if cfg!(target_os = "macos") { "Cmd K" } else { "Ctrl K" };
                    let edit = egui::TextEdit::singleline(&mut self.cmd.text).id(id).hint_text(egui::RichText::new("What do you want to do?").size(17.0).color(theme::muted())).frame(egui::Frame::NONE).font(FontId::proportional(17.0)).desired_width(W - 36.0 - 70.0);
                    let r = ui.add(edit);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(egui::RichText::new(key).size(13.0).color(theme::muted())));
                    if r.changed() {
                        self.cmd.sel = 0;
                    }
                    if r.lost_focus() {
                        if ui.input(|i| i.key_pressed(Key::Enter)) {
                            run = found.get(self.cmd.sel).map(|f| f.0);
                        }
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.cmd.text.clear();
                        }
                    }
                });
            });
        });
        // the matches, over the bar: kept while the pointer is on them, so a click lands
        if (focused || self.cmd.over_list) && !found.is_empty() {
            let first = self.cmd.sel.saturating_sub(SHOWN - 1);
            let rows = &found[first..found.len().min(first + SHOWN)];
            let h = rows.len() as f32 * ROW + 16.0;
            let r = egui::Area::new(egui::Id::unique("command matches")).fixed_pos(pos2(at.x, at.y - 8.0 - h)).order(egui::Order::Foreground).show(ctx, |ui| {
                egui::Frame::new().fill(theme::panel()).corner_radius(10.0).stroke(egui::Stroke::new(1.0, theme::line())).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(W - 16.0);
                    for (k, (c, name)) in rows.iter().enumerate() {
                        let on = first + k == self.cmd.sel;
                        let (rr, resp) = ui.allocate_exact_size(vec2(W - 16.0, ROW), Sense::click());
                        if on || resp.hovered() {
                            ui.painter().rect_filled(rr, 8.0, theme::p().hover);
                        }
                        ui.painter().text(rr.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, *name, FontId::proportional(16.0), if on { theme::accent() } else { theme::ink() });
                        if resp.clicked() {
                            run = Some(*c);
                        }
                    }
                });
            });
            self.cmd.over_list = r.response.contains_pointer();
        } else {
            self.cmd.over_list = false;
        }
        if let Some(c) = run {
            (self.cmd.text, self.cmd.sel, self.cmd.over_list) = (String::new(), 0, false);
            ctx.memory_mut(|m| m.surrender_focus(id));
            self.run_command(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn finds_by_name_first_then_other_words() {
        assert_eq!(score("", "Make paths", "toolpaths"), Some(0));
        assert_eq!(score("make", "Make paths", "toolpaths"), Some(0));
        assert_eq!(score("paths", "Make paths", "toolpaths"), Some(1));
        assert_eq!(score("generate", "Make paths", "toolpaths generate"), Some(2));
        assert_eq!(score("tool lib", "Tool library", ""), Some(0));
        assert_eq!(score("drill", "Make paths", "toolpaths"), None);
    }
}
