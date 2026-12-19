//! Materials of the user's own: the window to make, change and delete them, and the lists that
//! offer them beside the library.

use super::*;
use construct_model::material::{self, Material};

#[derive(Default)]
pub struct MatsUi {
    open: bool,
    draft: Option<Draft>,
}

/// A material as typed.
struct Draft {
    /// The design's material it changes; empty: a new one.
    of: String,
    name: String,
    numbers: [String; 6],
    like: String,
}

/// Handle, label, unit, and how many of the unit make one of `Material`'s.
const NUMBERS: [(&str, &str, &str, f64); 6] = [
    ("density", "Density", "g/cm³", 1.0),
    ("youngs", "Stiffness (Young's modulus)", "MPa", 1.0),
    ("poisson", "Poisson's ratio", "", 1.0),
    ("strength", "Strength (yield)", "MPa", 1.0),
    ("conductivity", "Heat conductivity", "W/(m·K)", 1.0),
    ("expansion", "Heat expansion", "millionths per K", 1e6),
];

impl Draft {
    fn new(m: &Material, of: &str, name: &str) -> Self {
        let v = [m.density, m.youngs, m.poisson, m.yield_strength, m.conductivity, m.expansion];
        // the factor leaves digits of rounding behind; ten figures are more than any of these has
        let numbers = std::array::from_fn(|i| format!("{:.9e}", v[i] * NUMBERS[i].3).parse::<f64>().unwrap_or_default().to_string());
        Draft { of: of.into(), name: name.into(), numbers, like: if m.is_built_in() { m.name.to_string() } else { m.like.clone() } }
    }

    fn material(&self) -> Result<Material, String> {
        let mut v = [0.0; 6];
        for (i, t) in self.numbers.iter().enumerate() {
            v[i] = t.trim().parse::<f64>().map_err(|_| format!("{} is not a number: '{t}'", NUMBERS[i].1))? / NUMBERS[i].3;
        }
        let m = Material { name: self.name.trim().to_string().into(), density: v[0], youngs: v[1], poisson: v[2], yield_strength: v[3], conductivity: v[4], expansion: v[5], like: self.like.clone() };
        m.check()?;
        Ok(m)
    }
}

impl App {
    /// The materials to choose from: the design's own, those of the user's other designs, then
    /// the library.
    pub(super) fn materials(&self) -> Vec<Material> {
        let mut v = self.doc.materials.clone();
        v.extend(self.ui_cfg.materials.iter().filter(|m| self.doc.material(&m.name).is_none()).cloned());
        v.extend(material::LIBRARY.iter().cloned());
        v
    }

    /// Makes a body of a material, bringing it into the design if it is from another.
    pub(super) fn set_material(&mut self, body: BodyId, name: &str) {
        let mut cmds = Vec::new();
        if !name.is_empty()
            && self.doc.material(name).is_none()
            && let Some(m) = self.ui_cfg.materials.iter().find(|m| m.name == name)
        {
            cmds.push(Command::SetMaterial { name: String::new(), material: Some(m.clone()) });
        }
        cmds.push(Command::SetBodyMaterial { body, material: name.into() });
        match self.hist.apply_all(&mut self.doc, "Body material", &cmds) {
            Ok(_) => self.want += 1,
            Err(e) => self.error(e.to_string()),
        }
    }

    /// The button that opens the window.
    pub(super) fn materials_button(&mut self, ui: &mut egui::Ui) {
        let r = ui.small_button("My materials…").on_hover_text("make materials of your own, with their weight and strength");
        self.mark_handles(vec![("mats".into(), r.rect)]);
        if r.clicked() {
            self.mats.open = true;
        }
    }

