//! The lights of a render besides the sun, in the Render workspace.

use super::*;
use construct_model::rendering::{LIGHTS, Light};

pub(super) fn lights_ui(ui: &mut egui::Ui, all: &mut Vec<Light>, rects: &mut std::collections::HashMap<String, egui::Rect>) {
    let mut drop = None;
    let edits = egui::SliderClamping::Edits;
    for (i, l) in all.iter_mut().enumerate() {
        ui.push_id(("light", i), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Light {}", i + 1)).strong());
                ui.color_edit_button_srgb(&mut l.color);
                let r = ui.button("×").on_hover_text("delete");
                rects.insert(format!("light-delete{i}"), r.rect);
                if r.clicked() {
                    drop = Some(i);
                }
            });
            ui.add(egui::Slider::new(&mut l.azimuth, -180.0..=180.0).clamping(edits).text("Direction °"));
            ui.add(egui::Slider::new(&mut l.elevation, 0.0..=90.0).clamping(edits).text("Height °"));
            ui.add(egui::Slider::new(&mut l.distance, 0.6..=5.0).clamping(edits).text("Distance")).on_hover_text("from the middle of the model, as a part of its diagonal");
            ui.add(egui::Slider::new(&mut l.radius, 0.0..=0.5).clamping(edits).text("Size")).on_hover_text("larger gives softer shadows; a part of the model's diagonal");
            let r = ui.add(egui::Slider::new(&mut l.strength, 0.0..=8.0).clamping(edits).text("Brightness")).on_hover_text("at the middle of the model, on the scale of the sun's");
            rects.insert(format!("light-strength{i}"), r.rect);
        });
    }
    if let Some(i) = drop {
        all.remove(i);
    }
    let r = ui.add_enabled(all.len() < LIGHTS, egui::Button::new("Add a light")).on_hover_text("a round light beside the model; you see what it lights, not the light");
    rects.insert("light-add".into(), r.rect);
    if r.clicked() {
        // each from another side
        let azimuth = [30.0, 150.0, -60.0, -150.0][all.len().min(3)];
        all.push(Light { azimuth, ..Default::default() });
    }
}
