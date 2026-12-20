//! Properties of a body in the inspector: names and values the user gives it, for the parts list.

use super::*;
use construct_model::Property;

#[derive(Default)]
pub struct PropsUi {
    body: Option<BodyId>,
    /// What the rows were made from, to see when the design changed under them.
    from: Vec<Property>,
    /// The rows as typed, with any still empty.
    rows: Vec<Property>,
}

/// Rows of name, value and whether the parts list shows it, and a button for another. True
/// when something is settled rather than still being typed.
pub(super) fn property_rows(ui: &mut egui::Ui, rows: &mut Vec<Property>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let (mut done, mut drop) = (false, None);
    // the fields share what the tick box and the button leave
    let wide = ((ui.available_width() - 2.0 * ui.spacing().interact_size.x - 4.0 * ui.spacing().item_spacing.x) / 2.0).max(60.0);
    for (i, r) in rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let name = ui.add(egui::TextEdit::singleline(&mut r.name).hint_text("name").desired_width(wide));
            let value = ui.add(egui::TextEdit::singleline(&mut r.value).hint_text("value").desired_width(wide));
            let listed = ui.checkbox(&mut r.listed, "").on_hover_text("show it in the parts list");
            let x = ui.small_button("×").on_hover_text("remove this property");
            done |= name.lost_focus() || value.lost_focus() || listed.changed();
            if x.clicked() {
                drop = Some(i);
            }
            for (k, r) in [("name", name), ("value", value), ("listed", listed), ("remove", x)] {
                marks.push((format!("prop-{k}{i}"), r.rect));
            }
        });
    }
    if let Some(i) = drop {
        rows.remove(i);
        done = true;
    }
    let add = ui.small_button("Add property").on_hover_text("such as a vendor, a finish or a part number");
    marks.push(("prop-add".into(), add.rect));
    if add.clicked() {
        rows.push(Property::default());
    }
    done
}

/// The rows that have a name; one without is still being typed.
pub(super) fn named(rows: &[Property]) -> Vec<Property> {
    rows.iter().filter(|r| !r.name.trim().is_empty()).cloned().collect()
}

impl App {
    pub(super) fn props_ui(&mut self, ui: &mut egui::Ui, body: BodyId) {
        let now = self.doc.body_properties.get(&body).cloned().unwrap_or_default();
        let p = &mut self.props;
        if p.body != Some(body) || p.from != now {
            *p = PropsUi { body: Some(body), from: now.clone(), rows: now };
        }
        let mut marks: Vec<(String, egui::Rect)> = Vec::new();
        ui.label(RichText::new("Properties").strong());
        let done = property_rows(ui, &mut p.rows, &mut marks);
        let named = named(&p.rows);
        let wrong = construct_model::check_properties(&named).err();
        if let Some(e) = &wrong {
            ui.colored_label(Color32::from_rgb(255, 110, 90), e);
        }
        if done && wrong.is_none() && named != p.from {
            p.from = named.clone();
            self.apply(Command::SetBodyProperties { body, properties: named });
        }
        self.mark_handles(marks);
    }
}
