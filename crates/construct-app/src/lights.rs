//! The lights of a render besides the sun, in the Render workspace.

use super::*;
use construct_model::rendering::{LIGHTS, Light};

pub(super) fn lights_ui(ui: &mut egui::Ui, all: &mut Vec<Light>, chosen: &mut Option<usize>, show: bool, rects: &mut std::collections::HashMap<String, egui::Rect>) {
    let mut drop = None;
    let edits = egui::SliderClamping::Edits;
    for (i, l) in all.iter_mut().enumerate() {
        ui.push_id(("light", i), |ui| {
            ui.horizontal(|ui| {
                // the one whose mark in the view was clicked
                let r = ui.selectable_label(*chosen == Some(i), RichText::new(format!("Light {}", i + 1)).strong());
                if show && *chosen == Some(i) {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    *chosen = if *chosen == Some(i) { None } else { Some(i) };
                }
                ui.color_edit_button_srgb(&mut l.color);
                let r = ui.button("×").on_hover_text("delete");
                rects.insert(format!("light-delete{i}"), r.rect);
                if r.clicked() {
                    drop = Some(i);
                }
            });
            ui.add(egui::Slider::new(&mut l.azimuth, -180.0..=180.0).clamping(edits).text("Direction °"));
            ui.add(egui::Slider::new(&mut l.elevation, 0.0..=90.0).clamping(edits).text("Height °"));
            ui.add(egui::Slider::new(&mut l.distance, 0.6..=5.0).clamping(edits).text("Distance")).on_hover_text("from the middle of the model, as a part of its diagonal");
            ui.add(egui::Slider::new(&mut l.radius, 0.0..=0.5).clamping(edits).text("Size")).on_hover_text("larger gives softer shadows; a part of the model's diagonal");
            let r = ui.add(egui::Slider::new(&mut l.strength, 0.0..=8.0).clamping(edits).text("Brightness")).on_hover_text("at the middle of the model, on the scale of the sun's");
            rects.insert(format!("light-strength{i}"), r.rect);
        });
    }
    if let Some(i) = drop {
        all.remove(i);
        *chosen = None;
    }
    let r = ui.add_enabled(all.len() < LIGHTS, egui::Button::new("Add a light")).on_hover_text("a round light beside the model; you see what it lights, not the light");
    rects.insert("light-add".into(), r.rect);
    if r.clicked() {
        // each from another side
        let azimuth = [30.0, 150.0, -60.0, -150.0][all.len().min(3)];
        all.push(Light { azimuth, ..Default::default() });
    }
}

/// Where a render has a light, by the middle and the diagonal of the box round the model.
fn place(l: &Light, centre: DVec3, extent: f64) -> DVec3 {
    let (az, el) = (f64::from(l.azimuth).to_radians(), f64::from(l.elevation).to_radians());
    centre + DVec3::new(el.cos() * az.cos(), el.cos() * az.sin(), el.sin()) * (f64::from(l.distance) * extent)
}

