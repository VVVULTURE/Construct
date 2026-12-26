//! Picking the points, lines and planes that construction geometry goes through.

use super::*;
use construct_params::Dim;

/// One thing a construction feature asks for.
pub(super) enum Slot<'a> {
    Spot(&'a mut AlignOn),
    Plane(&'a mut PlaneRef),
    Axis(&'a mut AxisRef),
}

/// What `Field::Spot(i)` stands for in a dialog's feature.
pub(super) fn slot(k: &mut FeatureKind, i: u8) -> Option<Slot<'_>> {
    Some(match (k, i) {
        (FeatureKind::ConstructionAxis { def: AxisDef::Points(a, _) }, 0) | (FeatureKind::ConstructionAxis { def: AxisDef::Points(_, a) }, 1) => Slot::Spot(a),
        (FeatureKind::ConstructionPlaneBy { def: PlaneDef::Points(a, ..) }, 0)
        | (FeatureKind::ConstructionPlaneBy { def: PlaneDef::Points(_, a, _) }, 1)
        | (FeatureKind::ConstructionPlaneBy { def: PlaneDef::Points(_, _, a) }, 2)
        | (FeatureKind::ConstructionPoint { def: PointDef::On(a) }, 0) => Slot::Spot(a),
        (FeatureKind::ConstructionPoint { def: PointDef::Axes(a, _) | PointDef::Through(a, _) }, 0) | (FeatureKind::ConstructionPoint { def: PointDef::Axes(_, a) }, 1) => Slot::Axis(a),
        (FeatureKind::ConstructionPoint { def: PointDef::Planes(p, ..) }, 0)
        | (FeatureKind::ConstructionPoint { def: PointDef::Planes(_, p, _) | PointDef::Through(_, p) }, 1)
        | (FeatureKind::ConstructionPoint { def: PointDef::Planes(_, _, p) }, 2)
        | (FeatureKind::ConstructionPlaneBy { def: PlaneDef::Midplane(_, p) }, 1)
        | (FeatureKind::ConstructionAxis { def: AxisDef::PlanesIntersect(_, p) }, 1) => Slot::Plane(p),
        _ => return None,
    })
}

pub(super) fn no_spot() -> AlignOn {
    AlignOn::Face(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None })
}

/// What a click in the view can give an open dialog beside bodies, faces and edges.
#[derive(Default)]
pub(super) struct Wanted {
    pub corners: bool,
    /// Construction points and points of sketches.
    points: bool,
    /// Lines of sketches.
    lines: bool,
    /// The body that moves: its own corners are nothing to land on.
    not: Option<BodyId>,
}

impl App {
    /// The first points there are among what is selected.
    pub(super) fn sel_spots<const N: usize>(&self) -> [AlignOn; N] {
        let mut at = self.sel.iter().cloned().filter_map(|s| match s {
            Sel::Feature(f) => self.scene.as_ref()?.points.contains_key(&f).then_some(AlignOn::Spot { spot: f }),
            s => align_pick(Some(s), self.scene.as_deref()).filter(|a| !matches!(a, AlignOn::Axis { .. })),
        });
        [(); N].map(|()| at.next().unwrap_or_else(no_spot))
    }

    /// The field for the first of these that is not picked yet.
    pub(super) fn next_spot(at: &[AlignOn]) -> Field {
        at.iter().position(|a| a.name().is_empty()).map_or(Field::None, |i| Field::Spot(i as u8))
    }

    /// What the active field of the open dialog takes in the view.
    pub(super) fn wanted(&self) -> Option<Wanted> {
        let d = self.dialog.as_ref()?;
        Some(match (&d.kind, d.field) {
            (FeatureKind::Hole { place: Some(_), .. }, Field::Tools) => Wanted { corners: true, points: true, ..Default::default() },
            (FeatureKind::Align { .. }, Field::Face) => Wanted { corners: true, ..Default::default() },
            (FeatureKind::Align { body, .. }, Field::ToFace) => Wanted { corners: true, points: true, lines: true, not: Some(*body) },
            (FeatureKind::CloseLoop { .. }, Field::JointA | Field::JointB) => Wanted { corners: true, points: true, ..Default::default() },
            (FeatureKind::Joint { .. }, Field::JointA) => Wanted { corners: true, points: true, ..Default::default() },
            (FeatureKind::Joint { moving, as_built, .. }, Field::JointB) => Wanted { corners: true, points: true, lines: true, not: (!as_built).then_some(*moving) },
            (k, Field::Spot(i)) => match slot(&mut k.clone(), i)? {
                Slot::Spot(_) => Wanted { corners: true, points: true, ..Default::default() },
                Slot::Axis(_) => Wanted { lines: true, ..Default::default() },
                Slot::Plane(_) => return None,
            },
            _ => return None,
        })
    }

