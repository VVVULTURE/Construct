//! Parts of sketches as things to select: closed profiles, points and single curves, and what
//! the tools make of them.

use super::*;

/// A part of a sketch.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// A closed profile, by its key.
    Profile(String),
    Point(u32),
    Curve(u32),
}

/// What of sketches and which construction planes lie in a region of the screen (all that are
/// shown, without one): of the kinds taken, the first that has anything there, profiles before
/// points, curves, whole sketches and planes. Unless `through`, only what can be seen.
#[allow(clippy::too_many_arguments)]
pub fn region_parts(sc: &Scene, cam: &Camera, size: DVec2, region: Option<&pick::Region>, through: bool, t: &select::Takes, hidden: &dyn Fn(FeatureId) -> bool, planes: &[(FeatureId, [DVec3; 4])]) -> Vec<Sel> {
    let px = |p: DVec3| cam.project(p, size);
    // some of it both inside and in sight
    let seen = |at: &[DVec3]| {
        let Some(r) = region.filter(|_| !through) else { return true };
        at.iter().any(|p| px(*p).is_some_and(|q| r.holds(q)) && pick::in_sight(sc, cam, size, *p))
    };
    // places along a line, close enough together to find what of it is inside and seen
    let along = |pts: &[DVec3]| -> Vec<DVec3> {
        let long: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
        let one = |w: &[DVec3]| {
            let n = (64.0 * w[0].distance(w[1]) / long.max(1e-300)).ceil().max(1.0) as usize;
            let (a, b) = (w[0], w[1]);
            (0..n).map(move |k| a.lerp(b, (k as f64 + 0.5) / n as f64)).collect::<Vec<_>>()
        };
        pts.windows(2).flat_map(one).collect()
    };
    let lined = |pts: &[DVec3]| region.is_none_or(|r| r.catches(pts.windows(2).map(|w| [px(w[0]), px(w[1])])));
    let filled = |tri: &[[DVec3; 3]]| region.is_none_or(|r| r.catches(tri.iter().map(|t| t.map(px))));
    // places across triangles
    let across = |tri: &[[DVec3; 3]]| -> Vec<DVec3> {
        let n = 12;
        let one = |t: &[DVec3; 3]| {
            let t = *t;
            (0..n).flat_map(move |i| (0..n - i).map(move |k| {
                let (u, v) = ((i as f64 + 0.33) / n as f64, (k as f64 + 0.33) / n as f64);
                t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v
            })).collect::<Vec<_>>()
        };
        tri.iter().flat_map(one).collect()
    };
    let shown = || sc.sketches.iter().filter(|(f, _)| !hidden(**f));
    let mut out = Vec::new();
    if t.profiles {
        for (f, s) in shown() {
            for r in s.shapes.picks() {
                let tri: Vec<[DVec3; 3]> = sketcher::region_triangles(std::slice::from_ref(r)).into_iter().map(|t| t.map(|p| s.frame.to_world(DVec2::new(p[0], p[1])))).collect();
                if filled(&tri) && seen(&across(&tri)) {
                    out.push(Sel::Sketched { sketch: *f, part: Part::Profile(r.key.clone()) });
                }
            }
        }
    }
    if out.is_empty() && t.points {
        for (f, s) in shown() {
            for p in &s.sketch.points {
                let w = s.frame.to_world(DVec2::new(p.x, p.y));
                if region.is_none_or(|r| px(w).is_some_and(|q| r.holds(q))) && seen(&[w]) {
                    out.push(Sel::Sketched { sketch: *f, part: Part::Point(p.id) });
                }
            }
        }
    }
    let line = |s: &construct_model::engine::SolvedSketch, c: &construct_sketch::SCurve| -> Vec<DVec3> { sketcher::curve_poly(&s.sketch, c).iter().map(|p| s.frame.to_world(DVec2::new(p[0], p[1]))).collect() };
    if out.is_empty() && t.curves {
        for (f, s) in shown() {
            for c in &s.sketch.curves {
                let l = line(s, c);
                if lined(&l) && seen(&along(&l)) {
                    out.push(Sel::Sketched { sketch: *f, part: Part::Curve(c.id) });
                }
            }
        }
    }
    if out.is_empty() && t.sketches {
        for (f, s) in shown() {
            let lines: Vec<Vec<DVec3>> = s.sketch.curves.iter().map(|c| line(s, c)).collect();
            let caught = match region {
                Some(r) if r.crossing => lines.iter().any(|l| lined(l)),
                _ => lines.iter().all(|l| lined(l)),
            };
            if caught && !lines.is_empty() && lines.iter().any(|l| seen(&along(l))) {
                out.push(Sel::Feature(*f));
            }
        }
    }
    if out.is_empty() && t.planes {
        for (f, [a, b, c, d]) in planes {
            let tri = [[*a, *b, *c], [*a, *c, *d]];
            if filled(&tri) && seen(&across(&tri)) && !out.contains(&Sel::Feature(*f)) {
                out.push(Sel::Feature(*f));
            }
        }
    }
    out
}

