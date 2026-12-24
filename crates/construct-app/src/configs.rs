//! The configuration table: a row for each configuration, a column for each thing that differs
//! between them.

use super::*;
use construct_model::Configuration;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Column {
    Param(String),
    /// Whether a feature is there.
    Feature(FeatureId),
    Material(BodyId),
}

#[derive(Default)]
pub struct ConfigUi {
    pub open: bool,
    /// Columns asked for though all rows are alike there, and ones put away though they differ.
    more: std::collections::BTreeSet<Column>,
    less: std::collections::BTreeSet<Column>,
    name: String,
}

impl Column {
    /// What a configuration has there, as it is written in its cell; none where it leaves the
    /// design as it is.
    fn of(&self, c: &Configuration) -> Option<String> {
        match self {
            Column::Param(p) => c.params.iter().find(|x| x.0 == *p).map(|x| x.1.clone()),
            Column::Feature(f) => c.suppressed.iter().find(|x| x.0 == *f).map(|x| if x.1 { "no" } else { "yes" }.into()),
            Column::Material(b) => c.styles.as_ref().map(|s| s.iter().find(|s| s.body == *b).and_then(|s| s.material.clone()).unwrap_or_default()),
        }
    }

    fn put(&self, c: &mut Configuration, v: String) {
        match self {
            Column::Param(p) => match c.params.iter_mut().find(|x| x.0 == *p) {
                Some(x) => x.1 = v,
                None => c.params.push((p.clone(), v)),
            },
            Column::Feature(f) => match c.suppressed.iter_mut().find(|x| x.0 == *f) {
                Some(x) => x.1 = v == "no",
                None => c.suppressed.push((*f, v == "no")),
            },
            Column::Material(b) => {
                let m = Some(v).filter(|v| !v.is_empty());
                let Some(all) = &mut c.styles else { return };
                match all.iter_mut().find(|s| s.body == *b) {
                    Some(s) => s.material = m,
                    None => all.push(construct_model::BodyStyle { body: *b, material: m, rgb: None, finish: None, texture: None, faces: Default::default() }),
                }
            }
        }
    }

    fn title(&self, doc: &Document) -> String {
        match self {
            Column::Param(p) => p.clone(),
            Column::Feature(f) => doc.feature(*f).map_or_else(|| f.to_string(), |f| f.name.clone()),
            Column::Material(b) => format!("Material of {}", doc.body_names.get(b).cloned().unwrap_or_else(|| b.to_string())),
        }
    }
}

/// Every column there can be: the parameters, the features and the bodies with a material.
fn all_columns(doc: &Document) -> Vec<Column> {
    let bodies: std::collections::BTreeSet<BodyId> = doc.body_materials.keys().copied().chain(doc.configurations.iter().flat_map(|c| c.styles.iter().flatten()).filter(|s| s.material.is_some()).map(|s| s.body)).collect();
    let params = doc.params.params.iter().map(|p| Column::Param(p.name.clone()));
    params.chain(doc.features.iter().map(|f| Column::Feature(f.id))).chain(bodies.into_iter().map(Column::Material)).collect()
}

fn differs(all: &[Configuration], c: &Column) -> bool {
    all.windows(2).any(|w| c.of(&w[0]) != c.of(&w[1]))
}

impl App {
    /// Changes the rows; the design follows when its own row is changed.
    fn set_configurations(&mut self, all: Vec<Configuration>, now: Option<String>) {
        let was = self.doc.active_configuration.as_ref().and_then(|a| self.doc.configurations.iter().find(|c| c.name == *a)).cloned();
        let mut cmds = vec![Command::SetConfigurations { configurations: all.clone() }];
        if let Some(n) = now.filter(|n| all.iter().find(|c| c.name == *n) != was.as_ref()) {
            cmds.push(Command::ApplyConfiguration { name: n });
        }
        match self.hist.apply_all(&mut self.doc, "Configurations", &cmds) {
            Ok(_) => self.want += 1,
            Err(e) => self.error(e.to_string()),
        }
    }