    /// Finds the corner, construction point or part of a sketch under the pointer.
    pub(super) fn seek(&mut self, w: &Wanted, p: DVec2, size: DVec2) {
        let Some(s) = self.scene.clone() else { return };
        // a feature can only stand on what comes before it
        let upto = self.dialog.as_ref().and_then(|d| d.edit).and_then(|e| self.doc.index_of(e)).unwrap_or(usize::MAX);
        let before = |f: FeatureId| self.doc.index_of(f).is_some_and(|i| i < upto);
        if w.points
            && let Some(f) = self.point_at(p, size).filter(|f| before(*f))
        {
            self.over_land = Some((AlignOn::Spot { spot: f }, vec![s.points[&f]]));
        } else if w.corners
            && let Some((b, e, at)) = pick::pick_vertex(&s, &self.cam, p, size, 6.0, &|i| self.rims_of(s.bodies[i].id, &s.bodies[i].mesh)).filter(|c| w.not != Some(s.bodies[c.0].id))
        {
            self.over_vertex = self.vertex(&s, b, e, at);
        } else if (w.points || w.lines) && self.show_sketches {
            let part = pick::pick_sketch_part(&s, &self.cam, p, size, 6.0, &|f| self.doc.hidden_sketches.contains(&f) || !before(f), pick::SketchWant { points: w.points, lines: w.lines, all_curves: false, through: false });
            // a point of a sketch goes before an edge of a body, a line of one after it
            self.over_land = part.filter(|p| if p.1.is_ok() { w.points } else { w.lines && !matches!(self.hover, Some(Hit::Edge { .. })) }).map(|(f, what, at)| {
                let on = match what {
                    Ok(point) => AlignOn::Sketch { sketch: f, point: Some(point) },
                    Err(curve) => AlignOn::Axis { axis: AxisRef::SketchLine { sketch: f, curve } },
                };
                (on, at)
            });
        }
        if self.over_vertex.is_some() || self.over_land.is_some() {
            self.hover = None;
        }
    }

    /// The shown construction point under a place in the view.
    pub(super) fn point_at(&self, p: DVec2, size: DVec2) -> Option<FeatureId> {
        let far = |at: &DVec3| self.cam.project(*at, size).map(|q| DVec2::new(q.x, q.y).distance(p));
        let near = self.scene.as_ref()?.points.iter().filter(|(f, _)| !self.doc.hidden_sketches.contains(f)).filter_map(|(f, at)| Some((far(at)?, *f)));
        near.filter(|n| n.0 <= 7.0).min_by(|a, b| a.0.total_cmp(&b.0)).map(|n| n.1)
    }

    /// Gives what was clicked to the dialog's active field.
    pub(super) fn land(&mut self, on: AlignOn) {
        let Some(d) = &mut self.dialog else { return };
        match (&mut d.kind, d.field) {
            (FeatureKind::Align { to, .. }, _) => *to = on,
            (FeatureKind::Hole { place: Some(HolePlace { at: HoleAt::Over(v), .. }), .. }, Field::Tools) => {
                let place = |o: &AlignOn| if let AlignOn::Edge { edge, .. } = o { (edge.body, edge.name.clone()) } else { (BodyId(FeatureId(0), 0), format!("{o:?}")) };
                match v.iter().position(|o| place(o) == place(&on)) {
                    Some(i) => drop(v.remove(i)),
                    None => v.push(on),
                }
            }
            (FeatureKind::Joint { on_moving, target, .. } | FeatureKind::CloseLoop { a: on_moving, b: target, .. }, Field::JointA) => {
                *on_moving = JointOrigin::On(on);
                if matches!(target, JointOrigin::Point(_)) {
                    d.field = Field::JointB;
                }
            }
            (FeatureKind::Joint { target, .. } | FeatureKind::CloseLoop { b: target, .. }, Field::JointB) => *target = JointOrigin::On(on),
            (k, Field::Spot(i)) => {
                match (slot(k, i), on) {
                    (Some(Slot::Spot(a)), on) => *a = on,
                    (Some(Slot::Axis(a)), AlignOn::Axis { axis } ) => *a = axis,
                    (Some(Slot::Axis(a)), AlignOn::Edge { edge, .. }) => *a = AxisRef::Edge(edge),
                    (Some(Slot::Plane(p)), AlignOn::Face(f)) => *p = PlaneRef::Face(f),
                    (Some(Slot::Plane(p)), AlignOn::Plane { plane }) => *p = plane,
                    _ => return,
                }
                // on to the next that is still to be picked
                let more = match slot(k, i + 1) {
                    Some(Slot::Spot(a)) => a.name().is_empty(),
                    Some(_) => true,
                    None => false,
                };
                if more {
                    d.field = Field::Spot(i + 1);
                }
            }
            _ => return,
        }
        self.want += 1;
    }

