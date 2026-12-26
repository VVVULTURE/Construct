//! Edit In Place: the design of an inserted component is worked on in this window, with the rest
//! of the design it is in standing round it. When it is finished it is saved in its own file, and
//! the design it is in takes it over.

use super::*;
use construct_model::measure::Pick;

/// A design put aside while one of its parts is worked on.
pub struct Outer {
    doc: Document,
    hist: History,
    path: Option<PathBuf>,
    /// The feature that inserts the part.
    of: FeatureId,
    component: String,
    camera: Camera,
    around: Arc<Around>,
    /// Bodies of it that were measured, exactly, as the part sees them. (It does not change while the part is worked on.)
    seen: Vec<(BodyId, crate::worker::SeenBody)>,
}

/// What a face or an edge that stands round the part was clicked for.
pub struct Wanted {
    of: BodyId,
    called: String,
    /// A face, or an edge with its other half.
    face: Option<(String, Hint)>,
    edges: Vec<(String, Hint)>,
    /// The end of the edge that is meant (true for its last), not the edge.
    corner: Option<bool>,
    /// The sketch it is projected into; none for one that is begun on it.
    into: Option<FeatureId>,
    /// The open dialog asked for it.
    dialog: bool,
}

/// What stands round the part, where it is seen from the part.
#[derive(Default)]
pub struct Around {
    pub bodies: Vec<Beside>,
    /// The same, to point at.
    pub scene: Scene,
    /// Where the part stands in the design round it.
    pub at: Option<construct_geom::Frame3>,
}

pub struct Beside {
    pub corners: Vec<[f32; 3]>,
    pub triangles: Vec<u32>,
    pub edges: Vec<Vec<[f32; 3]>>,
}

/// How clear it is, and its colour.
const CLEAR: construct_render::Finish = construct_render::Finish { metal: 0.0, roughness: 0.9, transmission: 0.7, pattern: construct_render::Pattern::None };
const GREY: [f32; 3] = [0.42, 0.45, 0.52];

impl App {
    /// The design a component was inserted from, where it can be edited in place: the feature,
    /// and the file.
    pub(super) fn inserted(&self, component: &str) -> Option<(FeatureId, String)> {
        let origin = self.doc.components.iter().find(|c| c.name == component)?.origin?;
        self.doc.features.iter().filter(|f| f.home == Some(origin)).find_map(|f| if let FeatureKind::Insert { source, .. } = &f.kind { Some((f.id, source.clone())) } else { None })
    }

    pub(super) fn edit_in_place(&mut self, component: &str, file: &Path) {
        if self.dialog.is_some() || self.sketch.is_some() {
            return self.error("Finish the current command first.");
        }
        if self.path.is_none() || self.dirty() {
            return self.error("Save this design first: it is put aside while the part is worked on.");
        }
        let Some((of, _)) = self.inserted(component) else { return };
        let around = match self.around(component) {
            Ok(a) => Arc::new(a),
            Err(e) => return self.error(e),
        };
        let inner = match construct_io::load(file) {
            Ok(d) => d,
            Err(e) => return self.error(format!("{}: {e}", file.display())),
        };
        let mut outer = std::mem::take(&mut self.outer);
        let (doc, hist) = (std::mem::replace(&mut self.doc, Document::new("")), std::mem::replace(&mut self.hist, History::new()));
        outer.push(Outer { doc, hist, path: self.path.clone(), of, component: component.into(), camera: self.cam.clone(), around, seen: vec![] });
        self.reset_doc(inner, Some(file.to_path_buf()));
        self.outer = outer;
        self.home = false;
        self.info(format!("{component} is worked on in place. Project, and a new sketch, can take edges and faces of what stands round it."));
        self.renew_round();
    }

    /// The other bodies on show, as they stand to the component's own design.
    fn around(&self, component: &str) -> Result<Around, String> {
        let s = self.scene.as_ref().ok_or("the design has no model yet")?;
        let origin = self.doc.components.iter().find(|c| c.name == component).and_then(|c| c.origin).ok_or("the component has no origin")?;
        let f = s.plane_copies.get(&(origin, 1)).ok_or("the component's origin is not there")?;
        let back = glam::DAffine3::from_cols(f.x, f.y, f.z(), f.origin).inverse();
        let own: std::collections::BTreeSet<BodyId> = component::with_parts(&self.doc.components, component).iter().flat_map(|c| c.bodies.iter().copied()).collect();
        let to = |p: &[f32; 3]| back.transform_point3(DVec3::from(p.map(f64::from))).as_vec3().to_array();
        let bodies = s.bodies.iter().filter(|b| b.visible && !own.contains(&b.id)).map(|b| Beside {
            corners: b.mesh.positions.iter().map(to).collect(),
            triangles: b.mesh.indices.clone(),
            edges: b.mesh.edges.iter().map(|(_, l)| l.iter().map(to).collect()).collect(),
        });
        let turned = |b: &SceneBody| {
            let m = &b.mesh;
            let way = |v: &[f32; 3]| back.transform_vector3(DVec3::from(v.map(f64::from))).as_vec3().to_array();
            let mesh = construct_geom::BodyMesh { positions: m.positions.iter().map(to).collect(), normals: m.normals.iter().map(way).collect(), edges: m.edges.iter().map(|(e, l)| (*e, l.iter().map(to).collect())).collect(), ..(**m).clone() };
            SceneBody { mesh: Arc::new(mesh), ..b.clone() }
        };
        // (a mesh has no edges or faces to be exact about)
        let there = s.bodies.iter().filter(|b| b.visible && !own.contains(&b.id) && !matches!(b.kind, SceneBodyKind::Mesh)).map(turned).collect();
        Ok(Around { bodies: bodies.collect(), scene: Scene { bodies: there, ..Default::default() }, at: Some(*f) })
    }

    /// The file of the design round the part, by its name alone: it can be on another computer the next time.
    fn design_round(&self) -> Option<String> {
        Some(self.outer.last()?.path.as_ref()?.file_name()?.to_string_lossy().into_owned())
    }

    /// Whether the open dialog asks for something that can be measured from what stands round the part; and whether edges count.
    pub(super) fn round_for_dialog(&self) -> Option<bool> {
        self.outer.last()?;
        let d = self.dialog.as_ref()?;
        match (&d.kind, d.field) {
            (_, Field::Spot(_)) | (FeatureKind::Align { .. }, Field::ToFace) | (FeatureKind::Revolve { .. }, Field::AxisEdge) => Some(true),
            // (what moves is of the part, what it is joined to can stand round it)
            (FeatureKind::Joint { .. } | FeatureKind::CloseLoop { .. }, Field::JointB) | (FeatureKind::Constrain { .. }, Field::ConB(_)) => Some(true),
            (_, Field::PlaneFace) | (FeatureKind::Extrude { extent: Extent::ToFace { .. }, .. }, Field::Face) => Some(false),
            _ => None,
        }
    }

