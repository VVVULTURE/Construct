//! Find Features: holes, chamfers and rounded edges of a body that has lost its history, listed
//! to choose from, and made features again.

use super::*;
use construct_io::recognise::{self, Found};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};

#[derive(Default)]
pub struct Finder {
    pub open: bool,
    /// The body to look through from the next frame on.
    begin: Option<BodyId>,
    run: Option<Run>,
    /// What was found in which body of which state of the design, and whether it is ticked.
    list: Option<(u64, BodyId, Vec<(Found, bool)>)>,
    /// What looked like a feature and could not be made one, with why.
    not: Vec<(String, String)>,
}

struct Run {
    rx: Receiver<Result<Got, String>>,
    stop: Arc<AtomicBool>,
    /// The state of the design it is for, and the body.
    of: (u64, BodyId),
}

enum Got {
    Found(Vec<Found>, Vec<(String, String)>),
    /// The steps that make them, and what does not go without what was left out.
    Steps(Vec<Command>, Vec<String>),
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// Works something out with an engine of its own, away from the window.
fn start(of: (u64, BodyId), doc: Document, ctx: egui::Context, work: impl FnOnce(&mut Engine, &Document, &AtomicBool) -> Result<Got, String> + Send + 'static) -> Run {
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let halt = stop.clone();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
            construct_io::wire_engine(&mut e);
            work(&mut e, &doc, &halt)
        }));
        let _ = tx.send(r.unwrap_or_else(|_| Err("the geometry kernel failed".into())));
        ctx.request_repaint();
    });
    Run { rx, stop, of }
}

use construct_model::engine::Engine;

impl App {
    /// The tool: looks through the selected solid, or the only one there is.
    pub(super) fn find_features(&mut self) {
        if self.sketch.is_some() || self.dialog.is_some() {
            return self.error("Finish the current command first.");
        }
        self.finder.open = true;
        self.finder.list = None;
        self.finder.not.clear();
        self.finder.begin = self.finder_body();
    }

    fn finder_body(&self) -> Option<BodyId> {
        let s = self.scene.as_ref()?;
        let solid = |id: &BodyId| s.body(*id).is_some_and(|b| matches!(b.kind, SceneBodyKind::Solid { .. }));
        let mut picked: Vec<BodyId> = self.sel_bodies().into_iter().filter(solid).collect();
        if picked.is_empty() {
            picked = s.bodies.iter().map(|b| b.id).filter(solid).collect();
        }
        if let [one] = picked[..] { Some(one) } else { None }
    }

    /// Takes in what has been worked out.
    fn finder_pump(&mut self) {
        let Some(got) = self.finder.run.as_ref().and_then(|r| r.rx.try_recv().ok().map(|g| (r.of, g))) else { return };
        self.finder.run = None;
        let ((rev, id), got) = got;
        // the design is another by now
        if rev != self.want {
            return;
        }
        match got {
            Ok(Got::Found(f, not)) => {
                self.finder.list = Some((rev, id, f.into_iter().map(|f| (f, true)).collect()));
                self.finder.not = not;
            }
            Ok(Got::Steps(cmds, left)) => {
                let made = cmds.len().saturating_sub(1);
                match self.hist.apply_all(&mut self.doc, "Find Features", &cmds) {
                    Ok(done) => {
                        done.iter().filter_map(|a| a.feature).for_each(|f| self.made_here(f));
                        self.sel.clear();
                        self.want += 1;
                        self.finder = Finder::default();
                        self.info(format!("{made} features are in the timeline now, to be edited like any other. The body is as it was."));
                    }
                    Err(e) => self.error(format!("Find Features: {e}")),
                }
                if !left.is_empty() {
                    self.error(format!("These do not go without what was left out: {}.", left.join("; ")));
                }
            }
            Err(e) if e == "stopped" => {}
            Err(e) => self.error(format!("Find Features: {e}.")),
        }
    }

