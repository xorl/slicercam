//! The Device page: machines and their connection, live control (position, jogging, the job),
//! a step-by-step setup wizard, the network camera, diagnostics and firmware settings.

use crate::camera;
use crate::sender::{self, Firmware, Link, Target};
use crate::theme::{self, Icon};
use crate::tools::{Conn, Machine};
use crate::{App, Tab, num, view};
use egui::{Color32, Panel, Stroke, vec2};
use solidcraft_viewport::{Rgb, Scene, SceneLine, SceneMesh};
use solidcraft_viewport::vec::Bounds;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Page {
    #[default]
    Control,
    Wizard,
    Camera,
    Diagnostics,
    Firmware,
}

/// Answers from work done off the UI thread.
pub enum Busy {
    Found(Result<Vec<String>, String>),
    Uri(Result<String, String>),
}

pub struct DevState {
    pub page: Page,
    pub step: usize,
    pub stream: Option<camera::Stream>,
    pub stream_err: Option<String>,
    pub show_url: bool,
    pub onvif_user: String,
    pub onvif_pass: String,
    pub found: Vec<String>,
    pub busy: Option<Receiver<Busy>>,
    pub view: view::View,
    /// What the monitor scene was built from: the job's move count and the tool's position.
    built: (usize, [f64; 3]),
    built_at: Option<std::time::Instant>,
    pub fit: bool,
    pub inset: bool,
    /// The last work offset the controller reported.
    pub wco: [f64; 3],
    pub jog_feed: f64,
    pub settings: Vec<(String, String)>,
    /// The line to resume a stopped job from, as the user set it.
    pub resume_line: Option<usize>,
}

impl Default for DevState {
    fn default() -> Self {
        DevState {
            page: Page::Control,
            step: 0,
            stream: None,
            stream_err: None,
            show_url: false,
            onvif_user: String::new(),
            onvif_pass: String::new(),
            found: Vec::new(),
            busy: None,
            view: view::View::default(),
            built: (usize::MAX, [f64::NAN; 3]),
            built_at: None,
            fit: true,
            inset: true,
            wco: [0.0; 3],
            jog_feed: 1000.0,
            settings: Vec::new(),
            resume_line: None,
        }
    }
}

/// A GRBL / FluidNC status report, taken apart.
#[derive(Default, Debug, PartialEq)]
pub struct Status {
    pub state: String,
    pub mpos: Option<[f64; 3]>,
    pub wpos: Option<[f64; 3]>,
    pub wco: Option<[f64; 3]>,
    pub feed: Option<f64>,
    pub speed: Option<f64>,
    pub pins: String,
    pub ov: Option<[u32; 3]>,
    pub line: Option<u64>,
}

fn three(s: &str) -> Option<[f64; 3]> {
    let v: Vec<f64> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (v.len() >= 3).then(|| [v[0], v[1], v[2]])
}

pub fn parse(status: &str) -> Status {
    let mut st = Status::default();
    let body = status.trim().trim_start_matches('<').trim_end_matches('>');
    let mut parts = body.split('|');
    st.state = parts.next().unwrap_or("").to_string();
    for p in parts {
        let Some((k, v)) = p.split_once(':') else { continue };
        match k {
            "MPos" => st.mpos = three(v),
            "WPos" => st.wpos = three(v),
            "WCO" => st.wco = three(v),
            "FS" | "F" => {
                let mut it = v.split(',').map(|x| x.parse::<f64>().ok());
                st.feed = it.next().flatten();
                st.speed = it.next().flatten();
            }
            "Pn" => st.pins = v.to_string(),
            "Ov" => {
                let o: Vec<u32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                st.ov = (o.len() >= 3).then(|| [o[0], o[1], o[2]]);
            }
            "Ln" => st.line = v.parse().ok(),
            _ => {}
        }
    }
    st
}

/// What a GRBL alarm number means, in short.
fn alarm_text(code: &str) -> &'static str {
    match code.trim() {
        "1" => "Hard limit hit: the machine position is lost. Home it again.",
        "2" => "The move would go past the soft limits.",
        "3" => "Reset while moving: the position may be lost. Home it again.",
        "4" => "The probe was already touching before probing.",
        "5" => "The probe never touched within its travel.",
        "6" => "Homing was reset part-way.",
        "7" => "A door opened during homing.",
        "8" => "Homing could not pull off the switch.",
        "9" => "Homing could not find the switch.",
        "10" => "Homing: the second switch of a dual axis was not found.",
        _ => "See the controller's documentation.",
    }
}

/// What common GRBL settings do, in short.
fn setting_text(key: &str) -> &'static str {
    match key {
        "$0" => "Step pulse, µs",
        "$1" => "Step idle delay, ms",
        "$2" => "Step pulse invert, mask",
        "$3" => "Direction invert, mask",
        "$4" => "Step enable invert",
        "$5" => "Limit pins invert",
        "$6" => "Probe pin invert",
        "$10" => "Status report options, mask",
        "$11" => "Junction deviation, mm",
        "$12" => "Arc tolerance, mm",
        "$13" => "Report in inches",
        "$20" => "Soft limits",
        "$21" => "Hard limits",
        "$22" => "Homing cycle",
        "$23" => "Homing direction invert, mask",
        "$24" => "Homing locate feed, mm/min",
        "$25" => "Homing search seek, mm/min",
        "$26" => "Homing switch debounce, ms",
        "$27" => "Homing switch pull-off, mm",
        "$30" => "Maximum spindle speed, rpm",
        "$31" => "Minimum spindle speed, rpm",
        "$32" => "Laser mode",
        "$100" => "X steps/mm",
        "$101" => "Y steps/mm",
        "$102" => "Z steps/mm",
        "$110" => "X max rate, mm/min",
        "$111" => "Y max rate, mm/min",
        "$112" => "Z max rate, mm/min",
        "$120" => "X acceleration, mm/s²",
        "$121" => "Y acceleration, mm/s²",
        "$122" => "Z acceleration, mm/s²",
        "$130" => "X max travel, mm",
        "$131" => "Y max travel, mm",
        "$132" => "Z max travel, mm",
        _ => "",
    }
}