    /// Points at what stands round the part, where that is nearer than anything of the part itself.
    pub(super) fn point_round(&mut self, p: Option<DVec2>, size: DVec2, edges: bool) {
        (self.over_round, self.over_round_corner) = (None, None);
        let (Some(o), Some(p)) = (self.outer.last(), p) else { return };
        let s = &o.around.scene;
        let (from, way) = self.cam.ray(p, size);
        let corners = edges && if self.dialog.is_some() { self.wanted().is_some_and(|w| w.corners) } else { self.measuring.on };
        let corner = if corners { pick::pick_vertex(s, &self.cam, p, size, 6.0, &|i| self.rims_of(s.bodies[i].id, &s.bodies[i].mesh)) } else { None };
        let hit = match corner {
            Some((body, edge, point)) => Some(Hit::Edge { body, edge, point, dir: DVec3::ZERO }),
            None if edges => pick::pick_edge(s, &self.cam, p, size, 6.0),
            None => None,
        };
        let Some(hit) = hit.or_else(|| pick::pick_face(s, from, way)) else { return };
        let far = |h: &Hit| match h {
            Hit::Face { point, .. } | Hit::Edge { point, .. } => (*point - from).dot(way),
        };
        // an edge that lies on a face is meant, not the face
        let room = 1e-3 * self.cam.distance;
        if self.hover.as_ref().is_some_and(|own| far(own) <= far(&hit) + if matches!(own, Hit::Edge { .. }) { room } else { -room }) {
            return;
        }
        (self.over_round, self.hover, self.over_round_corner) = (Some(hit), None, corner.map(|c| c.2));
    }

