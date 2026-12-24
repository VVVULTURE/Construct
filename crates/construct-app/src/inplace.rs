//! Edit In Place: the design of an inserted component is worked on in this window, with the rest
//! of the design it is in standing round it. When it is finished it is saved in its own file, and
//! the design it is in takes it over.

use super::*;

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
}

/// What stands round the part, where it is seen from the part.
#[derive(Default)]
pub struct Around {
    pub bodies: Vec<Beside>,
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
        outer.push(Outer { doc, hist, path: self.path.clone(), of, component: component.into(), camera: self.cam.clone(), around });
        self.reset_doc(inner, Some(file.to_path_buf()));
        self.outer = outer;
        self.home = false;
        self.info(format!("{component} is worked on in place. What stands round it cannot be picked."));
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
        Ok(Around { bodies: bodies.collect() })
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

#[cfg(test)]
mod tests {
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
}