impl App {
    /// The point or curve of a shown sketch under a place in the view, where the filters allow it.
    pub(super) fn free_part(&self, lp: DVec2, size: DVec2, hit: &Option<Hit>) -> Option<Sel> {
        let t = self.ui_cfg.takes();
        if !self.show_sketches || !(t.points || t.curves) {
            return None;
        }
        let s = self.scene.as_ref()?;
        let want = pick::SketchWant { points: t.points, lines: t.curves, all_curves: true, through: false };
        let (sketch, what, _) = pick::pick_sketch_part(s, &self.cam, lp, size, 5.0, &|f| self.doc.hidden_sketches.contains(&f), want)?;
        match what {
            Ok(p) => Some(Sel::Sketched { sketch, part: Part::Point(p) }),
            Err(_) if matches!(hit, Some(Hit::Edge { .. })) => None,
            Err(c) => Some(Sel::Sketched { sketch, part: Part::Curve(c) }),
        }
    }

    /// The nearest profile of a shown sketch under a place in the view, where no face stands
    /// before it. Of a face lying in the sketch's plane and a profile something is already made
    /// from, the face is meant.
    pub(super) fn free_profile(&self, lp: DVec2, size: DVec2, hit: &Option<Hit>) -> Option<Sel> {
        if !self.show_sketches || !self.ui_cfg.takes().profiles {
            return None;
        }
        let face = match hit {
            Some(Hit::Edge { .. }) => return None,
            Some(Hit::Face { t, .. }) => *t,
            None => f64::INFINITY,
        };
        let (o, d) = self.cam.ray(lp, size);
        let found = self.scene.as_ref()?.sketches.iter().filter(|(f, _)| !self.doc.hidden_sketches.contains(f)).filter_map(|(f, s)| region_under_ray(s, o, d).map(|(t, key)| (t, *f, key)));
        let (t, sketch, key) = found.min_by(|a, b| a.0.total_cmp(&b.0))?;
        let near = 1e-4 * (1.0 + t.abs());
        let used = || self.doc.active().iter().any(|f| f.kind.depends_on().contains(&sketch));
        if face < t - near || (face <= t + near && used()) {
            return None;
        }
        Some(Sel::Sketched { sketch, part: Part::Profile(key) })
    }

    /// The selected parts of a sketch, in the order they were clicked.
    fn sel_parts(&self, of: FeatureId) -> impl Iterator<Item = &Part> {
        self.sel.iter().filter_map(move |s| match s {
            Sel::Sketched { sketch, part } if *sketch == of => Some(part),
            _ => None,
        })
    }
    pub(super) fn sel_profiles(&self, of: FeatureId) -> Vec<String> {
        self.sel_parts(of).filter_map(|p| if let Part::Profile(k) = p { Some(k.clone()) } else { None }).collect()
    }
    pub(super) fn sel_points(&self, of: FeatureId) -> Vec<u32> {
        self.sel_parts(of).filter_map(|p| if let Part::Point(n) = p { Some(*n) } else { None }).collect()
    }
    pub(super) fn sel_curves(&self, of: FeatureId) -> Vec<u32> {
        self.sel_parts(of).filter_map(|p| if let Part::Curve(n) = p { Some(*n) } else { None }).collect()
    }
    /// The sketches with a selected part of a kind, in the order they were clicked.
    pub(super) fn sketches_with(&self, kind: fn(&Part) -> bool) -> Vec<FeatureId> {
        let mut v = Vec::new();
        for s in &self.sel {
            if let Sel::Sketched { sketch, part } = s
                && kind(part)
                && !v.contains(sketch)
            {
                v.push(*sketch);
            }
        }
        v
    }

    /// A selected straight sketch line, straight or round edge, or construction axis.
    fn sel_axis(&self) -> Option<AxisRef> {
        self.sel.iter().find_map(|s| match s {
            Sel::Sketched { sketch, part: Part::Curve(c) } => self.is_line(*sketch, *c).then_some(AxisRef::SketchLine { sketch: *sketch, curve: *c }),
            Sel::Edge { body, name, hint } => Some(AxisRef::Edge(EdgeRef { body: *body, name: name.clone(), hint: Some(*hint) })),
            Sel::Feature(f) => self.scene.as_ref()?.axes.contains_key(f).then_some(AxisRef::Construction(*f)),
            _ => None,
        })
    }

