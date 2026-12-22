//! Jobs in tabs: each tab is a job of its own (part, stock, steps, toolpaths, preview, and the
//! machine it runs on, connected or not), so several machines can run several jobs at once.
//! The app's own fields hold the job in front; each other tab's waits in a [`Job`], and the two
//! trade places when the tab in front changes. Jobs behind keep working: their toolpaths finish
//! calculating, their files finish opening, and their machines keep running and report back.

use crate::cam::{self, Op};
use crate::sim;
use crate::theme;
use crate::{App, Holder, JawRole, Level, Loading, Model, Sliced, Snap, Stock, Tab, device, sender, setups, view, workspace};
use egui::vec2;
use std::sync::mpsc::Receiver;

/// Declares each job's own state once: the [`Job`] that keeps it for a tab behind, a fresh one,
/// and the trade with the app's fields.
macro_rules! job_state {
    ($($f:ident: $t:ty = $init:expr,)*) => {
        /// A tab's job while another is in front: the same fields the app holds for the one in front.
        pub(crate) struct Job {
            $(pub(crate) $f: $t,)*
        }

        impl Job {
            /// A job with nothing in it yet.
            pub(crate) fn fresh() -> Job {
                Job { $($f: $init,)* }
            }
        }

        impl App {
            /// Trades the job in front for `j`.
            fn swap_job(&mut self, j: &mut Job) {
                $(std::mem::swap(&mut self.$f, &mut j.$f);)*
            }
        }
    };
}

job_state! {
    tab: Tab = Tab::Home,
    current: usize = 0,
    material: String = String::new(),
    ops: Vec<Op> = Vec::new(),
    stock: Stock = crate::default_stock(),
    model: Option<Model> = None,
    model_path: Option<std::path::PathBuf> = None,
    project_path: Option<std::path::PathBuf> = None,
    recovery: std::path::PathBuf = crate::recovery_file(),
    holder: Option<Holder> = None,
    placing_jaws: bool = false,
    vise_hl: Option<usize> = None,
    assigning: Option<JawRole> = None,
    sliced: Option<Sliced> = None,
    stale: bool = false,
    slicing: Option<Receiver<Result<Sliced, String>>> = None,
    slicing_key: Option<String> = None,
    progress: cam::Tracker = cam::Tracker::default(),
    loading: Option<Loading> = None,
    play_hint: bool = false,
    show_layers: u32 = 0,
    shown: usize = usize::MAX,
    playing: bool = false,
    turned: f32 = 1.0,
    turn_from: setups::Mat = setups::IDENTITY,
    turn_to: usize = 0,
    turn_asked: usize = 0,
    turn_note: bool = false,
    views: Option<((usize, usize, [i64; 3]), Option<cam::Views>)> = None,
    advice_hidden: Option<(usize, usize, [i64; 3])> = None,
    view: view::View = view::View::default(),
    dirty: bool = true,
    fit: bool = true,
    link: Option<sender::Link> = None,
    next_program: usize = 0,
    console: String = String::new(),
    tabs: bool = false,
    tab_opts: cam::TabOpts = cam::TabOpts::default(),
    two_sided: bool = false,
    setups: Vec<setups::Stage> = Vec::new(),
    auto_notes: Vec<String> = Vec::new(),
    gwatch: Option<sender::GWatch> = None,
    ncwatch: Option<crate::ncsender::NcWatch> = None,
    autosaved: Option<Vec<u8>> = None,
    autosaved_at: Option<std::time::Instant> = None,
    autosave_failed: bool = false,
    editing: Option<usize> = None,
    previewing: bool = false,
    step: crate::Step = crate::Step::Import,
    runs: Vec<cam::Run> = Vec::new(),
    path_pick: Option<usize> = None,
    path_error: Option<String> = None,
    feature_pick: Option<usize> = None,
    corner_ok: Option<f64> = None,
    pace: crate::Pace = crate::Pace::Normal,
    sim: Option<sim::Sim> = None,
    export: sim::ExportState = sim::ExportState::default(),
    undo: Vec<Snap> = Vec::new(),
    redo: Vec<Snap> = Vec::new(),
    last: Option<Snap> = None,
    drag: Option<(usize, [f64; 3])> = None,
    xf_in: workspace::XfInput = workspace::XfInput::default(),
    dev: device::DevState = device::DevState::default(),
}

