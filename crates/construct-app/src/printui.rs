//! The 3D print tab: whether the parts are closed, and handing them to a slicing program. Which
//! programs those are is chosen once and remembered.
use super::*;
use construct_mesh::Analysis;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// What the visible bodies were like when last looked over, on a thread of its own: a large mesh
/// takes a while, and the panel is drawn many times a second.
#[derive(Default)]
pub(super) struct Checks {
    /// Of which state of the design.
    of: Option<Of>,
    found: Vec<(String, Analysis)>,
    coming: Option<(Of, Receiver<Vec<(String, Analysis)>>)>,
}

#[derive(Clone)]
struct Of {
    bodies: Vec<(BodyId, String, Arc<construct_geom::BodyMesh>)>,
}

impl PartialEq for Of {
    fn eq(&self, o: &Of) -> bool {
        // the very same mesh: it is held here, so that no other can have come to its place
        let same = |a: &(BodyId, String, Arc<construct_geom::BodyMesh>), b: &(BodyId, String, Arc<construct_geom::BodyMesh>)| a.0 == b.0 && a.1 == b.1 && Arc::ptr_eq(&a.2, &b.2);
        self.bodies.len() == o.bodies.len() && self.bodies.iter().zip(&o.bodies).all(|(a, b)| same(a, b))
    }
}

impl Checks {
    fn look(&mut self, ctx: &egui::Context, s: &Scene) {
        let seen = || s.bodies.iter().filter(|b| b.visible);
        let of = Of { bodies: seen().map(|b| (b.id, b.name.clone(), b.mesh.clone())).collect() };
        if let Some((was, rx)) = &self.coming
            && let Ok(found) = rx.try_recv()
        {
            (self.of, self.found) = (Some(was.clone()), found);
            self.coming = None;
        }
        if self.of.as_ref() == Some(&of) || self.coming.is_some() {
            return;
        }
        let all: Vec<_> = seen().map(|b| (b.name.clone(), b.mesh.clone())).collect();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let look = |m: &construct_geom::BodyMesh| construct_mesh::analyse(&construct_mesh::TriMesh { positions: m.positions.clone(), indices: m.indices.clone() }, 45.0);
            let _ = tx.send(all.into_iter().map(|(n, m)| (n, look(&m))).collect());
            ctx.request_repaint();
        });
        self.coming = Some((of, rx));
    }
}

/// What keeps a part from being printed as it is, in words.
fn faults(a: &Analysis) -> Vec<String> {
    let mut out = vec![];
    if a.boundary_edges > 0 {
        out.push(format!("not closed: {} open edges", a.boundary_edges));
    }
    if a.non_manifold_edges > 0 {
        out.push(format!("{} edges where more than two sides meet", a.non_manifold_edges));
    }
    if a.inconsistent_edges > 0 {
        out.push(format!("{} sides look the wrong way", a.inconsistent_edges));
    }
    out
}