    pub(super) fn materials_window(&mut self, ctx: &egui::Context) {
        if !self.mats.open {
            return;
        }
        let (mut open, mut marks) = (true, Vec::new());
        let mut draft = self.mats.draft.take();
        // what to do once the window is drawn: the design's material to change and what to, or
        // one to forget
        let (mut change, mut forget) = (None, None);
        egui::Window::new("My Materials").default_pos([260.0, 180.0]).default_width(380.0).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
            let own = self.doc.materials.clone();
            let others: Vec<Material> = self.ui_cfg.materials.iter().filter(|m| self.doc.material(&m.name).is_none()).cloned().collect();
            if own.is_empty() && others.is_empty() {
                ui.label(RichText::new("None yet. Start one from a material like it.").weak());
            }
            for m in &own {
                let r = ui.selectable_label(draft.as_ref().is_some_and(|d| d.of == m.name), format!("{}  ({} g/cm³)", m.name, m.density));
                marks.push((format!("mat-own-{}", m.name), r.rect));
                if r.clicked() {
                    draft = Some(Draft::new(m, &m.name, &m.name));
                }
            }
            if !others.is_empty() {
                ui.label(RichText::new("From your other designs").small().weak());
            }
            for m in &others {
                ui.horizontal(|ui| {
                    ui.label(format!("{}  ({} g/cm³)", m.name, m.density));
                    let r = ui.small_button("Bring in");
                    marks.push((format!("mat-bring-{}", m.name), r.rect));
                    if r.clicked() {
                        change = Some((String::new(), Some(m.clone())));
                    }
                    let r = ui.small_button("Forget").on_hover_text("take it off this list; designs that use it keep it");
                    marks.push((format!("mat-forget-{}", m.name), r.rect));
                    if r.clicked() {
                        forget = Some(m.name.clone());
                    }
                });
            }
            let r = egui::ComboBox::from_id_salt("mat-new").selected_text("New, starting from…").height(380.0).show_ui(ui, |ui| {
                for m in own.iter().chain(material::LIBRARY) {
                    let r = ui.selectable_label(false, m.name.as_ref());
                    marks.push((format!("mat-from-{}", m.name), r.rect));
                    if r.clicked() {
                        let called = |i: usize| if i == 1 { format!("My {}", m.name) } else { format!("My {} {i}", m.name) };
                        let name = (1..).map(called).find(|n| !own.iter().chain(&others).any(|o| o.name == *n)).unwrap_or_default();
                        draft = Some(Draft::new(m, "", &name));
                    }
                }
            });
            marks.push(("mat-new".into(), r.response.rect));
            let Some(d) = &mut draft else { return };
            ui.separator();
            egui::Grid::new("mat-fields").num_columns(3).show(ui, |ui| {
                ui.label("Name");
                marks.push(("mat-name".into(), ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(170.0)).rect));
                ui.end_row();
                for ((key, label, unit, _), text) in NUMBERS.iter().zip(&mut d.numbers) {
                    ui.label(*label);
                    marks.push((format!("mat-{key}"), ui.add(egui::TextEdit::singleline(text).desired_width(110.0)).rect));
                    ui.label(RichText::new(*unit).weak());
                    ui.end_row();
                }
                ui.label("Looks like");
                egui::ComboBox::from_id_salt("mat-like").selected_text(if d.like.is_empty() { "(plain)".to_string() } else { d.like.clone() }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.like, String::new(), "(plain)");
                    for m in material::LIBRARY {
                        ui.selectable_value(&mut d.like, m.name.to_string(), m.name.as_ref());
                    }
                });
                ui.end_row();
            });
            ui.label(RichText::new("Take the numbers from the supplier's sheet.").small().weak());
            let made = d.material().and_then(|m| if own.iter().any(|o| o.name != d.of && o.name.eq_ignore_ascii_case(&m.name)) { Err(format!("there is a material called {} already", m.name)) } else { Ok(m) });
            if let Err(e) = &made {
                ui.colored_label(Color32::from_rgb(255, 110, 90), e);
            }
            ui.horizontal(|ui| {
                let r = ui.add_enabled(made.is_ok(), egui::Button::new(if d.of.is_empty() { "Add" } else { "Save" }));
                marks.push(("mat-save".into(), r.rect));
                if r.clicked()
                    && let Ok(m) = made
                {
                    change = Some((d.of.clone(), Some(m)));
                }
                if !d.of.is_empty() {
                    let r = ui.button("Delete");
                    marks.push(("mat-delete".into(), r.rect));
                    if r.clicked() {
                        change = Some((d.of.clone(), None));
                    }
                }
            });
        });
        self.mark_handles(marks);
        if let Some(n) = forget {
            self.ui_cfg.materials.retain(|m| m.name != n);
            self.save_ui();
        }
        if let Some((name, material)) = change
            && self.apply(Command::SetMaterial { name: name.clone(), material: material.clone() }).is_some()
        {
            // kept for the next design under its name of now
            self.ui_cfg.materials.retain(|m| m.name != name && material.as_ref().is_none_or(|n| n.name != m.name));
            self.ui_cfg.materials.extend(material);
            self.save_ui();
            draft = None;
        }
        self.mats.open = open;
        self.mats.draft = draft.filter(|_| open);
    }
}
