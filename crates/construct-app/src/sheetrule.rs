//! The sheet metal rule window: pick a rule for the design, change it, keep your own.

use super::*;
use construct_model::sheetmetal::{SheetRule, library};
use construct_params::Dim;

#[derive(Default)]
pub(crate) struct RuleUi {
    pub open: bool,
    /// The rule as typed, not yet used.
    draft: Option<SheetRule>,
}

impl App {
    pub(crate) fn rule_window(&mut self, ctx: &egui::Context) {
        if !self.rule_ui.open {
            return;
        }
        let now = self.doc.sheet_rule.clone().unwrap_or_default();
        let mut draft = self.rule_ui.draft.clone().unwrap_or_else(|| now.clone());
        let (mut open, mut apply, mut keep, mut drop) = (true, None, false, None);
        let mut marks = Vec::new();
        let scene = self.scene.clone();
        egui::Window::new("Sheet metal rule").open(&mut open).collapsible(false).resizable(false).default_pos([240.0, 150.0]).show(ctx, |ui| {
            ui.set_max_width(330.0);
            ui.label("Flanges, bends and flat patterns use this rule wherever their own field is left blank.");
            ui.add_space(4.0);
            ui.strong("Rules");
            for (i, (r, own)) in library().into_iter().map(|r| (r, false)).chain(self.ui_cfg.sheet_rules.iter().cloned().map(|r| (r, true))).enumerate() {
                ui.horizontal(|ui| {
                    let b = ui.selectable_label(r == now, &r.name).on_hover_text(format!("thickness {}, bend radius {}, K-factor {}", r.thickness, r.bend_radius, r.k_factor));
                    marks.push((format!("rule{i}"), b.rect));
                    if b.clicked() {
                        apply = Some(r.clone());
                    }
                    if own && ui.button("×").on_hover_text("delete from your rules; designs keep theirs").clicked() {
                        drop = Some(r.name.clone());
                    }
                });
            }
            ui.separator();
            ui.strong("This design");
            let mut good = !draft.name.trim().is_empty();
            egui::Grid::new("sheet-rule").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Name");
                marks.push(("rule-name".into(), ui.add_sized([150.0, 20.0], egui::TextEdit::singleline(&mut draft.name)).rect));
                ui.end_row();
                for (l, t, dim, key) in [
                    ("Thickness", &mut draft.thickness, Dim::LENGTH, "rule-thickness"),
                    ("Bend radius (inner)", &mut draft.bend_radius, Dim::LENGTH, "rule-radius"),
                    ("K-factor", &mut draft.k_factor, Dim::NONE, "rule-k"),
                ] {
                    ui.label(l);
                    marks.push((key.into(), ui.add_sized([150.0, 20.0], egui::TextEdit::singleline(t)).rect));
                    match scene.as_ref().map(|s| s.params.eval_field(t, dim)) {
                        Some(Ok(v)) => {
                            let fine = match key { "rule-k" => (0.0..=1.0).contains(&v), "rule-radius" => v >= 0.0, _ => v > 0.0 };
                            good &= fine;
                            if !fine {
                                ui.label("!").on_hover_text("the thickness must be positive, the radius not negative, the K-factor between 0 and 1");
                            }
                        }
                        Some(Err(e)) => {
                            good = false;
                            ui.label("!").on_hover_text(e.to_string());
                        }
                        None => {}
                    }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                let b = ui.add_enabled(good && draft != now, egui::Button::new("Use these values"));
                marks.push(("rule-apply".into(), b.rect));
                if b.clicked() {
                    apply = Some(draft.clone());
                }
                let b = ui.add_enabled(good, egui::Button::new("Add to my rules"));
                marks.push(("rule-keep".into(), b.rect));
                keep = b.clicked();
            });
            ui.label(RichText::new("The radii and K-factors listed are usual starting values; test bends decide.").weak().small());
        });
        self.mark_handles(marks);
        self.rule_ui.draft = (draft != now).then(|| draft.clone());
        if keep {
            if library().iter().any(|r| r.name == draft.name) {
                self.error("Give your rule a name of its own.");
            } else {
                match self.ui_cfg.sheet_rules.iter_mut().find(|r| r.name == draft.name) {
                    Some(r) => *r = draft,
                    None => self.ui_cfg.sheet_rules.push(draft),
                }
                self.save_ui();
            }
        }
        if let Some(n) = drop {
            self.ui_cfg.sheet_rules.retain(|r| r.name != n);
            self.save_ui();
        }
        if let Some(r) = apply {
            self.rule_ui.draft = None;
            self.apply(Command::SetSheetRule { rule: Some(r) });
        }
        self.rule_ui.open = open;
        if !open {
            self.rule_ui.draft = None;
        }
    }
}