    pub(super) fn configs_window(&mut self, ctx: &egui::Context) {
        let mut open = self.configs.open;
        if !open {
            return;
        }
        let all = self.doc.configurations.clone();
        let active = self.doc.active_configuration.clone();
        let every = all_columns(&self.doc);
        let mut ui_state = std::mem::take(&mut self.configs);
        let shown: Vec<Column> = every.iter().filter(|c| ui_state.more.contains(c) || differs(&all, c) && !ui_state.less.contains(c)).cloned().collect();
        let (mut change, mut single): (Option<(Vec<Configuration>, Option<String>)>, Option<Command>) = (None, None);
        let mut marks = vec![];
        egui::Window::new("Configurations").id(egui::Id::unique("configs-window")).open(&mut open).default_pos([240.0, 150.0]).default_width(640.0).show(ctx, |ui| {
            if all.is_empty() {
                ui.label("A configuration is the design with these values, these features and these materials. Keep the design as it is now as the first, then add others and change what differs.");
            }
            egui::ScrollArea::horizontal().show(ui, |ui| {
                egui::Grid::new("configs").striped(true).show(ui, |ui| {
                    if !all.is_empty() {
                        ui.strong("In use");
                        ui.strong("Name");
                        for c in &shown {
                            ui.horizontal(|ui| {
                                ui.strong(c.title(&self.doc));
                                if ui.small_button("–").on_hover_text("put this column away; what the rows have there stays").clicked() {
                                    ui_state.more.remove(c);
                                    ui_state.less.insert(c.clone());
                                }
                            });
                        }
                        ui.end_row();
                    }
                    for (i, row) in all.iter().enumerate() {
                        let used = active.as_deref() == Some(row.name.as_str());
                        let r = ui.radio(used, "").on_hover_text("make the design this one");
                        marks.push((format!("config-use{i}"), r.rect));
                        if r.clicked() {
                            single = Some(Command::ApplyConfiguration { name: row.name.clone() });
                        }
                        ui.horizontal(|ui| {
                            if let Some(t) = cell(ui, ("name", i), &row.name, 110.0, &mut marks) {
                                let mut new = all.clone();
                                new[i].name = t.trim().into();
                                let now = if used { Some(new[i].name.clone()) } else { None };
                                change = Some((new, now));
                            }
                            if ui.small_button("Copy").on_hover_text("another row like this one").clicked() {
                                let mut new = all.clone();
                                let name = (2..).map(|n| format!("{} {n}", row.name)).find(|n| !all.iter().any(|c| c.name == *n)).unwrap_or_default();
                                new.insert(i + 1, Configuration { name, ..row.clone() });
                                change = Some((new, None));
                            }
                            let r = ui.small_button("×").on_hover_text("take this row out; the design stays as it is");
                            marks.push((format!("config-out{i}"), r.rect));
                            if r.clicked() {
                                let mut new = all.clone();
                                new.remove(i);
                                change = Some((new, None));
                            }
                        });
                        let values = row.table(&self.doc).ok().map(|t| t.evaluate(self.doc.units));
                        for c in &shown {
                            let had = c.of(row);
                            let mut put = None;
                            match c {
                                Column::Param(p) => {
                                    let text = had.clone().unwrap_or_default();
                                    ui.horizontal(|ui| {
                                        put = cell(ui, (p.as_str(), i), &text, 80.0, &mut marks);
                                        if text.is_empty() {
                                            ui.weak("as it is");
                                        } else {
                                            match values.as_ref().and_then(|v| v.values.get(p)) {
                                                Some(Ok(q)) if text.trim().parse::<f64>().is_err() && q.display(self.doc.units) != text.trim() => drop(ui.weak(q.display(self.doc.units))),
                                                Some(Err(e)) => drop(ui.colored_label(Color32::from_rgb(255, 110, 90), "!").on_hover_text(e.to_string())),
                                                _ => {}
                                            }
                                        }
                                    });
                                }
                                Column::Feature(f) => {
                                    let mut on = had.as_deref() != Some("no");
                                    let r = ui.checkbox(&mut on, "").on_hover_text("whether the feature is there");
                                    marks.push((format!("config-{f}-{i}"), r.rect));
                                    if r.changed() {
                                        put = Some(if on { "yes" } else { "no" }.to_string());
                                    }
                                }
                                Column::Material(_) => {
                                    let mut m = had.clone().unwrap_or_default();
                                    let was = m.clone();
                                    ui.add_enabled_ui(row.styles.is_some(), |ui| {
                                        egui::ComboBox::from_id_salt(("config-material", c, i)).selected_text(if m.is_empty() { "(none)" } else { &m }).show_ui(ui, |ui| {
                                            ui.selectable_value(&mut m, String::new(), "(none)");
                                            for k in self.doc.materials.iter().chain(construct_model::material::LIBRARY).map(|m| m.name.to_string()) {
                                                ui.selectable_value(&mut m, k.clone(), k);
                                            }
                                        });
                                    });
                                    put = Some(m).filter(|m| *m != was);
                                }
                            }
                            if let Some(v) = put {
                                let mut new = all.clone();
                                c.put(&mut new[i], v.trim().to_string());
                                change = Some((new, used.then(|| row.name.clone())));
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut ui_state.name).hint_text("name").desired_width(120.0));
                marks.push(("config-name".into(), r.rect));
                let name = ui_state.name.trim().to_string();
                let again = all.iter().any(|c| c.name == name);
                let r = ui.add_enabled(!name.is_empty(), egui::Button::new(if again { "Keep the design in this row" } else { "Add the design as it is" }));
                marks.push(("config-add".into(), r.rect));
                if r.clicked() {
                    single = Some(Command::CaptureConfiguration { name });
                    ui_state.name.clear();
                }
                if !all.is_empty() {
                    let stay = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                    let (r, _) = egui::containers::menu::MenuButton::new("Columns").config(stay).ui(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for c in &every {
                                let mut on = shown.contains(c);
                                let r = ui.checkbox(&mut on, c.title(&self.doc));
                                marks.push((format!("config-column-{}", c.title(&self.doc)), r.rect));
                                if r.changed() {
                                    if on {
                                        ui_state.less.remove(c);
                                        ui_state.more.insert(c.clone());
                                    } else {
                                        ui_state.more.remove(c);
                                        ui_state.less.insert(c.clone());
                                    }
                                }
                            }
                        });
                    });
                    marks.push(("config-columns".into(), r.rect));
                }
            });
            ui.label(RichText::new("Columns that differ between rows are shown by themselves. A change to the row in use changes the design.").weak().small());
        });
        self.mark_handles(marks);
        ui_state.open = open;
        self.configs = ui_state;
        if let Some(c) = single {
            self.apply(c);
        }
        if let Some((all, now)) = change {
            self.set_configurations(all, now);
        }
    }
}