/// What a tab says about its job at a glance.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Busy {
    Idle,
    Working,
    Connected,
    Running,
}

impl App {
    /// The job in front's name: its file's, else its part's.
    pub(crate) fn title(&self) -> String {
        job_title(&self.project_path, &self.model_path)
    }

    fn busy(&self) -> Busy {
        let running = self.link.as_ref().and_then(|l| l.machine.lock().ok().map(|m| m.progress.is_some())).unwrap_or(false);
        if running {
            Busy::Running
        } else if self.ncwatch.as_ref().is_some_and(|w| w.state().running()) {
            Busy::Running
        } else if self.link.is_some() || self.gwatch.is_some() || self.ncwatch.is_some() {
            Busy::Connected
        } else if self.slicing.is_some() || self.loading.is_some() {
            Busy::Working
        } else {
            Busy::Idle
        }
    }

    /// Runs `f` with tab `i`'s job in front for the time it takes (the job in front if `i` is).
    pub(crate) fn with_job<R>(&mut self, i: usize, f: impl FnOnce(&mut App) -> R) -> R {
        let Some(mut j) = self.jobs.get_mut(i).and_then(Option::take) else { return f(self) };
        self.swap_job(&mut j);
        let r = f(self);
        self.swap_job(&mut j);
        self.jobs[i] = Some(j);
        r
    }

    /// Brings tab `i` to the front.
    pub(crate) fn switch_to(&mut self, i: usize) {
        if i == self.front || i >= self.jobs.len() {
            return;
        }
        let Some(mut j) = self.jobs[i].take() else { return };
        self.playing = false;
        self.swap_job(&mut j);
        self.jobs[self.front] = Some(j);
        self.front = i;
        // the machine being edited is this job's now
        self.saved = serde_json::to_vec(self.machine()).unwrap_or_default();
        self.dirty = true;
    }

    /// A new tab with nothing in it, in front, on the same machine as the one before.
    pub(crate) fn new_tab(&mut self) {
        let mut j = Job::fresh();
        (j.current, j.recovery, j.material) = (self.current, self.spare_recovery(), self.material.clone());
        self.jobs.push(Some(j));
        self.switch_to(self.jobs.len() - 1);
    }

    /// Makes room in front for another job: a new tab if the one in front has a job in it,
    /// otherwise it, emptied.
    pub(crate) fn spare_tab(&mut self) {
        if self.model.is_some() || self.loading.is_some() || self.slicing.is_some() {
            self.new_tab();
        } else {
            self.new_job();
        }
    }

    /// An auto-save file for a new tab's job until it has a file of its own: one no tab uses
    /// and no earlier session left behind.
    fn spare_recovery(&self) -> std::path::PathBuf {
        let used: Vec<std::path::PathBuf> = self.jobs.iter().flatten().map(|j| j.recovery.clone()).chain([self.recovery.clone()]).collect();
        (1..).map(crate::recovery_file_n).find(|p| !used.contains(p) && !p.exists()).unwrap_or_else(crate::recovery_file)
    }

    /// Another tab's job connected to the machine the job in front would use: its name.
    pub(crate) fn machine_taken(&self) -> Option<String> {
        let name = &self.machine().name;
        self.jobs.iter().flatten().find(|j| (j.link.is_some() || j.gwatch.is_some() || j.ncwatch.is_some()) && self.machines.get(j.current).is_some_and(|m| &m.name == name)).map(|j| job_title(&j.project_path, &j.model_path))
    }

