//! Custom features: a script that is part of the design, and its dialog.

use super::*;
use construct_script::Script;

type Read = Arc<Result<Script, String>>;

/// What was clicked in the dialog besides values.
#[derive(Default)]
pub(super) struct Asked {
    pub allow: bool,
    /// The script into the Script window, or from there.
    pub show: bool,
    pub take: bool,
}

impl App {
    /// The script in the Script window as a feature of the design. It is the user's own doing, so
    /// it may run.
    pub(super) fn script_as_feature(&mut self) {
        if self.sketch.is_some() || self.dialog.is_some() {
            self.error("Finish the current command first.");
            return;
        }
        let Some((script, values)) = self.script.as_feature() else { return };
        self.allow_script(&script.text);
        self.open_dialog(FeatureKind::Custom { name: script.name, script: script.text, values, on: PlaneRef::Origin(OriginPlane::XY), op: BodyOp::NewBody, targets: vec![] }, Field::None);
    }

    /// Lets a script run in features, from now on and in every design.
    pub(super) fn allow_script(&mut self, text: &str) {
        construct_script::allow(text);
        let all = &mut self.ui_cfg.allowed_scripts;
        if !all.iter().any(|t| t == text) {
            // the ones allowed long ago ask again
            if all.len() >= 200 {
                all.remove(0);
            }
            all.push(text.into());
            self.save_ui();
        }
        self.want += 1;
    }
}

/// The dialog's part: the inputs the script asks for, and whether it may run.
pub(super) fn ui(ui: &mut egui::Ui, kind: &mut FeatureKind, sc: Option<&Scene>, window: Option<&str>, asked: &mut Asked, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let FeatureKind::Custom { name, script, values, .. } = kind else { return false };
    let mut changed = false;
    let key = egui::Id::unique(("custom-script", &*script));
    let read: Read = ui.data(|d| d.get_temp(key)).unwrap_or_else(|| {
        let r: Read = Arc::new(Script::parse(script, name));
        ui.data_mut(|d| d.insert_temp(key, r.clone()));
        r
    });
    if !construct_script::allowed(script) {
        ui.colored_label(Color32::from_rgb(255, 200, 90), "This script came with the design. It has no way to your files or the network, but look at it before you let it run.");
        let r = ui.button("Let this script run");
        marks.push(("custom-allow".into(), r.rect));
        asked.allow = r.clicked();
    }
    match &*read {
        Err(e) => drop(ui.colored_label(Color32::from_rgb(255, 110, 100), e)),
        Ok(s) => {
            if !s.about.is_empty() {
                ui.label(&s.about);
            }
            // those of an older text of the script go, new ones come with what they start with
            let wanted: Vec<(String, String)> = s.inputs.iter().map(|i| values.iter().find(|v| v.0 == i.name).cloned().unwrap_or_else(|| (i.name.clone(), i.default.clone()))).collect();
            if wanted != *values {
                *values = wanted;
                changed = true;
            }
            for (i, v) in s.inputs.iter().zip(values.iter_mut()) {
                ui.horizontal(|ui| {
                    ui.label(if i.label.is_empty() { &i.name } else { &i.label });
                    let r = ui.add(egui::TextEdit::singleline(&mut v.1).desired_width(120.0));
                    marks.push((format!("custom-{}", i.name), r.rect));
                    changed |= r.changed();
                    // plain words have no value, and need none
                    if let Some((sc, e)) = sc.zip(construct_params::Expr::parse(&v.1).ok().filter(|e| !e.references().is_empty()))
                        && let Ok(q) = e.eval(&|n| sc.params.get(n))
                    {
                        ui.weak(format!("= {}", q.display(Default::default())));
                    }
                });
            }
        }
    }
    egui::CollapsingHeader::new("The script").show(ui, |ui| {
        egui::ScrollArea::both().max_height(180.0).show(ui, |ui| ui.add(egui::Label::new(RichText::new(&*script).monospace().small()).extend()));
        ui.horizontal(|ui| {
            asked.show = ui.button("Open in the Script window").clicked();
            if window.is_some_and(|t| t != script) {
                asked.take = ui.button("Take the one from there").clicked();
            }
        });
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    const POSTS: &str = "// name: Posts\n// input count = 2 : How many\n// input tall = 10 mm : How tall\nfor i in 0..value(count).to_int() { block(5, 5, value(tall), [i * 10, 0, 0]); }\n";

    fn volume(r: &mut Run) -> f64 {
        r.shown();
        let s = r.a.scene.as_ref().unwrap();
        s.bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum()
    }

    /// A script becomes a step that follows its parameters; one that came with a file waits.
    #[test]
    fn a_script_is_a_feature() {
        let mut r = Run::new();
        r.a.apply(Command::SetParam { name: "high".into(), expr: "20 mm".into(), comment: String::new() });
        r.a.script.put(POSTS.into(), None);
        (0..4).for_each(|_| r.frame(vec![]));
        r.click("script-feature");
        (0..4).for_each(|_| r.frame(vec![]));
        r.a.script.open = false;
        assert!((volume(&mut r) - 500.0).abs() < 1e-6, "{:?}", r.a.scene.as_ref().unwrap().status);
        (0..4).for_each(|_| r.frame(vec![]));
        r.click("custom-tall");
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        r.frame(vec![egui::Event::Text("high".into())]);
        assert!((volume(&mut r) - 1000.0).abs() < 1e-6, "{:?}", r.a.scene.as_ref().unwrap().status);
        r.key(egui::Key::Enter, Default::default());
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        assert!(r.a.dialog.is_none() && r.a.doc.features.len() == 1);
        r.a.apply(Command::SetParam { name: "high".into(), expr: "30 mm".into(), comment: String::new() });
        assert!((volume(&mut r) - 1500.0).abs() < 1e-6);

        // the same with another text, as from a file
        let FeatureKind::Custom { name, values, on, op, targets, .. } = r.a.doc.features[0].kind.clone() else { panic!() };
        let script = format!("{POSTS}// from elsewhere\n");
        let id = r.a.doc.features[0].id;
        r.a.apply(Command::EditFeature { id, kind: FeatureKind::Custom { name, script, values, on, op, targets } });
        assert_eq!(volume(&mut r), 0.0);
        assert!(r.a.scene.as_ref().unwrap().status[&id].errors[0].contains("allow"), "{:?}", r.a.scene.as_ref().unwrap().status);
        r.a.edit_feature(id);
        (0..4).for_each(|_| r.frame(vec![]));
        r.click("custom-allow");
        assert!((volume(&mut r) - 1500.0).abs() < 1e-6, "{:?}", r.a.scene.as_ref().unwrap().status);
    }
}
