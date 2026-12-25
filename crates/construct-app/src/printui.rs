//! The 3D print tab: what the parts are like, slicing with its settings, and handing them on.
use super::*;
use construct_mesh::Analysis;
use construct_slice::Pattern;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// What a print is made for.
#[derive(Default, Clone, Copy)]
pub(super) enum For {
    #[default]
    Look,
    File,
    Printer,
}

/// What the visible bodies were like when last looked over, on a thread of its own: a large mesh
/// takes a while, and the panel is drawn many times a second.
#[derive(Default)]
pub(super) struct Checks {
    /// Of which state of the design and which limit for overhangs.
    of: Option<Of>,
    found: Vec<(String, Analysis)>,
    coming: Option<(Of, Receiver<Vec<(String, Analysis)>>)>,
}

#[derive(Clone)]
struct Of {
    bodies: Vec<(BodyId, String, Arc<construct_geom::BodyMesh>)>,
    limit: f32,
}

impl PartialEq for Of {
    fn eq(&self, o: &Of) -> bool {
        // the very same mesh: it is held here, so that no other can have come to its place
        let same = |a: &(BodyId, String, Arc<construct_geom::BodyMesh>), b: &(BodyId, String, Arc<construct_geom::BodyMesh>)| a.0 == b.0 && a.1 == b.1 && Arc::ptr_eq(&a.2, &b.2);
        self.limit == o.limit && self.bodies.len() == o.bodies.len() && self.bodies.iter().zip(&o.bodies).all(|(a, b)| same(a, b))
    }
}

