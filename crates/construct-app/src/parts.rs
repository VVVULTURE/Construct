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

impl App {
    /// The point or curve of a shown sketch under a place in the view, where the filters allow it.
    pub(super) fn free_part(&self, lp: DVec2, size: DVec2, hit: &Option<Hit>) -> Option<Sel> {
        let t = self.ui_cfg.takes();
        if !self.show_sketches || !(t.points || t.curves) {
            return None;
        }
        let s = self.scene.as_ref()?;
        let want = pick::SketchWant { points: t.points, lines: t.curves, all_curves: true };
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
    fn sel_curves(&self, of: FeatureId) -> Vec<u32> {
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
    pub(super) fn pick_section(&mut self, px: DVec2) {
        let Some(sc) = self.scene.clone() else { return };
        let (o, dir) = self.cam.ray(px, self.viewport_size);
        let upto = self.dialog.as_ref().and_then(|d| d.edit).and_then(|e| self.doc.index_of(e)).unwrap_or(usize::MAX);
        let shown = sc.sketches.iter().filter(|(f, _)| !self.doc.hidden_sketches.contains(f) && self.doc.index_of(**f).is_some_and(|i| i < upto));
        let found = shown.filter_map(|(f, s)| region_under_ray(s, o, dir).map(|(t, key)| (t, *f, key))).min_by(|a, b| a.0.total_cmp(&b.0));
        let (Some((_, sketch, key)), Some(Dialog { kind: FeatureKind::Loft { sections, .. }, .. })) = (found, &mut self.dialog) else { return };
        let one = sc.sketches[&sketch].regions.len() == 1;
        match sections.iter().position(|s| s.sketch == sketch) {
            Some(i) if one || sections[i].profile.as_ref() == Some(&key) => drop(sections.remove(i)),
            Some(i) => sections[i].profile = Some(key),
            None => sections.push(LoftSection { sketch, profile: Some(key) }),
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
        let loft = self.loft_parts();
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
                    let Some(r) = s.regions.iter().find(|r| r.key == *key) else { continue };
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
                if let Some(r) = s.regions.iter().find(|r| r.key == *key) {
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