    /// Lines round what is pointed at there.
    pub(super) fn mark_round(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(o) = self.outer.last() else { return };
        let to = |p: &[f32; 3]| self.cam.project(DVec3::from(p.map(f64::from)), size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        // those that are being measured
        for p in self.measuring.picks.iter().filter(|_| self.measuring.on) {
            let Some(b) = crate::worker::beside(p).and_then(|b| o.around.scene.body(b)) else { continue };
            let of = |e: usize| match p {
                Pick::Edge(x) => b.edge_names[e] == x.name,
                Pick::Face(f) => b.edge_names[e].split(['&', '#']).any(|n| n == f.name),
                _ => false,
            };
            for e in (0..b.edge_names.len()).filter(|e| of(*e)) {
                let line: Vec<egui::Pos2> = b.mesh.edges[e].1.iter().filter_map(to).collect();
                painter.add(egui::Shape::line(line, egui::Stroke::new(2.5, Color32::from_rgb(255, 220, 60))));
            }
        }
        if let Some(q) = self.over_round_corner.and_then(|p| to(&p.as_vec3().to_array())) {
            painter.circle(q, 5.0, Color32::from_rgb(255, 170, 60), egui::Stroke::new(1.5, Color32::from_rgb(40, 30, 20)));
            return;
        }
        let Some(h) = &self.over_round else { return };
        let (body, edges): (usize, Vec<usize>) = match h {
            Hit::Edge { body, edge, .. } => {
                let b = &o.around.scene.bodies[*body];
                (*body, [Some(*edge), self.rims_of(b.id, &b.mesh).get(*edge).copied().flatten()].into_iter().flatten().collect())
            }
            Hit::Face { body, face, .. } => {
                let b = &o.around.scene.bodies[*body];
                let Some(name) = b.face_names.get(*face) else { return };
                (*body, (0..b.edge_names.len()).filter(|e| b.edge_names[*e].split(['&', '#']).any(|n| n == name)).collect())
            }
        };
        for e in edges {
            let line: Vec<egui::Pos2> = o.around.scene.bodies[body].mesh.edges[e].1.iter().filter_map(to).collect();
            painter.add(egui::Shape::line(line, egui::Stroke::new(3.0, Color32::from_rgb(255, 170, 60))));
        }
    }

    /// What is pointed at round the part is clicked: the part keeps that body, if it does not yet, and measures from it.
    pub(super) fn use_round(&mut self) {
        let (Some(o), Some(hit)) = (self.outer.last(), self.over_round.take()) else { return };
        let s = &o.around.scene;
        let (b, face, edges) = match hit {
            Hit::Face { body, face, point, normal, .. } => {
                let b = &s.bodies[body];
                let Some(n) = b.face_names.get(face) else { return };
                if self.pick_sketch_plane && !flat_face(&b.mesh, face as u32, normal) {
                    return self.error("A sketch is drawn on a flat face.");
                }
                (b, Some((n.clone(), Hint { of: construct_model::naming::pieces(&b.face_names, n), point, dir: normal })), vec![])
            }
            Hit::Edge { body, edge, .. } => (&s.bodies[body], None, self.halves(&s.bodies[body], edge)),
        };
        let into = if self.pick_sketch_plane { None } else { self.sketch.as_ref().map(|s| s.fid) };
        let dialog = !self.pick_sketch_plane && into.is_none();
        let corner = self.over_round_corner.take().and_then(|at| {
            let line = &b.mesh.edges.get(b.edge_names.iter().position(|n| Some(n) == edges.first().map(|e| &e.0))?)?.1;
            let far = |p: Option<&[f32; 3]>| p.map(|p| DVec3::from(p.map(f64::from)).distance(at));
            Some(far(line.last())? < far(line.first())?)
        });
        let wanted = Wanted { of: b.id, called: b.name.clone(), face, edges, corner, into, dialog };
        let design = self.design_round();
        let kept = self.doc.active().iter().find(|f| matches!(&f.kind, FeatureKind::Around { of, design: d, .. } if *of == wanted.of && Some(d) == design.as_ref())).map(|f| f.id);
        // (one that comes after the sketch is of no use to it)
        let before = |k: &FeatureId| wanted.into.or(self.dialog.as_ref().filter(|_| dialog).and_then(|d| d.edit)).is_none_or(|s| self.doc.index_of(*k) < self.doc.index_of(s));
        if let Some(k) = kept.filter(before) {
            return self.take_round(k, wanted);
        }
        let Some(at) = o.around.at else { return };
        self.worker.send(Job::Seen { doc: Box::new(o.doc.clone()), bodies: vec![wanted.of], at, had: vec![] });
        self.round_wants = Some(wanted);
    }

    /// What is pointed at round the part, to be measured.
    pub(super) fn round_pick(&self) -> Option<Pick> {
        let s = &self.outer.last()?.around.scene;
        let far = |b: &SceneBody| BodyId(FeatureId(b.id.0.0 | crate::worker::BESIDE), b.id.1);
        match self.over_round.as_ref()? {
            Hit::Face { body, face, point, normal, .. } => {
                let b = &s.bodies[*body];
                let name = b.face_names.get(*face)?.clone();
                let hint = Hint { of: construct_model::naming::pieces(&b.face_names, &name), point: *point, dir: *normal };
                Some(Pick::Face(FaceRef { body: far(b), name, hint: Some(hint) }))
            }
            Hit::Edge { body, edge, .. } => {
                let b = &s.bodies[*body];
                let (name, hint) = self.halves(b, *edge).into_iter().next()?;
                let e = EdgeRef { body: far(b), name, hint: Some(hint) };
                Some(match self.over_round_corner {
                    Some(p) => Pick::Corner(e, p),
                    None => Pick::Edge(e),
                })
            }
        }
    }

    /// What measuring has to know of the design round the part, where a pick is of that.
    pub(super) fn round_to_measure(&self, picks: &[Pick]) -> Option<Box<crate::worker::Round>> {
        picks.iter().any(|p| crate::worker::beside(p).is_some()).then_some(())?;
        let o = self.outer.last()?;
        Some(Box::new(crate::worker::Round { doc: o.doc.clone(), at: o.around.at?, had: o.seen.clone() }))
    }

    pub(super) fn round_measured(&mut self, seen: Vec<(BodyId, crate::worker::SeenBody)>) {
        if let Some(o) = self.outer.last_mut().filter(|_| !seen.is_empty()) {
            o.seen = seen;
        }
    }

    /// Projects what was clicked, or begins a sketch on it.
    fn take_round(&mut self, kept: FeatureId, w: Wanted) {
        let body = BodyId(kept, 0);
        if w.dialog {
            // (it can have been closed since)
            if self.round_for_dialog().is_none() {
                return;
            }
            if let (Some(end), Some((name, hint))) = (w.corner, w.edges.first()) {
                return self.land(AlignOn::Corner { corner: EdgeRef { body, name: name.clone(), hint: Some(*hint) }, end });
            }
            let sel = match (w.face, w.edges.into_iter().next()) {
                (Some((name, hint)), _) => Sel::Face { body, name, hint },
                (None, Some((name, hint))) => Sel::Edge { body, name, hint },
                _ => return,
            };
            self.dialog_take(Some(sel), DVec2::ZERO);
            // what is made on it is a body of its own: it cannot be joined to what is not in this design
            if let Some(FeatureKind::Primitive { op, targets, .. } | FeatureKind::Text { op, targets, .. }) = self.dialog.as_mut().map(|d| &mut d.kind)
                && targets.contains(&body)
            {
                (*op, *targets) = (BodyOp::NewBody, vec![]);
            }
            return;
        }
        match (w.into, w.face) {
            (Some(id), face) => {
                let face = face.map(|(name, hint)| ProjectRef::Face(FaceRef { body, name, hint: Some(hint) }));
                let edges = w.edges.into_iter().map(|(name, hint)| ProjectRef::Edge(EdgeRef { body, name, hint: Some(hint) }));
                self.project_into(id, face.into_iter().chain(edges).collect());
            }
            (None, Some((name, hint))) => {
                let fr = construct_model::engine::face_frame(hint.point, hint.dir);
                self.begin_sketch(PlaneRef::Face(FaceRef { body, name, hint: Some(hint) }), fr);
            }
            _ => {}
        }
    }

    /// Bodies round the part have come as it sees them.
    pub(super) fn seen_round(&mut self, found: Vec<(BodyId, crate::worker::SeenBody)>) {
        let Some(design) = self.design_round() else { return };
        for (of, got) in found {
            let kept: Vec<(FeatureId, String)> = self.doc.features.iter().filter_map(|f| match &f.kind {
                FeatureKind::Around { called, of: o, design: d, .. } if *o == of && *d == design => Some((f.id, called.clone())),
                _ => None,
            }).collect();
            let wants = self.round_wants.take_if(|w| w.of == of);
            let (text, faces) = match got {
                Ok(x) => x,
                Err(e) => {
                    let what = kept.first().map(|k| k.1.clone()).or(wants.map(|w| w.called)).unwrap_or_else(|| of.to_string());
                    self.error(format!("{what}, round this part: {e}. What was taken from it stays as it was."));
                    continue;
                }
            };
            let mut n = 1;
            let mut free = |doc: &Document| loop {
                let name = if n == 1 { "around.og".to_string() } else { format!("around-{n}.og") };
                n += 1;
                if !doc.attachments.contains_key(&name) {
                    break name;
                }
            };
            if let Some(w) = wants {
                let attachment = free(&self.doc);
                let id = FeatureId(self.doc.next_feature);
                // before the sketch it is for
                let index = w.into.or(self.dialog.as_ref().filter(|_| w.dialog).and_then(|d| d.edit)).and_then(|s| self.doc.index_of(s));
                let cmds = [Command::Attach { name: attachment.clone(), bytes: text.into_bytes() }, Command::AddFeature { name: Some(format!("Around: {}", w.called)), kind: FeatureKind::Around { attachment, faces, called: w.called.clone(), of, design: design.clone() }, index }];
                match self.hist.apply_all(&mut self.doc, "Take over what stands round", &cmds) {
                    Ok(_) => {
                        self.want += 1;
                        self.take_round(id, w);
                    }
                    Err(e) => self.error(e.to_string()),
                }
                continue;
            }
            // what was kept before is as it is there now
            let mut cmds = vec![];
            for (id, called) in &kept {
                let attachment = free(&self.doc);
                cmds.push(Command::Attach { name: attachment.clone(), bytes: text.clone().into_bytes() });
                cmds.push(Command::EditFeature { id: *id, kind: FeatureKind::Around { attachment, faces: faces.clone(), called: called.clone(), of, design: design.clone() } });
            }
            if cmds.is_empty() {
                continue;
            }
            match self.hist.apply_all(&mut self.doc, "Take over what stands round", &cmds) {
                Ok(_) => {
                    self.want += 1;
                    self.info(format!("{} has changed round this part: what is drawn after it follows.", kept[0].1));
                }
                Err(e) => self.error(e.to_string()),
            }
        }
    }

    /// Asks for what the part keeps of the design round it, as it is there now.
    fn renew_round(&mut self) {
        let (Some(o), Some(design)) = (self.outer.last(), self.design_round()) else { return };
        let had: Vec<(BodyId, String, Vec<String>)> = self.doc.features.iter().filter_map(|f| match &f.kind {
            FeatureKind::Around { attachment, faces, of, design: d, .. } if *d == design => Some((*of, String::from_utf8_lossy(self.doc.attachments.get(attachment)?).into_owned(), faces.clone())),
            _ => None,
        }).collect();
        let bodies: std::collections::BTreeSet<BodyId> = had.iter().map(|h| h.0).collect();
        if let Some(at) = o.around.at.filter(|_| !bodies.is_empty()) {
            self.worker.send(Job::Seen { doc: Box::new(o.doc.clone()), bodies: bodies.into_iter().collect(), at, had });
        }
    }

    /// Adds what stands round the part to what is drawn.
    pub(super) fn draw_around(&self, tris: &mut Vec<Vtx>, dd: &mut DrawData) {
        let Some(o) = self.outer.last() else { return };
        let fin = Self::finish_parts(CLEAR);
        for b in &o.around.bodies {
            let from = tris.len() as u32;
            for t in b.triangles.chunks_exact(3) {
                let p = [0, 1, 2].map(|i| glam::Vec3::from(b.corners[t[i] as usize]));
                let nrm = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().to_array();
                tris.extend(p.map(|p| Vtx { pos: p.to_array(), nrm, col: GREY, fin }));
            }
            dd.clear[0].push(from..tris.len() as u32);
            if crate::gpu::Style::from_u8(self.ui_cfg.visual_style).edges() {
                let end = |p: [f32; 3]| Vtx { pos: p, nrm: [0.0; 3], col: [0.32, 0.35, 0.41], fin: crate::gpu::NO_FINISH };
                dd.edges.extend(b.edges.iter().flat_map(|l| l.windows(2)).flat_map(|w| [end(w[0]), end(w[1])]));
            }
        }
    }

    /// Back to the design it is in, which takes over what was saved.
    pub(super) fn leave_place(&mut self) {
        let mut outer = std::mem::take(&mut self.outer);
        let Some(o) = outer.pop() else { return };
        self.reset_doc(o.doc, o.path);
        (self.hist, self.cam, self.outer, self.home) = (o.hist, o.camera, outer, false);
        self.saved_revision = self.hist.revision;
        self.fitted = true;
        self.update_derived(Some(o.of));
    }

    /// The bar over the view while a part is worked on in place.
    pub(super) fn place_bar(&mut self, ctx: &egui::Context) {
        let Some(o) = self.outer.last() else { return };
        let of = o.path.as_ref().and_then(|p| p.file_stem()).map_or(o.doc.meta.name.clone(), |n| n.to_string_lossy().into_owned());
        let part = o.component.clone();
        let (mut done, mut leave, mut marks) = (false, false, vec![]);
        let at = egui::pos2(self.viewport_rect.center().x, self.viewport_rect.top() + 10.0);
        egui::Area::new(egui::Id::unique("in-place")).fixed_pos(at).pivot(egui::Align2::CENTER_TOP).order(egui::Order::Middle).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{part}, in place in {of}"));
                    let r = ui.button("Finish").on_hover_text("Saves this design in its own file, goes back, and takes it over there");
                    marks.push(("place-finish".into(), r.rect));
                    done = r.clicked();
                    let r = ui.button("Leave").on_hover_text("Goes back without saving");
                    marks.push(("place-leave".into(), r.rect));
                    leave = r.clicked();
                });
            });
        });
        self.mark_handles(marks);
        if done || leave {
            if self.dialog.is_some() || self.sketch.is_some() {
                return self.error("Finish the current command first.");
            }
            if leave {
                return self.guard(|a| a.leave_place());
            }
            let Some(p) = self.path.clone() else { return };
            if !self.dirty() || self.save_to(p) {
                self.leave_place();
            }
        }
    }
}

