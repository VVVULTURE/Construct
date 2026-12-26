//! Choosing things: by a box, a loop or by painting over them, and from the SELECT menu by
//! name, by size, all at once or the other way round.

use super::*;
use pick::{Region, WinItem, WinWhat};

/// How a left-drag selects.
pub const WINDOW: u8 = 0;
pub const FREEFORM: u8 = 1;
pub const PAINT: u8 = 2;

/// The priorities: only this one kind is taken.
pub const BODY: u8 = 1;
pub const FACE: u8 = 2;
pub const EDGE: u8 = 3;
pub const COMPONENT: u8 = 4;

/// What a click, a window or a brush may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Takes {
    pub bodies: bool,
    pub faces: bool,
    pub edges: bool,
    pub vertices: bool,
    pub sketches: bool,
    pub planes: bool,
    pub axes: bool,
    pub joints: bool,
    pub profiles: bool,
    pub points: bool,
    pub curves: bool,
    pub components: bool,
}

impl crate::workspace::UiSettings {
    pub fn takes(&self) -> Takes {
        let p = self.sel_priority;
        if (BODY..=COMPONENT).contains(&p) {
            return Takes { bodies: p == BODY, faces: p == FACE, edges: p == EDGE, vertices: false, sketches: false, planes: false, axes: false, joints: false, profiles: false, points: false, curves: false, components: p == COMPONENT };
        }
        Takes { bodies: self.sel_bodies, faces: self.sel_faces, edges: self.sel_edges, vertices: self.sel_vertices, sketches: self.sel_sketches, planes: self.sel_planes, axes: self.sel_axes, joints: self.sel_joints, profiles: self.sel_profiles, points: self.sel_points, curves: self.sel_curves, components: false }
    }
}

/// The bodies of the components these belong to, with what is inside those: of each that has
/// any of them, or only of those that are shown nowhere else.
pub fn by_component(all: &[construct_model::component::Component], shown: &dyn Fn(BodyId) -> bool, caught: &[BodyId], any: bool) -> Vec<BodyId> {
    let mut out: Vec<BodyId> = Vec::new();
    for c in all.iter().filter(|c| c.bodies.iter().any(|b| caught.contains(b))) {
        let within = || component::with_parts(all, &c.name).into_iter().flat_map(|c| c.bodies.iter().copied()).filter(|b| shown(*b));
        if any || within().all(|b| caught.contains(&b)) {
            out.extend(within().filter(|b| !out.contains(b)).collect::<Vec<_>>());
        }
    }
    out
}

#[derive(Default)]
pub struct SelectUi {
    pub boundary: Option<boundary::Boundary>,
    /// The loop being drawn, in the panel's points.
    pub path: Vec<DVec2>,
    /// Where painting has got to.
    pub paint: Option<DVec2>,
    name: String,
    /// What the next selection set is to be called.
    set: String,
    size: [String; 2],
}

/// Puts what was caught into the selection: instead of it, added to it (Shift), or each
/// one the other way round (Ctrl).
pub fn merge(sel: &mut Vec<Sel>, new: Vec<Sel>, shift: bool, ctrl: bool) {
    if !(shift || ctrl) {
        sel.clear();
    }
    let before = sel.len();
    for x in new {
        match sel.iter().position(|y| y.same(&x)) {
            // only what was selected before: the halves of a rim come as the same edge twice
            Some(i) if ctrl && i < before => {
                sel[i] = Sel::Feature(FeatureId(0));
            }
            Some(_) => {}
            None => sel.push(x),
        }
    }
    sel.retain(|s| *s != Sel::Feature(FeatureId(0)));
}

impl App {
    /// What a drag collects, by the priority and the filters.
    fn collects(&self) -> Option<WinWhat> {
        let t = self.ui_cfg.takes();
        [(t.faces, WinWhat::Faces), (t.edges, WinWhat::Edges), (t.bodies || t.components, WinWhat::Bodies), (t.vertices, WinWhat::Vertices)].into_iter().find(|x| x.0).map(|x| x.1)
    }

    /// With the component priority, the components of these bodies (`any`: also those only
    /// partly among them); else the same again.
    fn whole_components(&self, sel: Vec<Sel>, any: bool) -> Vec<Sel> {
        if self.ui_cfg.sel_priority != COMPONENT {
            return sel;
        }
        let caught: Vec<BodyId> = sel.iter().filter_map(|s| if let Sel::Body(b) = s { Some(*b) } else { None }).collect();
        let shown = |b: BodyId| self.scene.as_ref().and_then(|s| s.body(b)).is_some_and(|b| b.visible);
        by_component(&self.doc.components, &shown, &caught, any).into_iter().map(Sel::Body).collect()
    }

