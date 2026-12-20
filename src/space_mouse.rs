//! 3D mice (six degrees of freedom): 3Dconnexion's SpaceMouse family and any other HID multi-axis
//! controller, homemade ones included. Read straight from the device on Windows and macOS, so no
//! vendor driver is needed; the device's own report descriptor says where its axes and buttons
//! are (solidcraft-space-mouse). A thread reads the device and keeps its latest axes; the UI
//! applies them to the 3D view on screen once a frame.
//!
//! Axis directions and speeds follow SolidCraft's 3D mouse navigation (MIT OR Apache-2.0): the
//! object mode 3Dconnexion's driver uses by default (push the cap and the model goes that way),
//! with the horizon kept level, which suits a machine whose Z is always up.

#[cfg(windows)]
mod windows_hid;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use solidcraft_space_mouse::buttons::Action;
use solidcraft_viewport::Camera;

/// The raw reading of a full deflection.
const FULL: f64 = 350.0;
/// Raw units around rest that don't move the view.
const DEAD_ZONE: f64 = 20.0;
/// No new report for this long reads as rest: some devices send nothing more once let go.
const STALE_AFTER: Duration = Duration::from_millis(150);
/// The scroll wheel stays ignored this long after the cap last moved: a driver running alongside
/// may turn the same push into wheel turns.
const WHEEL_QUIET: Duration = Duration::from_millis(300);
/// At full deflection, a second pans this share of the view's height,
const PAN_PER_SECOND: f64 = 0.6;
/// zooms by e^ this,
const ZOOM_PER_SECOND: f64 = 1.5;
/// and orbits as a pointer drag of this many points does.
const ORBIT_POINTS_PER_SECOND: f64 = 250.0;

/// How the 3D mouse moves the view: the user's choices, saved with the settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Read no 3D mouse.
    pub off: bool,
    /// 0.1 to 5, 1 as the device reports.
    pub speed: f32,
    /// Reverse each axis of the cap: left/right, forward/back, up/down, tilt, roll, spin.
    pub reverse: [bool; 6],
    /// The view only pans and zooms.
    pub no_turn: bool,
    /// The view only turns.
    pub no_move: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { off: false, speed: 1.0, reverse: [false; 6], no_turn: false, no_move: false }
    }
}

/// The names of the cap's axes, in [`Prefs::reverse`]'s order.
pub const AXES: [&str; 6] = ["Left / right", "Forward / back", "Up / down", "Tilt", "Roll", "Spin"];

/// The device being read.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub vendor: u16,
    pub product: u16,
}

/// What the reader thread hands the UI.
#[derive(Default)]
struct Shared {
    device: Option<Device>,
    /// X, Y, Z, Rx, Ry, Rz as the device last reported them, ±[`FULL`] at full deflection.
    axes: [i16; 6],
    /// When the last report came.
    at: Option<Instant>,
    /// Buttons pressed since the UI last looked, by number (from 1).
    presses: Vec<u8>,
    /// Buttons held now: bit N for button N + 1.
    held: u32,
}

/// The 3D mouse: its reader and what the UI needs between frames.
pub struct SpaceMouse {
    shared: Arc<Mutex<Shared>>,
    last_frame: Option<Instant>,
    moved_at: Option<Instant>,
}