/// The name a program is shown by.
fn called(p: &std::path::Path) -> String {
    crate::slicer::name_of(p).unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

impl App {
    pub(super) fn print_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Make · 3D print");
        ui.label(RichText::new("Opens the parts in your slicing program, which does the layers, supports and printing.").weak());
        let Some(s) = self.scene.clone() else { return };
        self.checks.look(ui.ctx(), &s);
        if s.bodies.iter().any(|b| b.visible) {
            for (name, a) in &self.checks.found {
                let bad = faults(a);
                let e = a.bbox_max - a.bbox_min;
                if bad.is_empty() {
                    ui.colored_label(Color32::from_rgb(120, 220, 120), format!("OK {name}: closed, {:.1} × {:.1} × {:.1} mm", e.x, e.y, e.z));
                } else {
                    ui.colored_label(Color32::from_rgb(255, 110, 90), format!("NO {name}: {}", bad.join(", "))).on_hover_text("Repair (MODIFY) can mend this. As it is, a slicing program may leave parts of it out.");
                }
            }
            if self.checks.found.is_empty() {
                ui.label(RichText::new("looking the parts over…").weak());
            }
        } else {
            ui.label("Nothing is shown that could be printed.");
        }
        ui.separator();
        self.slicers_ui(ui, true);
        ui.separator();
        ui.strong("As a file");
        ui.horizontal(|ui| {
            if ui.button("Export 3MF…").clicked() {
                self.export(ExportFormat::ThreeMf);
            }
            if ui.button("Export STL…").clicked() {
                self.export(ExportFormat::StlBinary);
            }
        });
        ui.add(egui::Slider::new(&mut self.export_chord, 0.002..=0.2).logarithmic(true).text("fineness mm")).on_hover_text("how far the triangles may stand off round faces, in files and in what the slicing program gets");
    }

    /// The slicing programs that are remembered, each to open the parts in (`send`) and to forget, and
    /// the choice of another.
    pub(super) fn slicers_ui(&mut self, ui: &mut egui::Ui, send: bool) {
        // looked for once: it reads folders
        if self.slicers.is_none() {
            self.slicers = Some(crate::slicer::installed());
        }
        let mut marks = vec![];
        let any = self.scene.as_ref().is_some_and(|s| s.bodies.iter().any(|b| b.visible));
        let kept = self.ui_cfg.slicers.clone();
        let (mut run, mut add, mut forget) = (None, None, None);
        for (i, p) in kept.iter().enumerate() {
            ui.horizontal(|ui| {
                let there = p.is_file();
                if send {
                    let r = ui.add_enabled(any && there, egui::Button::new(format!("Open in {}", called(p)))).on_hover_text(format!("the visible bodies, as 3MF, in {}", p.display()));
                    marks.push((format!("slicer-{i}"), r.rect));
                    if r.clicked() {
                        run = Some(p.clone());
                    }
                } else {
                    ui.label(called(p)).on_hover_text(p.display().to_string());
                }
                if !there {
                    ui.colored_label(Color32::from_rgb(240, 170, 80), "not there any more").on_hover_text(p.display().to_string());
                }
                let r = ui.small_button("Forget").on_hover_text("takes it off this list; the program stays on the computer");
                marks.push((format!("slicer-forget-{i}"), r.rect));
                if r.clicked() {
                    forget = Some(i);
                }
            });
        }
        if kept.is_empty() {
            ui.label("Choose your slicing program once; Construct remembers it.");
        }
        let found: Vec<_> = self.slicers.iter().flatten().filter(|f| !kept.contains(&f.1)).cloned().collect();
        ui.horizontal_wrapped(|ui| {
            for (n, (name, p)) in found.iter().enumerate() {
                let r = ui.button(format!("Add {name}")).on_hover_text(p.display().to_string());
                marks.push((format!("slicer-add-{n}"), r.rect));
                if r.clicked() {
                    add = Some(p.clone());
                }
            }
            if ui.button(if kept.is_empty() { "Choose a program…" } else { "Add another…" }).clicked() {
                let mut f = rfd::FileDialog::new().set_title("The slicing program");
                if cfg!(windows) {
                    f = f.add_filter("Program", &["exe"]);
                }
                add = f.pick_file();
            }
        });
        self.handle_rects.extend(marks);
        if let Some(i) = forget {
            self.ui_cfg.slicers.remove(i);
            self.save_ui();
        }
        if let Some(p) = add
            && !self.ui_cfg.slicers.contains(&p)
        {
            self.ui_cfg.slicers.push(p);
            self.save_ui();
        }
        if let Some(p) = run {
            self.send_to_slicer(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;

    /// Chosen once, a program stays: its button sends, and only Forget takes it away.
    #[test]
    fn slicing_programs_are_chosen_once_and_remembered() {
        let d = std::env::temp_dir().join(format!("construct-slicers-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("my-slicer.exe");
        std::fs::write(&p, b"").unwrap();
        let mut r = Run::new();
        r.add("20");
        r.shown();
        r.a.slicers = Some(vec![("My Slicer".into(), p.clone())]);
        r.a.run_tool("print");
        (0..4).for_each(|_| r.frame(vec![]));
        assert!(r.a.ui_cfg.slicers.is_empty() && !r.a.handle_rects.contains_key("slicer-0"));
        r.click("slicer-add-0");
        (0..2).for_each(|_| r.frame(vec![]));
        assert_eq!(r.a.ui_cfg.slicers, [p.clone()]);
        // it is there at the next start
        let back: crate::workspace::UiSettings = serde_json::from_slice(&serde_json::to_vec(&r.a.ui_cfg).unwrap()).unwrap();
        assert_eq!(back.slicers, [p.clone()]);
        // one press sends the parts
        let want = r.a.want;
        r.click("slicer-0");
        r.frame(vec![]);
        assert_eq!(r.a.want, want + 1);
        r.click("slicer-forget-0");
        r.frame(vec![]);
        assert!(r.a.ui_cfg.slicers.is_empty() && p.is_file());
        std::fs::remove_dir_all(d).unwrap();
    }
}