    fn picked_items(&self, s: &Scene, items: &[WinItem], what: WinWhat) -> Vec<Sel> {
        let one = |it: &WinItem| {
            let bd = &s.bodies[it.body];
            let of = |names: &[String], i: usize| names.get(i).map_or(0, |n| construct_model::naming::pieces(names, n));
            let hint = |of: u32| Hint { point: it.point, dir: it.dir, of };
            Some(match (what, it.index) {
                (WinWhat::Faces, Some(i)) => Sel::Face { body: bd.id, name: bd.face_names.get(i)?.clone(), hint: hint(of(&bd.face_names, i)) },
                (WinWhat::Edges, Some(i)) => {
                    let i = self.rims_of(bd.id, &bd.mesh).get(i).copied().flatten().map_or(i, |o| o.min(i));
                    Sel::Edge { body: bd.id, name: bd.edge_names.get(i)?.clone(), hint: hint(of(&bd.edge_names, i)) }
                }
                (WinWhat::Vertices, Some(i)) => self.vertex(s, it.body, i, it.point)?,
                _ => Sel::Body(bd.id),
            })
        };
        items.iter().filter_map(one).collect()
    }

    pub(super) fn select_region(&mut self, region: &Region, size: DVec2, m: egui::Modifiers) {
        let Some(s) = self.scene.clone() else { return };
        let mut new = vec![];
        if let Some(what) = self.collects() {
            let items = pick::region_pick(&s, &self.cam, size, Some(region), self.ui_cfg.sel_through, what);
            new = self.whole_components(self.picked_items(&s, &items, what), region.crossing);
        }
        // nothing of bodies there: what is drawn
        if new.is_empty() {
            new = self.drawn(&s, size, Some(region));
        }
        merge(&mut self.sel, new, m.shift, m.ctrl);
    }

    /// Everything the priority and filters allow.
    fn everything(&self) -> Vec<Sel> {
        let Some(s) = &self.scene else { return vec![] };
        let Some(what) = self.collects() else { return self.drawn(s, DVec2::ONE, None) };
        let mut all = Vec::new();
        merge(&mut all, self.picked_items(s, &pick::region_pick(s, &self.cam, DVec2::ONE, None, true, what), what), false, false);
        if all.is_empty() {
            return self.drawn(s, DVec2::ONE, None);
        }
        self.whole_components(all, true)
    }

    fn drawn(&self, s: &Scene, size: DVec2, region: Option<&Region>) -> Vec<Sel> {
        let half = f64::from(self.model_extent) / 2.0;
        let planes: Vec<(FeatureId, [DVec3; 4])> = shown_planes(s, &self.doc, self.home_planes())
            .filter_map(|(p, fr)| match p {
                PlaneRef::Construction(f) | PlaneRef::Copy(f, _) => Some((f, plane_corners(&fr, half))),
                _ => None,
            })
            .collect();
        let hidden = |f: FeatureId| !self.show_sketches || self.doc.hidden_sketches.contains(&f);
        parts::region_parts(s, &self.cam, size, region, self.ui_cfg.sel_through, &self.ui_cfg.takes(), &hidden, &planes)
    }

    pub(super) fn select_all(&mut self) {
        self.sel = self.everything();
        self.say_selected();
    }

    fn select_others(&mut self) {
        let was = std::mem::take(&mut self.sel);
        self.sel = self.everything().into_iter().filter(|x| !was.iter().any(|y| y.same(x))).collect();
        self.say_selected();
    }

    pub(super) fn say_selected(&mut self) {
        let n = self.sel.len();
        self.info(format!("{n} selected"));
    }

    /// The bodies whose name has this in it, whatever the case.
    fn select_named(&mut self) {
        let t = self.select.name.trim().to_lowercase();
        if t.is_empty() {
            return self.error("Type a name, or a part of one.");
        }
        let s = self.scene.clone();
        self.sel = s.iter().flat_map(|s| &s.bodies).filter(|b| b.visible && b.name.to_lowercase().contains(&t)).map(|b| Sel::Body(b.id)).collect();
        self.say_selected();
    }