impl SpaceMouse {
    /// Starts looking for a 3D mouse in the background; plugging one in later finds it too.
    pub fn start(ctx: &egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        #[cfg(any(windows, target_os = "macos"))]
        {
            let (ctx, shared) = (ctx.clone(), shared.clone());
            let _ = std::thread::Builder::new().name("3D mouse".into()).spawn(move || reader::run(&ctx, &shared));
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = ctx;
        SpaceMouse { shared, last_frame: None, moved_at: None }
    }

    /// The device being read, if one is plugged in.
    pub fn device(&self) -> Option<Device> {
        self.shared.lock().ok().and_then(|s| s.device.clone())
    }

    /// The axes as the device reports them now, each -1 to 1 (zero when it has gone quiet).
    pub fn axes(&self) -> [f64; 6] {
        let Ok(s) = self.shared.lock() else { return [0.0; 6] };
        if s.at.is_none_or(|t| t.elapsed() > STALE_AFTER) {
            return [0.0; 6];
        }
        s.axes.map(|v| (f64::from(v) / FULL).clamp(-1.0, 1.0))
    }

    /// Buttons held now: bit N for button N + 1.
    pub fn held(&self) -> u32 {
        self.shared.lock().map(|s| s.held).unwrap_or(0)
    }

    /// The default jobs of the buttons pressed since the last call, for this device; buttons of a
    /// device nobody has measured do nothing.
    pub fn take_actions(&mut self) -> Vec<Action> {
        let Ok(mut s) = self.shared.lock() else { return Vec::new() };
        let presses = std::mem::take(&mut s.presses);
        let Some(d) = &s.device else { return Vec::new() };
        let Some(jobs) = solidcraft_space_mouse::buttons::defaults(d.vendor, d.product) else { return Vec::new() };
        presses.iter().filter_map(|b| jobs.get(b).copied()).collect()
    }

    /// Whether the cap moved the view a moment ago: the scroll wheel is ignored then.
    pub fn moving(&self) -> bool {
        self.moved_at.is_some_and(|t| t.elapsed() < WHEEL_QUIET)
    }

    /// Moves `cam` (in a view `height` points tall) as far as the cap says for the time since the
    /// last frame. True when it moved, so the caller draws another frame.
    pub fn drive(&mut self, cam: &mut Camera, height: f64, prefs: &Prefs) -> bool {
        let now = Instant::now();
        let seconds = self.last_frame.map_or(0.0, |t| (now - t).as_secs_f64()).min(0.1);
        self.last_frame = Some(now);
        if prefs.off {
            return false;
        }
        let Some(m) = motion(self.axes(), prefs) else { return false };
        apply(cam, m, seconds * f64::from(prefs.speed).clamp(0.1, 5.0), height, prefs);
        self.moved_at = Some(now);
        true
    }
}

/// The cap's push as view motion, each -1 to 1 past the dead zone: pan x, zoom, pan y, tilt, and
/// the two that turn the view about Z. None at rest.
fn motion(axes: [f64; 6], prefs: &Prefs) -> Option<[f64; 6]> {
    let mut raw = axes.map(|v| v * FULL);
    for (v, reverse) in raw.iter_mut().zip(prefs.reverse) {
        if reverse {
            *v = -*v;
        }
    }
    // the driver's object mode: the physical Ry and Rz swapped and reversed
    let logical = [raw[0], raw[1], raw[2], raw[3], -raw[5], -raw[4]];
    let group = |v: [f64; 3]| -> [f64; 3] {
        let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if length <= DEAD_ZONE {
            return [0.0; 3];
        }
        // the part of the push past the dead zone, along its own direction
        v.map(|x| (x * (length - DEAD_ZONE) / (length * (FULL - DEAD_ZONE))).clamp(-1.0, 1.0))
    };
    let [t, r] = [group([logical[0], logical[1], logical[2]]), group([logical[3], logical[4], logical[5]])];
    let m = [t[0], t[1], t[2], r[0], r[1], r[2]];
    (m != [0.0; 6]).then_some(m)
}

/// `seconds` of motion `m` ([`motion`]) on `cam`, in a view `height` points tall.
fn apply(cam: &mut Camera, m: [f64; 6], seconds: f64, height: f64, prefs: &Prefs) {
    if !(seconds > 0.0) || !seconds.is_finite() {
        return;
    }
    let [x, y, z, rx, ry, rz] = m;
    if !prefs.no_move {
        let pan = height * PAN_PER_SECOND * seconds;
        cam.pan(x * pan, z * pan, height);
        cam.zoom_at((-y * ZOOM_PER_SECOND * seconds).exp(), None);
    }
    if !prefs.no_turn {
        // the horizon stays level: tilt tilts, roll and spin both turn about Z
        let points = ORBIT_POINTS_PER_SECOND * seconds;
        cam.orbit((ry + rz) * points, rx * points);
    }
}

impl SpaceMouse {
    /// Nothing on screen for the cap to move: the next frame starts its time afresh.
    fn idle(&mut self) {
        self.last_frame = None;
    }
}

impl crate::App {
    /// Once a frame: the 3D mouse moves the 3D view on screen (Plan, or Run's monitor) while the
    /// window has the focus, and its buttons do their jobs.
    pub(crate) fn drive_space_mouse(&mut self, ctx: &egui::Context) {
        use solidcraft_viewport::StandardView as V;
        let sm = self.space_mouse.get_or_insert_with(|| SpaceMouse::start(ctx));
        let prefs = self.settings.space_mouse;
        let view = match self.tab {
            crate::Tab::Cam => Some(&mut self.view),
            crate::Tab::Device if self.dev.page == crate::device::Page::Control => Some(&mut self.dev.view),
            _ => None,
        };
        let actions = sm.take_actions();
        let Some(view) = view.filter(|_| !prefs.off && ctx.input(|i| i.focused)) else {
            sm.idle();
            if actions.contains(&Action::Menu) {
                self.tab = crate::Tab::Settings;
            }
            return;
        };
        for a in actions {
            match a {
                Action::Fit => view.fit(),
                Action::ViewTop => view.look(V::Top),
                Action::ViewFront => view.look(V::Front),
                Action::ViewRight => view.look(V::Right),
                Action::ViewLeft => view.look(V::Left),
                Action::ViewBack => view.look(V::Back),
                Action::ViewBottom => view.look(V::Bottom),
                Action::ViewIso => view.look(V::Iso),
                Action::Menu => self.tab = crate::Tab::Settings,
                _ => {}
            }
        }
        let height = f64::from(view.rect.height()).max(1.0);
        if sm.drive(&mut view.cam, height, &prefs) {
            ctx.request_repaint();
        }
        view.wheel_off = sm.moving();
    }

