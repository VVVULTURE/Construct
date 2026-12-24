//! The Hole dialog: where holes go, their shape and size.

use super::*;
use construct_model::{FromEdge, HoleAt, HolePlace};
use construct_params::Dim;

/// What is asked for beyond the dialog's own feature, once the dialog is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Switch {
    /// Points of a sketch say where holes go.
    Sketch,
    Edges,
    Points,
}

/// The start and end of a straight edge as drawn.
fn ends(s: &Scene, e: &EdgeRef) -> Option<(DVec3, DVec3)> {
    let b = s.body(e.body)?;
    let line = &b.mesh.edges.get(b.edge_names.iter().position(|n| *n == e.name)?)?.1;
    let p = |q: &[f32; 3]| DVec3::from(q.map(f64::from));
    let (a, z) = (p(line.first()?), p(line.last()?));
    let straight = line.iter().all(|q| (p(q) - a).cross((z - a).normalize_or_zero()).length() < 1e-3);
    (straight && a.distance(z) > 1e-6).then_some((a, z))
}

/// How far a place on a face is from a straight edge, as a distance to type: negative on the
/// side the engine measures as negative.
fn away(s: &Scene, face: &FaceRef, e: &EdgeRef, at: DVec3, unit: construct_params::LengthUnit) -> Option<String> {
    let (a, z) = ends(s, e)?;
    let u = (z - a).normalize();
    let far = (at - a).cross(u).length();
    let other = || {
        let b = s.body(face.body)?;
        let i = b.face_names.iter().position(|n| *n == face.name)?;
        let w = face.hint?.dir.cross(u);
        Some(((at - a).dot(w) > 0.0) != construct_model::engine::into_face(&b.mesh, i as u32, a, z, w))
    };
    let far = if other().unwrap_or(false) { -far } else { far };
    Some(format!("{} {}", plain(snap_length(far / unit.factor())), unit.symbol()))
}