/// Whether a face of a mesh is flat: all of its triangles lie one way.
fn flat_face(m: &construct_geom::BodyMesh, face: u32, n: DVec3) -> bool {
    let at = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    m.indices.chunks_exact(3).zip(&m.tri_face).filter(|(_, f)| **f == face).all(|(t, _)| {
        let c = (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0]));
        c.length() < 1e-12 || c.normalize().dot(n.normalize()).abs() > 1.0 - 1e-6
    })
}

#[cfg(test)]
mod tests {
    use construct_model::measure::Size;
    use super::super::logic::{Run, sized};
    use super::*;

    fn volume(r: &Run) -> f64 {
        r.a.scene.as_ref().unwrap().bodies.iter().map(|b| match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
            k => panic!("{k:?}"),
        }).sum()
    }

    /// A design with a block, and a cube inserted 30 mm along x and lying on its side.
    #[test]
    fn a_part_is_worked_on_where_it_is() {
        let dir = std::env::temp_dir().join(format!("construct-in-place-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (whole, part) = (dir.join("whole.construct"), dir.join("cube.construct"));
        let mut inner = Document::new("cube");
        Command::AddFeature { name: None, kind: sized("10"), index: None }.apply(&mut inner).unwrap();
        construct_io::save_fresh(&inner, &part).unwrap();
        let mut r = Run::new();
        r.add("20");
        assert!(r.a.save_to(whole.clone()));
        r.a.insert_design(&part);
        // its place: where the dialog of its origin puts it
        r.shown();
        if let Some(d) = &mut r.a.dialog {
            if let FeatureKind::ComponentOrigin { translate, base, .. } = &mut d.kind {
                translate[0] = "30".into();
                *base = PlaneRef::Origin(OriginPlane::XZ);
            }
            r.a.want += 1;
            r.shown();
            r.frame(vec![]);
            r.key(egui::Key::Enter, Default::default());
        }
        r.shown();
        let name = r.a.doc.components[0].name.clone();
        assert!((volume(&r) - 9000.0).abs() < 1e-6, "{:?}", r.a.log);
        // not while there is something to save
        r.a.edit_in_place(&name, &part);
        assert!(r.a.outer.is_empty());
        assert!(r.a.save_to(whole.clone()));
        let steps = r.a.hist.undo_len();
        let block = r.a.scene.as_ref().unwrap().bodies[0].mesh.positions.clone();
        r.a.edit_in_place(&name, &part);
        r.shown();
        assert_eq!((r.a.outer.len(), r.a.doc.meta.name.as_str()), (1, "cube"), "{:?}", r.a.log);
        assert!((volume(&r) - 1000.0).abs() < 1e-6);
        // the block as seen from the cube: x 30 less, and what was up is y
        let seen = &r.a.outer[0].around.bodies;
        assert_eq!(seen.len(), 1);
        for (p, q) in block.iter().zip(&seen[0].corners) {
            let want = [p[0] - 30.0, p[2], -p[1]];
            assert!((0..3).all(|k| (want[k] - q[k]).abs() < 1e-4), "{p:?} {q:?}");
        }
        // made larger there, finished with a click
        let id = r.a.doc.features[0].id;
        r.a.apply(Command::EditFeature { id, kind: sized("12") }).unwrap();
        r.shown();
        r.frame(vec![]);
        r.frame(vec![]);
        r.click("place-finish");
        r.shown();
        assert!(r.a.outer.is_empty() && r.a.path.as_ref() == Some(&whole), "{:?}", r.a.log);
        assert!((volume(&r) - 8000.0 - 1728.0).abs() < 1e-6, "{:?}", r.a.log);
        assert_eq!(construct_io::load(&part).unwrap().features[0].kind, sized("12"));
        // the update is one step more, and what was done before can still be undone
        assert_eq!(r.a.hist.undo_len(), steps + 1);
        assert!(r.a.dirty());
        // looked at only: nothing changes
        assert!(r.a.save_to(whole.clone()));
        r.a.edit_in_place(&name, &part);
        r.shown();
        r.frame(vec![]);
        r.frame(vec![]);
        r.click("place-leave");
        r.shown();
        assert!(r.a.outer.is_empty() && !r.a.dirty());
        assert!((volume(&r) - 9728.0).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A plate with a bore, and a small part inserted 60 mm beside it. In place a sketch is begun on the plate's top by a click, the
    /// bore's rim projected by another, and a pin drawn from that. With the bore made wider the pin follows, the next time the part
    /// is worked on in place; opened alone it needs the plate no more.
    #[test]
    fn a_part_is_drawn_after_what_is_clicked_round_it() {
        let dir = std::env::temp_dir().join(format!("construct-round-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (whole, part) = (dir.join("whole.construct"), dir.join("pin.construct"));
        let mut inner = Document::new("pin");
        Command::AddFeature { name: None, kind: sized("4"), index: None }.apply(&mut inner).unwrap();
        construct_io::save_fresh(&inner, &part).unwrap();
        let mut r = Run::new();
        let at = |p: [&str; 3]| p.map(String::from);
        let prim = |kind, origin, op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin, op, targets };
        let bore = |radius: &str, b: BodyId| prim(construct_model::PrimitiveKind::Cylinder { radius: radius.into(), height: "10".into() }, at(["20", "20", "0"]), BodyOp::Cut, vec![b]);
        let plate = r.a.apply(Command::AddFeature { name: None, kind: prim(construct_model::PrimitiveKind::Box { x: "40".into(), y: "40".into(), z: "10".into() }, at(["0", "0", "0"]), BodyOp::NewBody, vec![]), index: None }).unwrap().feature.unwrap();
        let hole = r.a.apply(Command::AddFeature { name: None, kind: bore("4", BodyId(plate, 0)), index: None }).unwrap().feature.unwrap();
        assert!(r.a.save_to(whole.clone()));
        r.a.insert_design(&part);
        r.shown();
        if let Some(d) = &mut r.a.dialog {
            if let FeatureKind::ComponentOrigin { translate, .. } = &mut d.kind {
                translate[0] = "60".into();
            }
            r.a.want += 1;
            r.shown();
            r.frame(vec![]);
            r.key(egui::Key::Enter, Default::default());
        }
        r.shown();
        let name = r.a.doc.components[0].name.clone();
        assert!(r.a.save_to(whole.clone()));
        let look = |r: &mut Run| {
            (r.a.cam.target, r.a.cam.distance) = (DVec3::new(-40.0, 20.0, 10.0), 120.0);
            (0..4).for_each(|_| r.frame(vec![]));
        };
        let come = |r: &mut Run| {
            let since = std::time::Instant::now();
            while r.a.round_wants.is_some() && since.elapsed().as_secs() < 60 {
                r.frame(vec![]);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            r.shown();
        };
        r.a.edit_in_place(&name, &part);
        r.shown();
        look(&mut r);
        // a sketch on the plate's top, 60 to the left here
        r.a.sel.clear();
        r.a.run_tool("sketch");
        r.frame(vec![]);
        assert!(r.a.pick_sketch_plane, "{:?}", r.a.log);
        r.click_on(DVec3::new(-55.0, 5.0, 10.0));
        come(&mut r);
        let id = r.a.sketch.as_ref().unwrap_or_else(|| panic!("{:?}", r.a.log)).fid;
        let on = r.a.scene.as_ref().unwrap().sketches[&id].frame;
        assert!((on.origin.z - 10.0).abs() < 1e-9 && on.z().z > 0.999, "{on:?}");
        // the rim, clicked at one place, comes whole; and a second click adds nothing
        look(&mut r);
        r.a.project_mode = true;
        r.frame(vec![]);
        for _ in 0..2 {
            r.click_on(DVec3::new(-40.0 + 4.0 * 0.6, 20.0 - 4.0 * 0.8, 10.0));
            come(&mut r);
        }
        let round = |r: &Run| r.a.scene.as_ref().unwrap().sketches[&id].regions.iter().map(|x| x.outer.signed_area().abs()).sum::<f64>();
        assert!((round(&r) - 16.0 * std::f64::consts::PI).abs() < 0.1, "{} {:?} {:?}", round(&r), r.a.log, r.a.doc.feature(id));
        let kept = |r: &Run| r.a.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Around { .. })).count();
        assert_eq!(kept(&r), 1);
        r.a.finish_sketch(true);
        r.shown();
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Extrude { sketch: id, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }, index: None }).unwrap();
        r.shown();
        assert!((volume(&r) - 64.0 - 80.0 * std::f64::consts::PI).abs() < 1e-6, "{}", volume(&r));
        (0..2).for_each(|_| r.frame(vec![]));
        r.click("place-finish");
        r.shown();
        assert!(r.a.outer.is_empty(), "{:?}", r.a.log);
        assert!((volume(&r) - 16000.0 + 160.0 * std::f64::consts::PI - 64.0 - 80.0 * std::f64::consts::PI).abs() < 1e-6, "{}", volume(&r));
        // nothing has changed round it: nothing to take over
        assert!(r.a.save_to(whole.clone()));
        r.a.edit_in_place(&name, &part);
        r.shown();
        let settle = |r: &mut Run| for _ in 0..60 { r.frame(vec![]); std::thread::sleep(std::time::Duration::from_millis(10)); };
        settle(&mut r);
        assert!(!r.a.dirty(), "{:?}", r.a.log);
        r.click("place-leave");
        r.shown();
        // the bore is made wider: the pin is, too
        r.a.apply(Command::EditFeature { id: hole, kind: bore("6", BodyId(plate, 0)) }).unwrap();
        r.shown();
        assert!(r.a.save_to(whole.clone()));
        r.a.edit_in_place(&name, &part);
        r.shown();
        settle(&mut r);
        r.shown();
        assert!((volume(&r) - 64.0 - 180.0 * std::f64::consts::PI).abs() < 1e-6, "{} {:?}", volume(&r), r.a.log);
        assert!(r.a.log.iter().any(|l| l.0.contains("has changed round this part")) && r.a.dirty() && kept(&r) == 1);
        r.click("place-finish");
        r.shown();
        // opened alone it is all there
        let alone = construct_io::load(&part).unwrap();
        r.a.outer.clear();
        r.a.reset_doc(alone, Some(part.clone()));
        r.shown();
        assert!((volume(&r) - 64.0 - 180.0 * std::f64::consts::PI).abs() < 1e-6 && r.a.scene.as_ref().unwrap().errors() == 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Dialogs take what stands round the part: a post goes up to the underside of a neighbour, a plane lies on its side, an
    /// axis runs through its bore, and a box put on it is a body of its own.
    #[test]
    fn dialogs_take_what_stands_round() {
        let dir = std::env::temp_dir().join(format!("construct-round-dialogs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (whole, part) = (dir.join("whole.construct"), dir.join("post.construct"));
        let mut inner = Document::new("post");
        let mut s = Sketch2d::default();
        s.add_rectangle([-2.0, -2.0], [2.0, 2.0]);
        let sk = Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }.apply(&mut inner).unwrap().feature.unwrap();
        let post = Command::AddFeature { name: None, kind: FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }, index: None }.apply(&mut inner).unwrap().feature.unwrap();
        construct_io::save_fresh(&inner, &part).unwrap();
        let mut r = Run::new();
        let at = |p: [&str; 3]| p.map(String::from);
        let prim = |kind, origin, op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin, op, targets };
        // a plate 10 thick, 30 over the ground, with a bore of 8 beside the post
        let plate = r.a.apply(Command::AddFeature { name: None, kind: prim(construct_model::PrimitiveKind::Box { x: "40".into(), y: "40".into(), z: "10".into() }, at(["-20", "-20", "30"]), BodyOp::NewBody, vec![]), index: None }).unwrap().feature.unwrap();
        r.a.apply(Command::AddFeature { name: None, kind: prim(construct_model::PrimitiveKind::Cylinder { radius: "4".into(), height: "20".into() }, at(["12", "0", "25"]), BodyOp::Cut, vec![BodyId(plate, 0)]), index: None }).unwrap();
        assert!(r.a.save_to(whole.clone()));
        r.a.insert_design(&part);
        r.shown();
        r.frame(vec![]);
        if r.a.dialog.is_some() {
            r.key(egui::Key::Enter, Default::default());
        }
        r.shown();
        let name = r.a.doc.components[0].name.clone();
        assert!(r.a.save_to(whole.clone()));
        r.a.edit_in_place(&name, &part);
        r.shown();
        let come = |r: &mut Run| {
            let since = std::time::Instant::now();
            while r.a.round_wants.is_some() && since.elapsed().as_secs() < 60 {
                r.frame(vec![]);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            r.shown();
            (0..2).for_each(|_| r.frame(vec![]));
        };
        let look = |r: &mut Run, pitch: f64| {
            r.a.cam = crate::camera::Camera { target: DVec3::new(0.0, 0.0, 30.0), distance: 150.0, pitch, ..r.a.cam.clone() };
            (0..4).for_each(|_| r.frame(vec![]));
        };
        // the post, edited: up to a face, and that is the plate's underside, seen from below
        r.a.edit_feature(post);
        if let Some(d) = &mut r.a.dialog
            && let FeatureKind::Extrude { extent, .. } = &mut d.kind
        {
            *extent = Extent::ToFace { face: FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None }, reverse: false };
            d.field = Field::Face;
        }
        look(&mut r, -0.6);
        r.click_on(DVec3::new(-10.0, 10.0, 30.0));
        come(&mut r);
        assert!(matches!(&r.a.dialog, Some(Dialog { kind: FeatureKind::Extrude { extent: Extent::ToFace { face, .. }, .. }, .. }) if !face.name.is_empty()), "{:?} {:?}", r.a.dialog.as_ref().map(|d| &d.kind), r.a.log);
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        assert!((volume(&r) - 16.0 * 30.0).abs() < 1e-6, "{} {:?}", volume(&r), r.a.log);
        // what it is measured from stands before it in the timeline
        let kept = r.a.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Around { .. })).unwrap().id;
        assert!(r.a.doc.index_of(kept) < r.a.doc.index_of(post));
        // an axis through the bore's rim, from above: the body that is kept already serves again
        look(&mut r, 0.9);
        r.a.sel.clear();
        r.a.open_dialog(FeatureKind::ConstructionPoint { def: construct_model::PointDef::On(points::no_spot()) }, Field::Spot(0));
        (0..2).for_each(|_| r.frame(vec![]));
        r.click_on(DVec3::new(12.0 - 4.0 * 0.6, -4.0 * 0.8, 40.0));
        come(&mut r);
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        let p = *r.a.scene.as_ref().unwrap().points.values().next_back().unwrap_or_else(|| panic!("{:?}", r.a.log));
        assert!((p.z - 40.0).abs() < 1e-6 && p.truncate().distance(DVec2::new(12.0, 0.0)) < 4.0 + 1e-6, "{p}");
        // each corner of the plate that is in sight, once by every edge that is picked for it
        for (x, y) in [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)] {
            for z in [40.0, 30.0] {
                look(&mut r, if z > 35.0 { 0.9 } else { -0.6 });
                r.a.sel.clear();
                r.a.open_dialog(FeatureKind::ConstructionPoint { def: construct_model::PointDef::On(points::no_spot()) }, Field::Spot(0));
                (0..2).for_each(|_| r.frame(vec![]));
                r.click_on(DVec3::new(x, y, z));
                come(&mut r);
                assert!(matches!(&r.a.dialog, Some(Dialog { kind: FeatureKind::ConstructionPoint { def: construct_model::PointDef::On(AlignOn::Corner { .. }) }, .. })), "{x} {y} {z}: {:?}", r.a.dialog.as_ref().map(|d| &d.kind));
                r.key(egui::Key::Enter, Default::default());
                r.shown();
                let p = *r.a.scene.as_ref().unwrap().points.values().next_back().unwrap();
                assert!(p.distance(DVec3::new(x, y, z)) < 1e-9, "{x} {y} {z}: {p}");
                r.a.undo();
                r.shown();
            }
        }
        // the post moved with its corner to one of the plate's
        look(&mut r, 0.9);
        r.a.sel = vec![Sel::Body(BodyId(post, 0))];
        r.a.run_tool("align");
        (0..2).for_each(|_| r.frame(vec![]));
        let Some(Dialog { kind: FeatureKind::Align { body, from, .. }, field, .. }) = &mut r.a.dialog else { panic!("{:?}", r.a.log) };
        let b = r.a.scene.as_ref().unwrap().bodies.iter().find(|b| b.id == BodyId(post, 0)).unwrap().clone();
        let near = |q: &[f32; 3]| DVec3::from(q.map(f64::from)).distance(DVec3::new(2.0, 2.0, 0.0)) < 1e-6;
        let e = b.mesh.edges.iter().position(|e| near(&e.1[0]) || near(&e.1[e.1.len() - 1])).unwrap();
        *body = b.id;
        *from = AlignOn::Corner { corner: EdgeRef { body: b.id, name: b.edge_names[e].clone(), hint: None }, end: !near(&b.mesh.edges[e].1[0]) };
        *field = Field::ToFace;
        (0..2).for_each(|_| r.frame(vec![]));
        r.click_on(DVec3::new(20.0, 20.0, 40.0));
        come(&mut r);
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        let b = r.a.scene.as_ref().unwrap().bodies.iter().find(|b| b.id == BodyId(post, 0)).unwrap().clone();
        let (lo, hi) = b.mesh.positions.iter().fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(l, h), p| (l.min((*p).into()), h.max((*p).into())));
        assert!(lo.distance(glam::vec3(16.0, 16.0, 40.0)) < 1e-4 && hi.distance(glam::vec3(20.0, 20.0, 70.0)) < 1e-4, "{lo} {hi} {:?}", r.a.log);
        r.a.undo();
        r.shown();
        // the post joined to the bore, by its lower face: it stands in the middle of the rim, and turns there
        look(&mut r, 0.9);
        r.a.sel = vec![Sel::Body(BodyId(post, 0))];
        r.a.run_tool("joint");
        (0..2).for_each(|_| r.frame(vec![]));
        let b = r.a.scene.as_ref().unwrap().bodies.iter().find(|b| b.id == BodyId(post, 0)).unwrap().clone();
        let low = b.mesh.tri_face.iter().zip(b.mesh.indices.chunks_exact(3)).find(|(_, t)| t.iter().all(|i| b.mesh.positions[*i as usize][2].abs() < 1e-6)).unwrap().0;
        let Some(Dialog { kind: FeatureKind::Joint { moving, on_moving, kind, angle, .. }, field, .. }) = &mut r.a.dialog else { panic!("{:?}", r.a.log) };
        (*moving, *kind, *angle) = (b.id, construct_model::JointKind::Revolute, "0".into());
        *on_moving = JointOrigin::On(AlignOn::Face(FaceRef { body: b.id, name: b.face_names[*low as usize].clone(), hint: None }));
        *field = Field::JointB;
        (0..2).for_each(|_| r.frame(vec![]));
        r.click_on(DVec3::new(12.0 - 4.0 * 0.6, -4.0 * 0.8, 40.0));
        come(&mut r);
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        let reach = |r: &Run| {
            let b = r.a.scene.as_ref().unwrap().bodies.iter().find(|b| b.id == BodyId(post, 0)).unwrap().clone();
            b.mesh.positions.iter().fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(l, h), p| (l.min((*p).into()), h.max((*p).into())))
        };
        let (lo, hi) = reach(&r);
        assert!(lo.distance(glam::vec3(10.0, -2.0, 40.0)) < 1e-4 && hi.distance(glam::vec3(14.0, 2.0, 70.0)) < 1e-4, "{lo} {hi} {:?}", r.a.log);
        let joint = r.a.doc.features.last().unwrap().clone();
        let FeatureKind::Joint { mut angle, target, .. } = joint.kind.clone() else { panic!("{joint:?}") };
        assert_eq!(target.body(), Some(BodyId(kept, 0)));
        angle.clear();
        angle.push_str("45");
        let mut kind = joint.kind.clone();
        if let FeatureKind::Joint { angle: a, .. } = &mut kind {
            *a = angle;
        }
        r.a.apply(Command::EditFeature { id: joint.id, kind });
        r.shown();
        let (lo, hi) = reach(&r);
        let far = 8.0f32.sqrt();
        assert!(lo.distance(glam::vec3(12.0 - far, -far, 40.0)) < 1e-4 && hi.distance(glam::vec3(12.0 + far, far, 70.0)) < 1e-4, "{lo} {hi} {:?}", r.a.log);
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0);
        // and it is turned by hand, by its top
        let cam = r.a.cam.clone();
        r.a.cam = crate::camera::Camera { target: DVec3::new(12.0, 0.0, 70.0), distance: 30.0, pitch: 1.2, ..cam.clone() };
        r.a.run_tool("drive");
        (0..4).for_each(|_| r.frame(vec![]));
        let top = |deg: f64| DVec3::new(12.0 + 1.8 * deg.to_radians().cos(), 1.8 * deg.to_radians().sin(), 70.0);
        let turned = |r: &Run| r.a.scene.as_ref().unwrap().mechanism.0.iter().find(|l| l.joint == joint.id).unwrap().at.angle.to_degrees();
        let on = |r: &Run, p: DVec3| {
            let q = r.a.cam.project(p, r.a.viewport_size).unwrap();
            r.a.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32)
        };
        let was = turned(&r);
        r.drag(on(&r, top(0.0)), on(&r, top(30.0)), Default::default());
        r.shown();
        assert!(((turned(&r) - was).abs() - 30.0).abs() < 1.0, "{was} {} {:?}", turned(&r), r.a.log.last());
        let (lo, hi) = reach(&r);
        assert!(((lo + hi) / 2.0).distance(glam::vec3(12.0, 0.0, 55.0)) < 1e-4, "{lo} {hi}");
        r.key(egui::Key::Escape, Default::default());
        r.a.cam = cam;
        r.a.undo();
        r.a.undo();
        r.a.undo();
        r.shown();
        // Close Loop and Constrain take it as the second thing
        let nothing = || GeoRef::Face(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None });
        let point = || JointOrigin::Point(at(["0", "0", "0"]));
        for (kind, field) in [
            (FeatureKind::Constrain { moving: BodyId(post, 0), constraints: vec![construct_model::AsmConstraint { kind: construct_model::AsmKind::Mate, a: nothing(), b: nothing(), value: String::new() }] }, Field::ConB(0)),
            (FeatureKind::CloseLoop { a: point(), b: point(), kind: construct_model::JointKind::Cylindrical }, Field::JointB),
        ] {
            look(&mut r, 0.9);
            r.a.sel.clear();
            r.a.open_dialog(kind, field);
            (0..2).for_each(|_| r.frame(vec![]));
            r.click_on(DVec3::new(-10.0, 5.0, 40.0));
            come(&mut r);
            let on = match r.a.dialog.as_ref().map(|d| &d.kind) {
                Some(FeatureKind::Constrain { constraints, .. }) => if let GeoRef::Face(f) = &constraints[0].b { Some(f.body) } else { None },
                Some(FeatureKind::CloseLoop { b, .. }) => b.body(),
                _ => None,
            };
            assert_eq!(on, Some(BodyId(kept, 0)), "{:?}", r.a.dialog.as_ref().map(|d| &d.kind));
            r.key(egui::Key::Escape, Default::default());
            assert!(r.a.dialog.is_none());
            r.shown();
        }
        // a box put on its top
        r.a.sel.clear();
        r.a.open_dialog(prim(construct_model::PrimitiveKind::Box { x: "3".into(), y: "3".into(), z: "3".into() }, at(["0", "0", "0"]), BodyOp::NewBody, vec![]), Field::PlaneFace);
        (0..2).for_each(|_| r.frame(vec![]));
        r.click_on(DVec3::new(-10.0, 5.0, 40.0));
        come(&mut r);
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        let s = r.a.scene.as_ref().unwrap();
        assert!(s.errors() == 0 && s.bodies.len() == 2 && (volume(&r) - 507.0).abs() < 1e-6, "{} {:?} {:?}", volume(&r), s.bodies.len(), r.a.log);
        let low = s.bodies[1].mesh.positions.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
        assert!((low - 40.0).abs() < 1e-4, "{low}");
        assert_eq!(r.a.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Around { .. })).count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Measured from the part, moved and turned in the design it is in, to what stands round it: faces, corners and a bore, exactly,
    /// with nothing of it put in the part's design.
    #[test]
    fn it_is_measured_to_what_stands_round() {
        let dir = std::env::temp_dir().join(format!("construct-round-measured-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (whole, part) = (dir.join("whole.construct"), dir.join("pin.construct"));
        let mut inner = Document::new("pin");
        let prim = |kind, origin: [&str; 3], op, targets| Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op, targets }, index: None };
        let cube = |x: &str, y: &str, z: &str| construct_model::PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
        prim(cube("4", "4", "4"), ["0", "0", "0"], BodyOp::NewBody, vec![]).apply(&mut inner).unwrap();
        construct_io::save_fresh(&inner, &part).unwrap();
        let mut r = Run::new();
        let plate = r.a.apply(prim(cube("40", "40", "10"), ["0", "0", "0"], BodyOp::NewBody, vec![])).unwrap().feature.unwrap();
        r.a.apply(prim(construct_model::PrimitiveKind::Cylinder { radius: "4".into(), height: "10".into() }, ["20", "20", "0"], BodyOp::Cut, vec![BodyId(plate, 0)])).unwrap();
        assert!(r.a.save_to(whole.clone()));
        r.a.insert_design(&part);
        r.shown();
        if let Some(d) = &mut r.a.dialog {
            if let FeatureKind::ComponentOrigin { translate, angle, .. } = &mut d.kind {
                translate[0] = "60".into();
                *angle = "90".into();
            }
            r.a.want += 1;
            r.shown();
            r.frame(vec![]);
            r.key(egui::Key::Enter, Default::default());
        }
        r.shown();
        let name = r.a.doc.components[0].name.clone();
        assert!(r.a.save_to(whole.clone()));
        r.a.edit_in_place(&name, &part);
        r.shown();
        let before = r.a.doc.clone();
        // where a place of the design round it is from here: (x, y) there is (y, 60 - x) here
        let here = |x: f64, y: f64, z: f64| DVec3::new(y, 60.0 - x, z);
        r.a.cam = crate::camera::Camera { target: DVec3::new(15.0, 30.0, 5.0), distance: 150.0, pitch: 0.9, ..r.a.cam.clone() };
        r.a.run_tool("measure");
        (0..4).for_each(|_| r.frame(vec![]));
        let measured = |r: &mut Run, at: &[DVec3]| {
            r.a.measuring.picks.clear();
            r.frame(vec![]);
            for p in at {
                r.click_on(*p);
                (0..2).for_each(|_| r.frame(vec![]));
            }
            let since = std::time::Instant::now();
            loop {
                r.frame(vec![]);
                if let Some(m) = r.a.measuring.answer() {
                    break m.unwrap_or_else(|e| panic!("{e} {:?}", r.a.measuring.picks));
                }
                assert!(since.elapsed().as_secs() < 60, "{:?}", r.a.measuring.picks);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        // the plate's top alone, then to the cube's top: 16 beside it and 6 higher
        let m = measured(&mut r, &[here(8.0, 8.0, 10.0)]);
        assert!(matches!(&m.sizes[..], [Size::Face(f)] if (f.area - 1600.0 + 16.0 * std::f64::consts::PI).abs() < 1e-6), "{m:?}");
        let m = measured(&mut r, &[here(8.0, 8.0, 10.0), DVec3::new(2.0, 2.0, 4.0)]);
        let (d, p, q) = m.gap.unwrap();
        assert!((d - (16.0f64 * 16.0 + 36.0).sqrt()).abs() < 1e-9 && m.angle.unwrap().abs() < 1e-9, "{d} {p} {q}");
        assert!((p.z - 10.0).abs() < 1e-9 && (p.y - 20.0).abs() < 1e-9 && (q.y - 4.0).abs() < 1e-9, "{p} {q}");
        // corner to corner, the cube's first
        let m = measured(&mut r, &[DVec3::new(4.0, 4.0, 4.0), here(40.0, 40.0, 10.0)]);
        assert!(matches!(&m.sizes[..], [Size::Corner(a), Size::Corner(b)] if a.distance(DVec3::splat(4.0)) < 1e-9 && b.distance(here(40.0, 40.0, 10.0)) < 1e-9), "{:?}", m.sizes);
        assert!((m.gap.unwrap().0 - (36.0f64 * 36.0 + 16.0 * 16.0 + 36.0).sqrt()).abs() < 1e-9);
        // the rim of the bore, whole
        let m = measured(&mut r, &[here(20.0 + 4.0 * 0.8, 20.0 - 4.0 * 0.6, 10.0)]);
        assert!(matches!(&m.sizes[..], [Size::Edge(e)] if (e.length - 8.0 * std::f64::consts::PI).abs() < 1e-6 && e.circle.is_some_and(|c| c.0.distance(here(20.0, 20.0, 10.0)) < 1e-9)), "{:?}", m.sizes);
        // fetched once, and nothing of it is in the part's design
        assert_eq!(r.a.outer.last().unwrap().seen.len(), 1);
        assert_eq!(serde_json::to_string(&r.a.doc).unwrap(), serde_json::to_string(&before).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
