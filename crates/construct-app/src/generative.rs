//! The Generative workspace: a new part between places, from its loads. The steps are in the panel
//! (see `joinui`); here is what of it is in the view: the places' forces as arrows that can be dragged,
//! the room and what stays clear seen through, and the part as it grows.

use super::*;
use construct_model::generative::{AreaShape, JoinArea, JoinPoint, JoinRoom, JoinSpot, JoinStudy, Pad};
use construct_params::Dim;

/// The finish of bodies that are only in the way or give the room: glass.
pub(super) const SEEN_THROUGH: [f32; 3] = [0.0, 0.35, 0.75];
const PUSH: Color32 = Color32::from_rgb(255, 92, 74);
/// How long an arrow is on the screen (px).
const LONG: f32 = 70.0;

/// To steps that suit the size of a force: about a fiftieth of it, as 1, 2 or 5 of some power of ten.
fn snap_force(v: f64, size: f64) -> f64 {
    let raw = (size.abs().max(1e-9)) / 50.0;
    let ten = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].map(|k| k * ten).into_iter().find(|s| *s >= raw * 0.999).unwrap_or(ten);
    let r = super::sim::trim((v / step).round() * step);
    if r == 0.0 { 0.0 } else { r }
}

/// The areas nothing may enter.
const AREA: Color32 = Color32::from_rgb(242, 115, 102);

fn mm(v: f64) -> String {
    format!("{} mm", super::sim::trim(v))
}

/// Whether a field holds a number alone: what is worked out from parameters is not dragged, as that would be lost.
fn plain(t: &str) -> bool {
    let t = t.trim();
    t.strip_suffix("mm").unwrap_or(t).trim().parse::<f64>().is_ok()
}

