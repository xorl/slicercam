//! The 3D view: SolidCraft's viewport renderer in an egui panel.

use cad_values::Vec3;
use solidcraft_viewport::Camera;
use solidcraft_viewport::{Rgb, Scene};
use solidcraft_viewport::vec::{Bounds, Vec3Ops};
use solidcraft_viewport_gpu::view::{EDGE_PX, Frame, GpuTarget, MAX_SECTION_PLANES, SceneSlot};
use std::sync::{Arc, Mutex};

/// Put SolidCraft's pipelines in the window's render state. The scene draws offscreen with depth
/// and stencil, then is blitted into egui's pass, as SolidCraft's own window does.
pub fn install(rs: &egui_wgpu::RenderState) {
    let scene = GpuTarget { format: rs.target_format, depth: egui_wgpu::depth_format_from_bits(24, 8), samples: 4, tess: false, oit: false, edges: false };
    let window = GpuTarget { format: rs.target_format, depth: None, samples: 1, tess: false, oit: false, edges: false };
    solidcraft_viewport_egui::install(rs, scene, window, false, false, |_| {});
}

pub struct View {
    pub cam: Camera,
    /// Light grey workspace (the default) or the dark one.
    pub dark: bool,
    /// Where it was last drawn, for projecting points onto it.
    pub rect: egui::Rect,
    key: u64,
    slot: SceneSlot,
    bounds: Bounds,
}

impl Default for View {
    fn default() -> Self {
        View { cam: Camera::default(), dark: false, rect: egui::Rect::NOTHING, key: 0, slot: Arc::default(), bounds: Bounds { min: Vec3::ZERO, max: Vec3::new(100.0, 100.0, 10.0) } }
    }
}

impl View {
    /// Show `scene`; `fit` frames the camera on `bounds`.
    pub fn set_scene(&mut self, scene: &Scene, bounds: Bounds, fit: bool) {
        self.key += 1;
        self.slot = Arc::new(Mutex::new(Some(solidcraft_viewport_gpu::capture::scene_geometry(scene))));
        self.bounds = bounds;
        if fit {
            self.cam.fit(&bounds);
        }
    }

    fn radius(&self) -> f64 {
        self.bounds.min.dist(self.bounds.max).max(1.0) * 4.0 + self.cam.distance
    }

    /// Where a point lands on screen, as last drawn.
    pub fn project(&self, p: Vec3) -> Option<egui::Pos2> {
        let r = self.rect;
        let (x, y, _) = self.cam.to_screen(p, f64::from(r.width()), f64::from(r.height()), self.radius())?;
        Some(egui::pos2(r.left() + x as f32, r.top() + y as f32))
    }

    /// Turns to a named view and frames the scene.
    pub fn look(&mut self, v: solidcraft_viewport::StandardView) {
        self.cam.set_view(v);
        self.cam.fit(&self.bounds);
    }

    pub fn fit(&mut self) {
        self.cam.fit(&self.bounds);
    }

    /// Draws the view; on a click, the picking ray (origin, direction) under the pointer.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<(Vec3, Vec3)> {
        let rect = ui.available_rect_before_wrap();
        self.rect = rect;
        let r = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ray = r.clicked().then(|| r.interact_pointer_pos()).flatten().map(|p| {
            let p = p - rect.min;
            self.cam.ray(f64::from(p.x), f64::from(p.y), f64::from(rect.width()), f64::from(rect.height()))
        });
        // only drags that began on the view turn it, never one that wandered in from a button
        let began_here = ui.input(|i| i.pointer.press_origin()).is_some_and(|p| rect.contains(p));
        let d = if began_here { r.drag_delta() } else { egui::Vec2::ZERO };
        if r.dragged_by(egui::PointerButton::Primary) {
            self.cam.orbit(f64::from(d.x), f64::from(d.y));
        } else if r.dragged_by(egui::PointerButton::Secondary) || r.dragged_by(egui::PointerButton::Middle) {
            self.cam.pan(f64::from(d.x), f64::from(d.y), f64::from(rect.height()));
        }
        if r.double_clicked() {
            self.cam.fit(&self.bounds);
        }
        if r.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.cam.zoom_at((-f64::from(scroll) * 0.003).exp(), None);
            }
        }

        let painter = ui.painter_at(rect);
        let grey = |v| egui::Color32::from_rgb(v, v + 1, v + 4);
        if self.dark {
            solidcraft_viewport_egui::paint_background(&painter, rect, grey(52), None, grey(24));
        } else {
            solidcraft_viewport_egui::paint_background(&painter, rect, grey(242), None, grey(222));
        }
        let radius = self.radius();
        let ppp = ui.ctx().pixels_per_point();
        let (back, eye) = (self.cam.back(), self.cam.eye());
        let f = |v: f64| v as f32;
        let frame = Frame {
            product_lights: None,
            product: false,
            upload_error: None,
            key: self.key,
            slot: self.slot.clone(),
            sketch_key: 0,
            sketch_slot: Arc::default(),
            hl_key: 0,
            hl_slot: Arc::default(),
            hover_body: None,
            pv_key: 0,
            pv_slot: Arc::default(),
            pv_hide: false,
            preview_bounds: None,
            view_proj: self.cam.view_proj(f64::from(rect.aspect_ratio()), radius).to_f32(),
            turned_depth: None,
            back: [f(back.x), f(back.y), f(back.z)],
            size_px: [rect.width() * ppp, rect.height() * ppp],
            clip: [[0.0; 4]; MAX_SECTION_PLANES],
            clip_hatch: [0; MAX_SECTION_PLANES],
            selection_all: false,
            cap: [0.0; 4],
            images: Vec::new(),
            clouds: Vec::new(),
            analysis: [0.0; 8],
            analysis_colors: [0.0; 44],
            access: None,
            outline: false,
            eye: [f(eye.x), f(eye.y), f(eye.z), if self.cam.fov > 0.0 { 1.0 } else { 0.0 }],
            ao_radius: 0.0,
            ao_samples: 0,
            edge_px: EDGE_PX,
            coarse_lod_px: None,
            occlusion: false,
            ssaa: 1.0,
            hover_tint: [0.0; 3],
            selection_tint: [0.0; 3],
            hatch: Default::default(),
            sky: [0.0; 4],
            moving: None,
            motions: Default::default(),
            ground: None,
        };
        painter.add(egui_wgpu::Callback::new_paint_callback(rect, solidcraft_viewport_egui::ViewportCallback(frame)));
        ray
    }
}

pub fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// A wireframe box.
pub fn box_lines(lo: [f64; 3], hi: [f64; 3]) -> Vec<Vec<Vec3>> {
    let c = |x: bool, y: bool, z: bool| v([if x { hi[0] } else { lo[0] }, if y { hi[1] } else { lo[1] }, if z { hi[2] } else { lo[2] }]);
    let ring = |z| vec![c(false, false, z), c(true, false, z), c(true, true, z), c(false, true, z), c(false, false, z)];
    let mut out = vec![ring(false), ring(true)];
    for (x, y) in [(false, false), (true, false), (true, true), (false, true)] {
        out.push(vec![c(x, y, false), c(x, y, true)]);
    }
    out
}

/// Slicer-preview colour for a layer: blue at the top through orange at the bottom.
pub fn layer_color(layer: u32, layers: u32) -> Rgb {
    let t = layer as f64 / f64::from(layers.max(1));
    let mix = |a: f64, b: f64| (a + (b - a) * t) as u8;
    Rgb(mix(70.0, 250.0), mix(150.0, 150.0), mix(250.0, 40.0))
}