    /// After the machine list changed: each tab behind back on its machine by name, from
    /// `names`, the list before (or the first machine, if its went).
    pub(crate) fn reindex_jobs(&mut self, names: &[String]) {
        let now: Vec<String> = self.machines.iter().map(|m| m.name.clone()).collect();
        for j in self.jobs.iter_mut().flatten() {
            j.current = names.get(j.current).and_then(|n| now.iter().position(|m| m == n)).unwrap_or(0);
        }
    }

    /// The tabs behind: toolpaths and files finishing, machines reporting, each in its own
    /// name in the log.
    pub(crate) fn tabs_behind(&mut self, ctx: &egui::Context) {
        for i in 0..self.jobs.len() {
            let wants = self.jobs[i].as_ref().is_some_and(|j| j.slicing.is_some() || j.loading.is_some() || j.link.is_some() || j.gwatch.is_some() || j.ncwatch.is_some());
            if !wants {
                continue;
            }
            let from = self.log.len();
            let name = self.with_job(i, |a| {
                a.poll_slicing(ctx, false);
                a.poll_loading(ctx, false);
                a.poll_alerts();
                a.drain_messages();
                a.title()
            });
            for l in &mut self.log[from..] {
                l.2 = format!("{name}: {}", l.2);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Where the job in front has got to, for its tab and the overview.
    pub(crate) fn status(&self) -> Status {
        let busy = self.busy();
        let (mut state, mut lines, mut attention) = (String::new(), None, false);
        if let Some(l) = &self.link
            && let Ok(m) = l.machine.lock()
        {
            state = m.state().to_string();
            lines = m.progress;
            attention = m.stopped_at.is_some();
        } else if let Some(w) = &self.gwatch
            && let Ok(g) = w.state.lock()
        {
            state = if g.connected { g.active.clone() } else { "gSender not connected".into() };
            attention = g.error.is_some();
        } else if let Some(w) = &self.ncwatch {
            let g = w.state();
            state = if g.connected { g.status.clone() } else { "ncSender not connected".into() };
            lines = g.job.as_ref().filter(|_| g.running()).map(|j| (j.line as usize, j.total as usize));
            attention = g.error.is_some();
        }
        let low = state.to_lowercase();
        attention |= low.starts_with("alarm") || low.starts_with("door");
        let hold = low.starts_with("hold");
        let programs = self.sliced.as_ref().map_or(0, |s| s.split.len());
        Status {
            title: self.title(),
            machine: self.machine().name.clone(),
            busy,
            state,
            lines,
            program: (self.next_program, programs),
            hold,
            attention,
            hold_ok: self.link.is_some() || self.ncwatch.is_some(),
        }
    }

    /// Every tab's status, in tab order.
    pub(crate) fn statuses(&mut self) -> Vec<Status> {
        (0..self.jobs.len()).map(|i| if i == self.front { self.status() } else { self.with_job(i, |a| a.status()) }).collect()
    }

    /// The job tabs in the top bar: the overview, then each job's name and where it
    /// has got to, a close button, and a tab to add.
    pub(crate) fn job_tabs(&mut self, ui: &mut egui::Ui) {
        let all = self.statuses();
        let (mut pick, mut close) = (None, None);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let ov = egui::Button::new(egui::RichText::new("All jobs").color(if self.overview { theme::on_accent() } else { theme::ink() })).fill(if self.overview { theme::accent() } else { egui::Color32::TRANSPARENT });
            if ui.add(ov).on_hover_text("Every job and machine at once").clicked() {
                self.overview = !self.overview;
            }
            ui.separator();
            for (i, st) in all.iter().enumerate() {
                let on = i == self.front && !self.overview;
                egui::Frame::new()
                    .fill(if on { theme::accent_soft() } else { theme::panel() })
                    .stroke(egui::Stroke::new(1.0, if on { theme::accent() } else { theme::line() }))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 3.5, st.colour());
                            let text = egui::RichText::new(&st.title).color(if on { theme::accent() } else { theme::ink() });
                            if ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(st.detail()).clicked() {
                                pick = Some(i);
                            }
                            let short = st.short();
                            if !short.is_empty() {
                                ui.label(egui::RichText::new(short).small().color(st.colour()));
                            }
                            if ui.add(egui::Button::new(egui::RichText::new("x").small()).frame(false)).on_hover_text("Close this job").clicked() {
                                close = Some(i);
                            }
                        });
                    });
            }
            if ui.button("+").on_hover_text("Another job, in a tab of its own").clicked() {
                self.new_tab();
                self.overview = false;
            }
        });
        if all.iter().any(|s| s.busy != Busy::Idle) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if let Some(i) = pick {
            self.switch_to(i);
            self.overview = false;
        }
        if let Some(i) = close {
            if matches!(all[i].busy, Busy::Running | Busy::Connected) {
                self.closing = Some(i);
            } else {
                self.close_tab(i);
            }
        }
    }

    /// Every job at once: its machine, where it has got to, hold and resume, and a way to it.
    pub(crate) fn overview_page(&mut self, ui: &mut egui::Ui) {
        let all = self.statuses();
        let (mut open, mut send) = (None, None);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.heading("All jobs");
                let running = all.iter().filter(|s| s.busy == Busy::Running).count();
                ui.weak(format!("{} jobs, {running} running", all.len()));
            });
            ui.add_space(8.0);
            let w = 330.0;
            let cols = ((ui.available_width() - 24.0) / (w + 12.0)).floor().max(1.0) as usize;
            for row in all.chunks(cols).enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    for (k, st) in row.1.iter().enumerate() {
                        let i = row.0 * cols + k;
                        egui::Frame::new().fill(theme::panel()).stroke(egui::Stroke::new(if st.attention { 2.0 } else { 1.0 }, if st.attention { theme::err() } else { theme::line() })).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
                            ui.set_width(w);
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.5, st.colour());
                                ui.strong(&st.title);
                            });
                            ui.label(egui::RichText::new(format!("on {}", st.machine)).color(theme::muted()));
                            ui.label(egui::RichText::new(st.long()).color(st.colour()));
                            match st.lines {
                                Some((done, total)) => {
                                    ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!("{done} / {total} lines")).desired_height(18.0));
                                }
                                None => {
                                    ui.add(egui::ProgressBar::new(0.0).text("no program running").desired_height(18.0));
                                }
                            }
                            if st.program.1 > 0 {
                                ui.small(format!("program {} of {}", (st.program.0 + usize::from(st.lines.is_some())).clamp(1, st.program.1), st.program.1));
                            } else {
                                ui.small("no toolpaths yet");
                            }
                            ui.horizontal(|ui| {
                                if theme::primary(ui, true, "Open").clicked() {
                                    open = Some(i);
                                }
                                if st.hold_ok && st.lines.is_some() {
                                    if st.hold {
                                        if ui.button("Resume").on_hover_text("Cycle start (~)").clicked() {
                                            send = Some((i, b'~'));
                                        }
                                    } else if ui.button("Hold").on_hover_text("Feed hold (!): the machine stops where it is and waits").clicked() {
                                        send = Some((i, b'!'));
                                    }
                                }
                            });
                        });
                    }
                });
                ui.add_space(12.0);
            }
        });
        if let Some((i, byte)) = send {
            self.with_job(i, |a| {
                if let Some(l) = &a.link {
                    l.realtime(byte);
                } else if let Some(w) = &a.ncwatch {
                    w.realtime(byte);
                }
            });
        }
        if let Some(i) = open {
            self.switch_to(i);
            self.overview = false;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }

    /// Closes tab `i`, and its connection with it. Its auto-save stays for recovering.
    pub(crate) fn close_tab(&mut self, i: usize) {
        if i >= self.jobs.len() {
            return;
        }
        if self.jobs.len() == 1 {
            // the last tab: emptied, not gone
            self.new_job();
            (self.link, self.gwatch, self.ncwatch, self.tab) = (None, None, None, Tab::Home);
            return;
        }
        if i == self.front {
            let next = if i + 1 < self.jobs.len() { i + 1 } else { i - 1 };
            self.switch_to(next);
        }
        self.jobs.remove(i);
        if self.front > i {
            self.front -= 1;
        }
        self.dirty = true;
    }

    /// Asks before closing a tab whose job is connected to a machine, or running on one.
    pub(crate) fn close_window(&mut self, ctx: &egui::Context) {
        let Some(i) = self.closing else { return };
        if i >= self.jobs.len() {
            self.closing = None;
            return;
        }
        let (title, busy) = if i == self.front { (self.title(), self.busy()) } else { self.with_job(i, |a| (a.title(), a.busy())) };
        let mut keep = None;
        egui::Modal::new(egui::Id::unique("close job")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(format!("Close {title}?"));
            ui.label(if busy == Busy::Running {
                "This job is running on its machine. Closing the tab disconnects it: the machine stops getting lines part-way through the program."
            } else {
                "This job is connected to its machine. Closing the tab disconnects it."
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, "Keep it open").clicked() {
                    keep = Some(true);
                }
                if ui.button("Close and disconnect").clicked() {
                    keep = Some(false);
                }
            });
        });
        match keep {
            Some(true) => self.closing = None,
            Some(false) => {
                self.closing = None;
                if busy == Busy::Running {
                    self.say(Level::Warning, format!("{title}: closed while running"));
                }
                self.close_tab(i);
            }
            None => {}
        }
    }
}

