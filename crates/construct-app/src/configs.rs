//! The configuration table: a row for each configuration, a column for each thing that differs
//! between them.

use super::*;
use construct_model::Configuration;
use construct_model::rules::{self, Rule, Then};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Column {
    Param(String),
    /// Whether a feature is there.
    Feature(FeatureId),
    Material(BodyId),
    /// The angle or the offset of a joint.
    Joint(FeatureId, JointMotion),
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
            Column::Joint(f, m) => c.joints.iter().find(|x| x.0 == *f).map(|x| x.1[*m as usize].clone()),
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
            Column::Joint(f, m) => match c.joints.iter_mut().find(|x| x.0 == *f) {
                Some(x) => x.1[*m as usize] = v,
                None => {
                    let mut texts: [String; 2] = Default::default();
                    texts[*m as usize] = v;
                    c.joints.push((*f, texts));
                }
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
            Column::Joint(f, m) => format!("{} of {}", if *m == JointMotion::Angle { "Angle" } else { "Offset" }, doc.feature(*f).map_or_else(|| f.to_string(), |f| f.name.clone())),
            Column::Material(b) => format!("Material of {}", doc.body_names.get(b).cloned().unwrap_or_else(|| b.to_string())),
        }
    }
}

/// Every column there can be: the parameters, the features and the bodies with a material.
fn all_columns(doc: &Document) -> Vec<Column> {
    let bodies: std::collections::BTreeSet<BodyId> = doc.body_materials.keys().copied().chain(doc.configurations.iter().flat_map(|c| c.styles.iter().flatten()).filter(|s| s.material.is_some()).map(|s| s.body)).collect();
    let params = doc.params.params.iter().map(|p| Column::Param(p.name.clone()));
    let joints = doc.features.iter().flat_map(|f| construct_model::motion::motions(&f.kind).iter().map(|m| Column::Joint(f.id, *m)));
    params.chain(joints).chain(doc.features.iter().map(|f| Column::Feature(f.id))).chain(bodies.into_iter().map(Column::Material)).collect()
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
        let mut ruled = None;
        let (mut change, mut single): (Option<(Vec<Configuration>, Option<String>)>, Option<Command>) = (None, None);
        let mut marks = vec![];
        egui::Window::new("Configurations").id(egui::Id::unique("configs-window")).open(&mut open).default_pos([240.0, 150.0]).default_width(640.0).show(ctx, |ui| {
            if all.is_empty() {
                ui.label("A configuration is the design with these values, these features, these materials and its joints so. Keep the design as it is now as the first, then add others and change what differs.");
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
                        let values = row.table(&self.doc).ok().map(|t| t.evaluate(self.doc.units));
                        let against = values.as_ref().map(|v| rules::apply(&self.doc.rules, v).refused).unwrap_or_default();
                        let r = ui.horizontal(|ui| {
                            let r = ui.radio(used, "").on_hover_text("make the design this one");
                            if !against.is_empty() {
                                let r = ui.colored_label(Color32::from_rgb(255, 110, 90), "!").on_hover_text(against.join("\n"));
                                marks.push((format!("config-against{i}"), r.rect));
                            }
                            r
                        }).inner;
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
                                Column::Joint(f, m) => {
                                    let text = had.clone().unwrap_or_default();
                                    ui.horizontal(|ui| {
                                        put = cell(ui, (&format!("{f}-{}", if *m == JointMotion::Angle { "angle" } else { "offset" }), i), &text, 80.0, &mut marks);
                                        if had.is_none() {
                                            ui.weak("as it is");
                                        } else if text.trim().is_empty() {
                                            ui.weak("free");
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
            ui.separator();
            ruled = self.rules_ui(ui, &mut marks);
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
        if let Some(rules) = ruled {
            self.apply(Command::SetRules { rules });
        }
    }

    /// The rules, and what they come to if something was changed.
    fn rules_ui(&self, ui: &mut egui::Ui, marks: &mut Vec<(String, egui::Rect)>) -> Option<Vec<Rule>> {
        let mut all = self.doc.rules.clone();
        let mut out = None;
        let now = self.doc.params.evaluate(self.doc.units);
        ui.strong("Rules").on_hover_text("they hold for the design and for every row, whenever a value changes");
        for i in 0..all.len() {
            let mut gone = false;
            ui.horizontal_wrapped(|ui| {
                if let Some(t) = cell(ui, ("rule-name", i), &all[i].name, 90.0, marks) {
                    all[i].name = t.trim().into();
                    out = Some(());
                }
                ui.label(if matches!(all[i].then, Then::Only(_)) { "only while" } else { "never" });
                if let Some(t) = cell(ui, ("rule-when", i), &all[i].when, 170.0, marks) {
                    all[i].when = t.trim().into();
                    out = Some(());
                }
                match now.eval_field(&all[i].when, construct_params::Dim::NONE) {
                    Ok(v) => drop(ui.weak(if v != 0.0 { "(it is so)" } else { "(it is not)" })),
                    Err(e) => drop(ui.colored_label(Color32::from_rgb(255, 110, 90), "!").on_hover_text(e.to_string())),
                }
                match &mut all[i].then {
                    Then::Only(of) => {
                        let names: Vec<&str> = of.iter().filter_map(|f| self.doc.feature(*f)).map(|f| f.name.as_str()).collect();
                        let stay = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                        let title = if names.len() > 3 { format!("{} features", names.len()) } else { names.join(", ") };
                        let (r, _) = egui::containers::menu::MenuButton::new(title).config(stay).ui(ui, |ui| {
                            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                for f in &self.doc.features {
                                    let mut on = of.contains(&f.id);
                                    let r = ui.checkbox(&mut on, &f.name);
                                    marks.push((format!("rule-{i}-{}", f.name), r.rect));
                                    // the last one stays: a rule about nothing is none
                                    if r.changed() && (on || of.len() > 1) {
                                        if on { of.push(f.id) } else { of.retain(|x| *x != f.id) }
                                        out = Some(());
                                    }
                                }
                            });
                        });
                        marks.push((format!("rule-features-{i}"), r.rect));
                    }
                    Then::Refuse(why) => {
                        ui.label("because");
                        if let Some(t) = cell(ui, ("rule-why", i), why, 170.0, marks) {
                            *why = t.trim().into();
                            out = Some(());
                        }
                    }
                }
                let r = ui.small_button("×").on_hover_text("no such rule");
                marks.push((format!("rule-out{i}"), r.rect));
                gone = r.clicked();
            });
            if gone {
                all.remove(i);
                return Some(all);
            }
        }
        ui.horizontal(|ui| {
            let name = (1..).map(|n| format!("Rule {n}")).find(|n| !all.iter().any(|r| r.name == *n)).unwrap_or_default();
            // something that changes nothing until it is written
            let p = self.doc.params.params.first().map_or("1", |p| p.name.as_str());
            let picked: Vec<FeatureId> = self.sel.iter().filter_map(|s| if let Sel::Feature(f) = s { Some(*f) } else { None }).collect();
            let of = if picked.is_empty() { self.doc.features.last().map(|f| f.id).into_iter().collect() } else { picked };
            let r = ui.add_enabled(!of.is_empty(), egui::Button::new("Features only while…")).on_hover_text("for the features selected in the timeline, or the last one");
            marks.push(("rule-only".into(), r.rect));
            if r.clicked() {
                all.push(Rule { name: name.clone(), when: format!("{p} == {p}"), then: Then::Only(of) });
                out = Some(());
            }
            let r = ui.button("Values never…").on_hover_text("a combination of values that must not be, with the reason");
            marks.push(("rule-never".into(), r.rect));
            if r.clicked() {
                all.push(Rule { name, when: format!("{p} != {p}"), then: Then::Refuse(String::new()) });
                out = Some(());
            }
        });
        ui.label(RichText::new("Write comparisons as length > 100 mm, and(a < b, n == 3), or(..), not(..). In any field, if(length > 100 mm, 5 mm, 3 mm) chooses a value.").weak().small());
        out.map(|()| all)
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

    /// Rules made and written by clicks: a feature that comes and goes with a size, and a size
    /// that may not be.
    #[test]
    fn rules_over_the_sizes() {
        let mut r = Run::new();
        r.a.apply(Command::SetParam { name: "side".into(), expr: "10 mm".into(), comment: String::new() });
        r.a.apply(Command::AddFeature { name: Some("Main".into()), kind: sized("side"), index: None });
        r.a.apply(Command::AddFeature { name: Some("Extra".into()), kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "5".into(), z: "5".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["100".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }, index: None });
        r.a.configs.open = true;
        (0..5).for_each(|_| r.frame(vec![]));
        assert!((volume(&mut r) - 1125.0).abs() < 1e-6);
        r.click("rule-only");
        (0..4).for_each(|_| r.frame(vec![]));
        // nothing changes until it says something
        assert!((volume(&mut r) - 1125.0).abs() < 1e-6 && r.a.doc.rules.len() == 1);
        write(&mut r, "config-rule-when-0", "side > 15 mm");
        assert!((volume(&mut r) - 1000.0).abs() < 1e-6, "{:?}", r.a.doc.rules);
        let side = |r: &mut Run, v: &str| { r.a.apply(Command::SetParam { name: "side".into(), expr: v.into(), comment: String::new() }); };
        side(&mut r, "20 mm");
        assert!((volume(&mut r) - 8125.0).abs() < 1e-6);
        r.click("rule-never");
        (0..4).for_each(|_| r.frame(vec![]));
        write(&mut r, "config-rule-when-1", "side >= 30 mm");
        write(&mut r, "config-rule-why-1", "the shelf is 300 wide");
        assert!(r.a.scene.as_ref().unwrap().ruled.refused.is_empty());
        // a value that is typed is told, a configuration that has it is refused
        side(&mut r, "30 mm");
        volume(&mut r);
        assert!(r.a.scene.as_ref().unwrap().ruled.refused[0].contains("the shelf is 300 wide"));
        r.a.apply(Command::CaptureConfiguration { name: "Wide".into() });
        side(&mut r, "20 mm");
        volume(&mut r);
        (0..4).for_each(|_| r.frame(vec![]));
        assert!(r.a.handle_rects.contains_key("config-against0"));
        r.click("config-use0");
        r.frame(vec![]);
        assert!((volume(&mut r) - 8125.0).abs() < 1e-6 && r.a.log.last().unwrap().0.contains("not allowed"), "{:?}", r.a.log.last());
        // what cannot be read is not taken
        write(&mut r, "config-rule-when-0", "side > 15 deg");
        assert!(r.a.log.last().unwrap().1 && r.a.doc.rules[0].when == "side > 15 mm");
        r.click("rule-out1");
        (r.frame(vec![]), r.frame(vec![]));
        r.click("config-use0");
        r.frame(vec![]);
        assert!((volume(&mut r) - 27125.0).abs() < 1e-6 && r.a.doc.rules.len() == 1);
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

    /// A lid on a hinge, shut in one row and open in the other: the joint has a column of its own, and what is typed there
    /// moves the lid when the row is in use.
    #[test]
    fn a_lid_that_is_open_or_shut() {
        let mut r = Run::new();
        let f = r.a.apply(Command::AddFeature { name: Some("Lid".into()), kind: sized("10"), index: None }).unwrap().feature.unwrap();
        let at = || JointOrigin::Point(["0".into(), "0".into(), "0".into()]);
        let hinge = r.a.apply(Command::AddFeature { name: Some("Hinge".into()), kind: FeatureKind::Joint { moving: BodyId(f, 0), on_moving: at(), target: at(), kind: JointKind::Revolute, angle: String::new(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: Default::default(), link: None, as_built: true, along: None }, index: None }).unwrap().feature.unwrap();
        r.a.apply(Command::CaptureConfiguration { name: "Shut".into() });
        let mut all = r.a.doc.configurations.clone();
        assert_eq!(all[0].joints, vec![(hinge, [String::new(), String::new()])]);
        all.push(Configuration { name: "Open".into(), ..all[0].clone() });
        r.a.set_configurations(all, None);
        r.a.configs.open = true;
        r.a.configs.more.insert(Column::Joint(hinge, JointMotion::Angle));
        (0..4).for_each(|_| r.frame(vec![]));
        let low = |r: &mut Run| {
            r.shown();
            r.a.scene.as_ref().unwrap().bodies[0].mesh.positions.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min)
        };
        let shut = low(&mut r);
        write(&mut r, &format!("config-{hinge}-angle-1"), "90 deg");
        assert!((low(&mut r) - shut).abs() < 1e-6, "the row is not in use");
        r.click("config-use1");
        r.frame(vec![]);
        // a cube from 0 to 10 a quarter turn round z: from -10 to 0
        assert!((low(&mut r) - shut + 10.0).abs() < 1e-4, "{} and {shut}", low(&mut r));
        write(&mut r, &format!("config-{hinge}-angle-1"), "5 mm");
        assert!(r.a.log.last().unwrap().1 && r.a.doc.configurations[1].joints[0].1[0] == "90 deg", "{:?}", r.a.log.last());
        // written and read again, and the joint taken out of the design
        let text = serde_json::to_string(&r.a.doc.configurations).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Configuration>>(&text).unwrap(), r.a.doc.configurations);
        r.click("config-use0");
        r.frame(vec![]);
        assert!((low(&mut r) - shut).abs() < 1e-6);
        r.a.apply(Command::DeleteFeatures { ids: vec![hinge], cascade: false }).unwrap();
        assert!(r.a.doc.configurations.iter().all(|c| c.joints.is_empty()));
    }
}