/// A number without needless zeros.
fn plain(v: f64) -> String {
    let t = format!("{v:.3}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn same(a: &EdgeRef, b: &EdgeRef) -> bool {
    a.body == b.body && a.name == b.name
}

impl App {
    pub(super) fn first_hole(sketch: FeatureId, place: Option<HolePlace>, targets: Vec<BodyId>) -> FeatureKind {
        FeatureKind::Hole { sketch, place, points: vec![], kind: HoleKind::Simple, diameter: "5 mm".into(), depth: HoleDepth::ThroughAll, tip_angle: "118 deg".into(), targets, thread: String::new() }
    }

    /// Where a hole goes when more than its face is selected: so far from two straight edges, or
    /// over points and round edges.
    pub(super) fn hole_beside(&self, face: &FaceRef) -> Option<HolePlace> {
        let s = self.scene.as_deref()?;
        let rest = self.sel.iter().filter(|s| !matches!(s, Sel::Face { body, name, .. } if *body == face.body && *name == face.name));
        let on: Vec<AlignOn> = rest
            .filter_map(|x| match x {
                Sel::Feature(f) => s.points.contains_key(f).then_some(AlignOn::Spot { spot: *f }),
                Sel::Face { .. } => None,
                x => align_pick(Some(x.clone()), Some(s)).filter(|a| !matches!(a, AlignOn::Axis { .. })),
            })
            .collect();
        let line = |o: &AlignOn| if let AlignOn::Edge { edge, .. } = o { ends(s, edge).map(|_| edge.clone()) } else { None };
        let lines: Vec<EdgeRef> = on.iter().filter_map(line).collect();
        let at = if let ([a, b], 2) = (lines.as_slice(), on.len()) {
            let from = face.hint?.point;
            HoleAt::FromEdges(vec![self.from_edge(face, a, from)?, self.from_edge(face, b, from)?])
        } else if on.is_empty() {
            return None;
        } else {
            HoleAt::Over(on)
        };
        Some(HolePlace { face: face.clone(), at })
    }

    fn from_edge(&self, face: &FaceRef, e: &EdgeRef, at: DVec3) -> Option<FromEdge> {
        Some(FromEdge { edge: e.clone(), distance: away(self.scene.as_deref()?, face, e, at, self.doc.units)? })
    }

    /// Gives what was clicked to a hole that stands on a face without a sketch. Whether it was
    /// one of the things it asks for.
    pub(super) fn hole_take(&mut self, sel: &Option<Sel>) -> bool {
        let Some(Dialog { kind: FeatureKind::Hole { place: Some(p), .. }, field, .. }) = &self.dialog else { return false };
        let (mut p, field) = (p.clone(), *field);
        match (field, &mut p.at, sel) {
            (Field::Face, _, Some(Sel::Face { body, name, hint })) => {
                let f = FaceRef { body: *body, name: name.clone(), hint: Some(*hint) };
                if !self.face_is_flat(&f) {
                    self.info("Holes go into a flat face.");
                    return true;
                }
                p.face = f;
            }
            (Field::Edges, HoleAt::FromEdges(v), Some(Sel::Edge { body, name, hint })) => {
                let e = EdgeRef { body: *body, name: name.clone(), hint: Some(*hint) };
                if let Some(i) = v.iter().position(|x| same(&x.edge, &e)) {
                    v.remove(i);
                } else {
                    let Some(new) = self.from_edge(&p.face, &e, p.face.hint.map_or(hint.point, |h| h.point)) else {
                        self.info("Distances are measured from straight edges.");
                        return true;
                    };
                    v.truncate(1);
                    v.push(new);
                }
            }
            (Field::Tools, HoleAt::Over(_), Some(s)) => {
                // the middle of a flat face is seldom what a click on it means
                let flat = matches!(s, Sel::Face { body, name, hint } if self.face_is_flat(&FaceRef { body: *body, name: name.clone(), hint: Some(*hint) }));
                if !flat && let Some(on) = align_pick(Some(s.clone()), self.scene.as_deref()) {
                    self.land(on);
                }
                return true;
            }
            (Field::Face | Field::Edges | Field::Tools, ..) => return true,
            _ => return false,
        }
        if let Some(d) = &mut self.dialog
            && let FeatureKind::Hole { place, targets, .. } = &mut d.kind
        {
            if field == Field::Face {
                *targets = vec![p.face.body];
                d.field = if matches!(p.at, HoleAt::Over(_)) { Field::Tools } else { Field::Edges };
            }
            *place = Some(p);
            self.want += 1;
        }
        true
    }

    /// Says where the holes of the open dialog go in another way.
    pub(super) fn switch_hole(&mut self, to: Switch) {
        let Some(mut d) = self.dialog.take() else { return };
        let FeatureKind::Hole { sketch, place, targets, .. } = &mut d.kind else { return self.dialog = Some(d) };
        let on = match self.doc.feature(*sketch).map(|f| &f.kind) {
            Some(FeatureKind::Sketch { plane: PlaneRef::Face(f), .. }) => Some(f.clone()),
            _ => None,
        };
        let face = place.as_ref().map(|p| p.face.clone()).or(on);
        if to == Switch::Sketch {
            *place = None;
            if sketch.0 == 0 {
                // as when a face is clicked with the Hole tool: a sketch with the centre on it
                // before a hole that is there already, or it could not refer to it
                let index = d.edit.and_then(|id| self.doc.index_of(id));
                match face.and_then(|f| self.point_on_face_at(f, index)) {
                    Some(sk) => (*sketch, d.made_sketch) = (sk, Some(self.hist.revision)),
                    None => self.info("Choose the sketch whose points are the centres."),
                }
            }
            d.field = Field::Targets;
        } else {
            // the sketch a click made for this hole is not needed
            if d.made_sketch == Some(self.hist.revision) {
                let said = self.log.len();
                self.undo();
                self.log.truncate(said);
                (*sketch, d.made_sketch) = (FeatureId(0), None);
            }
            let none = face.is_none();
            let face = face.unwrap_or(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None });
            if targets.is_empty() && !none {
                *targets = vec![face.body];
            }
            let (at, field) = if to == Switch::Edges { (HoleAt::FromEdges(vec![]), Field::Edges) } else { (HoleAt::Over(vec![]), Field::Tools) };
            *place = Some(HolePlace { face, at });
            d.field = if none { Field::Face } else { field };
        }
        self.dialog = Some(d);
        self.want += 1;
    }
}