impl App {
    /// Every tab's job connected to a machine: its name, and whether it is running.
    fn connected_jobs(&mut self) -> Vec<(String, bool)> {
        (0..self.jobs.len())
            .filter_map(|i| {
                let (t, b) = if i == self.front { (self.title(), self.busy()) } else { self.with_job(i, |a| (a.title(), a.busy())) };
                matches!(b, Busy::Running | Busy::Connected).then_some((t, b == Busy::Running))
            })
            .collect()
    }

    /// Quitting with jobs connected, or running, in any tab: asks first, since quitting
    /// disconnects them all.
    pub(crate) fn quit_guard(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_ok {
            if self.connected_jobs().is_empty() {
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.quitting = true;
        }
        if !self.quitting {
            return;
        }
        let jobs = self.connected_jobs();
        if jobs.is_empty() {
            self.quitting = false;
            return;
        }
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("quit with jobs")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Quit SlicerCam?");
            let running = jobs.iter().filter(|j| j.1).count();
            ui.label(if running > 0 {
                "Quitting disconnects every machine. A running job stops getting lines part-way through its program:"
            } else {
                "Quitting disconnects every machine:"
            });
            for (name, run) in &jobs {
                ui.label(format!("• {name}{}", if *run { ": running" } else { ": connected" }));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, true, "Keep SlicerCam open").clicked() {
                    answer = Some(false);
                }
                if ui.button("Quit anyway").clicked() {
                    answer = Some(true);
                }
            });
        });
        match answer {
            Some(true) => {
                (self.quitting, self.quit_ok) = (false, true);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(false) => self.quitting = false,
            None => {}
        }
    }
}