impl App {
    pub(super) fn generative_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Generative");
        self.join_panel(ui);
        self.take_marks(ui);
    }

    /// Where a point of a study is, when that can be told.
    fn study_point(&self, at: &JoinPoint) -> Option<DVec3> {
        let sc = self.scene.as_ref()?;
        match at {
            JoinPoint::At(t) => {
                let v: Vec<f64> = t.iter().filter_map(|t| sc.params.eval_field(t, Dim::LENGTH).ok()).collect();
                let [x, y, z] = v[..] else { return None };
                Some(DVec3::new(x, y, z))
            }
            JoinPoint::Point(f) => sc.points.get(f).copied(),
            // as it is worked out: the middle of the box round the face
            JoinPoint::Face(f) => {
                let t = construct_io::faces_of(sc, f.body, std::slice::from_ref(f)).ok()?;
                let (lo, hi) = t.iter().flatten().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| (a.min(*p), b.max(*p)));
                lo.is_finite().then(|| (lo + hi) / 2.0)
            }
        }
    }

    /// The pad round a point as triangles, when its sizes can be told.
    fn pad_shape(&self, at: &JoinPoint, pad: &Pad) -> Option<Vec<[DVec3; 3]>> {
        let len = |t: &str| self.scene.as_ref()?.params.eval_field(t, Dim::LENGTH).ok().filter(|v| v.is_finite());
        let at = self.study_point(at)?;
        // rings of a radius and a height, turned round an axis
        let (axis, rings) = match pad {
            Pad::Ball { radius } => {
                let r = len(radius).filter(|r| *r > 0.0)?;
                (2, (0..=12).map(|k| { let (s, c) = (k as f64 * 15.0).to_radians().sin_cos(); (r * s, -r * c) }).collect::<Vec<_>>())
            }
            Pad::Disc { axis, radius, thickness, hole } => {
                let (r, h) = (len(radius).filter(|r| *r > 0.0)?, len(thickness).filter(|t| *t > 0.0)? / 2.0);
                let hole = if hole.trim().is_empty() { 0.0 } else { len(hole).filter(|v| (0.0..r).contains(v))? };
                (*axis as usize % 3, vec![(hole, -h), (r, -h), (r, h), (hole, h), (hole, -h)])
            }
        };
        Some(turned(&rings).into_iter().map(|t| t.map(|p| at + match axis { 0 => DVec3::new(p.z, p.x, p.y), 1 => DVec3::new(p.y, p.z, p.x), _ => p })).collect())
    }

    /// The box round some of a study's places, or all, of what can be told quickly.
    pub(super) fn places_box(&self, s: &JoinStudy, only: Option<usize>) -> Option<(DVec3, DVec3)> {
        let sc = self.scene.as_ref()?;
        let len = |t: &str| sc.params.eval_field(t, Dim::LENGTH).ok();
        let mut ends: Option<(DVec3, DVec3)> = None;
        let mut take = |p: DVec3| ends = Some(ends.map_or((p, p), |(a, b)| (a.min(p), b.max(p))));
        for (_, p) in s.places.iter().enumerate().filter(|(i, _)| only.is_none_or(|o| o == *i)) {
            match &p.spot {
                JoinSpot::Body(b) => sc.body(*b)?.mesh.positions.iter().for_each(|p| take(DVec3::from(p.map(f64::from)))),
                JoinSpot::Faces(f) => construct_io::faces_of(sc, f.first()?.body, f).ok()?.iter().flatten().for_each(|p| take(*p)),
                JoinSpot::Point { at, pad } => {
                    let Some(at) = self.study_point(at) else { continue };
                    let half = match pad {
                        Pad::Ball { radius } => DVec3::splat(len(radius).unwrap_or(0.0)),
                        Pad::Disc { axis, radius, thickness, .. } => { let mut h = DVec3::splat(len(radius).unwrap_or(0.0)); h[*axis as usize % 3] = len(thickness).unwrap_or(0.0) / 2.0; h }
                    };
                    take(at - half);
                    take(at + half);
                }
            }
        }
        ends
    }

    /// The room of the study on show, when it is a box.
    fn room_box(&self, s: &JoinStudy) -> Option<(DVec3, DVec3)> {
        let JoinRoom::Round(m) = &s.room else { return None };
        let (lo, hi) = self.places_box(s, None).filter(|_| s.places.len() > 1)?;
        let len = |t: &str| self.scene.as_ref()?.params.eval_field(t, Dim::LENGTH).ok();
        // as it is worked out when nothing is entered
        let by = if m.trim().is_empty() { len(&s.wishes.member).unwrap_or(0.0).max(0.1 * (hi - lo).max_element()) } else { len(m)? };
        Some((lo - by, hi + by))
    }

    /// Whether a body is only in the way or gives the room, and is seen through.
    pub(super) fn seen_through(&self, b: BodyId) -> bool {
        if self.scan_sees_through(b) {
            return true;
        }
        let Some(s) = self.sim.join.draft.as_ref().filter(|_| self.ui_cfg.space == Space::Generative) else { return false };
        s.clear.iter().any(|c| c.body == b) || s.room == JoinRoom::Body(b)
    }

    /// Changes with what [`App::generative_draw`] draws.
    pub(super) fn generative_key(&self) -> String {
        if self.ui_cfg.space != Space::Generative {
            return String::new();
        }
        let s = self.sim.join.draft.as_ref();
        format!("{:?}{:?}{:?}{:?}", s.and_then(|s| self.room_box(s)), s.map(|s| &s.room), s.map(|s| &s.areas), self.grown().map(|g| g.0))
    }

    /// Whether a part grows in the view now.
    fn growing(&self) -> bool {
        self.sim.join.work.grown().is_some() || self.sim.tries.grown().is_some()
    }

    /// The part as it grows, or the outcome on show, with a number that changes with it.
    fn grown(&self) -> Option<(u64, Arc<construct_mesh::TriMesh>)> {
        self.sim.join.work.grown().or_else(|| self.sim.tries.grown()).or_else(|| self.sim.tries.shown(&self.doc.outcomes))
    }

    pub(super) fn generative_draw(&self, dd: &mut DrawData, tris: &mut Vec<Vtx>) {
        if self.ui_cfg.space != Space::Generative {
            return;
        }
        if let Some((lo, hi)) = self.sim.join.draft.as_ref().and_then(|s| self.room_box(s)) {
            let c: [DVec3; 8] = std::array::from_fn(|k| DVec3::from_array([0, 1, 2].map(|a| if k >> a & 1 == 0 { lo[a] } else { hi[a] })));
            let v = |p: DVec3, col: [f32; 3]| Vtx { pos: p.as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col };
            for (a, b) in (0..8usize).flat_map(|k| (0..3).filter(move |a| k >> a & 1 == 0).map(move |a| (k, k | 1 << a))) {
                dd.lines.extend([v(c[a], [0.45, 0.65, 0.95]), v(c[b], [0.45, 0.65, 0.95])]);
            }
            // its floor alone: six panes over each other would hide the places
            for k in [0, 1, 3, 0, 3, 2] {
                dd.glass.push(v(c[k], [0.35, 0.55, 0.95]));
            }
        }
        // the areas nothing may enter, as the search takes them
        for a in self.sim.join.draft.iter().flat_map(|s| &s.areas) {
            let Some(m) = self.scene.as_ref().and_then(|sc| construct_io::generative::area(sc, a).ok()) else { continue };
            let (red, line) = ([0.90, 0.38, 0.33], [0.95, 0.45, 0.40]);
            let v = |p: DVec3, col: [f32; 3]| Vtx { pos: p.as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col };
            let mut sides: std::collections::HashMap<(u32, u32), DVec3> = Default::default();
            for (t, i) in m.indices.chunks_exact(3).enumerate() {
                let p = m.tri(t);
                let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                dd.glass.extend(p.map(|p| v(p, red)));
                for k in 0..3 {
                    let (a, b) = (i[k], i[(k + 1) % 3]);
                    // an edge is drawn where its two sides stand at an angle
                    if sides.insert((a, b), n).is_none() && sides.get(&(b, a)).is_some_and(|o| o.dot(n) < 0.9) {
                        dd.lines.extend([v(p[k], line), v(p[(k + 1) % 3], line)]);
                    }
                }
            }
        }
        // pads of points are no bodies: without this they are not seen before there is a part
        if let Some(s) = &self.sim.join.draft {
            let acts = s.case(self.sim.join.case).map_or(&[][..], |c| &c.acts[..]);
            for (i, p) in s.places.iter().enumerate() {
                let JoinSpot::Point { at, pad } = &p.spot else { continue };
                let col = super::joinui::colour_of(acts.iter().find(|a| a.place == i));
                for t in self.pad_shape(at, pad).unwrap_or_default() {
                    let nrm = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero().as_vec3().to_array();
                    tris.extend(t.map(|p| Vtx { pos: p.as_vec3().to_array(), nrm, col, fin: [0.0, 0.6, 0.0] }));
                }
            }
        }
        if let Some((_, m)) = self.grown() {
            // what grows is not the outcome on show
            let stress = if self.growing() { None } else { self.sim.tries.stress().filter(|s| s.0.len() == m.positions.len()) };
            for t in m.indices.chunks_exact(3) {
                let p = [0, 1, 2].map(|k| glam::Vec3::from(m.positions[t[k] as usize]));
                let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().to_array();
                let col = |k: usize| stress.map_or([0.93, 0.72, 0.30], |s| super::sim::ramp(s.0[t[k] as usize] / s.1.max(1e-12) as f32));
                tris.extend([0, 1, 2].map(|k| Vtx { pos: p[k].to_array(), nrm: n, col: col(k), fin: [0.0, 0.6, 0.0] }));
            }
        }
    }

    /// The forces of the load case on show as arrows, and for each three knobs that change its part
    /// along x, y and z.
    pub(super) fn generative_canvas(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        if self.ui_cfg.space != Space::Generative || self.dialog.is_some() {
            return;
        }
        if let Some(s) = self.sim.tries.stress().filter(|_| !self.growing() && self.sim.tries.shown(&self.doc.outcomes).is_some()) {
            self.colour_scale(painter, 0.0, s.1, "Stress, MPa");
        }
        let Some(s) = self.sim.join.draft.clone() else { return };
        if !self.sim.join.running() {
            self.areas_canvas(ui, painter, rect, size, &s.areas);
        }
        let case = self.sim.join.case;
        let Some(c) = s.case(case) else { return };
        let Some(sc) = self.scene.clone() else { return };
        let running = self.sim.join.running();
        self.other_loads(painter, rect, size, &s, c);
        for (n, a) in c.acts.iter().enumerate() {
            let Some(f) = &a.force else { continue };
            let Some((lo, hi)) = self.places_box(&s, Some(a.place)) else { continue };
            let num = |t: &str, d: Dim| sc.params.eval_field(t, d).ok().filter(|v| v.is_finite());
            let Some(v) = f.iter().map(|t| num(t, Dim::NONE)).collect::<Option<Vec<_>>>() else { continue };
            let force = DVec3::new(v[0], v[1], v[2]);
            let at = a.at.as_ref().and_then(|t| t.iter().map(|t| num(t, Dim::LENGTH)).collect::<Option<Vec<_>>>()).map_or((lo + hi) / 2.0, |v| DVec3::new(v[0], v[1], v[2]));
            let Some(b) = self.cam.project(at, size) else { continue };
            // how long a pixel is there
            let ((o, u), (o2, u2)) = (self.cam.ray(b, size), self.cam.ray(b + DVec2::X, size));
            let far = (at - o).dot(u);
            let per = (o2 + u2 * (far / u2.dot(u)) - (o + u * far)).length();
            let to = |p: DVec3| self.cam.project(p, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
            if let (Some(tail), Some(tip)) = (to(at), to(at + force.normalize_or_zero() * per * 1.35 * LONG as f64)) {
                let d = tip - tail;
                if d.length() > 4.0 {
                    let (u, w) = (d.normalized(), egui::vec2(-d.y, d.x).normalized());
                    painter.line_segment([tail, tip - u * 8.0], egui::Stroke::new(4.0, PUSH));
                    painter.add(egui::Shape::convex_polygon(vec![tip, tip - u * 14.0 + w * 7.0, tip - u * 14.0 - w * 7.0], PUSH, egui::Stroke::NONE));
                }
                let words = painter.layout_no_wrap(format!("{} N", super::sim::trim((force.length() * 100.0).round() / 100.0)), egui::FontId::proportional(13.0), Color32::WHITE);
                let r = egui::Rect::from_min_size(tip + egui::vec2(8.0, -8.0), words.size()).expand2(egui::vec2(5.0, 2.0));
                painter.rect_filled(r, 3.0, Color32::from_black_alpha(170));
                painter.galley(tip + egui::vec2(8.0, -8.0), words, Color32::WHITE);
            }
            if running {
                continue;
            }
            for (k, (way, col)) in [(DVec3::X, Color32::from_rgb(235, 80, 70)), (DVec3::Y, Color32::from_rgb(90, 200, 90)), (DVec3::Z, Color32::from_rgb(70, 140, 255))].into_iter().enumerate() {
                let key = format!("gen-force-{}-{}", a.place, ["x", "y", "z"][k]);
                if let Some(new) = self.force_handle(ui, painter, rect, size, &key, at, way, per, v[k], force.length(), col) {
                    let text = format!("{new}");
                    if let Some(f) = self.sim.join.draft.as_mut().and_then(|s| s.cases.get_mut(case)).and_then(|c| c.acts.get_mut(n)).and_then(|a| a.force.as_mut()) {
                        f[k] = text;
                    }
                }
            }
        }
    }

    /// The areas to keep out of: the one in hand has knobs to move it along x, y and z and one on each side to make it larger,
    /// the others a dot that takes them in hand.
    fn areas_canvas(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, areas: &[JoinArea]) {
        let Some(sc) = self.scene.clone() else { return };
        let hand = self.sim.join.area.min(areas.len().saturating_sub(1));
        for (i, a) in areas.iter().enumerate() {
            let len = |t: &String| sc.params.eval_field(t, Dim::LENGTH).ok().filter(|v| v.is_finite());
            let [Some(x), Some(y), Some(z)] = [0, 1, 2].map(|k| len(&a.at[k])) else { continue };
            let at = DVec3::new(x, y, z);
            let Some(b) = self.cam.project(at, size) else { continue };
            if i != hand {
                let dot = egui::Rect::from_center_size(rect.min + egui::vec2(b.x as f32, b.y as f32), egui::vec2(16.0, 16.0));
                let r = ui.interact(dot, egui::Id::unique(("gen-area", i)), egui::Sense::click()).on_hover_text(format!("{}: click to move it", a.name));
                self.handle_rects.insert(format!("gen-area-{i}"), dot);
                painter.circle(dot.center(), if r.hovered() { 6.0 } else { 4.5 }, AREA, egui::Stroke::new(1.0, Color32::BLACK));
                if r.clicked() {
                    self.sim.join.area = i;
                }
                continue;
            }
            // how long a pixel is there
            let ((o, u), (o2, u2)) = (self.cam.ray(b, size), self.cam.ray(b + DVec2::X, size));
            let far = (at - o).dot(u);
            let per = (o2 + u2 * (far / u2.dot(u)) - (o + u * far)).length();
            let half = match &a.shape {
                AreaShape::Box { size } => [0, 1, 2].map(|k| len(&size[k]).map(|v| v / 2.0)),
                AreaShape::Cylinder { axis, radius, length } => [0, 1, 2].map(|k| if k == *axis as usize % 3 { len(length).map(|v| v / 2.0) } else { len(radius) }),
                AreaShape::Ball { radius } => [len(radius); 3],
            };
            let ways = [(DVec3::X, Color32::from_rgb(235, 80, 70)), (DVec3::Y, Color32::from_rgb(90, 200, 90)), (DVec3::Z, Color32::from_rgb(70, 140, 255))];
            let mut now = a.clone();
            for (k, (way, col)) in ways.into_iter().enumerate() {
                let axis = ["x", "y", "z"][k];
                if plain(&a.at[k])
                    && let Some(v) = self.slide(ui, painter, rect, size, &format!("gen-area-at-{axis}"), at, way, per * LONG as f64 * 0.6, at[k], per, col, "drag to move the area along this axis")
                {
                    now.at[k] = mm(v);
                }
                let Some(half) = half[k] else { continue };
                // the side towards the low end is taken, and the other stays where it is
                let mut side = |app: &mut App, of: &mut String, whole: bool| {
                    if !plain(of) || whole && !plain(&a.at[k]) {
                        return;
                    }
                    let value = if whole { 2.0 * half } else { half };
                    if let Some(v) = app.slide(ui, painter, rect, size, &format!("gen-area-side-{axis}"), at, -way, half, value, per, AREA, "drag to make the area larger or smaller") {
                        if v > 0.0 {
                            *of = mm(v);
                            if whole {
                                now.at[k] = mm(at[k] + half - v / 2.0);
                            }
                        }
                    }
                };
                match &mut now.shape.clone() {
                    AreaShape::Box { size } => { side(self, &mut size[k], true); now.shape = AreaShape::Box { size: size.clone() }; }
                    AreaShape::Cylinder { axis, radius, length } => {
                        let long = *axis as usize % 3;
                        // one knob for the radius is enough
                        if k == long { side(self, length, true) } else if k == (long + 1) % 3 { side(self, radius, false) }
                        now.shape = AreaShape::Cylinder { axis: *axis, radius: radius.clone(), length: length.clone() };
                    }
                    AreaShape::Ball { radius } => { if k == 0 { side(self, radius, false) } now.shape = AreaShape::Ball { radius: radius.clone() }; }
                }
            }
            if now != *a && let Some(d) = self.sim.join.draft.as_mut().and_then(|s| s.areas.get_mut(i)) {
                *d = now;
            }
        }
    }

    /// Moments as arrows that go round, pressures as arrows on their faces, and the weight.
    fn other_loads(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2, s: &JoinStudy, c: &construct_model::generative::JoinLoads) {
        let Some(sc) = &self.scene else { return };
        let to = |p: DVec3| self.cam.project(p, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let num = |t: &str| sc.params.eval_field(t, Dim::NONE).ok().filter(|v| v.is_finite());
        let three = |t: &[String; 3]| Some(DVec3::new(num(&t[0])?, num(&t[1])?, num(&t[2])?)).filter(|v| v.length() > 0.0);
        // so many mm are as long as an arrow there
        let long = |p: DVec3| (self.cam.eye() - p).length() * 0.09;
        let head = |tail: egui::Pos2, tip: egui::Pos2| {
            let d = tip - tail;
            if d.length() > 0.5 {
                let (u, w) = (d.normalized(), egui::vec2(-d.y, d.x).normalized());
                painter.add(egui::Shape::convex_polygon(vec![tip + u * 7.0, tip - u * 5.0 + w * 6.0, tip - u * 5.0 - w * 6.0], PUSH, egui::Stroke::NONE));
            }
        };
        let label = |at: egui::Pos2, t: String| {
            let words = painter.layout_no_wrap(t, egui::FontId::proportional(13.0), Color32::WHITE);
            painter.rect_filled(egui::Rect::from_min_size(at, words.size()).expand2(egui::vec2(5.0, 2.0)), 3.0, Color32::from_black_alpha(170));
            painter.galley(at, words, Color32::WHITE);
        };
        let line = egui::Stroke::new(3.0, PUSH);
        for a in &c.acts {
            let Some((lo, hi)) = self.places_box(s, Some(a.place)) else { continue };
            let at = (lo + hi) / 2.0;
            if let Some(m) = a.moment.as_ref().and_then(three) {
                let way = m.normalize();
                let x = way.any_orthonormal_vector();
                let y = way.cross(x);
                let r = long(at) * 0.8;
                let round: Vec<egui::Pos2> = turn_of(x, y).filter_map(|d| to(at + d * r)).collect();
                if let [.., p, q] = round[..] {
                    painter.add(egui::Shape::line(round.clone(), line));
                    head(p, q);
                    label(q + egui::vec2(12.0, -8.0), format!("{} N·mm", super::sim::trim((m.length() * 100.0).round() / 100.0)));
                }
            }
            if let (Some(p), JoinSpot::Faces(f)) = (num(&a.pressure).filter(|p| *p != 0.0), &s.places[a.place].spot) {
                for (k, f) in f.iter().enumerate() {
                    let Some(b) = sc.body(f.body) else { continue };
                    let Some((_, mid, n)) = b.face_names.iter().position(|x| *x == f.name).and_then(|i| face_area_centre_normal(&b.mesh, i as u32)) else { continue };
                    let far = mid + n * long(mid);
                    // it presses the new part away from the face; less than none draws it there
                    let (from, on) = if p > 0.0 { (mid, far) } else { (far, mid) };
                    if let (Some(a), Some(b)) = (to(from), to(on)) {
                        painter.line_segment([a, b], line);
                        head(a, b);
                        if k == 0 {
                            label(a + egui::vec2(8.0, -8.0), format!("{} MPa", super::sim::trim(p)));
                        }
                    }
                }
            }
        }
        if let (Some(g), Some((lo, hi))) = (c.gravity.as_ref().and_then(three), self.places_box(s, None)) {
            // beside the places, as it is of no one of them
            let from = DVec3::new(lo.x, lo.y, hi.z);
            if let (Some(a), Some(b)) = (to(from), to(from + g.normalize() * long(from))) {
                painter.line_segment([a, b], line);
                head(a, b);
                label(a + egui::vec2(10.0, -8.0), format!("weight, {} m/s²", super::sim::trim((g.length() * 100.0).round() / 100.0)));
            }
        }
    }

    /// A knob `out` mm along `way` from a place, that slides along it: what `value` becomes while it is dragged, in steps that
    /// suit the size of the view.
    #[allow(clippy::too_many_arguments)]
    fn slide(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, key: &str, at: DVec3, way: DVec3, out: f64, value: f64, per: f64, col: Color32, tip: &str) -> Option<f64> {
        let to = |p: DVec3| self.cam.project(p, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let (b, t) = (to(at)?, to(at + way * out)?);
        // seen from its end it cannot be dragged
        if (to(at + way * per * 40.0)? - b).length() < 8.0 {
            return None;
        }
        let knob = egui::Rect::from_center_size(t, egui::vec2(16.0, 16.0));
        let r = ui.interact(knob, egui::Id::unique(("gen-slide", key)), egui::Sense::drag()).on_hover_text(tip);
        self.handle_rects.insert(key.to_string(), knob);
        let hot = r.hovered() || r.dragged();
        painter.line_segment([b, t], egui::Stroke::new(1.0, col.gamma_multiply(0.7)));
        painter.circle(t, if hot { 6.0 } else { 4.5 }, if hot { Color32::from_rgb(255, 196, 90) } else { col }, egui::Stroke::new(1.0, Color32::BLACK));
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        // from where it was when the drag began, as the place moves along
        let along = |base: DVec3, p: egui::Pos2| {
            let (o, v) = self.cam.ray(DVec2::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64), size);
            line_param_nearest_ray(base, way, o, v)
        };
        if r.drag_started() {
            let t0 = along(at, r.interact_pointer_pos()?)?;
            self.handle_drag = Some(HandleDrag { key: key.to_string(), base: at, dir: way, side: DVec3::ZERO, v0: value, t0 });
            return None;
        }
        if r.drag_stopped() {
            self.handle_drag = None;
            return None;
        }
        let d = self.handle_drag.as_ref().filter(|d| r.dragged() && d.key == key)?;
        let now = along(d.base, r.interact_pointer_pos()?)?;
        Some(snap_force(d.v0 + (now - d.t0), per * 150.0))
    }

    /// A knob beside a force that changes one part of it by dragging along that axis: over its own length
    /// by as much as the whole force was. The new amount while it is dragged.
    #[allow(clippy::too_many_arguments)]
    fn force_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, key: &str, at: DVec3, way: DVec3, per: f64, value: f64, whole: f64, col: Color32) -> Option<f64> {
        let to = |p: DVec3| self.cam.project(p, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let long = per * LONG as f64 * 0.6;
        let (b, t) = (to(at)?, to(at + way * long)?);
        // seen from its end it cannot be dragged
        if (t - b).length() < 12.0 {
            return None;
        }
        let r = ui.interact(egui::Rect::from_center_size(t, egui::vec2(16.0, 16.0)), egui::Id::unique(("gen-force", key)), egui::Sense::drag()).on_hover_text("drag to change the force along this axis");
        self.handle_rects.insert(key.to_string(), egui::Rect::from_center_size(t, egui::vec2(16.0, 16.0)));
        let hot = r.hovered() || r.dragged();
        painter.line_segment([b, t], egui::Stroke::new(1.0, col.gamma_multiply(0.7)));
        painter.circle(t, if hot { 6.0 } else { 4.5 }, if hot { Color32::from_rgb(255, 196, 90) } else { col }, egui::Stroke::new(1.0, Color32::BLACK));
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let along = |p: egui::Pos2| {
            let (o, v) = self.cam.ray(DVec2::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64), size);
            line_param_nearest_ray(at, way, o, v)
        };
        if r.drag_started() {
            let t0 = along(r.interact_pointer_pos()?)?;
            // `side.x` keeps the size of the force, `side.y` how many mm stand for it
            self.handle_drag = Some(HandleDrag { key: key.to_string(), base: at, dir: way, side: DVec3::new(if whole > 0.0 { whole } else { 100.0 }, long, 0.0), v0: value, t0 });
            return None;
        }
        if r.drag_stopped() {
            self.handle_drag = None;
            return None;
        }
        let d = self.handle_drag.as_ref().filter(|d| r.dragged() && d.key == key)?;
        let now = along(r.interact_pointer_pos()?)?;
        Some(snap_force(d.v0 + (now - d.t0) / d.side.y * d.side.x, d.side.x))
    }
}