/// Where the holes go. Returns whether something changed, and the way asked for instead.
pub(super) fn place_ui(ui: &mut egui::Ui, place: &mut Option<HolePlace>, field: &mut Field, sc: Option<&Scene>, label: &dyn Fn(&AlignOn) -> String, marks: &mut Vec<(String, egui::Rect)>) -> (bool, Option<Switch>) {
    let now = match place.as_ref().map(|p| &p.at) {
        None => Switch::Sketch,
        Some(HoleAt::FromEdges(_)) => Switch::Edges,
        Some(HoleAt::Over(_)) => Switch::Points,
    };
    let (mut changed, mut to) = (false, None);
    ui.horizontal(|ui| {
        ui.label("Centres");
        for (k, key, text, tip) in [
            (Switch::Sketch, "sketch", "Sketch points", "at the points of a sketch"),
            (Switch::Edges, "edges", "From edges", "one hole, so far from two straight edges of the face"),
            (Switch::Points, "points", "On points", "a hole over each construction point, corner, round edge or sketch point"),
        ] {
            let r = ui.selectable_label(now == k, text).on_hover_text(tip);
            marks.push((format!("hole-by-{key}"), r.rect));
            if r.clicked() && now != k {
                to = Some(k);
            }
        }
    });
    let Some(p) = place else { return (changed, to) };
    let button = |ui: &mut egui::Ui, f: Field, key: &str, text: String, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>| {
        let r = ui.selectable_label(*field == f, text).on_hover_text("click, then pick in the viewport");
        marks.push((key.into(), r.rect));
        if r.clicked() {
            *field = f;
        }
    };
    button(ui, Field::Face, "hole-face", format!("Face: {}", if p.face.name.is_empty() { "(pick one)" } else { p.face.name.as_str() }), field, marks);
    match &mut p.at {
        HoleAt::FromEdges(v) => {
            let text = match v.len() {
                0 => "Click two straight edges".into(),
                1 => "Click one more straight edge".into(),
                n => format!("Edges: {n}"),
            };
            button(ui, Field::Edges, "hole-edges", text, field, marks);
            for (i, e) in v.iter_mut().enumerate() {
                let r = ui.scope(|ui| changed |= expr_field(ui, if i == 0 { "From the first" } else { "From the second" }, &mut e.distance, sc, Dim::LENGTH));
                marks.push((format!("hole-from{i}"), r.response.rect));
            }
        }
        HoleAt::Over(v) => {
            button(ui, Field::Tools, "hole-points", if v.is_empty() { "Click the points".into() } else { format!("Points: {}", v.len()) }, field, marks);
            let mut gone = None;
            for (i, o) in v.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("   {}", label(o)));
                    let r = ui.small_button("×");
                    marks.push((format!("hole-point-drop{i}"), r.rect));
                    if r.clicked() {
                        gone = Some(i);
                    }
                });
            }
            if let Some(i) = gone {
                v.remove(i);
                changed = true;
            }
        }
    }
    (changed, to)
}

/// A plain hole, or one with a wider start for the head of a screw.
pub(super) fn shape_ui(ui: &mut egui::Ui, kind: &mut HoleKind, diameter: &str, sc: Option<&Scene>, unit: construct_params::LengthUnit, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    let d = sc.and_then(|s| s.params.eval_field(diameter, Dim::LENGTH).ok()).unwrap_or(5.0);
    let len = |v: f64| format!("{} {}", plain(snap_length(v / unit.factor())), unit.symbol());
    ui.horizontal(|ui| {
        ui.label("Type");
        for (key, text, on) in [("simple", "Simple", matches!(kind, HoleKind::Simple)), ("counterbore", "Counterbore", matches!(kind, HoleKind::Counterbore { .. })), ("countersink", "Countersink", matches!(kind, HoleKind::Countersink { .. }))] {
            let r = ui.selectable_label(on, text);
            marks.push((format!("hole-{key}"), r.rect));
            if r.clicked() && !on {
                *kind = match key {
                    "simple" => HoleKind::Simple,
                    "counterbore" => HoleKind::Counterbore { diameter: len(d * 2.0), depth: len(d) },
                    _ => HoleKind::Countersink { diameter: len(d * 2.0), angle: "90 deg".into() },
                };
                changed = true;
            }
        }
    });
    let mut field = |ui: &mut egui::Ui, key: &str, text: &str, v: &mut String, dim: Dim| {
        let r = ui.scope(|ui| changed |= expr_field(ui, text, v, sc, dim));
        marks.push((key.into(), r.response.rect));
    };
    match kind {
        HoleKind::Simple => {}
        HoleKind::Counterbore { diameter, depth } => {
            field(ui, "hole-head", "Counterbore diameter", diameter, Dim::LENGTH);
            field(ui, "hole-head-depth", "Counterbore depth", depth, Dim::LENGTH);
        }
        HoleKind::Countersink { diameter, angle } => {
            field(ui, "hole-head", "Countersink diameter", diameter, Dim::LENGTH);
            field(ui, "hole-head-angle", "Countersink angle", angle, Dim::ANGLE);
        }
    }
    changed
}