    /// The 3D mouse's part of Settings: what is plugged in, how fast and which way it moves the
    /// view. True when a setting changed.
    pub(crate) fn space_mouse_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let (device, axes, held) = self.space_mouse.as_ref().map_or((None, [0.0; 6], 0), |m| (m.device(), m.axes(), m.held()));
        match &device {
            Some(d) => {
                ui.strong(&d.name);
                let measured = solidcraft_space_mouse::buttons::defaults(d.vendor, d.product).is_some();
                ui.small(if measured { "Its buttons fit the view and turn to the standard views, as printed on them." } else { "Its buttons have no jobs here: only measured devices' do." });
            }
            None => {
                ui.strong("No 3D mouse found");
                ui.small("Plug one in: 3Dconnexion's SpaceMouse and any other HID multi-axis controller work, homemade ones too. No driver needed.");
            }
        }
        if cfg!(target_os = "macos") {
            ui.small("If 3Dconnexion's driver keeps the device to itself, quit 3DxWare to use it here.");
        }
        if cfg!(target_os = "linux") {
            ui.colored_label(crate::theme::warn(), "3D mice are not read on Linux yet.");
        }
        ui.add_space(4.0);
        let p = &mut self.settings.space_mouse;
        let mut on = !p.off;
        changed |= ui.checkbox(&mut on, "Move the view with the 3D mouse").changed();
        p.off = !on;
        changed |= ui.add(egui::Slider::new(&mut p.speed, 0.1..=5.0).logarithmic(true).text("speed")).changed();
        let mut turn = !p.no_turn;
        changed |= ui.checkbox(&mut turn, "Turn the view").changed();
        p.no_turn = !turn;
        let mut shift = !p.no_move;
        changed |= ui.checkbox(&mut shift, "Pan and zoom").changed();
        p.no_move = !shift;
        ui.add_space(4.0);
        ui.label("Reverse an axis; push the cap to see which is which:");
        egui::Grid::new("space mouse axes").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
            for (k, name) in AXES.iter().enumerate() {
                changed |= ui.checkbox(&mut p.reverse[k], *name).changed();
                let (r, _) = ui.allocate_exact_size(egui::vec2(160.0, 8.0), egui::Sense::hover());
                let painter = ui.painter_at(r);
                painter.rect_filled(r, 3.0, crate::theme::line());
                let v = axes[k] as f32;
                let mid = r.center().x;
                let end = mid + v * r.width() / 2.0;
                painter.rect_filled(egui::Rect::from_x_y_ranges(mid.min(end)..=mid.max(end), r.y_range()), 3.0, crate::theme::accent());
                ui.end_row();
            }
        });
        if held != 0 {
            let down: Vec<String> = (0..32).filter(|b| held & (1 << b) != 0).map(|b| (b + 1).to_string()).collect();
            ui.small(format!("Button {} held", down.join(", ")));
        }
        changed
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod reader {
    use super::*;
    use hidapi::{HidApi, HidDevice};
    use solidcraft_space_mouse::{Descriptor, Layout};
    use std::ffi::CString;

    /// How often to look for a device while none is plugged in.
    const LOOK_EVERY: Duration = Duration::from_secs(3);
    /// The fastest the reader asks for a new frame: devices report faster than anyone sees.
    const REPAINT_EVERY: Duration = Duration::from_millis(16);

    pub(super) fn run(ctx: &egui::Context, shared: &Arc<Mutex<Shared>>) {
        // Windows finds devices through Plug and Play (windows_hid), never hidapi's enumeration
        #[cfg(windows)]
        HidApi::disable_device_discovery();
        let Ok(mut api) = HidApi::new() else { return };
        loop {
            for path in candidates(&mut api) {
                // a device that misbehaves mid-read is let go, not the app
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Some((device, layout, info)) = open(&api, &path) {
                        follow(ctx, shared, &device, layout, info);
                    }
                }));
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }

    /// The paths of the multi-axis controllers plugged in.
    fn candidates(api: &mut HidApi) -> Vec<CString> {
        #[cfg(windows)]
        {
            let _ = api;
            super::windows_hid::multi_axis_controllers()
        }
        #[cfg(target_os = "macos")]
        {
            if api.refresh_devices().is_err() {
                return Vec::new();
            }
            api.device_list().filter(|d| d.usage_page() == 0x01 && d.usage() == 0x08).map(|d| d.path().to_owned()).collect()
        }
    }

    /// The device at `path`, how it lays out its reports, and what it is; None when it can't be
    /// opened or names no motion axis.
    fn open(api: &HidApi, path: &CString) -> Option<(HidDevice, Layout, Device)> {
        let device = api.open_path(path).ok()?;
        let info = device.get_device_info().ok()?;
        let (vendor, product) = (info.vendor_id(), info.product_id());
        let mut descriptor = [0_u8; hidapi::MAX_REPORT_DESCRIPTOR_SIZE];
        let layout = match device.get_report_descriptor(&mut descriptor) {
            Ok(n @ 1..) => Descriptor::parse(descriptor.get(..n).unwrap_or_default()).layout()?,
            // no descriptor: 3Dconnexion's own layout for one of theirs, nothing guessed for others
            _ if matches!(vendor, 0x046d | 0x256f) => Layout::default(),
            _ => return None,
        };
        let name = [device.get_manufacturer_string().ok().flatten(), device.get_product_string().ok().flatten()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let name = if name.trim().is_empty() { format!("3D mouse {vendor:04x}:{product:04x}") } else { name };
        Some((device, layout, Device { name, vendor, product }))
    }

    /// Reads `device` until it goes away, keeping `shared` up to date.
    fn follow(ctx: &egui::Context, shared: &Arc<Mutex<Shared>>, device: &HidDevice, layout: Layout, info: Device) {
        if let Ok(mut s) = shared.lock() {
            *s = Shared { device: Some(info), ..Shared::default() };
        }
        ctx.request_repaint();
        let mut buf = [0_u8; 64];
        let mut painted = Instant::now();
        loop {
            match device.read_timeout(&mut buf, 100) {
                Ok(0) => {}
                Ok(n) => {
                    let Some(report) = layout.decode(&buf[..n]) else { continue };
                    if let Ok(mut s) = shared.lock() {
                        for (axis, v) in s.axes.iter_mut().zip(report.axes) {
                            if let Some(v) = v {
                                *axis = v;
                            }
                        }
                        s.at = Some(Instant::now());
                        if let Some(down) = report.buttons {
                            let pressed = down & !s.held;
                            s.presses.extend((0..32).filter(|b| pressed & (1 << b) != 0).map(|b| b as u8 + 1));
                            s.held = down;
                        }
                    }
                    if painted.elapsed() >= REPAINT_EVERY {
                        ctx.request_repaint();
                        painted = Instant::now();
                    }
                }
                Err(_) => break,
            }
        }
        if let Ok(mut s) = shared.lock() {
            *s = Shared::default();
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A light touch within the dead zone moves nothing; a full push one way moves one axis all
    /// the way; the twist turns the view about Z, the way the driver's object mode does.
    #[test]
    fn reads_the_cap_as_motion() {
        let p = Prefs::default();
        assert_eq!(motion([0.03, 0.0, 0.0, 0.0, 0.0, 0.0], &p), None);
        let m = motion([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], &p).unwrap();
        assert!((m[0] - 1.0).abs() < 1e-9 && m[1..].iter().all(|v| *v == 0.0));
        // a twist (physical Rz) comes out as a turn about Z (logical Ry), reversed
        let m = motion([0.0, 0.0, 0.0, 0.0, 0.0, 1.0], &p).unwrap();
        assert!((m[4] + 1.0).abs() < 1e-9);
        // and the user's reverse flips it back
        let r = Prefs { reverse: [false, false, false, false, false, true], ..p };
        assert!((motion([0.0, 0.0, 0.0, 0.0, 0.0, 1.0], &r).unwrap()[4] - 1.0).abs() < 1e-9);
    }

    fn gap(a: cad_values::Vec3, b: cad_values::Vec3) -> f64 {
        ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
    }

    /// A push to the right pans the view; a twist turns it about Z and keeps it upright; with
    /// turning off it only pans, with moving off it only turns.
    #[test]
    fn moves_the_camera() {
        let cam = Camera::default();
        let push = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let twist = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let mut c = cam.clone();
        apply(&mut c, push, 0.1, 600.0, &Prefs::default());
        assert!(gap(c.eye(), cam.eye()) > 1e-6, "the push moved nothing");
        let mut c = cam.clone();
        apply(&mut c, twist, 0.1, 600.0, &Prefs::default());
        assert!((c.roll - cam.roll).abs() < 1e-12, "the horizon tipped");
        assert!(gap(c.eye(), cam.eye()) > 1e-6, "the twist turned nothing");
        let mut c = cam.clone();
        apply(&mut c, twist, 0.1, 600.0, &Prefs { no_turn: true, ..Prefs::default() });
        assert!(gap(c.eye(), cam.eye()) < 1e-9);
        let mut c = cam.clone();
        apply(&mut c, push, 0.1, 600.0, &Prefs { no_move: true, ..Prefs::default() });
        assert!(gap(c.eye(), cam.eye()) < 1e-9);
    }

    /// Settings saved before the 3D mouse, or with only some of its fields, read with the rest at
    /// their defaults: on, at speed 1.
    #[test]
    fn old_settings_read_with_defaults() {
        let p: Prefs = serde_json::from_str(r#"{"no_turn":true}"#).unwrap();
        assert_eq!(p, Prefs { no_turn: true, ..Prefs::default() });
    }
}