/// A job at a glance: what its tab and the overview show.
pub(crate) struct Status {
    pub title: String,
    pub machine: String,
    pub busy: Busy,
    /// The machine's own word for its state ("Run", "Hold:0", "Alarm"), or gSender's.
    pub state: String,
    /// Lines sent of the program running.
    pub lines: Option<(usize, usize)>,
    /// The next program to send, of how many.
    pub program: (usize, usize),
    pub hold: bool,
    /// An alarm, a door open, or a program stopped by an error.
    pub attention: bool,
    /// Holding and resuming go over this job's own connection.
    pub hold_ok: bool,
}

impl Status {
    pub fn colour(&self) -> egui::Color32 {
        if self.attention {
            theme::err()
        } else if self.hold {
            theme::warn()
        } else {
            match self.busy {
                Busy::Running => theme::accent(),
                Busy::Connected => theme::ok(),
                Busy::Working => theme::warn(),
                Busy::Idle => theme::muted(),
            }
        }
    }

    fn percent(&self) -> String {
        self.lines.map_or(String::new(), |(d, t)| format!(" {:.0}%", 100.0 * d as f64 / t.max(1) as f64))
    }

    /// For the tab: a word or two.
    pub fn short(&self) -> String {
        let word = self.state.split(':').next().unwrap_or("").to_string();
        match self.busy {
            _ if self.attention => if word.is_empty() { "stopped".into() } else { word },
            Busy::Running => format!("{}{}", if word.is_empty() { "Run" } else { &word }, self.percent()),
            Busy::Connected => if word.is_empty() { "connected".into() } else { word },
            Busy::Working => "working".into(),
            Busy::Idle => String::new(),
        }
    }