/// Convert to Sheet Metal: what was found out about the solid, and the rule to use.
pub(crate) struct ConvertUi {
    face: FaceRef,
    found: Option<Result<construct_model::engine::SheetCheck, String>>,
    rule: String,
    matching: bool,
}

impl App {
    /// Asks how thick the body is at a face; the window opens with the answer still to come.
    pub(super) fn convert_to_sheet(&mut self, face: FaceRef) {
        self.worker.send(Job::Sheet { doc: Box::new(self.shown_doc()), face: face.clone() });
        self.convert = Some(ConvertUi { face, found: None, rule: self.doc.sheet_rule.clone().unwrap_or_default().name, matching: false });
    }

    pub(super) fn sheet_checked(&mut self, face: FaceRef, r: Result<construct_model::engine::SheetCheck, String>) {
        if let Some(c) = self.convert.as_mut().filter(|c| c.face == face) {
            c.found = Some(r);
        }
    }

    pub(super) fn convert_window(&mut self, ctx: &egui::Context) {
        let Some(mut c) = self.convert.take() else { return };
        let (mut open, mut done, mut marks) = (true, None, Vec::new());
        let params = self.scene.as_ref().map(|s| s.params.clone());
        let mm = |r: &SheetRule| params.as_ref().and_then(|p| p.eval_field(&r.thickness, Dim::LENGTH).ok());
        let mut rules: Vec<SheetRule> = self.doc.sheet_rule.iter().cloned().collect();
        for r in library().into_iter().chain(self.ui_cfg.sheet_rules.iter().cloned()) {
            if !rules.contains(&r) {
                rules.push(r);
            }
        }
        egui::Window::new("Convert to Sheet Metal").open(&mut open).collapsible(false).resizable(false).default_pos([240.0, 150.0]).show(ctx, |ui| {
            ui.set_max_width(330.0);
            ui.label(format!("Face: {}", c.face.name));
            let t = match &c.found {
                None => {
                    ui.label("Measuring…");
                    return;
                }
                Some(Err(e)) => {
                    ui.colored_label(Color32::from_rgb(240, 120, 90), e);
                    return;
                }
                Some(Ok(s)) => {
                    ui.horizontal(|ui| {
                        ui.label("Thickness (found):");
                        ui.strong(self.len_text(s.thickness));
                    });
                    match &s.flat {
                        Ok(0) => ui.label("It is a flat sheet."),
                        Ok(n) => ui.label(format!("It can be laid flat: {n} bend{}.", if *n == 1 { "" } else { "s" })),
                        Err(e) => ui.colored_label(Color32::from_rgb(235, 180, 80), format!("It cannot be laid flat as it is: {e}")),
                    };
                    s.thickness
                }
            };
            ui.separator();
            ui.strong("Bend radius and K-factor from the rule");
            let r = ui.checkbox(&mut c.matching, "Only rules of this thickness");
            marks.push(("convert-matching".to_string(), r.rect));
            for (i, r) in rules.iter().enumerate() {
                let same = mm(r).is_some_and(|w| (w - t).abs() < 1e-6);
                if c.matching && !same {
                    continue;
                }
                let b = ui.selectable_label(c.rule == r.name, &r.name).on_hover_text(format!("thickness {}, bend radius {}, K-factor {}", r.thickness, r.bend_radius, r.k_factor));
                marks.push((format!("convert-rule{i}"), b.rect));
                if b.clicked() {
                    c.rule = r.name.clone();
                }
            }
            if c.matching && !rules.iter().any(|r| mm(r).is_some_and(|w| (w - t).abs() < 1e-6)) {
                ui.label("None is. Untick the box to start from another: its thickness is replaced.");
            }
            ui.add_space(4.0);
            let pick = rules.iter().find(|r| r.name == c.rule && (!c.matching || mm(r).is_some_and(|w| (w - t).abs() < 1e-6)));
            let b = ui.add_enabled(pick.is_some(), egui::Button::new("OK")).on_hover_text("the design's sheet metal tools use this thickness from now on");
            marks.push(("convert-ok".into(), b.rect));
            if b.clicked() {
                done = pick.map(|r| r.with_thickness(mm(r), t));
            }
        });
        self.mark_handles(marks);
        if let Some(r) = done {
            self.info(format!("Sheet metal rule: {}, {} thick.", r.name, r.thickness));
            if self.doc.sheet_rule.as_ref() != Some(&r) {
                self.rule_ui.draft = None;
                self.apply(Command::SetSheetRule { rule: Some(r) });
            }
        } else if open {
            self.convert = Some(c);
        }
    }
}
