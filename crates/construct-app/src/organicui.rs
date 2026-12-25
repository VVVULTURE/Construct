//! Mesh to Form: a rounded mesh, such as a scan or something sculpted, made into a smooth solid
//! whose cage can be edited.

use super::*;
use construct_generative::{ACROSS, Organic};
use construct_io::organic::{organic_steps, organic_words};
use std::sync::atomic::{AtomicBool, Ordering};

type Made = Result<Organic, String>;

pub(super) struct OrganicUi {
    pub open: bool,
    body: Option<BodyId>,
    across: usize,
    /// Of which mesh and how many faces; where the answer comes; what stops it.
    working: Option<(Key, std::sync::mpsc::Receiver<Made>, Arc<AtomicBool>)>,
    made: Option<(Key, Made)>,
}

type Key = (BodyId, Arc<construct_geom::BodyMesh>, usize);

impl Default for OrganicUi {
    fn default() -> Self {
        OrganicUi { open: false, body: None, across: 24, working: None, made: None }
    }
}

fn same(a: &Key, b: &Key) -> bool {
    a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1) && a.2 == b.2
}

impl App {
    /// Opens the window with the mesh that is selected, or the only one.
    pub(super) fn organic_open(&mut self) {
        let meshes: Vec<BodyId> = self.scene.iter().flat_map(|s| s.bodies.iter()).filter(|b| b.visible && matches!(b.kind, SceneBodyKind::Mesh)).map(|b| b.id).collect();
        let picked = self.sel_bodies().into_iter().find(|b| meshes.contains(b));
        self.organic.body = picked.or(self.organic.body.filter(|b| meshes.contains(b))).or(meshes.first().copied());
        self.organic.open = true;
    }