    /// For the overview: a sentence.
    pub fn long(&self) -> String {
        match self.busy {
            Busy::Idle => "not connected".into(),
            Busy::Working => "calculating toolpaths or opening".into(),
            _ if self.state.is_empty() => "connected".into(),
            _ => format!("{}{}", self.state, self.percent()),
        }
    }

    /// For the tab's hover.
    pub fn detail(&self) -> String {
        let mut s = format!("{} on {}: {}", self.title, self.machine, self.long());
        if let Some((d, t)) = self.lines {
            s += &format!("\n{d} / {t} lines");
        }
        if self.program.1 > 0 {
            s += &format!("\n{} programs, next {}", self.program.1, (self.program.0 + 1).min(self.program.1));
        }
        s
    }
}

fn job_title(project: &Option<std::path::PathBuf>, model: &Option<std::path::PathBuf>) -> String {
    project.as_ref().and_then(|p| p.file_stem()).or_else(|| model.as_ref().and_then(|p| p.file_stem())).map_or("New job".to_string(), |s| s.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each tab keeps its own job: switching trades them whole, and jobs behind can be worked
    /// on in place.
    #[test]
    fn tabs_keep_their_own_jobs() {
        let mut a = App::default();
        a.ops.push(Op::new(cam::OpKind::Rough, "6mm"));
        a.project_path = Some("one.scjob".into());
        a.new_tab();
        assert_eq!((a.front, a.jobs.len()), (1, 2));
        assert!(a.ops.is_empty() && a.title() == "New job", "a new tab starts empty");
        assert_ne!(a.recovery, crate::recovery_file(), "and auto-saves somewhere of its own");
        a.project_path = Some("two.scjob".into());
        a.switch_to(0);
        assert_eq!((a.title(), a.ops.len()), ("one".to_string(), 1));
        assert_eq!(a.with_job(1, |b| b.title()), "two");
        assert_eq!(a.title(), "one", "the job in front is back after");
        a.close_tab(0);
        assert_eq!((a.front, a.jobs.len(), a.title()), (0, 1, "two".to_string()));
        a.close_tab(0);
        assert_eq!((a.jobs.len(), a.title()), (1, "New job".to_string()), "the last tab empties");
    }

    /// A tab says where its job has got to in a word or two, in its own colour.
    #[test]
    fn tabs_say_where_their_jobs_are() {
        let st = |busy, state: &str, lines| Status { title: "t".into(), machine: "m".into(), busy, state: state.into(), lines, program: (1, 3), hold: state.starts_with("Hold"), attention: state.starts_with("Alarm"), hold_ok: true };
        assert_eq!(st(Busy::Running, "Run", Some((42, 100))).short(), "Run 42%");
        assert_eq!(st(Busy::Running, "Hold:0", Some((50, 100))).short(), "Hold 50%");
        assert_eq!(st(Busy::Running, "Hold:0", Some((50, 100))).colour(), theme::warn());
        let alarm = st(Busy::Connected, "Alarm:1", None);
        assert_eq!((alarm.short(), alarm.colour()), ("Alarm".to_string(), theme::err()));
        assert_eq!(st(Busy::Connected, "Idle", None).short(), "Idle");
        assert_eq!(st(Busy::Idle, "", None).short(), "");
        assert!(st(Busy::Running, "Run", Some((1, 4))).detail().contains("1 / 4 lines"));
    }
}