    /// Dots on the construction points.
    pub(super) fn draw_points(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(s) = &self.scene else { return };
        for (f, at) in s.points.iter().filter(|(f, _)| !self.doc.hidden_sketches.contains(f)) {
            let Some(q) = self.cam.project(*at, size) else { continue };
            let on = self.over_feature == Some(*f) || self.sel.contains(&Sel::Feature(*f));
            let (r, c) = if on { (5.0, Color32::from_rgb(255, 170, 60)) } else { (4.0, Color32::from_rgb(80, 205, 230)) };
            painter.circle(rect.min + egui::vec2(q.x as f32, q.y as f32), r, c, egui::Stroke::new(1.5, Color32::from_rgb(20, 40, 50)));
        }
    }
}

/// The button that asks for a point, with what there is to choose about it.
#[allow(clippy::too_many_arguments)]
pub(super) fn spot_ui(ui: &mut egui::Ui, label: &str, i: u8, on: &mut AlignOn, what: String, field: &mut Field, sc: Option<&Scene>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let r = ui.selectable_label(*field == Field::Spot(i), format!("{label}: {what}")).on_hover_text("a corner, the middle of an edge, the centre of a round edge, a flat face or a ball, a construction point or a point of a sketch");
        marks.push((format!("spot-{i}"), r.rect));
        if r.clicked() {
            *field = Field::Spot(i);
        }
        let typed = matches!(on, AlignOn::Place { .. });
        let r = ui.selectable_label(typed, "X Y Z").on_hover_text("type its coordinates");
        marks.push((format!("spot-typed-{i}"), r.rect));
        if r.clicked() && !typed {
            *on = AlignOn::Place { place: ["0 mm"; 3].map(String::from) };
            changed = true;
        }
    });
    if let AlignOn::Place { place } = on {
        for (axis, v) in ["X", "Y", "Z"].into_iter().zip(place) {
            changed |= expr_field(ui, axis, v, sc, Dim::LENGTH);
        }
    }
    changed | ends_ui(ui, &format!("spot-{i}"), on, sc, marks)
}

/// Which place of a straight edge is meant; a closed edge has no ends.
pub(super) fn ends_ui(ui: &mut egui::Ui, key: &str, on: &mut AlignOn, sc: Option<&Scene>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let AlignOn::Edge { edge, at } = on else { return false };
    if !sc.and_then(|s| s.body(edge.body)).is_some_and(|b| b.edge_names.iter().zip(&b.mesh.edges).any(|(n, (_, p))| *n == edge.name && p.first() != p.last())) {
        return false;
    }
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("   at");
        for (v, t) in [(EdgeSpot::Middle, "Middle"), (EdgeSpot::Start, "One end"), (EdgeSpot::End, "Other end")] {
            let r = ui.selectable_value(at, v, t);
            marks.push((format!("{key}-{v:?}"), r.rect));
            changed |= r.changed();
        }
    });
    changed
}

/// The plane picker for the plane a feature asks for as its `i`th thing.
pub(super) fn plane_slot_ui(ui: &mut egui::Ui, i: u8, p: &mut PlaneRef, field: &mut Field) -> bool {
    let mut f = if *field == Field::Spot(i) { Field::PlaneFace } else { Field::None };
    let was = f;
    let changed = ui.push_id(("plane", i), |ui| plane_ui(ui, p, &mut f)).inner;
    if f != was {
        *field = Field::Spot(i);
    }
    changed
}