/// A text cell, whose new text comes out once the cell is left.
fn cell(ui: &mut egui::Ui, key: (&str, usize), now: &str, width: f32, marks: &mut Vec<(String, egui::Rect)>) -> Option<String> {
    let id = egui::Id::unique(("construct-config-cell", key));
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| now.into());
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(width));
    marks.push((format!("config-{}-{}", key.0, key.1), r.rect));
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if !r.lost_focus() {
        return None;
    }
    ui.data_mut(|d| d.remove::<String>(id));
    (text != now && !ui.input(|i| i.key_pressed(egui::Key::Escape))).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    fn write(r: &mut Run, field: &str, text: &str) {
        r.click(field);
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        r.frame(vec![egui::Event::Text(text.into())]);
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        (r.frame(vec![]), r.frame(vec![]));
    }

    fn volume(r: &mut Run) -> f64 {
        r.shown();
        r.a.scene.as_ref().unwrap().bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum()
    }

    /// Rows made, filled in, used and taken out by clicks and typing.
    #[test]
    fn a_table_of_sizes() {
        let mut r = Run::new();
        r.a.apply(Command::SetParam { name: "side".into(), expr: "10 mm".into(), comment: String::new() });
        r.a.apply(Command::SetParam { name: "other".into(), expr: "side * 2".into(), comment: String::new() });
        r.a.apply(Command::AddFeature { name: Some("Main".into()), kind: sized("side"), index: None });
        let extra = r.a.apply(Command::AddFeature { name: Some("Extra".into()), kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "5".into(), z: "5".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["100".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap();
        r.a.configs.open = true;
        for _ in 0..4 {
            r.frame(vec![]);
        }
        write(&mut r, "config-name", "Small");
        r.click("config-add");
        (r.frame(vec![]), r.frame(vec![]));
        assert_eq!(r.a.doc.active_configuration.as_deref(), Some("Small"));
        // one row differs from none: no columns, until one is asked for
        assert!(!r.a.handle_rects.contains_key("config-side-0"));
        r.a.configs.more.insert(Column::Param("side".into()));
        r.a.configs.more.insert(Column::Feature(extra));
        let copy = Configuration { name: "Large".into(), ..r.a.doc.configurations[0].clone() };
        let mut all = r.a.doc.configurations.clone();
        all.push(copy);
        r.a.set_configurations(all, None);
        (r.frame(vec![]), r.frame(vec![]));
        assert!((volume(&mut r) - 1125.0).abs() < 1e-6);
        // the other row: the design stays
        write(&mut r, "config-side-1", "20 mm");
        assert_eq!(r.a.doc.configurations[1].params[0], ("side".into(), "20 mm".into()));
        assert!((volume(&mut r) - 1125.0).abs() < 1e-6);
        r.click(&format!("config-{extra}-1"));
        r.frame(vec![]);
        // used, it is the design
        r.click("config-use1");
        r.frame(vec![]);
        assert!((volume(&mut r) - 8000.0).abs() < 1e-6 && r.a.doc.active_configuration.as_deref() == Some("Large"));
        // now a change to it is one to the design, in one step
        let steps = r.a.hist.undo_len();
        write(&mut r, "config-side-1", "30 mm");
        assert!((volume(&mut r) - 27000.0).abs() < 1e-6 && r.a.hist.undo_len() == steps + 1);
        // what does not work out is refused as a whole there
        write(&mut r, "config-side-1", "nowhere + 1");
        assert!(r.a.log.last().unwrap().1 && r.a.doc.configurations[1].params[0].1 == "30 mm", "{:?}", r.a.log.last());
        // a new name goes along, with the row still in use
        write(&mut r, "config-name-1", "Huge");
        assert_eq!((r.a.doc.configurations[1].name.as_str(), r.a.doc.active_configuration.as_deref()), ("Huge", Some("Huge")));
        r.a.undo();
        assert_eq!(r.a.doc.active_configuration.as_deref(), Some("Large"));
        (r.frame(vec![]), r.frame(vec![]));
        r.click("config-use0");
        r.frame(vec![]);
        assert!((volume(&mut r) - 1125.0).abs() < 1e-6);
        r.click("config-out1");
        r.frame(vec![]);
        assert_eq!(r.a.doc.configurations.len(), 1);
    }
}
