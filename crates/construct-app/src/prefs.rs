//! The preferences window. Every change is applied and saved at once.
use crate::app::App;
use construct_params::LengthUnit;
use eframe::egui::{self, RichText};

const SCALES: [f32; 8] = [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

impl App {
    pub(crate) fn prefs_window(&mut self, ctx: &egui::Context) {
        let scale = self.ui_cfg.safe_scale();
        if scale != self.scale_set {
            self.scale_set = scale;
            ctx.set_zoom_factor(scale);
        }
        if !self.prefs {
            return;
        }
        let before = self.ui_cfg.clone();
        let mut open = true;
        let mut marks = Vec::new();
        let c = &mut self.ui_cfg;
        let shown = egui::Window::new("Preferences").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            egui::Grid::new("prefs").num_columns(2).spacing([18.0, 10.0]).show(ui, |ui| {
                ui.label("Mouse");
                ui.vertical(|ui| {
                    for (pans, label, key) in [(false, "Middle drag orbits, Shift+middle pans", "pref-orbit"), (true, "Middle drag pans, Shift+middle orbits (Fusion)", "pref-pan")] {
                        let r = ui.radio_value(&mut c.middle_pans, pans, label);
                        marks.push((key.to_string(), r.rect));
                    }
                });
                ui.end_row();
                ui.label("Wheel");
                ui.vertical(|ui| {
                    let r = ui.checkbox(&mut c.zoom_reversed, "Zoom the other way");
                    marks.push(("pref-reverse".into(), r.rect));
                    ui.add(egui::Slider::new(&mut c.zoom_speed, 0.25..=3.0).fixed_decimals(2).text("speed"));
                });
                ui.end_row();
                ui.label("Size of text and buttons");
                ui.horizontal(|ui| {
                    for s in SCALES {
                        let r = ui.selectable_label(c.scale == s, format!("{:.0}%", s * 100.0));
                        marks.push((format!("pref-scale{:.0}", s * 100.0), r.rect));
                        if r.clicked() {
                            c.scale = s;
                        }
                    }
                });
                ui.end_row();
                ui.label("Background");
                ui.horizontal(|ui| {
                    for (i, l) in ["Dark studio", "Light studio", "Flat"].iter().enumerate() {
                        ui.selectable_value(&mut c.background, i as u8, *l);
                    }
                });
                ui.end_row();
                ui.label("New designs use");
                ui.horizontal(|ui| {
                    for u in LengthUnit::ALL {
                        let r = ui.selectable_value(&mut c.new_units, u, u.symbol());
                        marks.push((format!("pref-{}", u.symbol()), r.rect));
                    }
                });
                ui.end_row();
                ui.label("Recovery copy of unsaved work");
                let r = ui.add(egui::DragValue::new(&mut c.recovery_minutes).range(1..=60).prefix("every ").suffix(" min"));
                marks.push(("pref-recovery".into(), r.rect));
                ui.end_row();
                ui.label("Updates");
                let r = ui.checkbox(&mut c.look_for_updates, "Look for a newer version at the start").on_hover_text("Asks GitHub for the number of the newest version. Nothing about you or your designs is sent, and nothing is downloaded before you say so.");
                marks.push(("pref-updates".into(), r.rect));
                ui.end_row();
            });
            ui.separator();
            ui.horizontal(|ui| {
                let r = ui.button("Put these back to normal");
                marks.push(("pref-reset".into(), r.rect));
                if r.clicked() {
                    c.reset_prefs();
                }
                ui.label(RichText::new("Changes are kept at once.").weak());
            });
        });
        if let Some(r) = shown {
            marks.push(("pref-close".into(), egui::Rect::from_center_size(r.response.rect.right_top() + egui::vec2(-20.0, 20.0), egui::Vec2::ZERO)));
        }
        self.mark_handles(marks);
        self.prefs = open;
        // a slider being dragged is saved when it is let go
        if self.ui_cfg != before {
            self.prefs_changed = true;
        }
        if self.prefs_changed && !ctx.input(|i| i.pointer.any_down()) {
            self.prefs_changed = false;
            self.save_ui();
        }
    }
}