    pub(super) fn is_line(&self, sketch: FeatureId, curve: u32) -> bool {
        let s = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch));
        s.is_some_and(|s| s.sketch.curves.iter().any(|c| c.id == curve && matches!(c.geom, construct_sketch::Geom::Line { .. })))
    }

    /// Gives a new feature the profiles, points, curves and axis that are selected.
    pub(super) fn use_parts(&self, k: &mut FeatureKind) {
        match k {
            FeatureKind::Extrude { sketch, profiles, .. }
            | FeatureKind::Revolve { sketch, profiles, .. }
            | FeatureKind::Coil { sketch, profiles, .. }
            | FeatureKind::Sweep { sketch, profiles, .. }
            | FeatureKind::Rest { sketch, profiles, .. }
            | FeatureKind::Emboss { sketch, profiles, .. }
            | FeatureKind::Patch { sketch, profiles } => *profiles = self.sel_profiles(*sketch),
            FeatureKind::Hole { sketch, points, .. } | FeatureKind::Boss { sketch, points, .. } | FeatureKind::Snap { sketch, points, .. } => *points = self.sel_points(*sketch),
            FeatureKind::SurfaceExtrude { sketch, curves, .. } | FeatureKind::Rib { sketch, curves, .. } | FeatureKind::ContourFlange { sketch, curves, .. } => *curves = self.sel_curves(*sketch),
            FeatureKind::SplitFace { sketch: Some(sketch), curves, .. } => *curves = self.sel_curves(*sketch),
            _ => {}
        }
        match k {
            FeatureKind::Sweep { path, .. }
            | FeatureKind::Pipe { path, .. }
            | FeatureKind::Pattern { kind: PatternKind::Path { path, .. }, .. }
            | FeatureKind::ConstructionPlaneBy { def: PlaneDef::AlongPath { path, .. } } => path.curves = self.sel_curves(path.sketch),
            FeatureKind::Revolve { axis, .. } | FeatureKind::Coil { axis, .. } | FeatureKind::SurfaceRevolve { axis, .. } => {
                if let Some(a) = self.sel_axis() {
                    *axis = a;
                }
            }
            _ => {}
        }
    }

    /// A click while a Loft asks for its profiles.
    pub(super) fn pick_section(&mut self, hit: Option<Hit>, px: DVec2) {
        let Some(sc) = self.scene.clone() else { return };
        let (o, dir) = self.cam.ray(px, self.viewport_size);
        let upto = self.dialog.as_ref().and_then(|d| d.edit).and_then(|e| self.doc.index_of(e)).unwrap_or(usize::MAX);
        let shown = sc.sketches.iter().filter(|(f, _)| !self.doc.hidden_sketches.contains(f) && self.doc.index_of(**f).is_some_and(|i| i < upto));
        let found = shown.filter_map(|(f, s)| region_under_ray(s, o, dir).map(|(t, key)| (t, *f, key))).min_by(|a, b| a.0.total_cmp(&b.0));
        // a face stands before a profile behind it, and is one itself where there is none
        let face = match (&hit, hit.as_ref().and_then(|h| self.hit_to_sel(h))) {
            (Some(Hit::Face { t, .. }), Some(Sel::Face { body, name, hint })) => Some((*t, FaceRef { body, name, hint: Some(hint) })),
            _ => None,
        };
        if let Some((_, f)) = face.filter(|f| found.as_ref().is_none_or(|r| f.0 < r.0 - 1e-4 * (1.0 + r.0.abs()))) {
            if !self.face_is_flat(&f) {
                return self.error("That face is curved: a loft goes through flat faces and sketch profiles.");
            }
            let Some(Dialog { kind: FeatureKind::Loft { sections, op, .. }, edit, .. }) = &mut self.dialog else { return };
            match sections.iter().position(|s| s.face.as_ref().is_some_and(|x| x.body == f.body && x.name == f.name)) {
                Some(i) => drop(sections.remove(i)),
                None => {
                    // the first one joins its body
                    if edit.is_none() && *op == BodyOp::NewBody && sections.iter().all(|s| s.face.is_none()) {
                        *op = BodyOp::Join;
                    }
                    sections.push(LoftSection::on(f));
                }
            }
            self.sel.clear();
            self.want += 1;
            return;
        }
        let (Some((_, sketch, key)), Some(Dialog { kind: FeatureKind::Loft { sections, .. }, .. })) = (found, &mut self.dialog) else { return };
        let one = sc.sketches[&sketch].shapes.picks().count() == 1;
        match sections.iter().position(|s| s.face.is_none() && s.sketch == sketch) {
            Some(i) if one || sections[i].profile.as_ref() == Some(&key) => drop(sections.remove(i)),
            Some(i) => sections[i].profile = Some(key),
            None => sections.push(LoftSection::of(sketch, Some(key))),
        }
        self.sel.clear();
        self.want += 1;
    }

    /// The profiles the open Loft goes through.
    fn loft_parts(&self) -> Vec<Sel> {
        let (Some(Dialog { kind: FeatureKind::Loft { sections, .. }, .. }), Some(sc)) = (&self.dialog, &self.scene) else { return vec![] };
        let key = |s: &LoftSection| s.profile.clone().or_else(|| sc.sketches.get(&s.sketch)?.regions.first().map(|r| r.key.clone()));
        sections.iter().filter_map(|s| Some(Sel::Sketched { sketch: s.sketch, part: Part::Profile(key(s)?) })).collect()
    }

    /// What is selected of sketches, and what a click would take.
    pub(super) fn draw_parts(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(sc) = &self.scene else { return };
        let col = Color32::from_rgb(255, 170, 60);
        let mut loft = self.loft_parts();
        loft.extend(self.path_parts());
        for x in self.sel.iter().filter(|_| loft.is_empty()).chain(&self.over_part).chain(&loft) {
            let Sel::Sketched { sketch, part } = x else { continue };
            let Some(s) = sc.sketches.get(sketch) else { continue };
            let px = |p: [f64; 2]| self.cam.project(s.frame.to_world(DVec2::new(p[0], p[1])), size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
            match part {
                Part::Point(n) => {
                    if let Some(q) = s.sketch.pos(*n).and_then(px) {
                        painter.circle(q, 5.0, col, egui::Stroke::new(1.5, Color32::from_rgb(40, 30, 20)));
                    }
                }
                Part::Curve(n) => {
                    let Some(c) = s.sketch.curves.iter().find(|c| c.id == *n) else { continue };
                    painter.line(sketcher::curve_poly(&s.sketch, c).into_iter().filter_map(px).collect(), egui::Stroke::new(3.0, col));
                }
                Part::Profile(key) => {
                    let Some(r) = s.shapes.regions.iter().chain(&s.shapes.open).find(|r| r.key == *key) else { continue };
                    let mut m = egui::Mesh::default();
                    for t in sketcher::region_triangles(std::slice::from_ref(r)) {
                        let [Some(a), Some(b), Some(c)] = t.map(px) else { continue };
                        let i = m.vertices.len() as u32;
                        for v in [a, b, c] {
                            m.colored_vertex(v, Color32::from_rgba_unmultiplied(255, 160, 40, 90));
                        }
                        m.add_triangle(i, i + 1, i + 2);
                    }
                    painter.add(egui::Shape::mesh(m));
                    for l in std::iter::once(&r.outer).chain(&r.holes) {
                        let mut pts: Vec<Pos2> = l.polygon().into_iter().filter_map(px).collect();
                        pts.extend(pts.first().copied());
                        painter.line(pts, egui::Stroke::new(2.5, col));
                    }
                }
            }
        }
    }

    /// A selected part in the panel on the right.
    pub(super) fn part_info(&self, ui: &mut egui::Ui, sketch: FeatureId, part: &Part) {
        let Some(s) = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch)) else { return };
        match part {
            Part::Profile(key) => {
                ui.strong("Profile");
                if let Some(r) = s.shapes.regions.iter().chain(&s.shapes.open).find(|r| r.key == *key) {
                    let u = self.doc.units;
                    ui.label(format!("Area {:.3} {}²", r.area / u.factor().powi(2), u.symbol()));
                }
            }
            Part::Point(n) => {
                ui.strong("Sketch point");
                if let Some(p) = s.sketch.pos(*n) {
                    ui.label(self.point_text(s.frame.to_world(DVec2::new(p[0], p[1]))));
                }
            }
            Part::Curve(_) => drop(ui.strong("Sketch curve")),
        }
        ui.label(format!("of {}", self.doc.feature(sketch).map_or("?", |f| f.name.as_str())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use construct_model::command::Command;

    #[test]
    fn windows_take_parts_of_sketches() {
        // two squares of 10 with 10 between them, and a line further right, seen from above
        let mut sk = construct_sketch::Sketch2d::default();
        sk.add_rectangle([0.0, 0.0], [10.0, 10.0]);
        sk.add_rectangle([20.0, 0.0], [30.0, 10.0]);
        let (line, a, b) = sk.add_line_xy([40.0, 0.0], [50.0, 10.0]);
        let mut d = Document::new("parts");
        let add = |d: &mut Document, kind| {
            Command::AddFeature { name: None, index: None, kind }.apply(d).unwrap();
            d.features.last().unwrap().id
        };
        let id = add(&mut d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: sk, projected: vec![] });
        // a lid over the first square
        let kind = PrimitiveKind::Box { x: "20".into(), y: "20".into(), z: "2".into() };
        add(&mut d, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-5", "-5", "20"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
        let sc = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(&d);
        assert_eq!(sc.bodies.len(), 1);
        let size = DVec2::new(800.0, 800.0);
        let mut cam = Camera { target: DVec3::new(25.0, 5.0, 0.0), distance: 200.0, ortho: true, ..Default::default() };
        cam.set_view(crate::camera::View::Top);
        let px = |x: f64, y: f64| cam.project(DVec3::new(x, y, 0.0), size).unwrap();
        let all = select::Takes { bodies: false, faces: false, edges: false, vertices: false, sketches: true, planes: true, axes: true, joints: true, profiles: true, points: true, curves: true, components: false };
        let get = |a: [f64; 2], b: [f64; 2], through, t: &select::Takes| region_parts(&sc, &cam, size, Some(&pick::Region::window(px(a[0], a[1]), px(b[0], b[1]))), through, t, &|_| false, &[]);
        let profiles = |v: &[Sel]| v.iter().filter(|s| matches!(s, Sel::Sketched { part: Part::Profile(_), .. })).count();
        // dragged right round both, then with the hidden one left out
        assert_eq!(profiles(&get([-1.0, 11.0], [31.0, -1.0], true, &all)), 2);
        assert_eq!(profiles(&get([-1.0, 11.0], [31.0, -1.0], false, &all)), 1);
        // half of one: not in a window, whose points are taken then; dragged left it is
        let half = get([18.0, 11.0], [25.0, -1.0], true, &all);
        assert!(half.len() == 2 && half.iter().all(|s| matches!(s, Sel::Sketched { part: Part::Point(_), .. })), "{half:?}");
        assert_eq!(profiles(&get([25.0, 11.0], [18.0, -1.0], true, &all)), 1);
        // a small one wholly inside a square, dragged left
        assert_eq!(profiles(&get([26.0, 6.0], [24.0, 4.0], true, &all)), 1);
        // the line and its ends
        let only = |points, curves| select::Takes { profiles: false, points, curves, ..all };
        assert_eq!(get([38.0, 11.0], [51.0, -1.0], true, &only(true, true)), [a, b].map(|p| Sel::Sketched { sketch: id, part: Part::Point(p) }));
        assert_eq!(get([38.0, 11.0], [51.0, -1.0], true, &only(false, true)), [Sel::Sketched { sketch: id, part: Part::Curve(line) }]);
        assert_eq!(get([46.0, 6.0], [44.0, 4.0], false, &only(true, true)), [Sel::Sketched { sketch: id, part: Part::Curve(line) }]);
        // the whole sketch only when all of it is inside, or any of it dragged left
        assert_eq!(get([-1.0, 11.0], [51.0, -1.0], true, &only(false, false)), [Sel::Feature(id)]);
        assert!(get([-1.0, 11.0], [31.0, -1.0], true, &only(false, false)).is_empty());
        assert_eq!(get([31.0, 11.0], [29.0, -1.0], true, &only(false, false)), [Sel::Feature(id)]);
        // a plane standing for itself, and everything without a region
        let plane = [(FeatureId(77), [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|p| DVec3::new(p[0], p[1], 0.0)))];
        let none = select::Takes { sketches: false, ..only(false, false) };
        assert_eq!(region_parts(&sc, &cam, size, Some(&pick::Region::window(px(-1.0, 11.0), px(11.0, -1.0))), true, &none, &|_| false, &plane), [Sel::Feature(FeatureId(77))]);
        assert_eq!(profiles(&region_parts(&sc, &cam, size, None, false, &all, &|_| false, &plane)), 2);
        assert!(region_parts(&sc, &cam, size, None, false, &all, &|_| true, &[]).is_empty());
    }
}
