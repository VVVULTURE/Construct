//! Paths, guides, rails and centrelines picked by clicking a curve: what is joined to it at its
//! ends comes along. An edge of a body does as well as a curve of a sketch, with the edges that run
//! on from it.

use super::*;
use construct_sketch::Sketch2d;

/// What the open dialog asks a path for, by the number in [`Field::Curves`].
pub(super) const PATH: u8 = 0;
pub(super) const GUIDE: u8 = 1;
pub(super) const RAILS: u8 = 2;
pub(super) const CENTRE: u8 = 3;
/// The curves of a Surface Loft.
pub(super) const SECTIONS: u8 = 4;

/// A curve and all that is joined to it end to end, as a path; the curve alone where the others
/// branch. None listed stands for all of the sketch's.
pub(super) fn joined(s: &Sketch2d, curve: u32) -> Vec<u32> {
    let ends = |id: u32| -> Vec<[f64; 2]> { s.curve(id).and_then(|c| c.geom.ends()).map(|(a, b)| [a, b].into_iter().filter_map(|p| s.pos(p)).collect()).unwrap_or_default() };
    let mut got = vec![curve];
    let mut k = 0;
    while k < got.len() {
        let here = ends(got[k]);
        for c in s.curves.iter().filter(|c| !c.construction) {
            if !got.contains(&c.id) && ends(c.id).iter().any(|p| here.iter().any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6)) {
                got.push(c.id);
            }
        }
        k += 1;
    }
    if s.chain(&got).is_err() {
        got = vec![curve];
    }
    got.sort_unstable();
    let mut all: Vec<u32> = s.curves.iter().filter(|c| !c.construction).map(|c| c.id).collect();
    all.sort_unstable();
    if got == all { vec![] } else { got }
}

impl App {
    /// The curve of a sketch under a place in the view, for a dialog that asks for a path.
    pub(super) fn path_curve(&self, px: DVec2) -> Option<(FeatureId, u32)> {
        let d = self.dialog.as_ref().filter(|d| matches!(d.field, Field::Curves(_)))?;
        let upto = d.edit.and_then(|e| self.doc.index_of(e)).unwrap_or(usize::MAX);
        let skip = |f: FeatureId| self.doc.hidden_sketches.contains(&f) || self.doc.index_of(f).is_none_or(|i| i >= upto);
        let want = pick::SketchWant { points: false, lines: true, all_curves: true, through: false };
        match pick::pick_sketch_part(self.scene.as_ref()?, &self.cam, px, self.viewport_size, 8.0, &skip, want)? {
            (sketch, Err(curve), _) => Some((sketch, curve)),
            _ => None,
        }
    }