    pub(super) fn finder_window(&mut self, ctx: &egui::Context) {
        self.finder_pump();
        if !self.finder.open {
            self.finder.run = None;
            return;
        }
        let mut f = std::mem::take(&mut self.finder);
        if let Some(id) = f.begin.take() {
            f.run = Some(start((self.want, id), self.doc.clone(), ctx.clone(), move |e, doc, stop| recognise::find(e, doc, id, stop).map(|(f, n)| Got::Found(f, n))));
        }
        if f.list.as_ref().is_some_and(|l| l.0 != self.want) {
            f.list = None;
            f.not.clear();
        }
        let (mut open, mut again, mut make, mut show, mut marks) = (true, false, false, None, vec![]);
        let one = self.finder_body();
        egui::Window::new("Find Features").default_pos([260.0, 180.0]).default_width(330.0).collapsible(false).open(&mut open).show(ctx, |ui| {
            if let Some(r) = &f.run {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Each is taken off the body and made again to see that it is one.");
                });
                if ui.button("Stop").clicked() {
                    r.stop.store(true, Relaxed);
                }
                return;
            }
            let Some((_, _, list)) = &mut f.list else {
                ui.label("Finds holes, chamfers and rounded edges in a solid without history, such as one from a STEP file, and makes features of them that can be edited.");
                again = ui.add_enabled(one.is_some(), egui::Button::new("Find")).on_disabled_hover_text("select one solid body").clicked();
                return;
            };
            if list.is_empty() {
                ui.label("No holes, chamfers or rounded edges were found that can be made features.");
            }
            egui::ScrollArea::vertical().id_salt("found").max_height(320.0).show(ui, |ui| {
                for (i, (x, on)) in list.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let c = ui.checkbox(on, "");
                        marks.push((format!("found-tick{i}"), c.rect));
                        let l = ui.add(egui::Button::selectable(false, &x.what)).on_hover_text("click to see its faces in the model");
                        marks.push((format!("found-{i}"), l.rect));
                        if l.clicked() {
                            show = Some(i);
                        }
                    });
                }
            });
            if !f.not.is_empty() {
                egui::CollapsingHeader::new(format!("Looked like one, but is left as it is ({})", f.not.len())).id_salt("not-found").show(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("not-found").max_height(160.0).show(ui, |ui| {
                        for (what, why) in &f.not {
                            ui.label(what).on_hover_text(why);
                        }
                    });
                });
            }
            ui.separator();
            let n = list.iter().filter(|x| x.1).count();
            let can = n > 0 && !self.doc.direct;
            let b = ui.add_enabled(can, egui::Button::new(format!("Make {n} feature{}", if n == 1 { "" } else { "s" }))).on_disabled_hover_text(if self.doc.direct { "The design is worked on without history: choose Keep history in the timeline first" } else { "tick at least one" });
            marks.push(("found-make".into(), b.rect));
            make = b.clicked();
        });
        if let Some((_, _, list)) = &f.list {
            if let Some(i) = show {
                self.sel = list[i].0.faces.iter().filter_map(|x| Some(Sel::Face { body: x.body, name: x.name.clone(), hint: x.hint? })).collect();
            }
            if make {
                let chosen: Vec<Found> = list.iter().filter(|x| x.1).map(|x| x.0.clone()).collect();
                let (rev, id) = f.list.as_ref().map(|l| (l.0, l.1)).unwrap();
                f.run = Some(start((rev, id), self.doc.clone(), ctx.clone(), move |e, doc, stop| recognise::commands(e, doc, id, &chosen, stop).map(|(c, l)| Got::Steps(c, l))));
            }
        }
        f.open = open;
        self.finder = f;
        if again {
            self.find_features();
        }
        self.mark_handles(marks);
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run as Window;
    use super::*;

    fn done(r: &mut Window) {
        r.frame(vec![]);
        let t = std::time::Instant::now();
        while r.a.finder.run.is_some() && t.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            r.frame(vec![]);
        }
        r.frame(vec![]);
    }

    /// A box with a hole and a rounded edge, baked; both are found, one is made a feature again.
    #[test]
    fn found_ticked_and_made() {
        let mut r = Window::new();
        let a = r.add("10");
        let b = BodyId(a, 0);
        let cyl = PrimitiveKind::Cylinder { radius: "2".into(), height: "10".into() };
        let origin = ["5", "5", "0"].map(String::from);
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: cyl, plane: PlaneRef::Origin(OriginPlane::XY), origin, op: BodyOp::Cut, targets: vec![b] }, index: None }).unwrap();
        let mut edge = [format!("{a}:+x"), format!("{a}:+y")];
        edge.sort();
        let edges = vec![construct_model::EdgeRef { body: b, name: edge.join("&"), hint: None }];
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Fillet { edges, radius: "1".into(), radius_end: String::new(), how: Default::default() }, index: None }).unwrap();
        r.shown();
        r.a.confirm_bake = true;
        r.frame(vec![]);
        r.frame(vec![]);
        let go = r.there().into_iter().find(|w| w.name == "Bake").unwrap().rect.center();
        r.click_at(go);
        r.shown();
        assert_eq!(r.a.doc.features.len(), 1);
        r.a.find_features();
        done(&mut r);
        assert!(r.a.finder.list.is_some(), "{:?} open {} want {}", r.a.log.last(), r.a.finder.open, r.a.want);
        let what: Vec<String> = r.a.finder.list.as_ref().unwrap().2.iter().map(|x| x.0.what.clone()).collect();
        assert_eq!(what, ["Hole Ø4 through", "Rounded edge, radius 1"]);
        // its faces show, and the rounded edge is left as it is
        r.frame(vec![]);
        r.click("found-0");
        assert!(!r.a.sel.is_empty() && r.a.sel.iter().all(|s| matches!(s, Sel::Face { .. })));
        r.click("found-tick1");
        r.frame(vec![]);
        r.click("found-make");
        done(&mut r);
        r.shown();
        let kinds: Vec<&str> = r.a.doc.features.iter().map(|f| f.kind.type_name()).collect();
        assert_eq!(kinds, ["Base", "Delete Face", "Hole"]);
        let v = match &r.a.scene.as_ref().unwrap().body(b).unwrap().kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
            k => panic!("{k:?}"),
        };
        let pi = std::f64::consts::PI;
        assert!((v - (1000.0 - 40.0 * pi - (1.0 - pi / 4.0) * 10.0)).abs() < 1e-6, "{v}");
        assert!(!r.a.finder.open);
        r.a.hist.undo(&mut r.a.doc).unwrap();
        assert_eq!(r.a.doc.features.len(), 1);
    }
}