/// A line of radii and heights turned about z, looking to the right of its way.
fn turned(rings: &[(f64, f64)]) -> Vec<[DVec3; 3]> {
    const N: usize = 32;
    let at = |(r, z): (f64, f64), k: usize| { let (s, c) = (k as f64 / N as f64 * std::f64::consts::TAU).sin_cos(); DVec3::new(r * c, r * s, z) };
    rings
        .windows(2)
        .flat_map(|w| (0..N).flat_map(move |k| { let (a, b, c, d) = (at(w[0], k), at(w[0], k + 1), at(w[1], k + 1), at(w[1], k)); [[a, b, c], [a, c, d]] }))
        .filter(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() > 1e-12)
        .collect()
}

/// Three quarters of a turn from `x` over `y`, in small steps.
fn turn_of(x: DVec3, y: DVec3) -> impl Iterator<Item = DVec3> {
    (0..=27).map(move |k| { let (s, c) = (k as f64 * 10.0).to_radians().sin_cos(); x * c + y * s })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disc with a hole and a ball are closed, look out, and have their volume but for the flat sides of
    /// 32 to a round.
    #[test]
    fn pads_are_drawn_as_what_they_are() {
        let volume = |rings: &[(f64, f64)]| turned(rings).iter().map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum::<f64>();
        let round = 16.0 * (std::f64::consts::TAU / 32.0).sin();
        assert!((volume(&[(3.0, -2.0), (8.0, -2.0), (8.0, 2.0), (3.0, 2.0), (3.0, -2.0)]) - round * 55.0 * 4.0).abs() < 1e-9);
        let ball: Vec<_> = (0..=12).map(|k| { let (s, c) = (k as f64 * 15.0).to_radians().sin_cos(); (5.0 * s, -5.0 * c) }).collect();
        let v = volume(&ball) / (500.0 / 3.0 * std::f64::consts::PI);
        assert!((0.97..1.0).contains(&v), "{v}");
    }

    /// Seen from the tip of its axis a positive moment turns counter-clockwise.
    #[test]
    fn a_moment_goes_round_its_axis_by_the_right_hand() {
        let way = DVec3::new(1.0, 2.0, -0.5).normalize();
        let x = way.any_orthonormal_vector();
        let all: Vec<DVec3> = turn_of(x, way.cross(x)).collect();
        assert!(all.windows(2).all(|w| w[0].cross(w[1]).dot(way) > 0.1));
    }

    /// An area is moved by the knobs on its middle and made larger by those on its sides, whose other side stays; what is worked
    /// out from a parameter has no knob; and one that is not in hand is taken by its dot.
    #[test]
    fn areas_are_dragged_in_the_view() {
        use super::super::logic::Run;
        let mut r = Run::new();
        r.shown();
        r.a.set_space(Space::Generative);
        let text = |t: [&str; 3]| t.map(String::from);
        let area = |name: &str, at: [&str; 3], shape| JoinArea { name: name.into(), at: text(at), shape };
        r.a.sim.join.draft = Some(JoinStudy { name: "A".into(), areas: vec![area("one", ["0", "0", "0"], AreaShape::Box { size: text(["20 mm", "20 mm", "2 * 10 mm"]) }), area("two", ["40", "0", "0"], AreaShape::Ball { radius: "8".into() })], ..Default::default() });
        (r.a.cam.target, r.a.cam.distance) = (DVec3::new(20.0, 0.0, 0.0), 150.0);
        (0..4).for_each(|_| r.frame(vec![]));
        let areas = |r: &Run| r.a.sim.join.draft.as_ref().unwrap().areas.clone();
        let num = |t: &str| t.trim_end_matches("mm").trim().parse::<f64>().unwrap();
        let pull = |r: &mut Run, key: &str, by: egui::Vec2| {
            let from = r.a.handle_rects.get(key).unwrap_or_else(|| panic!("no knob {key}: {:?}", r.a.handle_rects.keys())).center();
            r.drag(from, from + by, Default::default());
            r.frame(vec![]);
        };
        // which way an axis runs on the screen
        let on = |r: &Run, d: DVec3| { let at = |p: DVec3| r.a.cam.project(p, r.a.viewport_size).unwrap(); let v = at(d * 10.0) - at(DVec3::ZERO); egui::vec2(v.x as f32, v.y as f32) };
        let by = on(&r, DVec3::X);
        pull(&mut r, "gen-area-at-x", by);
        let one = areas(&r)[0].clone();
        assert!((num(&one.at[0]) - 10.0).abs() < 1.5 && one.at[1..] == ["0", "0"] && one.shape == AreaShape::Box { size: text(["20 mm", "20 mm", "2 * 10 mm"]) }, "{one:?}");
        // the low side goes out by about 10: larger by that, and the high side where it was
        let high = num(&one.at[0]) + 10.0;
        let by = on(&r, -DVec3::X);
        pull(&mut r, "gen-area-side-x", by);
        let one = areas(&r)[0].clone();
        let AreaShape::Box { size } = &one.shape else { panic!() };
        assert!((num(&size[0]) - 30.0).abs() < 1.5 && (num(&one.at[0]) + num(&size[0]) / 2.0 - high).abs() < 1e-3, "{one:?}");
        assert!(r.a.handle_rects.contains_key("gen-area-side-y") && !r.a.handle_rects.contains_key("gen-area-side-z"));
        // the other one
        let dot = r.a.handle_rects["gen-area-1"].center();
        r.click_at(dot);
        r.a.handle_rects.clear();
        r.frame(vec![]);
        assert!(r.a.sim.join.area == 1 && r.a.handle_rects.contains_key("gen-area-0"));
        let by = on(&r, -DVec3::X) * 0.5;
        pull(&mut r, "gen-area-side-x", by);
        let two = areas(&r)[1].clone();
        assert!(matches!(&two.shape, AreaShape::Ball { radius } if (num(radius) - 13.0).abs() < 1.5) && two.at == text(["40", "0", "0"]), "{two:?}");
    }

    #[test]
    fn a_dragged_force_is_a_round_number() {
        assert_eq!([snap_force(103.7, 100.0), snap_force(-9.96, 10.0), snap_force(0.3, 100.0), snap_force(1234.0, 1000.0)], [104.0, -10.0, 0.0, 1240.0]);
        assert_eq!([snap_force(0.0123, 0.01), snap_force(7.0, 0.0)], [0.0124, 7.0]);
    }
}