impl App {
    pub(crate) fn device_page(&mut self, ui: &mut egui::Ui) {
        self.poll_busy();
        let ctx = ui.ctx().clone();
        if let Some(s) = &mut self.dev.stream
            && let Some(e) = s.update(&ctx)
        {
            (self.dev.stream_err, self.dev.stream) = (Some(e), None);
        }
        Panel::left("dev nav").exact_size(270.0).resizable(false).show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.dev_nav(ui)));
        let m = self.machine().clone();
        // Through another sender the machine is that sender's to drive; the camera is this app's own.
        if m.conn.through_sender() {
            egui::CentralPanel::default().show(ui, |ui| {
                if self.dev.page == Page::Camera {
                    egui::ScrollArea::vertical().show(ui, |ui| self.camera_page(ui));
                } else if m.conn == Conn::NcSender {
                    self.ncsender_ui(ui, &m);
                } else {
                    self.gsender_ui(ui, &m);
                }
            });
            return;
        }
        let alive = self.link.as_ref().is_some_and(|l| l.machine.lock().is_ok_and(|m| m.connected));
        if self.link.is_some() && !alive {
            self.link = None;
            self.error = Some("the machine disconnected".into());
        }
        match self.dev.page {
            Page::Control | Page::Wizard => {
                Panel::right("dev control").exact_size(340.0).resizable(false).show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.control_column(ui)));
                if self.dev.page == Page::Control {
                    Panel::bottom("job card").exact_size(150.0).resizable(false).show(ui, |ui| self.job_card(ui));
                    egui::CentralPanel::no_frame().show(ui, |ui| self.monitor(ui));
                } else {
                    egui::CentralPanel::default().show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.wizard(ui)));
                }
            }
            Page::Camera => {
                egui::CentralPanel::default().show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.camera_page(ui)));
            }
            Page::Diagnostics => {
                egui::CentralPanel::default().show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.diagnostics(ui)));
            }
            Page::Firmware => {
                egui::CentralPanel::default().show(ui, |ui| self.firmware_page(ui));
            }
        }
    }

    fn poll_busy(&mut self) {
        let Some(rx) = &self.dev.busy else { return };
        match rx.try_recv() {
            Ok(Busy::Found(Ok(f))) => {
                if f.is_empty() {
                    self.note = Some("no ONVIF camera answered on this network".into());
                }
                (self.dev.found, self.dev.busy) = (f, None);
            }
            Ok(Busy::Found(Err(e))) | Ok(Busy::Uri(Err(e))) => (self.error, self.dev.busy) = (Some(format!("Camera: {e}")), None),
            Ok(Busy::Uri(Ok(uri))) => {
                self.machines[self.current].camera = uri;
                self.dev.busy = None;
                self.start_stream();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(_) => self.dev.busy = None,
        }
    }

    fn start_stream(&mut self) {
        let url = self.machine().camera.trim().to_string();
        if url.is_empty() {
            return;
        }
        match camera::Stream::open(&self.settings.ffmpeg, &url) {
            Ok(s) => (self.dev.stream, self.dev.stream_err) = (Some(s), None),
            Err(e) => self.dev.stream_err = Some(e),
        }
    }

    fn connect(&mut self) {
        let m = self.machine().clone();
        if let Some(other) = self.machine_taken() {
            return self.error = Some(format!("{} is already connected for the job {other}: one machine runs one job at a time. Pick another machine for this job, or disconnect it there", m.name));
        }
        let target = if m.conn == Conn::Wifi { Target::Tcp(m.host.clone()) } else { Target::Serial { port: m.port.clone(), baud: m.baud } };
        match Link::open(&target, m.rx_buffer) {
            Ok(l) => {
                (self.link, self.error, self.dev.fit) = (Some(l), None, true);
                self.say(crate::Level::Info, format!("connected to {}", m.name));
            }
            Err(e) => self.error = Some(format!("Could not connect: {e}")),
        }
    }

    fn dev_nav(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.heading("Machines");
        let connected = self.link.is_some();
        for i in 0..self.machines.len() {
            let on = i == self.current;
            let name = self.machines[i].name.clone();
            let fw = match self.machines[i].firmware {
                Firmware::Grbl => "GRBL",
                Firmware::FluidNc => "FluidNC",
            };
            let r = ui.add_enabled(!connected || on, egui::Button::selectable(on, format!("{name}   ·  {fw}")).min_size(vec2(ui.available_width(), 28.0)));
            if r.clicked() {
                self.current = i;
            }
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_machine).hint_text("New machine name").desired_width(150.0));
            let name = self.new_machine.trim().to_string();
            if ui.add_enabled(!name.is_empty() && !self.machines.iter().any(|m| m.name == name), egui::Button::new("Add")).clicked() {
                self.machines.push(Machine::new(&name));
                self.current = self.machines.len() - 1;
                self.new_machine.clear();
            }
        });
        if self.machines.len() > 1 && !connected && ui.small_button(format!("Delete {}", self.machine().name)).clicked() {
            let names: Vec<String> = self.machines.iter().map(|m| m.name.clone()).collect();
            let gone = self.machines.remove(self.current);
            self.reindex_jobs(&names);
            let _ = crate::tools::delete(&gone.name);
            self.current = 0;
            self.saved = serde_json::to_vec(self.machine()).unwrap_or_default();
        }
        ui.separator();
        // connection
        let m = &mut self.machines[self.current];
        egui::CollapsingHeader::new(egui::RichText::new("Machine and connection").strong()).default_open(!connected).show(ui, |ui| {
            ui.add_enabled_ui(!connected, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut m.firmware, Firmware::Grbl, "GRBL");
                    ui.selectable_value(&mut m.firmware, Firmware::FluidNc, "FluidNC");
                });
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut m.conn, Conn::Serial, "USB");
                    if m.firmware == Firmware::FluidNc {
                        ui.selectable_value(&mut m.conn, Conn::Wifi, "WiFi");
                    }
                    ui.selectable_value(&mut m.conn, Conn::GSender, "gSender");
                    ui.selectable_value(&mut m.conn, Conn::NcSender, "ncSender");
                });
                if m.conn == Conn::Wifi && m.firmware != Firmware::FluidNc {
                    m.conn = Conn::Serial;
                }
                match m.conn {
                    Conn::Serial => {
                        let ports: Vec<String> = serialport::available_ports().unwrap_or_default().into_iter().map(|p| p.port_name).collect();
                        egui::ComboBox::from_label("Port").selected_text(if m.port.is_empty() { "choose…" } else { &m.port }).show_ui(ui, |ui| {
                            for p in ports {
                                ui.selectable_value(&mut m.port, p.clone(), p);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Baud");
                            ui.add(egui::DragValue::new(&mut m.baud));
                        });
                    }
                    Conn::Wifi | Conn::GSender | Conn::NcSender => {
                        let (label, hint) = match m.conn {
                            Conn::Wifi => ("Host", "fluidnc.local"),
                            Conn::GSender => ("gSender at", "192.168.1.20:8000"),
                            _ => ("ncSender at", "192.168.1.20:8090"),
                        };
                        ui.horizontal(|ui| {
                            ui.label(label);
                            ui.add(egui::TextEdit::singleline(&mut m.host).hint_text(hint).desired_width(140.0));
                        });
                    }
                }
                if !m.conn.through_sender() {
                    ui.horizontal(|ui| {
                        ui.label("RX buffer");
                        ui.add(egui::DragValue::new(&mut m.rx_buffer).range(16..=4096).suffix(" B"));
                    });
                }
                num(ui, "Travel X", &mut m.travel[0], 1.0..=5000.0, " mm");
                num(ui, "Travel Y", &mut m.travel[1], 1.0..=5000.0, " mm");
                num(ui, "Travel Z", &mut m.travel[2], 1.0..=1000.0, " mm");
                num(ui, "Max spindle", &mut m.max_rpm, 0.0..=100000.0, " rpm");
                num(ui, "Rapid rate", &mut m.rapid_rate, 10.0..=50000.0, " mm/min");
            });
        });
        // Save works with or without a connection: settings are kept as they change too.
        let saved = serde_json::to_vec(self.machine()).unwrap_or_default() == self.saved;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Save").on_hover_text("Save this machine's settings now. They are also saved as you change them, connected or not.").clicked() {
                self.save_machine_now();
            }
            if saved {
                ui.small("All changes saved");
            } else {
                ui.colored_label(theme::warn(), "Not saved yet");
            }
        });
        let conn = self.machine().conn;
        if !conn.through_sender() {
            ui.add_space(4.0);
            if connected {
                if theme::wide(ui, true, "Disconnect").clicked() {
                    self.link = None;
                }
            } else if theme::primary_wide(ui, true, "Connect").clicked() {
                self.connect();
            }
        }
        ui.separator();
        // Through another sender, that sender jogs, zeroes and talks to the firmware: only its own
        // page and the camera here.
        let pages: &[(Page, Icon, &str)] = if conn == Conn::GSender {
            &[(Page::Control, Icon::Move, "gSender"), (Page::Camera, Icon::Camera, "Camera")]
        } else if conn == Conn::NcSender {
            &[(Page::Control, Icon::Move, "ncSender"), (Page::Camera, Icon::Camera, "Camera")]
        } else {
            &[
                (Page::Control, Icon::Move, "Jog and zero"),
                (Page::Wizard, Icon::Setup, "Zeroing guide"),
                (Page::Camera, Icon::Camera, "Camera"),
                (Page::Diagnostics, Icon::Log, "Diagnostics"),
                (Page::Firmware, Icon::Gear, "Firmware settings"),
            ]
        };
        let gsender = conn.through_sender();
        for &(page, icon, label) in pages {
            let on = self.dev.page == page || (gsender && page == Page::Control && self.dev.page != Page::Camera);
            let r = ui.add(egui::Button::selectable(on, format!("      {label}")).min_size(vec2(ui.available_width(), 30.0)));
            theme::draw(ui.painter(), egui::Rect::from_center_size(r.rect.left_center() + vec2(16.0, 0.0), vec2(15.0, 15.0)), icon, if on { theme::on_accent() } else { theme::muted() });
            if r.clicked() {
                self.dev.page = page;
            }
        }
    }

    fn gsender_ui(&mut self, ui: &mut egui::Ui, m: &Machine) {
        ui.heading("gSender");
        ui.small("In gSender: turn on Remote Mode and connect to the machine. The job goes over with M6 tool changes, and you run it from gSender.");
        let g = self.gwatch.as_ref().map(|w| w.state());
        match &g {
            None => {
                if theme::primary(ui, !m.host.trim().is_empty(), "Connect to gSender").clicked() {
                    match self.machine_taken() {
                        Some(other) => self.error = Some(format!("{} is already connected for the job {other}: one machine runs one job at a time", m.name)),
                        None => self.gwatch = Some(sender::GWatch::start(m.host.trim())),
                    }
                }
            }
            Some(g) => {
                if !g.connected {
                    match &g.error {
                        Some(e) => {
                            ui.colored_label(theme::err(), e);
                        }
                        None => {
                            ui.label("Connecting to gSender…");
                        }
                    }
                } else if let Some(port) = &g.port {
                    ui.label(format!("gSender has the machine on {port}"));
                    ui.label(format!("Job: {}   Machine: {}", g.workflow, if g.active.is_empty() { "?" } else { &g.active }));
                    if g.workflow != "idle"
                        && let Some(w) = &self.gwatch
                    {
                        ui.horizontal(|ui| {
                            if g.workflow == "paused" {
                                if ui.button("Resume").clicked() {
                                    w.job("gcode:resume");
                                }
                            } else if ui.button("Pause").clicked() {
                                w.job("gcode:pause");
                            }
                            if ui.button("Stop job").on_hover_text("Ends the job in gSender, as its own Stop button does").clicked() {
                                w.job("gcode:stop");
                            }
                        });
                    }
                } else {
                    ui.colored_label(theme::warn(), "gSender is up but has no machine connected: connect it in gSender");
                }
                if ui.button(if g.connected { "Disconnect" } else { "Retry" }).clicked() {
                    self.gwatch = (!g.connected).then(|| sender::GWatch::start(m.host.trim()));
                }
            }
        }
        let idle = g.as_ref().is_some_and(|g| g.idle());
        let send = ui.add_enabled(self.sliced.is_some() && idle, egui::Button::new("Send job to gSender"));
        let send = if !idle { send.on_disabled_hover_text("Connect to gSender first; it must have the machine connected, with no job running or paused") } else { send };
        if send.clicked()
            && let (Some(s), Some(g)) = (&self.sliced, &g)
        {
            let name = format!("{}.nc", self.model.as_ref().map_or("job", |m| &m.name));
            self.note = Some(match sender::gsender_upload(m.host.trim(), &name, &s.m6, g.port.as_deref()) {
                Ok(port) => format!("Loaded {name} into gSender ({port})"),
                Err(e) => e,
            });
        }
    }

    fn ncsender_ui(&mut self, ui: &mut egui::Ui, m: &Machine) {
        ui.heading("ncSender");
        ui.small("In ncSender: turn on remote control and connect to the machine. The job goes over with M6 tool changes; start it here or in ncSender.");
        let g = self.ncwatch.as_ref().map(|w| w.state());
        match &g {
            None => {
                if theme::primary(ui, !m.host.trim().is_empty(), "Connect to ncSender").clicked() {
                    match self.machine_taken() {
                        Some(other) => self.error = Some(format!("{} is already connected for the job {other}: one machine runs one job at a time", m.name)),
                        None => self.ncwatch = Some(crate::ncsender::NcWatch::start(m.host.trim())),
                    }
                }
            }
            Some(g) => {
                if !g.connected {
                    match &g.error {
                        Some(e) => {
                            ui.colored_label(theme::err(), e);
                        }
                        None => {
                            ui.label("Connecting to ncSender…");
                        }
                    }
                } else {
                    ui.label(format!("Machine: {}", if g.status.is_empty() { "?" } else { &g.status }));
                    if let Some(j) = &g.job {
                        let left = j.remaining_s.map(|s| format!(", about {} min left", (s / 60.0).ceil() as u64)).unwrap_or_default();
                        ui.label(format!("Job: {}  {}, line {} of {}{left}", j.file, j.status, j.line, j.total));
                    }
                    if let Some(e) = &g.error {
                        ui.colored_label(theme::err(), e);
                    }
                    if g.running()
                        && let Some(w) = &self.ncwatch
                    {
                        ui.horizontal(|ui| {
                            if g.status.to_lowercase().starts_with("hold") {
                                if ui.button("Resume").clicked() {
                                    w.realtime(b'~');
                                }
                            } else if ui.button("Hold").clicked() {
                                w.realtime(b'!');
                            }
                            if ui.button("Stop job").on_hover_text("Ends the job in ncSender").clicked() {
                                w.end();
                            }
                        });
                    }
                }
                if ui.button(if g.connected { "Disconnect" } else { "Retry" }).clicked() {
                    self.ncwatch = (!g.connected).then(|| crate::ncsender::NcWatch::start(m.host.trim()));
                }
            }
        }
        let idle = g.as_ref().is_some_and(|g| g.idle());
        let name = format!("{}.nc", self.model.as_ref().map_or("job", |m| &m.name));
        ui.horizontal(|ui| {
            let send = ui.add_enabled(self.sliced.is_some() && idle, egui::Button::new("Send job to ncSender"));
            let send = if !idle { send.on_disabled_hover_text("Connect to ncSender first; the machine must be idle, with no job running") } else { send };
            if send.clicked()
                && let (Some(s), Some(w)) = (&self.sliced, &self.ncwatch)
            {
                w.send(&name, &s.m6);
            }
            if let Some(sent) = g.as_ref().and_then(|g| g.sent.clone())
                && theme::primary(ui, idle, &format!("Start {sent}")).on_hover_text("Starts the job in ncSender. Check the zero and the first tool first.").clicked()
                && let Some(w) = &self.ncwatch
            {
                w.run(&sent);
            }
        });
    }

    /// Position, jogging, zeroing and the console: beside the monitor and the wizard.
    fn control_column(&mut self, ui: &mut egui::Ui) {
        let Some(link) = &self.link else {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("Not connected").size(16.0));
                ui.weak("Connect on the left to jog the machine.");
            });
            return;
        };
        let raw = link.machine.lock().map(|m| m.status.clone()).unwrap_or_default();
        let st = parse(&raw);
        if let Some(w) = st.wco {
            self.dev.wco = w;
        }
        let wco = self.dev.wco;
        let work = st.wpos.or(st.mpos.map(|m| [m[0] - wco[0], m[1] - wco[1], m[2] - wco[2]]));
        let mach = st.mpos.or(st.wpos.map(|w| [w[0] + wco[0], w[1] + wco[1], w[2] + wco[2]]));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let colour = match st.state.split(':').next().unwrap_or("") {
                "Idle" => theme::ok(),
                "Run" | "Jog" | "Home" => theme::accent(),
                "Hold" | "Door" | "Check" => theme::warn(),
                "Alarm" => theme::err(),
                _ => theme::muted(),
            };
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 6.0, colour);
            ui.label(egui::RichText::new(if st.state.is_empty() { "…" } else { &st.state }).size(16.0).strong());
            if let (Some(f), Some(s)) = (st.feed, st.speed) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak(format!("F {f:.0} · S {s:.0}"));
                });
            }
        });
        if st.state.starts_with("Alarm") {
            ui.colored_label(theme::err(), "In alarm: home the machine, or unlock it if you know where it is.");
        }
        // readout
        egui::Frame::new().fill(theme::or_light(Color32::from_rgb(246, 247, 249), |p| p.field)).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
            egui::Grid::new("dro").num_columns(4).spacing(vec2(14.0, 2.0)).show(ui, |ui| {
                ui.label("");
                for (k, a) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.label(egui::RichText::new(*a).strong().color([Color32::from_rgb(220, 60, 60), Color32::from_rgb(40, 170, 70), Color32::from_rgb(40, 100, 230)][k]));
                }
                ui.end_row();
                ui.weak("Work");
                for k in 0..3 {
                    ui.label(egui::RichText::new(work.map_or("–".into(), |p| format!("{:.3}", p[k]))).monospace().size(16.0));
                }
                ui.end_row();
                ui.weak("Machine");
                for k in 0..3 {
                    ui.label(egui::RichText::new(mach.map_or("–".into(), |p| format!("{:.3}", p[k]))).monospace().small());
                }
                ui.end_row();
            });
        });
        ui.horizontal(|ui| {
            for (label, cmd) in [("Zero X", "G10 L20 P1 X0"), ("Zero Y", "G10 L20 P1 Y0"), ("Zero Z", "G10 L20 P1 Z0"), ("Zero all", "G10 L20 P1 X0 Y0 Z0")] {
                if ui.small_button(label).clicked() {
                    link.send(cmd);
                }
            }
        });
        theme::section(ui, "Jog");
        ui.horizontal(|ui| {
            ui.label("Step");
            for s in [0.01, 0.1, 1.0, 10.0] {
                ui.selectable_value(&mut self.jog_step, s, format!("{s}"));
            }
            ui.label("mm");
        });
        ui.horizontal(|ui| {
            ui.label("Feed");
            for f in [100.0, 500.0, 1000.0, 3000.0] {
                ui.selectable_value(&mut self.dev.jog_feed, f, format!("{f:.0}"));
            }
        });
        let (step, feed) = (self.jog_step, self.dev.jog_feed);
        let jog = |axis: &str, sign: f64| format!("$J=G91 G21 {axis}{:.3} F{feed:.0}", sign * step);
        ui.horizontal(|ui| {
            egui::Grid::new("jog xy").spacing(vec2(4.0, 4.0)).show(ui, |ui| {
                let b = |ui: &mut egui::Ui, t: &str| ui.add(egui::Button::new(egui::RichText::new(t).strong()).min_size(vec2(44.0, 40.0)));
                ui.label("");
                if b(ui, "Y+").clicked() {
                    link.send(jog("Y", 1.0));
                }
                ui.label("");
                ui.end_row();
                if b(ui, "X−").clicked() {
                    link.send(jog("X", -1.0));
                }
                if b(ui, "XY0").on_hover_text("Go to work zero in X and Y (at a safe height first)").clicked() {
                    link.send("G91 G0 Z5");
                    link.send("G90 G0 X0 Y0");
                }
                if b(ui, "X+").clicked() {
                    link.send(jog("X", 1.0));
                }
                ui.end_row();
                ui.label("");
                if b(ui, "Y−").clicked() {
                    link.send(jog("Y", -1.0));
                }
                ui.label("");
                ui.end_row();
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                let b = |ui: &mut egui::Ui, t: &str| ui.add(egui::Button::new(egui::RichText::new(t).strong()).min_size(vec2(44.0, 40.0)));
                if b(ui, "Z+").clicked() {
                    link.send(jog("Z", 1.0));
                }
                ui.add_space(44.0);
                if b(ui, "Z−").clicked() {
                    link.send(jog("Z", -1.0));
                }
            });
        });
        if ui.small_button("Stop jogging").clicked() {
            link.realtime(0x85);
        }
        theme::section(ui, "Machine");
        ui.horizontal_wrapped(|ui| {
            for (label, cmd) in [("Home", "$H"), ("Unlock", "$X")] {
                if ui.button(label).clicked() {
                    link.send(cmd);
                }
            }
            for (label, byte) in [("Hold", b'!'), ("Resume", b'~'), ("Reset", 0x18)] {
                if ui.button(label).clicked() {
                    link.realtime(byte);
                }
            }
        });
        theme::section(ui, "Probe Z with a touch plate");
        let mut plate = self.machine().probe_plate;
        crate::opt(ui, "Plate thickness", &mut plate, None, " mm");
        if plate != self.machine().probe_plate {
            self.machines[self.current].probe_plate = plate;
        }
        let link = self.link.as_ref().expect("checked above");
        let probe = ui.add_enabled(plate.is_some(), egui::Button::new("Probe and set Z zero")).on_hover_text("Moves down until the tool touches the plate (at most 25 mm), sets Z zero on the work under the plate, and lifts 5 mm");
        if probe.clicked()
            && let Some(t) = plate
        {
            link.send("G91 G38.2 Z-25 F100");
            link.send(format!("G10 L20 P1 Z{t:.3}"));
            link.send("G91 G0 Z5");
            link.send("G90");
        }
        ui.small("Put the plate on the stock top under the tool, and its clip on the tool, before probing.");
        theme::section(ui, "Console");
        self.console_ui(ui);
    }

    pub(crate) fn console_ui(&mut self, ui: &mut egui::Ui) {
        let Some(link) = &self.link else { return };
        let input = ui.add(egui::TextEdit::singleline(&mut self.console).hint_text("G-code or $ command, Enter to send").desired_width(f32::INFINITY));
        if input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.console.trim().is_empty() {
            link.send(std::mem::take(&mut self.console).trim());
            input.request_focus();
        }
        egui::Frame::new().fill(Color32::from_rgb(28, 30, 36)).corner_radius(6.0).inner_margin(6.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("console").stick_to_bottom(true).max_height(200.0).auto_shrink([false, false]).show(ui, |ui| {
                let st = link.machine.lock().unwrap_or_else(|e| e.into_inner());
                for l in &st.log {
                    let c = if l.starts_with('>') {
                        Color32::from_rgb(140, 180, 255)
                    } else if l.starts_with("ALARM") || l.contains("error") {
                        Color32::from_rgb(255, 120, 110)
                    } else {
                        Color32::from_rgb(215, 218, 224)
                    };
                    ui.label(egui::RichText::new(l).monospace().small().color(c));
                }
            });
        });
    }

    /// The job's toolpath with the tool where the machine says it is; the camera in a corner.
    fn monitor(&mut self, ui: &mut egui::Ui) {
        let pos = self.link.as_ref().map(|l| l.machine.lock().map(|m| m.status.clone()).unwrap_or_default()).map(|s| {
            let st = parse(&s);
            let wco = self.dev.wco;
            st.wpos.or(st.mpos.map(|m| [m[0] - wco[0], m[1] - wco[1], m[2] - wco[2]])).unwrap_or([0.0, 0.0, 10.0])
        });
        let n = self.sliced.as_ref().map_or(0, |s| s.moves.len());
        let p = pos.unwrap_or([f64::NAN; 3]);
        let moved = self.dev.built.0 != n || (0..3).any(|k| (self.dev.built.1[k] - p[k]).abs() > 0.005 || self.dev.built.1[k].is_nan() != p[k].is_nan());
        let due = self.dev.built_at.is_none_or(|t| t.elapsed().as_millis() > 100);
        if moved && due {
            self.dev.built = (n, p);
            self.dev.built_at = Some(std::time::Instant::now());
            let mut scene = Scene::default();
            let line = |points, color, width| SceneLine { points, color, alpha: 1.0, width, on_top: false, motion_slot: 0 };
            let [sx, sy, sz] = self.stock.size;
            for l in view::box_lines([0.0, 0.0, -sz], [sx, sy, 0.0]) {
                scene.lines.push(line(l, Rgb(150, 150, 160), 1.0));
            }
            if let Some(s) = &self.sliced {
                // one polyline per run of cuts: a rapid ends a run
                let mut run = Vec::new();
                for w in s.moves.windows(2) {
                    if w[1].rapid {
                        if run.len() > 1 {
                            scene.lines.push(line(std::mem::take(&mut run), Rgb(60, 160, 90), 1.2));
                        }
                        run.clear();
                    } else {
                        if run.is_empty() {
                            run.push(view::v(w[0].p));
                        }
                        run.push(view::v(w[1].p));
                    }
                }
                if run.len() > 1 {
                    scene.lines.push(line(run, Rgb(60, 160, 90), 1.2));
                }
            }
            if pos.is_some() {
                scene.meshes.push(SceneMesh::solid(Arc::new(crate::sim::tool_mesh(p, 3.175, 40.0)), Rgb(52, 150, 142)));
            }
            let bounds = Bounds { min: view::v([0.0, 0.0, -sz]), max: view::v([sx, sy, 20.0]) };
            self.dev.view.set_scene(&scene, bounds, std::mem::take(&mut self.dev.fit));
        }
        let rect = ui.available_rect_before_wrap();
        self.dev.view.ui(ui);
        if self.sliced.is_none() {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Generate a job's toolpaths on the Prepare tab to see it here", egui::FontId::proportional(14.0), theme::muted());
        }
        // camera inset
        if let Some(t) = self.dev.stream.as_ref().and_then(|s| s.texture.as_ref())
            && self.dev.inset
        {
            let r = egui::Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(320.0, 180.0));
            ui.painter().rect_filled(r.expand(3.0), 8.0, Color32::from_rgb(20, 20, 24));
            ui.put(r, egui::Image::new(t).fit_to_exact_size(r.size()).corner_radius(6.0));
        }
        let toggle = egui::Rect::from_min_size(egui::pos2(rect.right() - 40.0, rect.top() + 10.0), vec2(28.0, 28.0));
        let r = ui.interact(toggle, egui::Id::unique("inset toggle"), egui::Sense::click());
        ui.painter().rect_filled(toggle, 6.0, if r.hovered() { theme::accent_soft() } else { theme::panel() });
        theme::draw(ui.painter(), toggle.shrink(6.0), Icon::Camera, if self.dev.inset { theme::accent() } else { theme::muted() });
        if r.on_hover_text("Show the camera").clicked() {
            self.dev.inset = !self.dev.inset;
            if self.dev.stream.is_none() && self.dev.inset {
                if self.machine().camera.trim().is_empty() {
                    self.dev.page = Page::Camera;
                } else {
                    self.start_stream();
                }
            }
        }
    }

    /// The job: what runs next, progress, start/pause/stop, and tool changes.
    fn job_card(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let name = self.model.as_ref().map_or("No job".to_string(), |m| m.name.clone());
            ui.heading(name);
            if let Some(s) = &self.sliced {
                let (_, _, min) = crate::cam::stats(&s.moves, &s.passes, self.machine().rapid_rate);
                ui.weak(format!("{} programs · about {}h {:02}m", s.split.len(), (min / 60.0) as u32, (min % 60.0).ceil() as u32));
            }
        });
        let Some(link) = &self.link else {
            ui.weak("Connect to the machine to run the job.");
            return;
        };
        let progress = link.machine.lock().map(|m| m.progress).unwrap_or(None);
        match (progress, &self.sliced) {
            (Some((done, total)), _) => {
                ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!("{done} / {total} lines")).desired_height(22.0));
            }
            (None, Some(s)) if self.next_program < s.split.len() => {
                let (tool, g) = &s.split[self.next_program];
                let n = self.next_program + 1;
                if let Some((k, u)) = s.ups.iter().enumerate().skip(1).find(|(_, u)| u.program == self.next_program) {
                    ui.colored_label(theme::warn(), format!("Setup {}, {}: {} Re-zero (index) X/Y on the stock's front-left corner as it now sits and Z on its top; put in {tool}.", k + 1, u.face.title().to_lowercase(), u.face.how()));
                } else if n > 1 {
                    ui.colored_label(theme::warn(), format!("Tool change: put in {tool}, then zero Z."));
                } else {
                    ui.label(format!("Ready: program 1 of {}, {tool}", s.split.len()));
                }
                let label = if n == 1 { format!("Start with {tool}") } else { format!("Continue with {tool}") };
                if theme::primary(ui, true, &label).clicked() {
                    link.stream(g);
                    self.next_program += 1;
                }
            }
            (None, Some(_)) => {
                ui.label("Job done.");
                if ui.button("Start again").clicked() {
                    self.next_program = 0;
                }
            }
            (None, None) => {
                ui.weak("Generate a job's toolpaths on the Prepare tab first.");
                if ui.button("Go to Prepare").clicked() {
                    self.tab = Tab::Cam;
                }
            }
        }
        let link = self.link.as_ref().expect("checked above");
        // After an error, alarm or stop: run the same program again from a line.
        let stopped = link.machine.lock().ok().and_then(|m| if m.progress.is_none() { m.stopped_at } else { None });
        if let (Some(at), Some(s)) = (stopped, &self.sliced)
            && let Some((tool, g)) = self.next_program.checked_sub(1).and_then(|i| s.split.get(i))
        {
            let line = self.dev.resume_line.get_or_insert(at);
            ui.horizontal(|ui| {
                ui.label(format!("Stopped in {tool}. Resume from line"));
                ui.add(egui::DragValue::new(line).range(1..=g.lines().count()));
            });
            ui.weak("Clear the cause first. The tool climbs to the job's safe height, goes over, spins up and plunges where that line starts.");
            if ui.button("Resume").clicked() {
                match link.stream_from(g, *line) {
                    Ok(()) => self.dev.resume_line = None,
                    Err(e) => self.error = Some(e),
                }
            }
        }
        let link = self.link.as_ref().expect("checked above");
        ui.horizontal(|ui| {
            for (icon, label, byte) in [(Icon::Pause, "Hold", b'!'), (Icon::Play, "Resume", b'~'), (Icon::Stop, "Stop (reset; drops the rest)", 0x18u8)] {
                if theme::icon_button(ui, icon, label).clicked() {
                    link.realtime(byte);
                }
            }
        });
    }

    /// Step by step: stock, origin, a check of the outline, then run.
    fn wizard(&mut self, ui: &mut egui::Ui) {
        const STEPS: [&str; 4] = ["Stock", "Origin", "Check", "Start"];
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (i, s) in STEPS.iter().enumerate() {
                let on = i == self.dev.step;
                let done = i < self.dev.step;
                let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
                ui.painter().circle_filled(r.center(), 12.0, if on || done { theme::accent() } else { theme::line() });
                if done {
                    // drawn: the bundled font has no tick mark
                    let c = r.center();
                    ui.painter().line(vec![c + vec2(-5.0, 0.0), c + vec2(-1.5, 4.0), c + vec2(5.5, -4.0)], egui::Stroke::new(2.0, theme::on_accent()));
                } else {
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, format!("{}", i + 1), egui::FontId::proportional(12.0), if on { theme::on_accent() } else { theme::muted() });
                }
                if resp.clicked() {
                    self.dev.step = i;
                }
                ui.label(egui::RichText::new(*s).strong().color(if on { theme::ink() } else { theme::muted() }));
                if i + 1 < STEPS.len() {
                    let (r, _) = ui.allocate_exact_size(vec2(40.0, 2.0), egui::Sense::hover());
                    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(2.0, theme::line()));
                }
            }
        });
        ui.separator();
        let [sx, sy, sz] = self.stock.size;
        let connected = self.link.is_some();
        match self.dev.step {
            0 => {
                ui.heading("Put the stock on the machine");
                ui.label(format!("Stock: {sx:.1} × {sy:.1} × {sz:.1} mm{}", if self.material.is_empty() { String::new() } else { format!(" of {}", self.material) }));
                if let Some(h) = &self.holder {
                    ui.label(format!("Held in {}", h.name));
                }
                if !self.stock.jaws.is_empty() {
                    ui.label(format!("Vise jaws on the {} side{}.", self.stock.jaws.iter().map(|s| format!("{s:?}").to_lowercase()).collect::<Vec<_>>().join(" and "), if self.stock.jaws.len() == 1 { "" } else { "s" }));
                }
                ui.label("Clamp it square to the X axis, with nothing the tool could hit above its top except what the job plans around.");
                if let Some(s) = &self.sliced {
                    ui.label(format!("First tool: {}", s.split.first().map_or("?", |p| p.0.as_str())));
                }
            }
            1 => {
                ui.heading("Set the work origin");
                ui.label("Jog the tool (right) to the stock's front-left corner and zero X and Y there. Then bring it down to the top and zero Z, or probe it with the touch plate.");
                ui.small("SlicerCam's work zero: X/Y at the stock's front-left corner, Z at its top.");
                if let Some(link) = &self.link {
                    ui.horizontal(|ui| {
                        if ui.button("Zero X and Y here").clicked() {
                            link.send("G10 L20 P1 X0 Y0");
                        }
                        if ui.button("Zero Z here").clicked() {
                            link.send("G10 L20 P1 Z0");
                        }
                    });
                }
            }
            2 => {
                ui.heading("Check the outline");
                let safe = self.stock.safe_z + 5.0;
                ui.label(format!("Traces the stock's outline {safe:.0} mm above its top, at rapid, so you can see it clears the clamps. The spindle stays off."));
                if theme::primary(ui, connected, "Trace the outline").clicked()
                    && let Some(link) = &self.link
                {
                    let g = format!("G21 G90\nG0 Z{safe:.3}\nG0 X0 Y0\nG0 X{sx:.3}\nG0 Y{sy:.3}\nG0 X0\nG0 Y0\n");
                    link.stream(&g);
                }
                if !connected {
                    ui.weak("Connect to the machine first.");
                }
            }
            _ => {
                ui.heading("Start the job");
                match &self.sliced {
                    Some(s) => {
                        ui.label(format!("{} program{} to run.", s.split.len(), if s.split.len() == 1 { "" } else { "s" }));
                        if self.dev.stream.is_some() {
                            ui.label("The camera is on: watch the first cuts from here.");
                        }
                        if ui.button("Go to Jog and zero to start").clicked() {
                            self.dev.page = Page::Control;
                        }
                    }
                    None => {
                        ui.weak("Generate a job's toolpaths on the Prepare tab first.");
                    }
                }
            }
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(self.dev.step > 0, egui::Button::new("Back")).clicked() {
                self.dev.step -= 1;
            }
            if self.dev.step + 1 < STEPS.len() && theme::primary(ui, true, "Next").clicked() {
                self.dev.step += 1;
            }
        });
    }

    fn camera_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Camera");
        ui.small("Watch the machine through a network camera: an RTSP stream, or an ONVIF camera found on the network. The picture is decoded by ffmpeg.");
        ui.add_space(6.0);
        let r = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width().min(800.0), ui.available_width().min(800.0) * 9.0 / 16.0));
        ui.allocate_rect(r, egui::Sense::hover());
        ui.painter().rect_filled(r, 8.0, Color32::from_rgb(24, 26, 30));
        match self.dev.stream.as_ref().and_then(|s| s.texture.as_ref()) {
            Some(t) => {
                ui.put(r, egui::Image::new(t).fit_to_exact_size(r.size()).corner_radius(8.0));
            }
            None => {
                let msg = if self.dev.stream.is_some() { "Connecting…" } else { "No picture" };
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(16.0), Color32::from_gray(160));
            }
        }
        if let Some(s) = &self.dev.stream {
            ui.weak(format!("From {}", camera::masked(&s.url)));
        }
        if let Some(e) = &self.dev.stream_err {
            ui.colored_label(theme::err(), e);
        }
        ui.horizontal(|ui| {
            if self.dev.stream.is_some() {
                if ui.button("Stop").clicked() {
                    self.dev.stream = None;
                }
            } else if theme::primary(ui, !self.machine().camera.trim().is_empty(), "Start").clicked() {
                self.start_stream();
            }
            ui.checkbox(&mut self.dev.inset, "Show it over the Jog and zero view");
        });
        theme::section(ui, "Stream address");
        let m = &mut self.machines[self.current];
        ui.horizontal(|ui| {
            if self.dev.show_url {
                ui.add(egui::TextEdit::singleline(&mut m.camera).hint_text("rtsp://user:password@192.168.1.50:554/stream1").desired_width(420.0));
            } else {
                let shown = if m.camera.is_empty() { "not set".to_string() } else { camera::masked(&m.camera) };
                ui.monospace(shown);
            }
            let label = if self.dev.show_url { "Done" } else { "Edit" };
            ui.toggle_value(&mut self.dev.show_url, label);
        });
        ui.small("Saved with this machine, login included, in its settings file on this computer.");
        theme::section(ui, "Find an ONVIF camera");
        ui.horizontal(|ui| {
            ui.label("User");
            ui.add(egui::TextEdit::singleline(&mut self.dev.onvif_user).desired_width(110.0));
            ui.label("Password");
            ui.add(egui::TextEdit::singleline(&mut self.dev.onvif_pass).password(true).desired_width(110.0));
        });
        let busy = self.dev.busy.is_some();
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Search the network")).clicked() {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(Busy::Found(camera::discover(std::time::Duration::from_secs(3))));
                });
                self.dev.busy = Some(rx);
            }
            if busy {
                ui.spinner();
            }
        });
        let mut use_dev = None;
        for d in &self.dev.found {
            ui.horizontal(|ui| {
                ui.monospace(d);
                if ui.add_enabled(!busy, egui::Button::new("Use")).clicked() {
                    use_dev = Some(d.clone());
                }
            });
        }
        if let Some(d) = use_dev {
            let (u, p) = (self.dev.onvif_user.clone(), self.dev.onvif_pass.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(Busy::Uri(camera::stream_uri(&d, &u, &p)));
            });
            self.dev.busy = Some(rx);
        }
        ui.add_space(8.0);
        ui.small("The ffmpeg that decodes the camera is set in Settings.");
    }

    fn diagnostics(&mut self, ui: &mut egui::Ui) {
        ui.heading("Diagnostics");
        let Some(link) = &self.link else {
            ui.weak("Connect to the machine to see its state.");
            return;
        };
        let (raw, log): (String, Vec<String>) = link.machine.lock().map(|m| (m.status.clone(), m.log.iter().cloned().collect())).unwrap_or_default();
        let st = parse(&raw);
        egui::Grid::new("diag").num_columns(2).spacing(vec2(20.0, 6.0)).show(ui, |ui| {
            ui.label("State");
            ui.strong(&st.state);
            ui.end_row();
            ui.label("Feed / spindle");
            ui.label(format!("{} mm/min · {} rpm", st.feed.map_or("–".into(), |f| format!("{f:.0}")), st.speed.map_or("–".into(), |s| format!("{s:.0}"))));
            ui.end_row();
            if let Some(l) = st.line {
                ui.label("Line");
                ui.label(l.to_string());
                ui.end_row();
            }
            ui.label("Raw report");
            ui.monospace(&raw);
            ui.end_row();
        });
        theme::section(ui, "Inputs");
        ui.small("Lit: the controller sees the switch or pin as triggered right now.");
        ui.horizontal_wrapped(|ui| {
            for (c, name) in [('X', "X limit"), ('Y', "Y limit"), ('Z', "Z limit"), ('P', "Probe"), ('D', "Door"), ('H', "Hold"), ('R', "Reset"), ('S', "Start")] {
                let on = st.pins.contains(c);
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 5.5, if on { theme::warn() } else { theme::line() });
                ui.label(name);
                ui.add_space(8.0);
            }
        });
        theme::section(ui, "Overrides");
        let ov = st.ov.unwrap_or([100, 100, 100]);
        for (label, val, bytes) in [("Feed", ov[0], [(0x92u8, "−10%"), (0x90, "100%"), (0x91, "+10%")]), ("Rapids", ov[1], [(0x97, "25%"), (0x96, "50%"), (0x95, "100%")]), ("Spindle", ov[2], [(0x9B, "−10%"), (0x99, "100%"), (0x9A, "+10%")])] {
            ui.horizontal(|ui| {
                ui.label(format!("{label}: {val}%"));
                for (b, t) in bytes {
                    if ui.small_button(t).clicked() {
                        link.realtime(b);
                    }
                }
            });
        }
        theme::section(ui, "Alarms and errors");
        let mut any = false;
        for l in log.iter().rev().filter(|l| l.starts_with("ALARM") || l.contains("error:")).take(8) {
            any = true;
            let code = l.split(':').nth(1).unwrap_or("").split_whitespace().next().unwrap_or("");
            if l.starts_with("ALARM") {
                ui.colored_label(theme::err(), format!("{l}: {}", alarm_text(code)));
            } else {
                ui.colored_label(theme::warn(), l);
            }
        }
        if !any {
            ui.weak("None since connecting.");
        }
        ui.horizontal(|ui| {
            if ui.button("Check mode on/off ($C)").on_hover_text("The controller reads G-code without moving: a dry run for errors").clicked() {
                link.send("$C");
            }
            if ui.button("Build info ($I)").clicked() {
                link.send("$I");
            }
            if ui.button("Parser state ($G)").clicked() {
                link.send("$G");
            }
        });
    }

    fn firmware_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Firmware settings");
        let Some(link) = &self.link else {
            ui.weak("Connect to the machine to read its settings.");
            return;
        };
        ui.small("Read the controller's $ settings, change one, and write it back. A wrong value can stop the machine moving or homing: note the old one first.");
        ui.horizontal(|ui| {
            if ui.button("Read settings ($$)").clicked() {
                link.send("$$");
                self.dev.settings.clear();
            }
        });
        // pick the settings out of the log as they arrive
        let log: Vec<String> = link.machine.lock().map(|m| m.log.iter().cloned().collect()).unwrap_or_default();
        for l in &log {
            if l.starts_with('$')
                && let Some((k, v)) = l.split_once('=')
                && !self.dev.settings.iter().any(|(key, _)| key == k)
                && !k.contains(' ')
            {
                self.dev.settings.push((k.to_string(), v.trim().to_string()));
            }
        }
        let mut write = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("settings").striped(true).num_columns(4).show(ui, |ui| {
                for h in ["Setting", "Value", "Meaning", ""] {
                    ui.strong(h);
                }
                ui.end_row();
                for (k, v) in &mut self.dev.settings {
                    ui.monospace(k.as_str());
                    ui.add(egui::TextEdit::singleline(v).desired_width(120.0));
                    ui.weak(setting_text(k));
                    if ui.small_button("Write").clicked() {
                        write = Some(format!("{k}={}", v.trim()));
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(cmd) = write {
            link.send(cmd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_status() {
        let s = parse("<Idle|MPos:10.000,-2.500,-1.000|FS:500,12000|Pn:XP|WCO:5.000,1.000,-3.000|Ov:100,50,110>");
        assert_eq!(s.state, "Idle");
        assert_eq!(s.mpos, Some([10.0, -2.5, -1.0]));
        assert_eq!(s.wco, Some([5.0, 1.0, -3.0]));
        assert_eq!((s.feed, s.speed), (Some(500.0), Some(12000.0)));
        assert_eq!(s.pins, "XP");
        assert_eq!(s.ov, Some([100, 50, 110]));
        assert_eq!(parse("<Hold:0|WPos:1,2,3>").wpos, Some([1.0, 2.0, 3.0]));
    }
}
