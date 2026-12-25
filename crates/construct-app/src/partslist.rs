//! The parts list as a window: what the model has, and rows for what is not modelled.

use super::*;
use construct_model::ExtraPart;

#[derive(Default)]
pub struct PartsUi {
    pub open: bool,
    /// What the rows were made from, to see when the design changed under them.
    from: Vec<ExtraPart>,
    /// The rows added by hand as typed, with any still without a name.
    rows: Vec<ExtraPart>,
    /// The one being edited.
    at: Option<usize>,
    /// The first number for parts that have none.
    first: String,
}

impl App {
    pub(super) fn parts_window(&mut self, ctx: &egui::Context) {
        if !self.parts.open {
            return;
        }
        if self.parts.from != self.doc.extra_parts {
            (self.parts.from, self.parts.rows) = (self.doc.extra_parts.clone(), self.doc.extra_parts.clone());
        }
        let rows = self.scene.as_ref().map(|s| construct_io::bom(s, &self.doc)).unwrap_or_default();
        let (mut open, mut marks, mut done, mut csv, mut pick, mut number) = (true, Vec::new(), false, false, None, false);
        let mut p = std::mem::take(&mut self.parts);
        egui::Window::new("Parts List").default_pos([260.0, 180.0]).default_width(460.0).collapsible(false).open(&mut open).show(ctx, |ui| {
            let names = construct_drawing::property_names(rows.iter().map(|r| &r.properties[..]));
            egui::ScrollArea::both().id_salt("parts-list").max_height(260.0).show(ui, |ui| {
                egui::Grid::new("parts-list").striped(true).num_columns(5 + names.len()).show(ui, |ui| {
                    for h in ["Item", "Name", "Material", "Qty", "Mass g"].into_iter().chain(names.iter().copied()) {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();
                    for r in &rows {
                        ui.label(r.item.to_string());
                        if r.bodies.is_empty() {
                            // in line with the names that can be clicked
                            ui.horizontal(|ui| {
                                ui.add_space(ui.spacing().button_padding.x);
                                ui.label(&r.name).on_hover_text("added by hand");
                            });
                        } else {
                            let on = r.bodies.iter().all(|b| self.sel.contains(&Sel::Body(*b)));
                            let l = ui.selectable_label(on, &r.name).on_hover_text("click to select them in the model");
                            marks.push((format!("parts-row{}", r.item), l.rect));
                            if l.clicked() {
                                pick = Some(r.bodies.clone());
                            }
                        }
                        ui.label(&r.material);
                        ui.label(r.qty.to_string());
                        ui.label(r.mass_g.map(|m| format!("{}{m:.2}", construct_geom::about(r.about))).unwrap_or_default());
                        for n in &names {
                            ui.label(construct_drawing::property(&r.properties, n));
                        }
                        ui.end_row();
                    }
                });
            });
            let known: f64 = rows.iter().filter_map(|r| r.mass_g.map(|m| m * f64::from(r.qty))).sum();
            let blank = rows.iter().filter(|r| r.mass_g.is_none()).count();
            let left = if blank > 0 { format!(" ({blank} of the rows without a mass)") } else { String::new() };
            ui.horizontal(|ui| {
                ui.label(format!("{} pieces, {}{known:.2} g{left}", rows.iter().map(|r| u64::from(r.qty)).sum::<u64>(), construct_geom::about(rows.iter().any(|r| r.about && r.mass_g.is_some())))).on_hover_text("Hidden bodies are not counted");
                let b = ui.button("Save as CSV…");
                marks.push(("parts-csv".into(), b.rect));
                csv = b.clicked();
            });
            ui.horizontal(|ui| {
                if p.first.is_empty() {
                    p.first = "P-001".into();
                }
                let b = ui.button("Number the parts from").on_hover_text("Gives each part without a number the next free one, and equal parts the same. Numbers there are stay.");
                marks.push(("parts-number".into(), b.rect));
                number = b.clicked();
                marks.push(("parts-first".into(), ui.add(egui::TextEdit::singleline(&mut p.first).desired_width(80.0)).rect));
            });
            ui.separator();
            ui.label(RichText::new("Added by hand").strong()).on_hover_text("Parts that are not modelled: screws, glue, packaging. They have no balloon on a drawing.");
            let mut drop = None;
            for (i, r) in p.rows.iter().enumerate() {
                ui.horizontal(|ui| {
                    let text = if r.name.trim().is_empty() { "(no name yet)".to_string() } else { format!("{} × {}", r.qty, r.name) };
                    let l = ui.selectable_label(p.at == Some(i), text);
                    let x = ui.small_button("×").on_hover_text("remove this part");
                    marks.push((format!("parts-own{i}"), l.rect));
                    marks.push((format!("parts-drop{i}"), x.rect));
                    if l.clicked() {
                        p.at = if p.at == Some(i) { None } else { Some(i) };
                    }
                    if x.clicked() {
                        drop = Some(i);
                    }
                });
            }
            if let Some(i) = drop {
                p.rows.remove(i);
                p.at = None;
                done = true;
            }
            let add = ui.small_button("Add part");
            marks.push(("parts-add".into(), add.rect));
            if add.clicked() {
                p.rows.push(ExtraPart::default());
                p.at = Some(p.rows.len() - 1);
            }
            if let Some(r) = p.at.and_then(|i| p.rows.get_mut(i)) {
                egui::Grid::new("parts-edit").num_columns(2).show(ui, |ui| {
                    for (key, label, text) in [("name", "Name", &mut r.name), ("material", "Material", &mut r.material)] {
                        ui.label(label);
                        let t = ui.text_edit_singleline(text);
                        done |= t.lost_focus();
                        marks.push((format!("parts-{key}"), t.rect));
                        ui.end_row();
                    }
                    ui.label("Quantity");
                    let q = ui.add(egui::DragValue::new(&mut r.qty).range(1..=ExtraPart::MOST));
                    marks.push(("parts-qty".into(), q.rect));
                    ui.end_row();
                    ui.label("Mass of one");
                    let mut mass = r.mass_g.unwrap_or(0.0);
                    let m = ui.add(egui::DragValue::new(&mut mass).range(0.0..=1e9).speed(0.1).max_decimals(4).suffix(" g")).on_hover_text("0: not known");
                    if m.changed() {
                        r.mass_g = (mass > 0.0).then_some(mass);
                    }
                    marks.push(("parts-mass".into(), m.rect));
                    ui.end_row();
                    // a drag counts once it ends
                    done |= [&q, &m].iter().any(|w| w.drag_stopped() || w.lost_focus() || (w.changed() && !w.dragged() && !w.has_focus()));
                });
                done |= props::property_rows(ui, &mut r.properties, &mut marks);
            }
            let named: Vec<ExtraPart> = p.rows.iter().filter(|r| !r.name.trim().is_empty()).map(|r| ExtraPart { properties: props::named(&r.properties), ..r.clone() }.tidy()).collect();
            if let Err(e) = construct_model::check_extra_parts(&named) {
                ui.colored_label(Color32::from_rgb(255, 110, 90), e);
            } else if done && named != self.doc.extra_parts {
                p.from = named.clone();
                self.apply(Command::SetExtraParts { parts: named });
            }
        });
        p.open = open;
        if number && let Some(s) = self.scene.clone() {
            match construct_io::number_parts(&s, &self.doc, &p.first) {
                Err(e) => self.error(e),
                Ok(n) if n.cmds.is_empty() && n.unsure.is_empty() => self.info("Every part has a number."),
                Ok(n) => {
                    if !n.cmds.is_empty() {
                        match self.hist.apply_all(&mut self.doc, "Number parts", &n.cmds) {
                            Ok(_) => {
                                self.want += 1;
                                self.info(format!("{} parts have a number now.", n.given.len()));
                            }
                            Err(e) => self.error(e.to_string()),
                        }
                    }
                    if !n.unsure.is_empty() {
                        self.error(format!("Left without a number, as equal parts have different ones: {}", n.unsure.join(", ")));
                    }
                }
            }
        }
        self.parts = p;
        self.mark_handles(marks);
        if let Some(b) = pick {
            self.sel = b.into_iter().map(Sel::Body).collect();
        }
        if csv && let Some(f) = rfd::FileDialog::new().add_filter("Table", &["csv"]).set_file_name(format!("{} - parts.csv", self.doc.meta.name)).save_file() {
            match std::fs::write(&f, construct_io::bom_csv(&rows)) {
                Ok(()) => self.info(format!("Parts list written to {}", f.display())),
                Err(e) => self.error(format!("{}: {e}", f.display())),
            }
        }
    }
}
