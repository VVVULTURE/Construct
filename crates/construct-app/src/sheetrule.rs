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