    /// A click while a dialog asks for a path, and the edge under it where no curve is.
    pub(super) fn pick_path(&mut self, px: DVec2, edge: Option<Sel>) {
        let Some((sketch, curve)) = self.path_curve(px) else { return self.pick_path_edge(edge) };
        let Some(s) = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch)) else { return };
        let path = PathRef { sketch, curves: joined(&s.sketch, curve), edges: vec![] };
        let Some(d) = &mut self.dialog else { return };
        let on = |at: &mut Option<PathRef>| *at = Some(path.clone()).filter(|p| at.as_ref() != Some(p));
        match (&mut d.kind, d.field) {
            (k, Field::Curves(PATH)) if main_path(k).is_some() => { main_path_mut(k).map(|at| *at = path); }
            (FeatureKind::Sweep { way, .. }, Field::Curves(GUIDE)) => on(&mut way.guide),
            (FeatureKind::Loft { way, .. }, Field::Curves(CENTRE)) => on(&mut way.centre),
            // clicked again it is taken out
            (FeatureKind::Loft { way: LoftWay { rails, .. }, .. } | FeatureKind::SurfaceLoft { rails, .. }, Field::Curves(RAILS)) => match rails.iter().position(|r| *r == path) {
                Some(i) => drop(rails.remove(i)),
                None => rails.push(path),
            },
            (FeatureKind::SurfaceLoft { sections, .. }, Field::Curves(SECTIONS)) => match sections.iter().position(|s| s.0 == path.sketch && s.1 == path.curves) {
                Some(i) if sections.len() > 2 => drop(sections.remove(i)),
                Some(_) => return,
                None => sections.push((path.sketch, path.curves)),
            },
            _ => return,
        }
        self.sel.clear();
        self.want += 1;
    }

    /// What is selected as a path: edges with those that run on from them, or the outline of a face
    /// and no more.
    pub(super) fn sel_path_edges(&self) -> Vec<EdgeRef> {
        let edges: Vec<EdgeRef> = self.sel.iter().filter_map(|s| if let Sel::Edge { body, name, hint } = s { Some(EdgeRef { body: *body, name: name.clone(), hint: Some(*hint) }) } else { None }).collect();
        match (&self.scene, self.sel.iter().find_map(|s| if let Sel::Face { body, name, .. } = s { Some((*body, name)) } else { None })) {
            (Some(sc), _) if !edges.is_empty() => if self.ui_cfg.tangent_chain { chain::all_of(sc, edges) } else { edges },
            (Some(sc), Some((body, name))) => face_outline(sc, body, name),
            _ => vec![],
        }
    }

    /// The edge at a place in the view that is in the path asked for already, whatever lies over it.
    pub(super) fn path_edge(&self, px: DVec2) -> Option<Sel> {
        let (d, sc) = (self.dialog.as_ref()?, self.scene.as_ref()?);
        let mut best: Option<(f64, Sel)> = None;
        for p in paths_of(&d.kind, d.field) {
            for e in &p.edges {
                let Some((b, i)) = sc.body(e.body).and_then(|b| b.edge_names.iter().position(|n| *n == e.name).map(|i| (b, i))) else { continue };
                let seen: Vec<DVec2> = b.mesh.edges[i].1.iter().filter_map(|q| self.cam.project(glam::Vec3::from(*q).as_dvec3(), self.viewport_size)).collect();
                for w in seen.windows(2) {
                    let way = w[1] - w[0];
                    let t = ((px - w[0]).dot(way) / way.length_squared().max(1e-12)).clamp(0.0, 1.0);
                    let far = (w[0] + way * t).distance(px);
                    if far < 6.0 && best.as_ref().is_none_or(|b| far < b.0) {
                        let r = edge_ref(b, i);
                        best = r.hint.map(|hint| (far, Sel::Edge { body: r.body, name: r.name, hint }));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// An edge into the path that is asked for, or out of it; each rail is one click.
    fn pick_path_edge(&mut self, edge: Option<Sel>) {
        let Some(e @ Sel::Edge { .. }) = edge else { return };
        let all = roundui::clicked(self.scene.as_deref(), Some(e), "", self.ui_cfg.tangent_chain);
        let Some(d) = self.dialog.as_mut().filter(|_| !all.is_empty()) else { return };
        let into = |at: Option<&PathRef>| -> PathRef {
            let mut v = at.map(|p| p.edges.clone()).unwrap_or_default();
            chain::toggle(&mut v, all.clone());
            PathRef::along(v)
        };
        let on = |at: &mut Option<PathRef>| *at = Some(into(at.as_ref())).filter(|p| !p.edges.is_empty());
        match (&mut d.kind, d.field) {
            (k, Field::Curves(PATH)) => {
                let Some(at) = main_path_mut(k) else { return };
                let p = into(Some(at));
                // the last one stays: there has to be a path
                if p.edges.is_empty() {
                    return;
                }
                *at = p;
            }
            (FeatureKind::Sweep { way, .. }, Field::Curves(GUIDE)) => on(&mut way.guide),
            (FeatureKind::Loft { way, .. }, Field::Curves(CENTRE)) => on(&mut way.centre),
            (FeatureKind::Loft { way: LoftWay { rails, .. }, .. } | FeatureKind::SurfaceLoft { rails, .. }, Field::Curves(RAILS)) => {
                match rails.iter().position(|r| r.edges.iter().any(|x| x.body == all[0].body && x.name == all[0].name)) {
                    Some(i) => drop(rails.remove(i)),
                    None => rails.push(PathRef::along(all)),
                }
            }
            _ => return,
        }
        self.sel.clear();
        self.want += 1;
    }

    /// The curves of the open dialog's paths.
    pub(super) fn path_parts(&self) -> Vec<Sel> {
        let (Some(d), Some(sc)) = (&self.dialog, &self.scene) else { return vec![] };
        let of: Vec<PathRef>;
        let all: Vec<&PathRef> = match &d.kind {
            FeatureKind::SurfaceLoft { sections, rails, .. } => {
                of = sections.iter().map(|(sketch, curves)| PathRef { sketch: *sketch, curves: curves.clone(), edges: vec![] }).chain(rails.iter().cloned()).collect();
                of.iter().collect()
            }
            FeatureKind::Sweep { path, way, .. } => [path].into_iter().chain(&way.guide).collect(),
            FeatureKind::Form { .. } => self.form_line_parts().iter().collect(),
            FeatureKind::Loft { way, .. } => way.rails.iter().chain(&way.centre).collect(),
            k => main_path(k).into_iter().collect(),
        };
        let curves = |p: &PathRef| -> Vec<u32> {
            if !p.edges.is_empty() {
                return vec![];
            }
            if !p.curves.is_empty() {
                return p.curves.clone();
            }
            sc.sketches.get(&p.sketch).map(|s| s.sketch.curves.iter().filter(|c| !c.construction).map(|c| c.id).collect()).unwrap_or_default()
        };
        all.into_iter().flat_map(|p| curves(p).into_iter().map(|c| Sel::Sketched { sketch: p.sketch, part: Part::Curve(c) })).collect()
    }
}

/// The one path a feature runs along, where it has one.
macro_rules! main_path {
    ($k:expr) => {
        match $k {
            FeatureKind::Sweep { path, .. }
            | FeatureKind::Pipe { path, .. }
            | FeatureKind::Pattern { kind: PatternKind::Path { path, .. }, .. }
            | FeatureKind::OccurrencePattern { kind: PatternKind::Path { path, .. }, .. }
            | FeatureKind::FeaturePattern { kind: PatternKind::Path { path, .. }, .. }
            | FeatureKind::ConstructionPattern { kind: PatternKind::Path { path, .. }, .. }
            | FeatureKind::ConstructionPlaneBy { def: PlaneDef::AlongPath { path, .. } }
            | FeatureKind::ConstructionPoint { def: PointDef::AlongPath { path, .. } } => Some(path),
            _ => None,
        }
    };
}

fn main_path(k: &FeatureKind) -> Option<&PathRef> {
    main_path!(k)
}

fn main_path_mut(k: &mut FeatureKind) -> Option<&mut PathRef> {
    main_path!(k)
}

/// Asks for the path of a feature: a whole sketch from the list, or curves and edges by clicking them.
pub(super) fn path_ui(ui: &mut egui::Ui, path: &mut PathRef, field: &mut Field, sketches: &[(FeatureId, String)], marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let what = match (path.edges.len(), path.curves.len()) {
        (0, 0) => "all of the sketch".into(),
        (0, 1) | (1, _) => format!("1 {}", if path.edges.is_empty() { "curve" } else { "edge" }),
        (0, n) => format!("{n} curves"),
        (n, _) => format!("{n} edges"),
    };
    let r = ui.selectable_label(*field == Field::Curves(PATH), format!("Path: {what}")).on_hover_text("click, then click a curve of a sketch or edges of a body in the view");
    marks.push(("path-path".into(), r.rect));
    if r.clicked() {
        *field = Field::Curves(PATH);
    }
    let mut sketch = if path.edges.is_empty() { path.sketch } else { FeatureId(0) };
    let other = sketch_combo(ui, &mut sketch, sketches);
    if other {
        *path = PathRef { sketch, curves: vec![], edges: vec![] };
    }
    other
}

/// The paths a field of a dialog stands for.
fn paths_of(k: &FeatureKind, field: Field) -> Vec<&PathRef> {
    match (k, field) {
        (k, Field::Curves(PATH)) => main_path(k).into_iter().collect(),
        (FeatureKind::Sweep { way, .. }, Field::Curves(GUIDE)) => way.guide.iter().collect(),
        (FeatureKind::Loft { way, .. }, Field::Curves(CENTRE)) => way.centre.iter().collect(),
        (FeatureKind::Loft { way: LoftWay { rails, .. }, .. } | FeatureKind::SurfaceLoft { rails, .. }, Field::Curves(RAILS)) => rails.iter().collect(),
        _ => vec![],
    }
}

/// Whether a path of this feature runs along the edge.
pub(super) fn runs_along(k: &FeatureKind, body: BodyId, name: &str) -> bool {
    let on = |p: &PathRef| p.edges.iter().any(|e| e.body == body && e.name == name);
    match k {
        FeatureKind::Sweep { path, way, .. } => on(path) || way.guide.iter().any(on),
        FeatureKind::Loft { way, .. } => way.rails.iter().chain(&way.centre).any(on),
        FeatureKind::SurfaceLoft { rails, .. } => rails.iter().any(on),
        k => main_path(k).is_some_and(on),
    }
}

pub(super) fn path_name(doc: &Document, p: &PathRef) -> String {
    if !p.edges.is_empty() {
        return if p.edges.len() == 1 { "1 edge".into() } else { format!("{} edges", p.edges.len()) };
    }
    let of = doc.feature(p.sketch).map_or("?", |f| f.name.as_str());
    if p.curves.is_empty() { of.to_string() } else { format!("{} curve{} of {of}", p.curves.len(), if p.curves.len() == 1 { "" } else { "s" }) }
}

/// The part of the Sweep dialog that says how the profile is carried.
pub(super) fn sweep_ui(doc: &Document, sc: Option<&Scene>, ui: &mut egui::Ui, way: &mut SweepWay, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    changed |= one_path_ui(doc, ui, "Guide", GUIDE, &mut way.guide, field, marks);
    if way.guide.is_some() {
        changed |= ui.checkbox(&mut way.grow, "Grows with the distance to the guide").changed();
    } else {
        let r = ui.checkbox(&mut way.parallel, "Keep its direction").on_hover_text("the profile stays as it stands instead of square to the path");
        marks.push(("sweep-parallel".into(), r.rect));
        changed |= r.changed();
    }
    for (label, tip, text, dim, off, on) in [
        ("Twist", "turned by this from the start of the path to its end", &mut way.twist, construct_params::Dim::ANGLE, "0 deg", !way.parallel),
        ("Size at the end", "of what it is at the start: 0.5 is half as large", &mut way.scale, construct_params::Dim::NONE, "1", !way.parallel && !way.grow),
        ("Distance along the path", "blank: all of it", &mut way.distance, construct_params::Dim::LENGTH, "all of it", true),
    ] {
        if on {
            changed |= blank_field(ui, label, tip, text, sc, dim, off, marks);
        } else if !text.is_empty() {
            text.clear();
            changed = true;
        }
    }
    changed
}

/// Rails of a Surface Loft, and whether it closes on itself.
pub(super) fn rails_ui(ui: &mut egui::Ui, rails: &mut Vec<PathRef>, closed: &mut bool, ruled: &bool, sections: usize, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    if !*ruled && !*closed {
        ui.horizontal(|ui| {
            let r = ui.selectable_label(*field == Field::Curves(RAILS), if rails.is_empty() { "Rails: none".into() } else { format!("Rails: {}", rails.len()) }).on_hover_text("click, then click curves of sketches or edges of bodies that cross every section; again takes one out");
            marks.push(("loft-rails".into(), r.rect));
            if r.clicked() {
                *field = Field::Curves(RAILS);
            }
            if !rails.is_empty() && ui.small_button("×").on_hover_text("no rails").clicked() {
                rails.clear();
                changed = true;
            }
        });
    } else if !rails.is_empty() {
        rails.clear();
        changed = true;
    }
    if rails.is_empty() && sections > 2 {
        let r = ui.checkbox(closed, "Close: from the last section back to the first");
        marks.push(("loft-closed".into(), r.rect));
        changed |= r.changed();
    } else if *closed {
        *closed = false;
        changed = true;
    }
    changed
}

/// The part of the Loft dialog that says how it runs between its profiles.
pub(super) fn loft_ui(doc: &Document, sc: Option<&Scene>, ui: &mut egui::Ui, way: &mut LoftWay, ruled: bool, faces: [bool; 2], field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    if !ruled {
        ui.horizontal(|ui| {
            let r = ui.selectable_label(*field == Field::Curves(RAILS), if way.rails.is_empty() { "Rails: none".into() } else { format!("Rails: {}", way.rails.len()) }).on_hover_text("click, then click curves of sketches or edges of bodies that cross the outline of every profile; again takes one out");
            marks.push(("loft-rails".into(), r.rect));
            if r.clicked() {
                *field = Field::Curves(RAILS);
            }
            if !way.rails.is_empty() && ui.small_button("×").on_hover_text("no rails").clicked() {
                way.rails.clear();
                changed = true;
            }
        });
        changed |= one_path_ui(doc, ui, "Centreline", CENTRE, &mut way.centre, field, marks);
    }
    let r = ui.checkbox(&mut way.closed, "Close: from the last profile back to the first");
    marks.push(("loft-closed".into(), r.rect));
    changed |= r.changed();
    if !ruled && !way.closed && way.rails.is_empty() && way.centre.is_none() {
        for (k, label) in ["Start", "End"].into_iter().enumerate() {
            let (end, on) = (&mut way.ends[k], &mut way.on[k]);
            ui.horizontal(|ui| {
                ui.label(label);
                for (v, l, tip) in [((false, false), "Free", "as the other profiles make it"), ((true, false), "Square", "leaves the profile square to its plane"), ((true, true), "Smooth", "goes on from the faces beside this one, without a crease")] {
                    if v.1 && !faces[k] {
                        continue;
                    }
                    let r = ui.selectable_label((end.is_some(), *on) == v, l).on_hover_text(tip);
                    marks.push((format!("loft-{}-{}", label.to_lowercase(), l.to_lowercase()), r.rect));
                    if r.clicked() && (end.is_some(), *on) != v {
                        if !v.0 {
                            *end = None;
                        } else if end.is_none() {
                            *end = Some("1".into());
                        }
                        *on = v.1;
                        changed = true;
                    }
                }
            });
            if let Some(w) = end {
                changed |= expr_field(ui, "Weight", w, sc, construct_params::Dim::NONE);
            }
        }
    }
    // what no longer goes together goes
    if ruled && *way != (LoftWay { closed: way.closed, ..Default::default() }) {
        *way = LoftWay { closed: way.closed, ..Default::default() };
        changed = true;
    }
    if (way.closed || !way.rails.is_empty() || way.centre.is_some()) && way.ends != [None, None] {
        way.ends = [None, None];
        changed = true;
    }
    for k in 0..2 {
        if way.on[k] && !(faces[k] && way.ends[k].is_some()) {
            way.on[k] = false;
            changed = true;
        }
    }
    changed
}

fn one_path_ui(doc: &Document, ui: &mut egui::Ui, label: &str, n: u8, at: &mut Option<PathRef>, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let r = ui.selectable_label(*field == Field::Curves(n), format!("{label}: {}", at.as_ref().map_or("none".into(), |p| path_name(doc, p)))).on_hover_text("click, then click a curve of a sketch or an edge of a body in the view");
        marks.push((format!("path-{}", label.to_lowercase()), r.rect));
        if r.clicked() {
            *field = Field::Curves(n);
        }
        if at.is_some() && ui.small_button("×").on_hover_text("none").clicked() {
            *at = None;
            changed = true;
        }
    });
    changed
}

/// A field that may be left blank, which stands for what is written in grey.
#[allow(clippy::too_many_arguments)]
fn blank_field(ui: &mut egui::Ui, label: &str, tip: &str, text: &mut String, sc: Option<&Scene>, dim: construct_params::Dim, off: &str, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(label).on_hover_text(tip);
        let r = ui.add(egui::TextEdit::singleline(text).hint_text(off).desired_width(90.0)).on_hover_text(tip);
        marks.push((format!("sweep-{}", label.split(' ').next().unwrap_or_default().to_lowercase()), r.rect));
        changed = r.changed();
        if !text.trim().is_empty()
            && let Some(Err(e)) = sc.map(|s| s.params.eval_field(text, dim))
        {
            ui.colored_label(Color32::from_rgb(255, 110, 90), e.to_string());
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::logic::Run;
    use super::*;

    fn sketch(r: &mut Run, plane: PlaneRef, draw: &dyn Fn(&mut Sketch2d)) -> FeatureId {
        let mut sketch = Sketch2d::default();
        draw(&mut sketch);
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane, sketch, projected: vec![] }, index: None }).unwrap().feature.unwrap()
    }

    fn up(r: &mut Run, z: &str, draw: &dyn Fn(&mut Sketch2d)) -> FeatureId {
        let p = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: z.into() }, index: None }).unwrap().feature.unwrap();
        sketch(r, PlaneRef::Construction(p), draw)
    }

    /// The volume of the one body there is, once it is worked out.
    fn volume(r: &mut Run) -> f64 {
        let n = r.shown();
        let s = r.a.scene.as_ref().unwrap();
        assert!(n == 1 && s.errors() == 0, "{n} bodies, {:?}", s.status);
        let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies[0].kind else { panic!("no solid") };
        m.volume
    }

    fn write(r: &mut Run, field: &str, text: &str) {
        r.click(field);
        r.frame(vec![egui::Event::Text(text.into())]);
        r.frame(vec![]);
    }

    fn open(r: &mut Run, tool: &str) {
        r.shown();
        (r.frame(vec![]), r.frame(vec![]));
        r.a.start_tool(tool);
        r.shown();
        // the dialog finds its size
        for _ in 0..4 {
            r.frame(vec![]);
        }
    }

    /// A surface within four edges: two arches and two rails, all clicked in the view.
    #[test]
    fn a_surface_loft_takes_sections_and_rails_from_clicks() {
        let mut r = Run::new();
        // two lines over the ground, and over them two half circles from one to the other
        let ground = PlaneRef::Origin(OriginPlane::XY);
        let lines = sketch(&mut r, ground, &|s| {
            s.add_line_xy([-10.0, 0.0], [-10.0, 30.0]);
            s.add_line_xy([10.0, 0.0], [10.0, 30.0]);
        });
        let arch = |s: &mut Sketch2d| { s.add_arc([0.0, 0.0], 10.0, 0.0, std::f64::consts::PI); };
        sketch(&mut r, PlaneRef::Origin(OriginPlane::XZ), &arch);
        let far = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XZ), offset: "-30".into() }, index: None }).unwrap().feature.unwrap();
        sketch(&mut r, PlaneRef::Construction(far), &arch);
        open(&mut r, "surf_loft");
        let kind = |r: &Run| r.a.dialog.as_ref().unwrap().kind.clone();
        // it begins with the last two sketches: the arches; the lines become its rails
        r.click("loft-rails");
        r.shown();
        r.click_on(DVec3::new(10.0, 15.0, 0.0));
        r.shown();
        // the other one is behind the surface, until the view is turned
        r.a.cam.yaw += std::f64::consts::PI;
        r.frame(vec![]);
        r.click_on(DVec3::new(-10.0, 15.0, 0.0));
        r.shown();
        let FeatureKind::SurfaceLoft { sections, rails, .. } = kind(&r) else { panic!() };
        assert!(sections.len() == 2 && rails.len() == 2 && rails.iter().all(|p| p.sketch == lines && p.curves.len() == 1), "{sections:?} {rails:?}");
        let s = r.a.scene.as_ref().unwrap();
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let SceneBodyKind::Sheet { area, .. } = &s.bodies[0].kind else { panic!("{:?}", s.bodies[0].kind) };
        assert!((area - 300.0 * std::f64::consts::PI).abs() < 0.05, "{area}");
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        assert!(r.a.dialog.is_none() && r.a.scene.as_ref().unwrap().bodies.len() == 1);
    }

    /// Rails and a centreline are clicked in the view, and clicked again are out.
    #[test]
    fn a_loft_takes_its_rails_from_clicks() {
        use std::f64::consts::PI;
        let mut r = Run::new();
        let rad = 34.0 / 6.0;
        let half = f64::asin(5.0 / rad);
        let xz = PlaneRef::Origin(OriginPlane::XZ);
        let right = sketch(&mut r, xz.clone(), &|s| { s.add_arc([8.0 - rad, 5.0], rad, -half, half); });
        sketch(&mut r, xz, &|s| { s.add_arc([rad - 8.0, 5.0], rad, PI - half, PI + half); });
        for z in ["0", "10"] {
            up(&mut r, z, &|s| { s.add_circle([0.0, 0.0], 5.0); });
        }
        open(&mut r, "loft");
        let straight = PI * 250.0;
        assert!((volume(&mut r) / straight - 1.0).abs() < 1e-6);
        r.click("loft-rails");
        assert!(r.a.dialog.as_ref().unwrap().field == Field::Curves(RAILS));
        let way = |r: &Run| if let FeatureKind::Loft { way, .. } = &r.a.dialog.as_ref().unwrap().kind { way.clone() } else { panic!() };
        r.click_on(DVec3::new(8.0, 0.0, 5.0));
        assert_eq!(way(&r).rails, vec![PathRef { sketch: right, curves: vec![], edges: vec![] }]);
        r.click_on(DVec3::new(-8.0, 0.0, 5.0));
        assert_eq!(way(&r).rails.len(), 2);
        let wide = volume(&mut r);
        assert!(wide > 1.2 * straight && wide < PI * 640.0, "{wide}");
        r.frame(vec![]);
        // once more: out again
        r.click_on(DVec3::new(8.0, 0.0, 5.0));
        assert_eq!(way(&r).rails.len(), 1);
        // the other one is behind the body, until the view is turned
        r.click_on(DVec3::new(-8.0, 0.0, 5.0));
        assert_eq!(way(&r).rails.len(), 1);
        r.a.cam.yaw += PI;
        r.frame(vec![]);
        r.click_on(DVec3::new(-8.0, 0.0, 5.0));
        assert!(way(&r).rails.is_empty());
        assert!((volume(&mut r) / straight - 1.0).abs() < 1e-6);
        // square at an end, then all the way round, which cannot be both
        (r.frame(vec![]), r.frame(vec![]));
        r.click("loft-start-square");
        assert_eq!(way(&r).ends, [Some("1".into()), None]);
        r.frame(vec![]);
        r.click("loft-closed");
        r.frame(vec![]);
        assert!(way(&r).closed && way(&r).ends == [None, None]);
        r.click("loft-closed");
        r.a.commit_dialog();
        assert!(r.a.dialog.is_none() && (volume(&mut r) / straight - 1.0).abs() < 1e-6);
    }

    /// Between two faces picked beforehand, on from what is beside them; a click takes one out and
    /// puts it back.
    #[test]
    fn a_loft_goes_between_faces() {
        let mut r = Run::new();
        // pyramids of 45 degrees: from 20 mm at the bottom to 10, and from 30 at 20 to 40
        let mut lean = |z: &str, half: f64, taper: &str| {
            let s = up(&mut r, z, &|s| { s.add_polygon(&[[-half, -half], [half, -half], [half, half], [-half, half]]); });
            r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Extrude { sketch: s, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: taper.into(), faces: vec![], wall: None }, index: None }).unwrap().feature.unwrap()
        };
        let (low, high) = (lean("0", 10.0, "45 deg"), lean("15", 5.0, "0"));
        r.shown();
        let face = |r: &Run, f: FeatureId, z: f32| {
            let b = r.a.scene.as_ref().unwrap().body(BodyId(f, 0)).unwrap();
            let n = (0..b.face_names.len()).find(|n| (0..b.mesh.tri_face.len()).filter(|t| b.mesh.tri_face[*t] as usize == *n).all(|t| b.mesh.indices[3 * t..3 * t + 3].iter().all(|i| b.mesh.positions[*i as usize][2] == z))).unwrap();
            Sel::Face { body: b.id, name: b.face_names[n].clone(), hint: Hint { point: DVec3::new(0.0, 0.0, z.into()), dir: DVec3::Z, of: 0 } }
        };
        r.a.sel = vec![face(&r, low, 5.0), face(&r, high, 15.0)];
        open(&mut r, "loft");
        let part = |r: &Run| if let FeatureKind::Loft { sections, way, op, .. } = &r.a.dialog.as_ref().unwrap().kind { (sections.iter().filter(|s| s.face.is_some()).count(), way.on, *op) } else { panic!() };
        assert_eq!(part(&r), (2, [false; 2], BodyOp::Join));
        // all three are one body: 5/3 of 400 + 200 + 100, 10 by 100 and 5 by 100
        let ends = 5.0 / 3.0 * 700.0 + 500.0;
        assert!((volume(&mut r) - ends - 1000.0).abs() < 1e-6);
        (r.frame(vec![]), r.frame(vec![]));
        r.click("loft-start-smooth");
        assert_eq!(part(&r).1, [true, false]);
        // it leaves the lower one still getting thinner, and has to come back
        let v = volume(&mut r) - ends;
        assert!(v < 990.0 && v > 300.0, "{v}");
        (r.frame(vec![]), r.frame(vec![]));
        r.click("loft-out-0");
        r.frame(vec![]);
        assert_eq!(part(&r).0, 2, "two are needed");
        r.a.commit_dialog();
        assert!(r.a.dialog.is_none());
        r.shown();
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0);
        // with nothing selected a click on a face puts it in
        let s = up(&mut r, "40", &|s| { s.add_polygon(&[[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]]); });
        let t = up(&mut r, "50", &|s| { s.add_circle([0.0, 0.0], 5.0); });
        open(&mut r, "loft");
        r.click_on(DVec3::new(1.0, 1.0, 20.0));
        let FeatureKind::Loft { sections, .. } = &r.a.dialog.as_ref().unwrap().kind else { panic!() };
        assert_eq!((sections.len(), sections[0].sketch, sections[1].sketch, sections[2].face.is_some()), (3, s, t, true));
        assert_eq!(part(&r).2, BodyOp::Join);
        // joined it is not there to be clicked again
        r.shown();
        (r.frame(vec![]), r.frame(vec![]));
        r.click("loft-out-2");
        r.frame(vec![]);
        assert_eq!(part(&r).0, 0);
    }

    /// Twist, size and distance typed, and a guide clicked.
    #[test]
    fn a_sweep_turns_grows_and_stops_as_typed() {
        let mut r = Run::new();
        let xz = PlaneRef::Origin(OriginPlane::XZ);
        let guide = sketch(&mut r, xz.clone(), &|s| { s.add_line_xy([6.0, 0.0], [6.0, 10.0]); });
        sketch(&mut r, PlaneRef::Origin(OriginPlane::XY), &|s| drop(s.add_polygon(&[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]])));
        sketch(&mut r, xz, &|s| { s.add_line_xy([0.0, 0.0], [0.0, 10.0]); });
        open(&mut r, "sweep");
        assert!((volume(&mut r) - 40.0).abs() < 1e-6);
        write(&mut r, "sweep-twist", "90 deg");
        let v = volume(&mut r);
        assert!((v - 40.0).abs() < 0.4, "{v}");
        write(&mut r, "sweep-size", "0.5");
        let v = volume(&mut r);
        assert!((v - 40.0 * 1.75 / 3.0).abs() < 0.3, "{v}");
        r.click("path-guide");
        r.click_on(DVec3::new(6.0, 0.0, 5.0));
        let FeatureKind::Sweep { way, .. } = &r.a.dialog.as_ref().unwrap().kind else { panic!() };
        assert_eq!(way.guide, Some(PathRef { sketch: guide, curves: vec![], edges: vec![] }));
        r.shown();
        (r.frame(vec![]), r.frame(vec![]));
        write(&mut r, "sweep-distance", "5");
        r.a.commit_dialog();
        assert!(r.a.dialog.is_none());
        let way = r.a.doc.features.iter().find_map(|f| if let FeatureKind::Sweep { way, .. } = &f.kind { Some(way.clone()) } else { None }).unwrap();
        assert_eq!((way.twist.as_str(), way.scale.as_str(), way.distance.as_str()), ("90 deg", "0.5", "5"));
        r.shown();
        let s = r.a.scene.as_ref().unwrap();
        let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies[0].kind else { panic!("{:?}", s.status) };
        assert!(s.errors() == 0 && (m.bbox_max.z - 5.0).abs() < 1e-6, "{:?}", m.bbox_max);
    }

    #[test]
    fn a_click_takes_what_is_joined() {
        let mut s = Sketch2d::default();
        let (a, ..) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        let (b, ..) = s.add_line_xy([10.0, 0.0], [10.0, 10.0]);
        assert!(joined(&s, a).is_empty(), "all there is");
        let (c, _) = s.add_circle([50.0, 0.0], 3.0);
        assert_eq!((joined(&s, b), joined(&s, c)), (vec![a, b], vec![c]));
        // three at one place are no path
        let (d, ..) = s.add_line_xy([10.0, 0.0], [20.0, 0.0]);
        assert_eq!((joined(&s, a), joined(&s, d)), (vec![a], vec![d]));
    }

    /// Edges of a block picked in the view: one before the tool, more after it, one out again.
    #[test]
    fn a_pipe_and_a_sweep_run_along_clicked_edges() {
        let mut r = Run::new();
        let size = ["40", "30", "20"].map(String::from);
        let [x, y, z] = size;
        let block = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap();
        // nothing to run along yet: the tool waits for it
        open(&mut r, "pipe");
        assert!(r.a.dialog.is_none());
        r.click_on(DVec3::new(20.0, 0.0, 20.0));
        r.shown();
        let edges = |r: &Run| match &r.a.dialog.as_ref().expect("a dialog").kind {
            FeatureKind::Pipe { path, .. } | FeatureKind::Sweep { path, .. } => path.edges.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
            _ => panic!(),
        };
        assert_eq!(edges(&r).len(), 1);
        assert_eq!(edges(&r)[0].matches(&format!("{block}:")).count(), 2);
        // the one round the corner goes on from it, and out again
        r.click_on(DVec3::new(40.0, 15.0, 20.0));
        r.shown();
        assert_eq!(edges(&r).len(), 2);
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0, "{:?}", r.a.scene.as_ref().unwrap().status);
        r.click_on(DVec3::new(40.0, 25.0, 20.0));
        r.shown();
        assert_eq!(edges(&r).len(), 1);
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        let n = r.shown();
        let s = r.a.scene.as_ref().unwrap();
        assert!(n == 2 && s.errors() == 0 && r.a.dialog.is_none(), "{n} {:?}", s.status);
        let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies.iter().find(|b| b.id.0 != block).unwrap().kind else { panic!() };
        assert!((m.volume / (std::f64::consts::PI * 2.5 * 2.5 * 40.0) - 1.0).abs() < 1e-9, "{}", m.volume);
        // a square beside the far end of another edge, which was picked first
        sketch(&mut r, PlaneRef::Origin(OriginPlane::XZ), &|s| { s.add_rectangle([39.0, -1.0], [41.0, 1.0]); });
        r.shown();
        r.a.sel.clear();
        r.click_on(DVec3::new(40.0, 15.0, 0.0));
        r.a.start_tool("sweep");
        r.shown();
        assert_eq!(edges(&r).len(), 1);
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        let n = r.shown();
        let s = r.a.scene.as_ref().unwrap();
        assert!(n == 3 && s.errors() == 0, "{n} {:?}", s.status);
        let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies.iter().max_by_key(|b| b.id.0).unwrap().kind else { panic!() };
        assert!((m.volume - 4.0 * 30.0).abs() < 1e-6, "{}", m.volume);
    }

    #[test]
    fn a_pattern_and_a_plane_run_along_clicked_edges() {
        let mut r = Run::new();
        let add = |r: &mut Run, kind: PrimitiveKind, origin: [&str; 3]| r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap();
        let [x, y, z] = ["40", "30", "20"].map(String::from);
        add(&mut r, PrimitiveKind::Box { x, y, z }, ["0", "0", "0"]);
        let ball = add(&mut r, PrimitiveKind::Sphere { radius: "1".into() }, ["0", "0", "20"]);
        r.shown();
        // there is no sketch at all
        r.a.sel = vec![Sel::Body(BodyId(ball, 0))];
        open(&mut r, "pathpattern");
        r.click("path-path");
        r.click_on(DVec3::new(20.0, 0.0, 20.0));
        let n = r.shown();
        assert!(n == 6 && r.a.scene.as_ref().unwrap().errors() == 0, "{n} {:?}", r.a.scene.as_ref().unwrap().status);
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        r.shown();
        assert!(r.a.dialog.is_none());
        r.a.sel.clear();
        // a face stands for its outline; two sides do not run on from it
        r.click_on(DVec3::new(20.0, 0.0, 10.0));
        open(&mut r, "pipe");
        let Some(FeatureKind::Pipe { path, .. }) = r.a.dialog.as_ref().map(|d| &d.kind) else { panic!() };
        assert_eq!(path.edges.len(), 4);
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0, "{:?}", r.a.scene.as_ref().unwrap().status);
        r.key(egui::Key::Escape, egui::Modifiers::NONE);
        r.shown();
        r.a.sel.clear();
        // a plane in the middle of an edge: the tool first, then the edge
        r.a.start_tool("plane_path");
        r.shown();
        assert!(r.a.dialog.is_none());
        r.click_on(DVec3::new(40.0, 15.0, 0.0));
        r.shown();
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        r.shown();
        let s = r.a.scene.as_ref().unwrap();
        let p = s.planes.values().next().expect("a plane");
        assert!(s.errors() == 0 && (p.origin.y - 15.0).abs() < 1e-9 && p.z().y.abs() > 1.0 - 1e-12, "{p:?}");
    }
}