    /// The bodies whose longest side, along X, Y or Z, is between two lengths.
    fn select_sized(&mut self) {
        let Some(s) = self.scene.clone() else { return };
        let mut at = [0.0, f64::INFINITY];
        for (v, t) in at.iter_mut().zip(&self.select.size) {
            if !t.trim().is_empty() {
                match s.params.eval_field(t, construct_params::Dim::LENGTH) {
                    Ok(x) => *v = x,
                    Err(e) => return self.error(format!("{t}: {e}")),
                }
            }
        }
        let side = |b: &SceneBody| {
            let (lo, hi) = b.mesh.positions.iter().fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(l, h), p| (l.min((*p).into()), h.max((*p).into())));
            f64::from((hi - lo).max_element())
        };
        // the display mesh holds single-precision numbers
        let fits = |d: f64| d >= at[0] - 1e-4 && d <= at[1] + 1e-4;
        self.sel = s.bodies.iter().filter(|b| b.visible && fits(side(b))).map(|b| Sel::Body(b.id)).collect();
        self.say_selected();
    }

    /// What lies under a place in the view when no dialog is open: a face or an edge, as the
    /// filters have it.
    pub(super) fn free_hit(&self, lp: DVec2, size: DVec2) -> Option<Hit> {
        let s = self.scene.as_ref()?;
        let t = self.ui_cfg.takes();
        let edge = if t.edges { pick::pick_edge(s, &self.cam, lp, size, 6.0) } else { None };
        edge.or_else(|| {
            if !(t.faces || t.bodies || t.components) {
                return None;
            }
            let (o, d) = self.cam.ray(lp, size);
            pick::pick_face(s, o, d)
        })
    }

    /// What a click there takes: the thing itself, its body (a double-click, or where faces
    /// are not taken), or every body of its component.
    pub(super) fn as_wanted(&self, s: Sel, double: bool) -> Vec<Sel> {
        let t = self.ui_cfg.takes();
        let body = match &s {
            Sel::Face { body, .. } if t.components || (t.bodies && (double || !t.faces)) => *body,
            Sel::Edge { body, .. } if t.components || (t.bodies && double) => *body,
            _ => return vec![s],
        };
        self.whole_components(vec![Sel::Body(body)], true)
    }

    /// A click in the view with no dialog open.
    pub(super) fn click_select(&mut self, s: Sel, double: bool, additive: bool) {
        let mut all = self.as_wanted(s, double);
        match all.len() {
            0 => {
                if !additive {
                    self.sel.clear();
                }
                self.info("That body is in no component.");
            }
            1 => self.toggle_sel(all.remove(0), additive),
            // all of a component, or none of it
            _ => {
                let had = all.iter().all(|x| self.sel.iter().any(|y| y.same(x)));
                if had {
                    self.sel.retain(|y| !all.iter().any(|x| x.same(y)));
                } else {
                    merge(&mut self.sel, all, additive, false);
                }
            }
        }
    }

    /// The corner of a body where an edge ends.
    pub(super) fn vertex(&self, s: &Scene, body: usize, edge: usize, at: DVec3) -> Option<Sel> {
        let b = &s.bodies[body];
        let line = &b.mesh.edges.get(edge)?.1;
        let p = |q: &[f32; 3]| DVec3::from(q.map(f64::from));
        let (first, last) = (p(line.first()?), p(line.last()?));
        let dir = if first.distance(at) < last.distance(at) { p(&line[1]) - first } else { last - p(&line[line.len() - 2]) };
        Some(Sel::Vertex { edge: EdgeRef { body: b.id, name: b.edge_names.get(edge)?.clone(), hint: Some(Hint { point: at, dir: dir.normalize_or_zero(), of: construct_model::naming::pieces(&b.edge_names, b.edge_names.get(edge)?) }) }, at })
    }

    /// The corner under a place in the view, where the filters allow it.
    pub(super) fn free_vertex(&self, lp: DVec2, size: DVec2) -> Option<Sel> {
        let s = self.scene.as_ref()?;
        if !self.ui_cfg.takes().vertices {
            return None;
        }
        let (b, e, at) = pick::pick_vertex(s, &self.cam, lp, size, 6.0, &|i| self.rims_of(s.bodies[i].id, &s.bodies[i].mesh))?;
        self.vertex(s, b, e, at)
    }

    /// Dots on the corners that are selected, or would be by a click.
    pub(super) fn draw_vertices(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        self.draw_parts(painter, rect, size);
        self.draw_points(painter, rect, size);
        if let Some((_, at)) = &self.over_land {
            let on: Vec<egui::Pos2> = at.iter().filter_map(|p| self.cam.project(*p, size)).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
            match on[..] {
                [q] => drop(painter.circle(q, 5.0, Color32::from_rgb(255, 170, 60), egui::Stroke::new(1.5, Color32::from_rgb(40, 30, 20)))),
                [a, b] => drop(painter.line_segment([a, b], egui::Stroke::new(3.0, Color32::from_rgb(255, 170, 60)))),
                _ => {}
            }
        }
        for s in self.sel.iter().chain(&self.over_vertex) {
            if let Sel::Vertex { at, .. } = s
                && let Some(q) = self.cam.project(*at, size)
            {
                painter.circle(rect.min + egui::vec2(q.x as f32, q.y as f32), 5.0, Color32::from_rgb(255, 170, 60), egui::Stroke::new(1.5, Color32::from_rgb(40, 30, 20)));
            }
        }
    }

    /// Selects what is in a set, as far as it is still there.
    fn take_set(&mut self, i: usize) {
        let (Some(set), Some(s)) = (self.doc.selection_sets.get(i).cloned(), self.scene.clone()) else { return };
        let there: Vec<Sel> = set.of.iter().filter_map(|x| match x {
            Chosen::Face(f) => s.body(f.body).filter(|b| b.face_names.contains(&f.name)).and(f.hint).map(|hint| Sel::Face { body: f.body, name: f.name.clone(), hint }),
            Chosen::Edge(e) => s.body(e.body).filter(|b| b.edge_names.contains(&e.name)).and(e.hint).map(|hint| Sel::Edge { body: e.body, name: e.name.clone(), hint }),
            Chosen::Body(b) => s.body(*b).map(|_| Sel::Body(*b)),
            Chosen::Feature(f) => self.doc.active().iter().any(|x| x.id == *f && !x.suppressed).then_some(Sel::Feature(*f)),
        }).collect();
        let lost = set.of.len() - there.len();
        self.sel = there;
        if lost == 0 {
            self.info(format!("{}: {} selected", set.name, self.sel.len()));
        } else {
            self.info(format!("{}: {} selected, {lost} of the set {} not there now", set.name, self.sel.len(), if lost == 1 { "is" } else { "are" }));
        }
    }

    /// The construction axes and joints the filters let through, with the ends of the line each is drawn as.
    fn free_lines(&self) -> Vec<(FeatureId, [DVec3; 2])> {
        let (Some(s), t) = (&self.scene, self.ui_cfg.takes()) else { return vec![] };
        let long = f64::from(self.model_extent) * 0.75;
        let line = |(o, d): &(DVec3, DVec3), by: f64| [*o - *d * by, *o + *d * by];
        let axes = s.axes.iter().map(|(f, a)| (*f, a)).chain(s.axis_copies.iter().map(|(k, a)| (k.0, a))).filter(|(f, _)| t.axes && !self.doc.hidden_sketches.contains(f));
        s.joints.iter().filter(|_| t.joints).map(|(f, j)| (*f, line(j, 8.0))).chain(axes.map(|(f, a)| (f, line(a, long)))).collect()
    }

    /// The axis or joint under a place in the view, unless a face hides it there.
    fn free_line(&self, lp: DVec2, size: DVec2) -> Option<FeatureId> {
        let s = self.scene.as_ref()?;
        let (o, d) = self.cam.ray(lp, size);
        let near = self.free_lines().into_iter().filter_map(|(f, [a, b])| {
            let on = pick::closest_on_segment_to_ray(a, b, o, d);
            let q = self.cam.project(on, size)?;
            Some((DVec2::new(q.x, q.y).distance(lp), f, (on - o).dot(d)))
        });
        let (_, f, far) = near.filter(|n| n.0 <= 5.0).min_by(|a, b| a.0.total_cmp(&b.0))?;
        let hidden = matches!(pick::pick_face(s, o, d), Some(Hit::Face { t, .. }) if t < far - 1e-3 * far.max(1.0));
        (!hidden).then_some(f)
    }

    /// Marks the axes and joints that are pointed at or selected.
    pub(super) fn mark_lines(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        for (f, ends) in self.free_lines() {
            if self.over_feature != Some(f) && !self.sel.contains(&Sel::Feature(f)) {
                continue;
            }
            let at: Vec<egui::Pos2> = ends.iter().filter_map(|p| self.cam.project(*p, size)).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
            if at.len() == 2 {
                painter.add(egui::Shape::line(at, egui::Stroke::new(3.0, Color32::from_rgb(255, 170, 60))));
            }
        }
    }

    /// Whether a feature is drawn as a line in the view.
    pub(super) fn drawn_as_line(&self, f: FeatureId) -> bool {
        self.scene.as_ref().is_some_and(|s| s.joints.contains_key(&f) || s.axes.contains_key(&f) || s.axis_copies.keys().any(|k| k.0 == f))
    }

    /// The sketch or construction plane under a place in the view, where the filters allow
    /// it. An edge there goes before both, and a face before a plane behind it.
    pub(super) fn free_feature(&self, lp: DVec2, size: DVec2, hit: &Option<Hit>) -> Option<FeatureId> {
        let s = self.scene.as_ref()?;
        let t = self.ui_cfg.takes();
        if matches!(hit, Some(Hit::Edge { .. })) {
            return None;
        }
        if t.planes
            && let Some(f) = self.point_at(lp, size)
        {
            return Some(f);
        }
        if (t.axes || t.joints)
            && let Some(f) = self.free_line(lp, size)
        {
            return Some(f);
        }
        let sketch = (t.sketches && self.show_sketches).then(|| pick::pick_sketch(s, &self.cam, lp, size, 5.0, &|f| self.doc.hidden_sketches.contains(&f))).flatten();
        sketch.or_else(|| {
            let plane = t.planes.then(|| self.seen_plane(lp, size)).flatten()?;
            match plane.0 {
                PlaneRef::Construction(f) | PlaneRef::Copy(f, _) => Some(f),
                _ => None,
            }
        })
    }

    /// Takes everything between where painting was and the pointer.
    pub(super) fn paint_to(&mut self, to: DVec2, size: DVec2) {
        let Some(at) = &mut self.select.paint else { return };
        let from = std::mem::replace(at, to);
        let steps = ((to - from).length() / 4.0).ceil().max(1.0) as usize;
        for k in 0..=steps {
            let p = from.lerp(to, k as f64 / steps as f64);
            let found = self.free_vertex(p, size).or_else(|| self.free_hit(p, size).and_then(|h| self.hit_to_sel(&h))).or_else(|| self.free_part(p, size, &None)).or_else(|| self.free_profile(p, size, &None));
            for s in found.map(|s| self.as_wanted(s, false)).into_iter().flatten() {
                if !self.sel.iter().any(|x| x.same(&s)) {
                    self.sel.push(s);
                }
            }
        }
    }

    /// The SELECT dropdown. Returns true when a setting changed.
    pub(super) fn select_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let mut marks: Vec<(String, egui::Rect)> = vec![];
        let c = &mut self.ui_cfg;
        let mut ch = false;
        let mut row = |r: egui::Response, key: &str| {
            marks.push((format!("select-{key}"), r.rect));
            r
        };
        ui.label(RichText::new("A left-drag selects").strong());
        for (mode, key, label, tip) in [
            (WINDOW, "window", "In a window (1)", "Drag right for what lies wholly inside, left for anything touched. Starts on empty space."),
            (FREEFORM, "freeform", "In a freeform loop (2)", "Draw round things: clockwise for what lies wholly inside, the other way for anything touched."),
            (PAINT, "paint", "By painting (3)", "Everything the pointer passes over."),
        ] {
            if row(ui.radio(c.window_select && c.sel_mode == mode, label).on_hover_text(tip), key).clicked() {
                (c.window_select, c.sel_mode) = (true, mode);
                ch = true;
            }
        }
        if row(ui.radio(!c.window_select, "Nothing: it orbits"), "orbit").clicked() {
            c.window_select = false;
            ch = true;
        }
        ch |= row(ui.checkbox(&mut c.sel_through, "Select Through").on_hover_text("Windows and loops also take what is hidden behind other things"), "through").changed();
        ui.separator();
        ui.label(RichText::new("Selection priority").strong());
        ui.horizontal_wrapped(|ui| {
            for (p, key, label, tip) in [
                (0, "parts", "None", "Whatever the filters below allow"),
                (BODY, "whole", "Body", "Only whole bodies"),
                (FACE, "face-only", "Face", "Only faces"),
                (EDGE, "edge-only", "Edge", "Only edges"),
                (COMPONENT, "component", "Component", "Only whole components, with those inside them"),
            ] {
                ch |= row(ui.radio_value(&mut c.sel_priority, p, label).on_hover_text(tip), key).changed();
            }
        });
        ui.separator();
        ui.label(RichText::new("Selection filters").strong());
        let free = c.sel_priority == 0;
        for (on, key, label, tip) in [
            (&mut c.sel_bodies, "bodies", "Bodies", "A double-click takes a whole body"),
            (&mut c.sel_faces, "faces", "Faces", "Off: a click on a face takes its body"),
            (&mut c.sel_edges, "edges", "Edges", "Edges near the pointer"),
            (&mut c.sel_vertices, "vertices", "Vertices", "Corners near the pointer. A window takes them when nothing above is ticked, and parts of sketches and planes where it catches nothing of bodies."),
            (&mut c.sel_sketches, "sketches", "Sketches", "A click on a sketch's line takes the sketch"),
            (&mut c.sel_profiles, "profiles", "Sketch profiles", "A click inside a closed shape of a sketch takes it"),
            (&mut c.sel_points, "points", "Sketch points", "Points and ends of lines near the pointer"),
            (&mut c.sel_curves, "curves", "Sketch curves", "A click on a sketch's line takes only that line, not the whole sketch"),
            (&mut c.sel_planes, "planes", "Construction planes and points", "A click on one takes it"),
            (&mut c.sel_axes, "axes", "Construction axes", "A click on an axis takes it"),
            (&mut c.sel_joints, "joints", "Joints", "A click on the short yellow axis of a joint takes it"),
        ] {
            ch |= row(ui.add_enabled(free, egui::Checkbox::new(on, label)).on_hover_text(tip).on_disabled_hover_text("The priority above decides"), key).changed();
        }
        ui.separator();
        let all = row(ui.button("Select All (Ctrl+A)"), "all").clicked();
        let others = row(ui.button("Invert Selection"), "invert").clicked();
        let boundary = row(ui.button("By Boundary…").on_hover_text("Bodies inside, across or outside a box, cylinder or sphere round a body"), "by-boundary").clicked();
        let u = &mut self.select;
        let (mut named, mut sized) = (false, false);
        ui.horizontal(|ui| {
            let r = row(ui.add(egui::TextEdit::singleline(&mut u.name).hint_text("part of a name").desired_width(130.0)), "name");
            named = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            named |= row(ui.button("By Name").on_hover_text("Shown bodies with this in their name"), "by-name").clicked();
        });
        ui.horizontal(|ui| {
            for (t, hint, key) in u.size.iter_mut().zip(["from", "to"]).map(|(t, h)| (t, h, h)) {
                row(ui.add(egui::TextEdit::singleline(t).hint_text(hint).desired_width(60.0)), key);
            }
            sized = row(ui.button("By Size").on_hover_text("Shown bodies whose longest side along X, Y or Z is between these lengths; an empty one does not count"), "by-size").clicked();
        });
        ui.separator();
        ui.label(RichText::new("Selection sets").strong()).on_hover_text("Selections kept with the design, to be taken again");
        let mut sets = None;
        let mut take = None;
        for (i, s) in self.doc.selection_sets.iter().enumerate() {
            ui.horizontal(|ui| {
                if row(ui.button(format!("{} ({})", s.name, s.of.len())), &format!("set-{i}")).clicked() {
                    take = Some(i);
                }
                if row(ui.small_button("×").on_hover_text("forget this set; what is in it stays"), &format!("set-out-{i}")).clicked() {
                    let mut all = self.doc.selection_sets.clone();
                    all.remove(i);
                    sets = Some(all);
                }
            });
        }
        let kept: Vec<Chosen> = self.sel.iter().filter_map(|s| match s {
            Sel::Face { body, name, hint } => Some(Chosen::Face(FaceRef { body: *body, name: name.clone(), hint: Some(*hint) })),
            Sel::Edge { body, name, hint } => Some(Chosen::Edge(EdgeRef { body: *body, name: name.clone(), hint: Some(*hint) })),
            Sel::Body(b) => Some(Chosen::Body(*b)),
            Sel::Feature(f) => Some(Chosen::Feature(*f)),
            Sel::Vertex { .. } | Sel::Sketched { .. } => None,
        }).collect();
        let whole = kept.len() == self.sel.len();
        ui.horizontal(|ui| {
            let u = &mut self.select;
            row(ui.add(egui::TextEdit::singleline(&mut u.set).hint_text("name").desired_width(130.0)), "set-name");
            let name = u.set.trim().to_string();
            let again = self.doc.selection_sets.iter().position(|s| s.name == name);
            let r = ui.add_enabled(!name.is_empty() && !kept.is_empty() && whole, egui::Button::new(if again.is_some() { "Replace" } else { "Keep" }));
            let r = r.on_hover_text("Keeps what is selected now under this name").on_disabled_hover_text(if whole { "Select something and give it a name" } else { "Corners and parts of sketches cannot be kept in a set" });
            if row(r, "set-keep").clicked() {
                let mut all = self.doc.selection_sets.clone();
                let new = SelectionSet { name, of: kept };
                match again {
                    Some(i) => all[i] = new,
                    None => all.push(new),
                }
                sets = Some(all);
                u.set.clear();
            }
        });
        self.mark_handles(marks);
        if let Some(sets) = sets {
            self.apply(Command::SetSelectionSets { sets });
        }
        if let Some(i) = take {
            ui.close();
            self.take_set(i);
        }
        if all {
            self.select_all();
        }
        if others {
            self.select_others();
        }
        if boundary {
            ui.close();
            self.open_boundary();
        }
        if named {
            self.select_named();
        }
        if sized {
            self.select_sized();
        }
        ch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_priority_stands_for_all_the_filters() {
        let mut c = crate::workspace::UiSettings { sel_faces: false, ..Default::default() };
        let t = c.takes();
        assert!(t.bodies && !t.faces && t.edges && t.vertices && t.sketches && t.planes && t.profiles && t.points && !t.curves && !t.components);
        for p in [BODY, FACE, EDGE, COMPONENT] {
            c.sel_priority = p;
            let t = c.takes();
            assert_eq!([t.bodies, t.faces, t.edges, t.components].map(u8::from), [BODY, FACE, EDGE, COMPONENT].map(|q| u8::from(p == q)));
            assert!(!(t.vertices || t.sketches || t.planes || t.profiles || t.points || t.curves));
        }
    }

    #[test]
    fn components_are_taken_whole() {
        let b = |n| BodyId(FeatureId(n), 0);
        let c = |name: &str, parent: &str, bodies: Vec<BodyId>| component::Component { name: name.into(), parent: parent.into(), bodies, ..Default::default() };
        // a pump of two bodies with a shaft inside it, and a body in none
        let all = [c("Pump", "", vec![b(1), b(2)]), c("Shaft", "Pump", vec![b(3)])];
        let pick = |caught: &[BodyId], any| by_component(&all, &|_| true, caught, any);
        assert_eq!(pick(&[b(2)], true), [b(1), b(2), b(3)]);
        assert_eq!(pick(&[b(3)], true), [b(3)]);
        assert_eq!(pick(&[b(9)], true), []);
        // a window that holds only some of it takes the part it holds whole
        assert_eq!(pick(&[b(1), b(3)], false), [b(3)]);
        assert_eq!(pick(&[b(1), b(2), b(3), b(9)], false), [b(1), b(2), b(3)]);
        // what is hidden does not count
        assert_eq!(by_component(&all, &|x| x != b(3), &[b(1), b(2)], false), [b(1), b(2)]);
    }

    #[test]
    fn shift_adds_and_ctrl_turns_round() {
        let b = |n| Sel::Body(BodyId(FeatureId(n), 0));
        let mut s = vec![b(1), b(2)];
        merge(&mut s, vec![b(2), b(3), b(3)], true, false);
        assert_eq!(s, [b(1), b(2), b(3)]);
        merge(&mut s, vec![b(2), b(4), b(4)], false, true);
        assert_eq!(s, [b(1), b(3), b(4)]);
        merge(&mut s, vec![b(5)], false, false);
        assert_eq!(s, [b(5)]);
    }

    /// A joint and a construction axis are clicked in the view, each with its filter; what lies in front of one hides it.
    #[test]
    fn joints_and_axes_are_clicked() {
        use super::super::logic::{Run, linkage};
        let mut r = Run::new();
        let (_, [drive, _]) = linkage(&mut r, false);
        let axis = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ConstructionAxis { def: AxisDef::Points(points::no_spot(), points::no_spot()) }, index: None }).and_then(|a| a.feature);
        // (an axis through nothing is none: through two corners of the crank instead)
        if let Some(f) = axis {
            r.a.undo();
            assert!(r.a.doc.feature(f).is_none());
        }
        r.shown();
        let s = r.a.scene.clone().unwrap();
        let at = |p: [f64; 3]| {
            let b = s.bodies.iter().find(|b| b.mesh.edges.iter().any(|e| DVec3::from(e.1[0].map(f64::from)).distance(DVec3::from(p)) < 1e-6 || DVec3::from(e.1[e.1.len() - 1].map(f64::from)).distance(DVec3::from(p)) < 1e-6)).unwrap();
            let i = b.mesh.edges.iter().position(|e| [e.1[0], e.1[e.1.len() - 1]].iter().any(|q| DVec3::from(q.map(f64::from)).distance(DVec3::from(p)) < 1e-6)).unwrap();
            let end = DVec3::from(b.mesh.edges[i].1[0].map(f64::from)).distance(DVec3::from(p)) > 1e-6;
            AlignOn::Corner { corner: EdgeRef { body: b.id, name: b.edge_names[i].clone(), hint: None }, end }
        };
        let axis = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ConstructionAxis { def: AxisDef::Points(at([-5.0, -5.0, 0.0]), at([-5.0, -5.0, 4.0])) }, index: None }).unwrap().feature.unwrap();
        r.shown();
        assert!(r.a.scene.as_ref().unwrap().axes.contains_key(&axis), "{:?}", r.a.log);
        r.a.sel.clear();
        (r.a.cam.target, r.a.cam.distance) = (DVec3::new(0.0, 0.0, 5.0), 90.0);
        (0..3).for_each(|_| r.frame(vec![]));
        // the crank's joint stands in its hole, 8 up from the ground
        r.click_on(DVec3::new(0.0, 0.0, 7.0));
        assert_eq!(r.a.sel, vec![Sel::Feature(drive)], "{:?}", r.a.over_feature);
        r.click_on(DVec3::new(-5.0, -5.0, 12.0));
        assert_eq!(r.a.sel, vec![Sel::Feature(axis)]);
        // the panel beside the view names it and opens it
        r.frame(vec![]);
        let edit = r.a.handle_rects[&format!("sel-edit-{}", axis.0)].center();
        r.click_at(edit);
        assert!(r.a.dialog.is_some());
        r.key(egui::Key::Escape, Default::default());
        assert!(r.a.dialog.is_none());
        (r.a.ui_cfg.sel_joints, r.a.ui_cfg.sel_axes) = (false, false);
        r.click_on(DVec3::new(0.0, 0.0, 7.0));
        assert!(!r.a.sel.contains(&Sel::Feature(drive)));
        r.click_on(DVec3::new(-5.0, -5.0, 12.0));
        assert!(!r.a.sel.contains(&Sel::Feature(axis)));
        // behind the crank: the face is taken
        (r.a.ui_cfg.sel_joints, r.a.ui_cfg.sel_axes) = (true, true);
        r.click_on(DVec3::new(6.0, 0.0, 4.0));
        assert!(matches!(&r.a.sel[..], [Sel::Face { .. }]), "{:?}", r.a.sel);
    }

    /// A set is kept by name from the menu, taken again by a click after something else was selected, says what is no longer
    /// there, goes with the file and is undone.
    #[test]
    fn a_selection_is_kept_by_name() {
        use super::super::logic::Run;
        let mut r = Run::new();
        let f = r.add("10");
        r.shown();
        let b = BodyId(f, 0);
        let s = r.a.scene.clone().unwrap();
        let hint = Hint { point: DVec3::ZERO, dir: DVec3::Z, of: 0 };
        let picked = vec![Sel::Face { body: b, name: s.bodies[0].face_names[1].clone(), hint }, Sel::Edge { body: b, name: s.bodies[0].edge_names[2].clone(), hint }, Sel::Body(b)];
        r.a.sel = picked.clone();
        let open = |r: &mut Run| {
            r.forget();
            r.frame(vec![]);
            let at = r.there().into_iter().find(|w| w.name == "SELECT").expect("the SELECT dropdown").rect.center();
            r.click_at(at);
            (0..3).for_each(|_| r.frame(vec![]));
        };
        open(&mut r);
        r.click("select-set-name");
        r.frame(vec![egui::Event::Text("Mounting".into())]);
        (0..2).for_each(|_| r.frame(vec![]));
        r.click("select-set-keep");
        (0..2).for_each(|_| r.frame(vec![]));
        assert_eq!(r.a.doc.selection_sets.iter().map(|s| (s.name.as_str(), s.of.len())).collect::<Vec<_>>(), [("Mounting", 3)]);
        let text = serde_json::to_string(&r.a.doc).unwrap();
        assert_eq!(serde_json::from_str::<Document>(&text).unwrap().selection_sets, r.a.doc.selection_sets);
        r.a.sel.clear();
        r.a.take_set(0);
        assert_eq!(r.a.sel, picked);
        // a corner cut off: that edge is gone
        let Sel::Edge { name, .. } = &picked[1] else { panic!() };
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Chamfer { edges: vec![EdgeRef { body: b, name: name.clone(), hint: None }], distance: "1".into(), kind: Default::default(), second: String::new(), flip: false }, index: None }).unwrap();
        r.shown();
        r.a.take_set(0);
        assert!(r.a.sel.len() == 2 && r.a.log.last().unwrap().0.contains("1 of the set is not there"), "{:?}", r.a.log.last());
        r.a.apply(Command::DeleteFeatures { ids: vec![f], cascade: true }).unwrap();
        assert!(r.a.doc.selection_sets.is_empty());
        r.a.undo();
        assert_eq!(r.a.doc.selection_sets.len(), 1);
        let set = |n: &str, of| SelectionSet { name: n.into(), of };
        for bad in [vec![set(" ", vec![Chosen::Body(b)])], vec![set("a", vec![])], vec![set("a", vec![Chosen::Body(b)]), set("a ", vec![Chosen::Body(b)])]] {
            assert!(Command::SetSelectionSets { sets: bad }.apply(&mut r.a.doc).is_err());
        }
    }

    /// In a low window with many sets the menu of SELECT stays inside it.
    #[test]
    fn a_long_select_menu_stays_in_the_window() {
        use super::super::logic::Run;
        let mut r = Run::new();
        let f = r.add("10");
        r.shown();
        r.size = egui::vec2(1000.0, 600.0);
        let sets = (0..40).map(|i| SelectionSet { name: format!("Set {i}"), of: vec![Chosen::Body(BodyId(f, 0))] }).collect();
        r.a.apply(Command::SetSelectionSets { sets }).unwrap();
        (0..3).for_each(|_| r.frame(vec![]));
        let at = r.there().into_iter().find(|w| w.name == "SELECT").expect("the SELECT dropdown").rect.center();
        r.click_at(at);
        (0..3).for_each(|_| r.frame(vec![]));
        // where the pointer is over it, the wheel moves it to its end
        let over = r.a.handle_rects["select-window"].center();
        for _ in 0..60 {
            r.frame(vec![egui::Event::PointerMoved(over), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -200.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() }]);
        }
        (0..10).for_each(|_| r.frame(vec![]));
        let last = r.a.handle_rects["select-set-name"];
        assert!(last.max.y <= 600.0 && last.min.y > 0.0, "{last:?}");
    }
}