impl Checks {
    fn look(&mut self, ctx: &egui::Context, s: &Scene, limit: f32) {
        let seen = || s.bodies.iter().filter(|b| b.visible);
        let of = Of { bodies: seen().map(|b| (b.id, b.name.clone(), b.mesh.clone())).collect(), limit };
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
            let look = |m: &construct_geom::BodyMesh| construct_mesh::analyse(&construct_mesh::TriMesh { positions: m.positions.clone(), indices: m.indices.clone() }, f64::from(limit));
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

impl App {
    pub(super) fn print_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Make · 3D print");
        let Some(s) = self.scene.clone() else { return };
        self.checks.look(ui.ctx(), &s, self.overhang_deg);
        if s.bodies.iter().any(|b| b.visible) {
            for (name, a) in &self.checks.found {
                let bad = faults(a);
                let e = a.bbox_max - a.bbox_min;
                if bad.is_empty() {
                    ui.colored_label(Color32::from_rgb(120, 220, 120), format!("OK {name}: closed, {:.1} × {:.1} × {:.1} mm", e.x, e.y, e.z));
                } else {
                    ui.colored_label(Color32::from_rgb(255, 110, 90), format!("NO {name}: {}", bad.join(", "))).on_hover_text("Repair (MODIFY) can mend this. Sliced as it is, layers can come out wrong");
                }
            }
            if self.checks.found.is_empty() {
                ui.label(RichText::new("looking the parts over…").weak());
            }
        } else {
            ui.label("Nothing is shown that could be printed.");
        }
        egui::CollapsingHeader::new("More about the parts").id_salt("print-about").show(ui, |ui| {
            for (name, a) in &self.checks.found {
                ui.strong(name);
                ui.label(format!("volume {:.2} mm³ · {} triangles", a.volume, a.triangles));
                ui.label(if a.components == 1 { "one piece".into() } else { format!("{} separate pieces", a.components) });
                ui.label(format!("{:.1} mm² lean out further than {:.0}°", a.overhang_area, self.overhang_deg));
            }
            ui.label(RichText::new("As the parts are drawn in the view.").weak().small());
            ui.add(egui::Slider::new(&mut self.overhang_deg, 20.0..=80.0).text("overhang limit °"));
        });
        ui.checkbox(&mut self.overhang_view, "Show overhangs in red");
        let mut on = self.section.is_some();
        if ui.checkbox(&mut on, "Layer section preview").changed() {
            self.section = if on { Some(0.2) } else { None };
        }
        if let Some(z) = &mut self.section {
            let top = s.bodies.iter().filter(|b| b.visible).flat_map(|b| b.mesh.positions.iter().map(|p| p[2])).fold(1.0f32, f32::max);
            ui.add(egui::Slider::new(z, 0.0..=top).text("Z (mm)"));
        }
        ui.separator();
        ui.strong("Slice (FFF, Marlin G-code)");
        self.profiles_ui(ui);
        self.slice_ui(ui, &s);
        self.slice_settings(ui);
        self.plate_ui(ui, &s);
        ui.separator();
        ui.strong("For another slicer");
        ui.add(egui::Slider::new(&mut self.export_chord, 0.002..=0.2).logarithmic(true).text("export chord (mm)"));
        ui.horizontal(|ui| {
            if ui.button("Export 3MF…").clicked() {
                self.export(ExportFormat::ThreeMf);
            }
            if ui.button("Export STL…").clicked() {
                self.export(ExportFormat::StlBinary);
            }
        });
        self.slicer_ui(ui);
    }

    fn slice_settings(&mut self, ui: &mut egui::Ui) {
        let mut marks = vec![];
        let ps = &mut self.print_settings;
        ui.add(egui::Slider::new(&mut ps.layer_height, 0.05..=0.4).text("layer height mm"));
        let mut infill = ps.infill_density * 100.0;
        if ui.add(egui::Slider::new(&mut infill, 0.0..=100.0).text("infill %")).changed() {
            ps.infill_density = infill / 100.0;
        }
        ui.horizontal(|ui| {
            ui.label("inside");
            for (p, key, text, tip) in [
                (Pattern::Lines, "lines", "Lines", "along x and y in turns: quick"),
                (Pattern::Grid, "grid", "Grid", "both ways in every layer: stiffer upright"),
                (Pattern::Gyroid, "gyroid", "Gyroid", "waves, as strong in every direction; takes longer"),
            ] {
                let r = ui.selectable_label(ps.pattern == p, text).on_hover_text(tip);
                marks.push((format!("infill-{key}"), r.rect));
                if r.clicked() {
                    ps.pattern = p;
                }
            }
        });
        let r = ui.add(egui::Slider::new(&mut ps.brim, 0.0..=15.0).step_by(0.5).text("brim mm"));
        marks.push(("print-brim".to_string(), r.rect));
        r.on_hover_text("lines round the part on the first layer that keep its corners on the bed; cut off afterwards. 0: none");
        let r = ui.checkbox(&mut ps.supports, "supports").on_hover_text("Under what leans out too far, to be broken off afterwards");
        marks.push(("print-supports".to_string(), r.rect));
        if ps.supports {
            ui.indent("supports", |ui| {
                ui.horizontal(|ui| {
                    for (trees, key, label, tip) in [(false, "lines", "Lines", "straight down from all that hangs over"), (true, "trees", "Trees", "thin tips that join into branches and go round the part to the bed: less material and fewer marks")] {
                        let r = ui.selectable_label(ps.support_trees == trees, label).on_hover_text(tip);
                        marks.push((format!("supports-{key}"), r.rect));
                        if r.clicked() {
                            ps.support_trees = trees;
                        }
                    }
                });
                ui.add(egui::Slider::new(&mut ps.support_spacing, 0.5..=6.0).text(if ps.support_trees { "tip spacing mm" } else { "line spacing mm" }));
                ui.add(egui::Slider::new(&mut ps.support_z_gap, 0..=3).text("empty layers to the part")).on_hover_text("a gap makes the support easier to break off, and the side over it rougher");
                ui.add(egui::Slider::new(&mut ps.support_interface_layers, 0..=6).text("dense layers on top")).on_hover_text("closer lines right under the part, for a smoother side");
                if ps.support_interface_layers > 0 {
                    ui.add(egui::Slider::new(&mut ps.support_interface_spacing, 0.4..=3.0).text("their spacing mm"));
                }
            });
        }
        ui.checkbox(&mut self.auto_orient, "auto-orient (least support, then widest base)");
        let ps = &mut self.print_settings;
        let r = egui::CollapsingHeader::new("Walls, temperatures and bed").id_salt("print-more").show(ui, |ui| {
            ui.add(egui::Slider::new(&mut ps.line_width, 0.2..=1.0).text("line width mm"));
            ui.add(egui::Slider::new(&mut ps.perimeters, 1..=6).text("perimeters"));
            ui.add(egui::Slider::new(&mut ps.top_layers, 0..=10).text("top layers"));
            ui.add(egui::Slider::new(&mut ps.bottom_layers, 0..=10).text("bottom layers"));
            ui.add(egui::Slider::new(&mut ps.skirt, 0..=5).text("skirt lines")).on_hover_text("lines beside the part that get the filament going");
            ui.add(egui::Slider::new(&mut ps.nozzle_temp, 150.0..=300.0).text("nozzle °C"));
            ui.add(egui::Slider::new(&mut ps.bed_temp, 0.0..=120.0).text("bed °C"));
            ui.horizontal(|ui| {
                ui.label("bed");
                ui.add(egui::DragValue::new(&mut ps.bed[0]).suffix(" mm"));
                ui.label("×");
                ui.add(egui::DragValue::new(&mut ps.bed[1]).suffix(" mm"));
            });
        });
        marks.push(("print-more".to_string(), r.header_response.rect));
        self.mark_handles(marks);
    }

    /// The buttons, and what became of the slicing.
    fn slice_ui(&mut self, ui: &mut egui::Ui, s: &Scene) {
        if let Some(rx) = &self.slicing {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("slicing…");
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            if let Ok(r) = rx.try_recv() {
                self.slicing = None;
                match r {
                    Err(e) => self.error(e),
                    Ok(l) => {
                        self.layers = Some(l);
                        self.hand_on(self.slice_for);
                    }
                }
            }
            return;
        }
        let mut marks = vec![];
        let mut ask = None;
        ui.horizontal_wrapped(|ui| {
            let any = s.bodies.iter().any(|b| b.visible);
            for (what, key, text, tip) in [
                (For::Look, "layers-slice", "Slice", "Shows the print in the view, layer by layer"),
                (For::File, "slice-file", "Save G-code…", "Saves the program for the printer as a file"),
                (For::Printer, "slice-send", "Send to printer…", "OctoPrint, Klipper or PrusaLink on your network. You see what it is before anything is sent"),
            ] {
                let r = ui.add_enabled(any, egui::Button::new(text)).on_hover_text(tip);
                marks.push((key.to_string(), r.rect));
                if r.clicked() {
                    ask = Some(what);
                }
            }
        });
        self.mark_handles(marks);
        if let Some(what) = ask {
            if self.fresh_print().is_some() {
                self.hand_on(what);
            } else {
                self.slice_for = what;
                self.slice_start(s);
            }
        }
        self.layers_ui(ui);
    }

    /// Does with the print what was asked for.
    fn hand_on(&mut self, what: For) {
        let Some(l) = &mut self.layers else { return };
        match what {
            For::Look => {
                l.on = true;
                self.cam_rev += 1;
            }
            For::File => self.save_gcode(),
            For::Printer => self.printing = Some(printing::Printing::new(&self.doc.meta.name, l.gcode.clone(), l.about(), l.left.clone())),
        }
    }

    fn profiles_ui(&mut self, ui: &mut egui::Ui) {
        let mut marks = Vec::new();
        let names: Vec<String> = self.ui_cfg.print_profiles.iter().map(|p| p.name.clone()).collect();
        let changed = self.ui_cfg.print_settings() != self.print_settings;
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.label("Profile");
            let now = self.ui_cfg.print_profile.clone();
            let shown = now.clone().unwrap_or_else(|| "Standard".into()) + if changed { " (changed)" } else { "" };
            let r = egui::ComboBox::from_id_salt("print-profile").selected_text(shown).show_ui(ui, |ui| {
                for n in std::iter::once(None).chain(names.iter().cloned().map(Some)) {
                    if ui.selectable_label(n == now, n.as_deref().unwrap_or("Standard")).clicked() {
                        pick = Some(n);
                    }
                }
            });
            marks.push(("print-profile".into(), r.response.rect));
            if now.is_some() && ui.button("×").on_hover_text("delete this profile").clicked() {
                self.ui_cfg.print_profiles.retain(|p| Some(&p.name) != now.as_ref());
                pick = Some(None);
            }
        });
        if let Some(n) = pick {
            self.ui_cfg.print_profile = n;
            self.print_settings = self.ui_cfg.print_settings();
            self.save_ui();
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.profile_name).desired_width(130.0).hint_text("printer, material…"));
            marks.push(("print-name".into(), r.rect));
            let name = self.profile_name.trim().to_string();
            let r = ui.add_enabled(!name.is_empty() && name != "Standard", egui::Button::new("Save profile"));
            marks.push(("print-save".into(), r.rect));
            if r.clicked() {
                self.ui_cfg.keep_profile(&name, self.print_settings.clone());
                self.profile_name.clear();
                self.save_ui();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Filament");
            for f in construct_slice::FILAMENTS {
                let ps = &mut self.print_settings;
                let r = ui.selectable_label((ps.nozzle_temp, ps.bed_temp, ps.print_speed) == (f.1, f.2, f.3), f.0).on_hover_text(format!("nozzle {} °C, bed {} °C, {} mm/s: usual starting values", f.1, f.2, f.3));
                marks.push((format!("print-{}", f.0), r.rect));
                if r.clicked() {
                    ps.set_filament(f.0);
                }
            }
        });
        self.mark_handles(marks);
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    #[test]
    fn parts_are_looked_over_once_for_each_change() {
        let mut r = Run::new();
        let id = r.add("20");
        r.shown();
        r.a.run_tool("print");
        let settle = |r: &mut Run| {
            for _ in 0..200 {
                r.frame(vec![]);
                if r.a.checks.coming.is_none() && !r.a.checks.found.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(r.a.checks.found.len(), 1);
            r.a.checks.found[0].1.volume
        };
        assert!((settle(&mut r) - 8000.0).abs() < 1.0);
        for _ in 0..5 {
            r.frame(vec![]);
            assert!(r.a.checks.coming.is_none(), "again without a change");
        }
        r.a.apply(Command::EditFeature { id, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] } });
        r.shown();
        r.frame(vec![]);
        assert!(r.a.checks.coming.is_some() || r.a.checks.found[0].1.volume < 1001.0);
        assert!((settle(&mut r) - 1000.0).abs() < 1.0);
    }

    #[test]
    fn faults_are_told_in_words() {
        let block = |n: usize| {
            let v = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f32]];
            construct_mesh::TriMesh { positions: v.to_vec(), indices: [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3][..n * 3].to_vec() }
        };
        assert!(faults(&construct_mesh::analyse(&block(4), 45.0)).is_empty());
        assert_eq!(faults(&construct_mesh::analyse(&block(3), 45.0)), ["not closed: 3 open edges"]);
    }
}