    pub(super) fn organic_window(&mut self, ctx: &egui::Context) {
        let o = &mut self.organic;
        if let Some((_, rx, _)) = &o.working {
            match rx.try_recv() {
                Ok(r) => o.made = o.working.take().map(|w| (w.0, r)),
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
                Err(_) => o.made = o.working.take().map(|w| (w.0, Err("it failed".into()))),
            }
        }
        if !o.open {
            return;
        }
        let meshes: Vec<(BodyId, String, Arc<construct_geom::BodyMesh>)> = self.scene.iter().flat_map(|s| s.bodies.iter()).filter(|b| matches!(b.kind, SceneBodyKind::Mesh)).map(|b| (b.id, b.name.clone(), b.mesh.clone())).collect();
        let body = o.body.and_then(|b| meshes.iter().find(|m| m.0 == b));
        let now: Option<Key> = body.map(|b| (b.0, b.2.clone(), o.across));
        let (mut open, mut add) = (true, None);
        let mut marks: Vec<(String, egui::Rect)> = vec![];
        let at = self.viewport_rect.right_top() + egui::vec2(-390.0, 130.0);
        egui::Window::new("Mesh to Form").open(&mut open).collapsible(false).resizable(false).default_pos(at).default_width(360.0).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.label(RichText::new("For rounded meshes, such as scans or sculptures: a smooth solid whose cage can be edited. For parts with flat faces and sharp edges use Mesh to B-Rep.").weak());
            egui::ComboBox::from_id_salt("organic-body").width(220.0).selected_text(body.map_or("choose a mesh", |b| b.1.as_str())).show_ui(ui, |ui| {
                for (id, n, _) in &meshes {
                    ui.selectable_value(&mut o.body, Some(*id), n);
                }
            });
            let r = ui.add(egui::Slider::new(&mut o.across, ACROSS).text("faces along the longest side")).on_hover_text("more follow the mesh closer; fewer are smoother and easier to edit");
            marks.push(("organic-across".into(), r.rect));
            if o.working.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    if ui.button("Stop").clicked()
                        && let Some(w) = &o.working
                    {
                        w.2.store(true, Ordering::Relaxed);
                    }
                });
            } else {
                let r = ui.add_enabled(now.is_some(), egui::Button::new("Work it out"));
                marks.push(("organic-run".into(), r.rect));
                if r.clicked()
                    && let Some(key) = &now
                {
                    let mesh = construct_mesh::TriMesh { positions: key.1.positions.clone(), indices: key.1.indices.clone() };
                    let (tx, rx) = std::sync::mpsc::channel();
                    let halt = Arc::new(AtomicBool::new(false));
                    let (across, stop) = (key.2, halt.clone());
                    std::thread::spawn(move || drop(tx.send(construct_generative::organic(&mesh, across, &stop))));
                    (o.made, o.working) = (None, Some((key.clone(), rx, halt)));
                }
            }
            if let (Some((key, made)), Some(now)) = (&o.made, &now)
                && same(key, now)
            {
                ui.separator();
                match made {
                    Err(e) => {
                        ui.colored_label(Color32::from_rgb(240, 110, 90), e);
                    }
                    Ok(f) => {
                        for l in organic_words(f) {
                            ui.label(l);
                        }
                        let r = ui.button("Add to the design").on_hover_text("the mesh is hidden, not deleted; double-click the new step to edit its cage");
                        marks.push(("organic-add".into(), r.rect));
                        if r.clicked() {
                            add = body.map(|b| organic_steps(b.0, &b.1, f));
                        }
                    }
                }
            }
        });
        o.open = open;
        self.handle_rects.extend(marks);
        if let Some(steps) = add {
            match self.hist.apply_all(&mut self.doc, "Mesh to Form", &steps) {
                Ok(_) => {
                    self.want += 1;
                    self.organic.open = false;
                    self.organic.made = None;
                }
                Err(e) => self.error(e.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    #[test]
    fn a_mesh_becomes_a_solid_by_clicks() {
        // a ball of 10 as an STL file
        let n = 41usize;
        let v: Vec<f32> = (0..n * n * n).map(|e| 10.0 - (DVec3::new((e % n) as f64, (e / n % n) as f64, (e / n / n) as f64) * 0.6 - 12.0).length() as f32).collect();
        let ball = construct_mesh::lattice::from_field(&v, DVec3::splat(-12.0), 0.6, [n; 3]).0;
        let mut r = Run::new();
        r.size = egui::vec2(1600.0, 1000.0);
        r.a.apply(Command::Attach { name: "ball.stl".into(), bytes: construct_mesh::write_stl_binary(&ball, "t") });
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ImportMesh { attachment: "ball.stl".into() }, index: None });
        assert_eq!(r.shown(), 1);
        let mesh = r.a.scene.as_ref().unwrap().bodies[0].id;
        r.a.run_tool("organic");
        r.a.organic.across = 12;
        (0..3).for_each(|_| r.frame(vec![]));
        r.click("organic-run");
        r.frame(vec![]);
        let since = Instant::now();
        while r.a.organic.made.is_none() {
            r.frame(vec![]);
            assert!(since.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        r.frame(vec![]);
        r.click("organic-add");
        r.frame(vec![]);
        r.shown();
        let s = r.a.scene.clone().unwrap();
        assert!(!s.body(mesh).unwrap().visible);
        let b = s.bodies.iter().find(|b| b.id != mesh).unwrap();
        let SceneBodyKind::Solid { h, .. } = b.kind else { panic!("a solid") };
        assert!(b.problems.is_empty() && h > 0, "{:?}", b.problems);
        let m = construct_mesh::TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() };
        let volume = construct_mesh::analyse(&m, 45.0).volume;
        assert!((volume / 4188.8 - 1.0).abs() < 0.01, "{volume}");
        // one step to undo
        r.a.undo();
        r.shown();
        assert!(r.a.scene.as_ref().unwrap().bodies.len() == 1 && r.a.scene.as_ref().unwrap().bodies[0].visible);
    }
}