/// How much of `far` a ball round the middle may have to be seen whole, `edge` pixels from the
/// border of the view: 1 at most, and none if the middle is not in the view.
fn seen_share(cam: &crate::camera::Camera, centre: DVec3, far: f64, size: DVec2, edge: f64) -> Option<f64> {
    let n = cam.eye_dir();
    let right = DVec3::Z.cross(n).normalize_or(DVec3::X);
    let (up, eye) = (n.cross(right), (cam.eye() - centre).length());
    let within = |t: f64| {
        let mut k = far * t;
        if !cam.ortho {
            // from near by its outline is wider than the ball, and none from within
            if k > 0.95 * eye {
                return false;
            }
            k /= (1.0 - (k / eye).powi(2)).sqrt();
        }
        [right, -right, up, -up].iter().all(|d| cam.project(centre + *d * k, size).is_some_and(|p| p.cmpge(DVec2::splat(edge)).all() && p.cmple(size - edge).all()))
    };
    if within(1.0) {
        return Some(1.0);
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    within(0.0).then(|| {
        for _ in 0..30 {
            let t = (lo + hi) / 2.0;
            if within(t) { lo = t } else { hi = t }
        }
        lo
    })
}

/// Where the pointer's ray takes a light that keeps its distance `far` from `centre`, on the side
/// of it (towards the eye or beyond) that it is on now.
fn dragged(centre: DVec3, far: f64, now: DVec3, eye: DVec3, ray: DVec3) -> DVec3 {
    // where along the ray it is nearest to the middle, and how far from it there
    let t = (centre - eye).dot(ray);
    let beside = eye + ray * t - centre;
    let half = (far * far - beside.length_squared()).max(0.0).sqrt();
    let near = (now - centre).dot(ray) < 0.0;
    // one behind the eye is out of reach
    let along = if near && t - half > 0.0 { -half } else { half };
    centre + (beside + ray * along).normalize_or(DVec3::Z) * far
}

impl App {
    /// Whether there is a graphics card for it.
    pub(super) fn may_light(&self) -> bool {
        self.wgpu.as_ref().is_none_or(|rs| crate::gpu::has_light(&rs.adapter))
    }

    /// The light of the render for the live view, if it is to have it.
    pub(super) fn live_light(&self) -> Option<construct_render::live::Light> {
        (self.ui_cfg.live_light && self.ui_cfg.finishes && self.may_light()).then(|| {
            // as bright as the background is on the whole
            let (top, bottom) = super::background(self.ui_cfg.background);
            let sum: f32 = [top, bottom].iter().flat_map(|c| [c.r(), c.g(), c.b()]).map(f32::from).sum();
            construct_render::live::Light::new(&self.raytrace.settings(1, 1), self.model_box, sum / 6.0 / 255.0)
        })
    }

    /// The way to the eye where it is the same from everywhere; else nothing.
    pub(super) fn flat_view(&self) -> glam::Vec3 {
        if self.cam.ortho { self.cam.eye_dir().as_vec3() } else { glam::Vec3::ZERO }
    }

    /// The middle and the diagonal of the box round what is shown, as a render takes them.
    fn render_box(&mut self) -> Option<(DVec3, f64)> {
        let s = self.scene.as_ref()?;
        if let Some((of, b)) = &self.raytrace.around
            && *of == self.scene_rev
        {
            return *b;
        }
        let (mut lo, mut hi) = (glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY);
        for p in s.bodies.iter().filter(|b| b.visible && !b.mesh.indices.is_empty()).flat_map(|b| &b.mesh.positions) {
            (lo, hi) = (lo.min((*p).into()), hi.max((*p).into()));
        }
        let b = (lo.x <= hi.x).then(|| (((lo + hi) / 2.0).as_dvec3(), f64::from((hi - lo).length().max(1e-3))));
        self.raytrace.around = Some((self.scene_rev, b));
        b
    }

    /// The lights as marks in the view of the Render workspace: a click chooses one in the
    /// panel, a drag takes it round the model.
    pub(super) fn light_marks(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        if self.ui_cfg.space != Space::Render || self.raytrace.session.is_some() || self.home {
            return;
        }
        let Some(lights) = self.doc.rendering.as_ref().map(|r| r.lights.clone()).filter(|l| !l.is_empty()) else { return };
        let Some((centre, extent)) = self.render_box() else { return };
        for (i, l) in lights.iter().enumerate() {
            let to = |w: DVec3| self.cam.project(w, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
            // one further out than the view shows is drawn nearer on its line to the middle: what
            // a drag sets is the direction, which is the same there
            let far = f64::from(l.distance) * extent;
            let Some(share) = seen_share(&self.cam, centre, far, size, 24.0) else { continue };
            let at = centre + (place(l, centre, extent) - centre) * share;
            let key = format!("light-mark{i}");
            let Some(p) = to(at).filter(|p| rect.contains(*p)) else { continue };
            let handle = egui::Rect::from_center_size(p, egui::vec2(24.0, 24.0));
            let r = ui.interact(handle, egui::Id::unique(("canvas-handle", &key)), egui::Sense::click_and_drag()).on_hover_text(format!("Light {}: drag it round the model{}", i + 1, if share < 1.0 { ". It stands further out than the view shows." } else { "" }));
            self.handle_rects.insert(key, handle);
            let hot = r.hovered() || r.dragged();
            let c = if hot || self.raytrace.light == Some(i) { Color32::from_rgb(255, 196, 90) } else { Color32::from_gray(190) };
            if let Some(m) = to(centre) {
                crate::sketcher::dashes(painter, p, m, egui::Stroke::new(1.0, c.gamma_multiply(0.5)), 4.0, 5.0);
            }
            let [red, green, blue] = l.color;
            let own = Color32::from_rgb(red, green, blue);
            if share < 1.0 {
                painter.circle_stroke(p, 5.0, egui::Stroke::new(2.5, own));
            } else {
                painter.circle(p, 6.0, own, egui::Stroke::new(1.5, c));
            }
            for k in 0..8 {
                let d = egui::Vec2::angled(k as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment([p + d * 9.0, p + d * 12.0], egui::Stroke::new(1.5, c));
            }
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if r.clicked() || r.drag_started() {
                self.raytrace.light = Some(i);
                self.raytrace.show_light = true;
            }
            if r.dragged()
                && let Some(q) = r.interact_pointer_pos()
                && r.drag_delta() != egui::Vec2::ZERO
            {
                let (eye, ray) = self.cam.ray(DVec2::new(f64::from(q.x - rect.min.x), f64::from(q.y - rect.min.y)), size);
                let d = (dragged(centre, far * share, at, eye, ray) - centre).normalize();
                let mut now = self.doc.rendering.clone().unwrap_or_default();
                // as the sliders have it, not under the model
                now.lights[i].elevation = (d.z.asin().to_degrees() as f32).clamp(0.0, 90.0);
                if d.x.hypot(d.y) > 1e-3 {
                    now.lights[i].azimuth = d.y.atan2(d.x).to_degrees() as f32;
                }
                self.apply_drag(ui, Command::SetRendering { rendering: Some(now) });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    #[test]
    fn a_dragged_light_keeps_its_distance_and_its_side() {
        let (c, eye) = (DVec3::new(1.0, 2.0, 3.0), DVec3::new(1.0, -98.0, 3.0));
        let to = |p: DVec3| (p - eye).normalize();
        // of the two places on its way round that the pointer is over, the one on its side
        for side in [-1.0, 1.0] {
            let there = c + DVec3::new(6.0, 8.0 * side, 0.0);
            let got = dragged(c, 10.0, c + DVec3::new(0.0, 10.0 * side, 0.0), eye, to(there));
            assert!((got - there).length() < 1e-9, "{got} for {there}");
        }
        // past its outline: the nearest place on it, square to the ray along (0, 2, 1)
        let got = dragged(c, 10.0, c - DVec3::Y * 10.0, eye, to(c + DVec3::Z * 50.0));
        assert!((got - c - DVec3::new(0.0, -1.0, 2.0) * 10.0 / 5f64.sqrt()).length() < 1e-9, "{got}");
        // with the eye inside, only what is before it can be meant
        let got = dragged(c, 200.0, c - DVec3::Y * 200.0, eye, DVec3::Y);
        assert!((got - (c + DVec3::Y * 200.0)).length() < 1e-9, "{got}");
    }

    #[test]
    fn a_light_stands_where_a_render_has_it() {
        // 20 from the middle, 30 degrees up: 17.32 out, -60 degrees round
        let l = Light { azimuth: -60.0, elevation: 30.0, distance: 2.0, ..Default::default() };
        let got = place(&l, DVec3::new(1.0, 1.0, 1.0), 10.0) - DVec3::ONE;
        assert!((got - DVec3::new(8.660_254, -15.0, 10.0)).length() < 1e-5, "{got}");
    }

    #[test]
    fn a_far_light_is_drawn_on_the_largest_ball_in_the_view() {
        // 100 mm on 1000 pixels: 40 mm to an edge 100 pixels in, on the shorter side 20
        let mut cam = crate::camera::Camera { target: DVec3::ZERO, ortho: true, ..Default::default() };
        cam.distance = 30.0 / (cam.fov_y / 2.0).tan();
        let share = |cam: &crate::camera::Camera, c: DVec3, far| seen_share(cam, c, far, DVec2::new(1000.0, 600.0), 100.0);
        assert!(share(&cam, DVec3::ZERO, 80.0).is_some_and(|s| (s - 0.25).abs() < 1e-6));
        assert_eq!(share(&cam, DVec3::ZERO, 19.0), Some(1.0));
        assert_eq!(share(&cam, DVec3::splat(500.0), 80.0), None);
        // in perspective the outline of the ball is what touches: 20 = k / sqrt(1 - (k / D)^2)
        cam.ortho = false;
        let k = 20.0 / (1.0 + (20.0 / cam.distance).powi(2)).sqrt();
        assert!(share(&cam, DVec3::ZERO, 80.0).is_some_and(|s| (s * 80.0 - k).abs() < 1e-6));
    }

    #[test]
    fn marks_choose_and_move_lights() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None });
        r.shown();
        r.a.ui_cfg.space = Space::Render;
        r.a.cam.target = DVec3::splat(5.0);
        r.a.cam.distance = 120.0;
        let light = |azimuth| Light { azimuth, ..Default::default() };
        r.a.apply(Command::SetRendering { rendering: Some(construct_model::rendering::Rendering { lights: vec![light(-60.0), light(0.0)], ..Default::default() }) });
        r.shown();
        (r.frame(vec![]), r.frame(vec![]));
        // the box is 10 wide: its middle at 5, its diagonal 17.32
        assert!(r.a.render_box().is_some_and(|(c, d)| (c - DVec3::splat(5.0)).length() < 1e-5 && (d - 17.320_508).abs() < 1e-4));
        let known = place(&light(0.0), DVec3::splat(5.0), 17.320_508);
        let q = r.a.cam.project(known, r.a.viewport_size).unwrap();
        let corner = r.a.handle_rects["light-mark1"].center() - egui::vec2(q.x as f32, q.y as f32);
        r.click("light-mark1");
        assert_eq!((r.a.raytrace.light, r.a.sel.len()), (Some(1), 0));
        let steps = r.a.hist.undo_len();
        let from = r.a.handle_rects["light-mark0"].center();
        let to = from + egui::vec2(40.0, -30.0);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let cam = r.a.cam;
        r.frame(vec![egui::Event::PointerMoved(from)]);
        r.frame(vec![button(from, true)]);
        for k in 1..=5 {
            r.frame(vec![egui::Event::PointerMoved(from + (to - from) * k as f32 / 5.0)]);
        }
        r.frame(vec![button(to, false)]);
        r.frame(vec![]);
        // it is where the pointer let go of it, by one step, and nothing else has moved
        let now = r.a.doc.rendering.clone().unwrap().lights;
        assert!((r.a.handle_rects["light-mark0"].center() - to).length() < 1.0, "{:?} for {to:?}", r.a.handle_rects["light-mark0"]);
        assert!(now[0].azimuth != -60.0 && now[0].elevation > 35.0 && (now[0].distance, now[1]) == (1.5, light(0.0)), "{now:?}");
        assert_eq!((r.a.hist.undo_len(), r.a.raytrace.light, r.a.cam), (steps + 1, Some(0), cam));
        r.a.undo();
        assert_eq!(r.a.doc.rendering.as_ref().unwrap().lights[0], light(-60.0));
        // near by, where the light is outside the view: its mark is in it, on the line from the
        // middle to the light, and follows the pointer as well
        r.a.cam.distance = 45.0;
        (r.frame(vec![]), r.frame(vec![]));
        let from = r.a.handle_rects["light-mark1"].center();
        let size = r.a.viewport_size;
        let at = place(&light(0.0), DVec3::splat(5.0), 17.320_508);
        let (p, m) = (r.a.cam.project(at, size), r.a.cam.project(DVec3::splat(5.0), size).unwrap());
        assert!(p.is_none_or(|p| p.x < 0.0 || p.y < 0.0 || p.x > size.x || p.y > size.y), "{p:?} in {size:?}");
        let mark = DVec2::new(f64::from(from.x - corner.x), f64::from(from.y - corner.y));
        let (along, p) = ((mark - m).normalize(), p.unwrap() - m);
        assert!(along.perp_dot(p.normalize()).abs() < 1e-3 && along.dot(p) > (mark - m).length(), "{mark} from {m} to {p}");
        // a third of the way to the middle and a little aside
        let to = from + egui::vec2((m - mark).x as f32, (m - mark).y as f32) / 3.0 - egui::vec2(0.0, 12.0);
        r.frame(vec![egui::Event::PointerMoved(from)]);
        r.frame(vec![button(from, true)]);
        for k in 1..=5 {
            r.frame(vec![egui::Event::PointerMoved(from + (to - from) * k as f32 / 5.0)]);
        }
        // a frame draws the mark before it takes the pointer: the next one has it there
        r.frame(vec![]);
        assert!((r.a.handle_rects["light-mark1"].center() - to).length() < 1.0, "{:?} for {to:?}", r.a.handle_rects["light-mark1"]);
        r.frame(vec![button(to, false)]);
        r.frame(vec![]);
        // and stays where it was let go
        assert!((r.a.handle_rects["light-mark1"].center() - to).length() < 1.0, "{:?} for {to:?}", r.a.handle_rects["light-mark1"]);
        let l = r.a.doc.rendering.as_ref().unwrap().lights[1].clone();
        assert!(l.azimuth != 0.0 && l.distance == 1.5, "{l:?}");
        // before the box too: a click on it chooses the light and not the face behind it
        r.a.raytrace.light = None;
        r.a.apply(Command::SetRendering { rendering: Some(construct_model::rendering::Rendering { lights: vec![Light { distance: 0.1, ..Default::default() }], ..Default::default() }) });
        (r.frame(vec![]), r.frame(vec![]));
        let p = r.a.handle_rects["light-mark0"].center() - corner;
        let (o, d) = r.a.cam.ray(DVec2::new(f64::from(p.x), f64::from(p.y)), size);
        assert!(crate::pick::pick_face(r.a.scene.as_ref().unwrap(), o, d).is_some());
        r.click("light-mark0");
        assert_eq!((r.a.raytrace.light, r.a.sel.len()), (Some(0), 0));
        // in another workspace there are none
        r.a.ui_cfg.space = Space::Design;
        r.a.handle_rects.clear();
        r.frame(vec![]);
        assert!(!r.a.handle_rects.contains_key("light-mark0"));
    }
}
