//! The components in the browser: a tree to make, fill, nest, name and hide them in.

use super::*;
use construct_model::component::{self, Component};

/// The window that names a component.
pub struct Naming {
    of: String,
    name: String,
    part_number: String,
    properties: Vec<construct_model::Property>,
}

/// Some bodies shown alone for a while, without a change to the design.
#[derive(Default)]
pub struct Isolated {
    only: std::collections::BTreeSet<BodyId>,
    /// Everything else there was then. Bodies made since stay in sight.
    others: std::collections::BTreeSet<BodyId>,
}

impl Isolated {
    pub(super) fn new(only: &[BodyId], all: impl Iterator<Item = BodyId>) -> Isolated {
        let only: std::collections::BTreeSet<BodyId> = only.iter().copied().collect();
        Isolated { others: all.filter(|b| !only.contains(b)).collect(), only }
    }

    /// The hidden bodies as they are for now.
    pub(super) fn over(&self, hidden: &mut std::collections::BTreeSet<BodyId>) {
        hidden.retain(|b| !self.only.contains(b));
        hidden.extend(&self.others);
    }

    /// Shows or hides a body for as long as this lasts; false for one it doesn't know.
    fn show(&mut self, b: BodyId, visible: bool) -> bool {
        let known = self.only.remove(&b) | self.others.remove(&b);
        if known {
            if visible { self.only.insert(b) } else { self.others.insert(b) };
        }
        known
    }
}

/// What a component's origin calls its planes, by their number less 1.
pub(super) const ORIGIN_PLANES: [&str; 3] = ["XY", "XZ", "YZ"];
/// What marks the component that is worked in.
const HERE: Color32 = Color32::from_rgb(110, 180, 255);

/// The feature with the planes and axes of a component's origin in place of the design's.
fn from_origin(kind: FeatureKind, o: FeatureId) -> FeatureKind {
    fn go(v: &mut serde_json::Value, o: FeatureId) {
        use serde_json::Value;
        if let Value::Object(m) = v
            && m.len() == 1
            && let Some(Value::String(which)) = m.get("Origin")
            && let Some(n) = ORIGIN_PLANES.iter().position(|p| p == which).or_else(|| ["X", "Y", "Z"].iter().position(|a| a == which))
        {
            *v = serde_json::json!({ "Copy": [o, n + 1] });
            return;
        }
        match v {
            Value::Object(m) => m.values_mut().for_each(|v| go(v, o)),
            Value::Array(a) => a.iter_mut().for_each(|v| go(v, o)),
            _ => {}
        }
    }
    let Ok(mut v) = serde_json::to_value(&kind) else { return kind };
    go(&mut v, o);
    serde_json::from_value(v).unwrap_or(kind)
}

/// What was chosen in the tree, done once it is drawn.
enum Act {
    New { parent: String, bodies: Vec<BodyId> },
    Put(Vec<BodyId>, String),
    Into { name: String, parent: String },
    Name(String),
    Dissolve(String),
    Again(String),
    Pattern(String),
    Mirror(String),
    /// Work in a component, or in none.
    Activate(Option<String>),
    Ground(String, bool),
    GiveOrigin(String),
    /// Its own design, in a window of its own.
    Open(std::path::PathBuf),
    /// Its own design here, with the rest round it.
    InPlace(String, std::path::PathBuf),
    EditOrigin(FeatureId),
    /// A plane of a component's origin, by its number.
    Plane(FeatureId, u32),
    /// The point of a component's origin.
    Point(FeatureId),
    Shown(FeatureId, bool),
    Show(Vec<BodyId>, bool),
    Isolate(Vec<BodyId>),
    ShowAll,
    Select(Vec<BodyId>, bool),
}

#[derive(Default)]
struct Tree {
    acts: Vec<Act>,
    marks: Vec<(String, egui::Rect)>,
    /// Whether rows out of sight are left out.
    skip: bool,
    /// Where each body is in the scene.
    at: std::collections::HashMap<BodyId, usize>,
}

impl Tree {
    fn item(&mut self, ui: &mut egui::Ui, key: &str, text: &str, act: Act) {
        let r = ui.button(text);
        self.marks.push((format!("comp-{key}"), r.rect));
        if r.clicked() {
            self.acts.push(act);
            ui.close();
        }
    }

    fn isolate(&mut self, ui: &mut egui::Ui, on: bool, these: &[BodyId]) {
        self.item(ui, "isolate", "Isolate", Act::Isolate(these.to_vec()));
        if on {
            self.item(ui, "show-all", "Unisolate", Act::ShowAll);
        }
    }
}

impl App {
    /// The component tree, then the bodies in none.
    pub(super) fn components_ui(&mut self, ui: &mut egui::Ui, s: &Scene) {
        let mut t = Tree { skip: may_skip(ui), at: s.bodies.iter().enumerate().map(|(i, b)| (b.id, i)).collect(), ..Default::default() };
        let scale = ui.ctx().pixels_per_point();
        // names long gone need not be kept
        if self.row_sizes.0 != scale || self.row_sizes.1.len() > 2 * s.bodies.len() + 100 {
            self.row_sizes = (scale, Default::default());
        }
        let all = self.doc.components.clone();
        if self.isolated.is_some() {
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(240, 200, 90), "Isolated");
                t.item(ui, "unisolate", "Unisolate", Act::ShowAll);
            });
        }
        if let Some(c) = self.working_in().map(|c| c.name.clone()) {
            ui.horizontal(|ui| {
                ui.colored_label(HERE, format!("Working in {c}"));
                t.item(ui, "back", "Back to the Design", Act::Activate(None));
            });
        }
        if !all.is_empty() {
            egui::CollapsingHeader::new(format!("Components ({})", all.len())).id_salt("components").default_open(true).show(ui, |ui| {
                for c in all.iter().filter(|c| c.parent.is_empty()) {
                    self.component_row(ui, s, &all, c, 0, &mut t);
                }
            });
        }
        let housed: std::collections::HashSet<BodyId> = all.iter().flat_map(|c| c.bodies.iter().copied()).collect();
        let loose: Vec<&SceneBody> = s.bodies.iter().filter(|b| !housed.contains(&b.id)).collect();
        if !loose.is_empty() || all.is_empty() {
            egui::CollapsingHeader::new(format!("Bodies ({})", loose.len())).id_salt("bodies").default_open(true).show(ui, |ui| {
                for b in loose {
                    self.body_row(ui, &all, b, &mut t);
                }
            });
        }
        self.mark_handles(t.marks);
        for a in t.acts {
            self.component_act(a);
        }
    }

    fn component_row(&mut self, ui: &mut egui::Ui, s: &Scene, all: &[Component], c: &Component, depth: usize, t: &mut Tree) {
        // a damaged file could hold a loop; the command refuses one
        if depth > all.len() {
            return;
        }
        let within = component::with_parts(all, &c.name);
        let bodies: Vec<BodyId> = within.iter().flat_map(|c| c.bodies.iter().copied()).filter(|b| t.at.contains_key(b)).collect();
        let id = ui.make_persistent_id(("component", &c.name));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
            .show_header(ui, |ui| {
                let mut vis = bodies.is_empty() || bodies.iter().any(|b| t.at.get(b).is_some_and(|i| s.bodies[*i].visible));
                let r = eye_toggle(ui, &mut vis);
                t.marks.push((format!("comp-eye-{}", c.name), r.rect));
                if r.changed() {
                    t.acts.push(Act::Show(bodies.clone(), vis));
                }
                small_icon(ui, "component");
                let on = !bodies.is_empty() && bodies.iter().all(|b| self.sel.contains(&Sel::Body(*b)));
                let tip = if c.part_number.is_empty() { "right-click for more".to_string() } else { format!("part number {} · right-click for more", c.part_number) };
                let here = self.active.is_some() && self.active == c.origin;
                let (dot, r) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
                let colour = if here { HERE } else if r.hovered() { Color32::LIGHT_GRAY } else { Color32::from_gray(110) };
                ui.painter().circle_stroke(dot.center(), 5.0, egui::Stroke::new(1.2, colour));
                if here {
                    ui.painter().circle_filled(dot.center(), 2.8, colour);
                }
                t.marks.push((format!("comp-active-{}", c.name), dot));
                if r.on_hover_text(if here { "Back to the design" } else { "Work in this component: what you make next belongs to it" }).clicked() {
                    t.acts.push(Act::Activate((!here).then(|| c.name.clone())));
                }
                let name = RichText::new(&c.name);
                let r = ui.selectable_label(on, if here { name.color(HERE) } else { name }).on_hover_text(tip);
                t.marks.push((format!("comp-{}", c.name), r.rect));
                if c.grounded {
                    ui.label(RichText::new("grounded").small().weak()).on_hover_text("Nothing moves it");
                }
                if r.double_clicked() {
                    t.acts.push(Act::Name(c.name.clone()));
                } else if r.clicked() {
                    t.acts.push(Act::Select(bodies.clone(), ui.input(|i| i.modifiers.shift)));
                }
                r.context_menu(|ui| {
                    if here {
                        t.item(ui, "deactivate", "Back to the Design", Act::Activate(None));
                    } else {
                        t.item(ui, "activate", "Activate", Act::Activate(Some(c.name.clone())));
                    }
                    t.item(ui, "ground", if c.grounded { "Unground" } else { "Ground" }, Act::Ground(c.name.clone(), !c.grounded));
                    if c.origin.is_none() {
                        t.item(ui, "origin", "Give It an Origin…", Act::GiveOrigin(c.name.clone()));
                    }
                    if let Some(source) = self.doc.features.iter().filter(|f| c.origin.is_some() && f.home == c.origin).find_map(|f| if let FeatureKind::Insert { source, .. } = &f.kind { Some(source) } else { None }) {
                        match construct_io::may_look(self.path.as_deref(), source).then(|| construct_io::find_source(self.path.as_deref(), source)).flatten() {
                            Some(p) => {
                                t.item(ui, "in-place", "Edit In Place", Act::InPlace(c.name.clone(), p.clone()));
                                t.item(ui, "open", "Open Its Design", Act::Open(p));
                            }
                            None => drop(ui.add_enabled(false, egui::Button::new("Open Its Design")).on_disabled_hover_text(format!("{source} was not found, or is on another computer"))),
                        }
                    }
                    ui.separator();
                    let chosen = self.sel_bodies();
                    let others: Vec<BodyId> = chosen.into_iter().filter(|b| !c.bodies.contains(b)).collect();
                    t.item(ui, "new-in", "New Component Inside", Act::New { parent: c.name.clone(), bodies: vec![] });
                    if !others.is_empty() {
                        let text = format!("Move {} Selected {} Here", others.len(), if others.len() == 1 { "Body" } else { "Bodies" });
                        t.item(ui, "put", &text, Act::Put(others, c.name.clone()));
                    }
                    let places: Vec<&Component> = all.iter().filter(|p| p.name != c.parent && !within.iter().any(|w| w.name == p.name)).collect();
                    if !c.parent.is_empty() || !places.is_empty() {
                        let r = ui.menu_button("Move Into", |ui| {
                            if !c.parent.is_empty() {
                                t.item(ui, "into-top", "(the design)", Act::Into { name: c.name.clone(), parent: String::new() });
                            }
                            for p in places {
                                t.item(ui, &format!("into-{}", p.name), &p.name, Act::Into { name: c.name.clone(), parent: p.name.clone() });
                            }
                        });
                        t.marks.push(("comp-into".into(), r.response.rect));
                    }
                    if !bodies.is_empty() {
                        t.isolate(ui, self.isolated.is_some(), &bodies);
                        t.item(ui, "again", "Place Again", Act::Again(c.name.clone()));
                        t.item(ui, "pattern", "Pattern…", Act::Pattern(c.name.clone()));
                        t.item(ui, "mirror", "Mirror…", Act::Mirror(c.name.clone()));
                    }
                    t.item(ui, "name", "Name and Properties…", Act::Name(c.name.clone()));
                    t.item(ui, "dissolve", "Dissolve (keeps what is in it)", Act::Dissolve(c.name.clone()));
                });
            })
            .body(|ui| {
                if let Some(o) = c.origin.filter(|o| s.points.contains_key(o)) {
                    self.origin_row(ui, &c.name, o, t);
                }
                for inner in all.iter().filter(|o| o.parent == c.name) {
                    self.component_row(ui, s, all, inner, depth + 1, t);
                }
                // in the order of the scene, each once
                let mut own: Vec<usize> = c.bodies.iter().filter_map(|b| t.at.get(b).copied()).collect();
                own.sort_unstable();
                own.dedup();
                for i in own {
                    self.body_row(ui, all, &s.bodies[i], t);
                }
                if bodies.is_empty() && within.len() == 1 {
                    ui.label(RichText::new("empty").small().weak());
                }
            });
    }

    /// A component's origin: its point and planes, to pick where one is asked for.
    fn origin_row(&self, ui: &mut egui::Ui, name: &str, o: FeatureId, t: &mut Tree) {
        let id = ui.make_persistent_id(("component-origin", o));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, self.active == Some(o))
            .show_header(ui, |ui| {
                let mut vis = !self.doc.hidden_sketches.contains(&o);
                let r = eye_toggle(ui, &mut vis);
                t.marks.push((format!("origin-eye-{name}"), r.rect));
                if r.changed() {
                    t.acts.push(Act::Shown(o, vis));
                }
                let r = ui.selectable_label(self.sel.contains(&Sel::Feature(o)), "Origin").on_hover_text("double-click to edit where it is");
                t.marks.push((format!("origin-{name}"), r.rect));
                if r.double_clicked() {
                    t.acts.push(Act::EditOrigin(o));
                }
            })
            .body(|ui| {
                let mut row = |ui: &mut egui::Ui, icon: &str, l: &str, key: String, act: Act| {
                    ui.horizontal(|ui| {
                        small_icon(ui, icon);
                        let r = ui.selectable_label(false, l);
                        t.marks.push((key, r.rect));
                        if r.clicked() {
                            t.acts.push(act);
                        }
                    });
                };
                row(ui, "point", "Point", format!("origin-{name}-point"), Act::Point(o));
                for (n, l) in ORIGIN_PLANES.iter().enumerate() {
                    row(ui, "plane", &format!("{l} plane"), format!("origin-{name}-{l}"), Act::Plane(o, n as u32 + 1));
                }
            });
    }

    /// The component that is worked in.
    pub(super) fn working_in(&self) -> Option<&Component> {
        self.active.and_then(|o| self.doc.origin_of(o))
    }

    /// What was just made belongs to the component that is worked in.
    pub(super) fn made_here(&mut self, id: FeatureId) {
        if let Some(o) = self.working_in().and_then(|c| c.origin)
            && let Err(e) = self.hist.amend(&mut self.doc, &Command::SetHome { ids: vec![id], origin: Some(o) })
        {
            self.error(e.to_string());
        }
    }

    /// Bodies made while a component was worked in come into it, once it is known which they are.
    pub(super) fn take_in(&mut self) {
        let made: Vec<BodyId> = self.scene.iter().flat_map(|s| &s.bodies).map(|b| b.id).collect();
        if let Some(components) = self.doc.take_in(made) {
            match self.hist.amend(&mut self.doc, &Command::SetComponents { components }) {
                Ok(_) => self.want += 1,
                Err(e) => self.error(e.to_string()),
            }
        }
    }

    /// In a component, what would start from the design's origin starts from the component's.
    pub(super) fn at_home(&self, kind: FeatureKind) -> FeatureKind {
        match self.working_in().and_then(|c| c.origin) {
            Some(o) if !matches!(kind, FeatureKind::ComponentOrigin { .. }) => from_origin(kind, o),
            _ => kind,
        }
    }

    /// Whether a body stands back, as another component is worked in.
    pub(super) fn stands_back(&self, body: BodyId) -> bool {
        self.working_in().is_some_and(|c| !component::with_parts(&self.doc.components, &c.name).iter().any(|c| c.bodies.contains(&body)))
    }

    /// Gives a component an origin where the design has its own, or that of the component it is in.
    fn give_origin(&mut self, component: &str) -> Option<FeatureId> {
        let parent = self.doc.components.iter().find(|c| c.name == component).map(|c| c.parent.clone()).unwrap_or_default();
        let base = self.doc.components.iter().find(|c| c.name == parent).and_then(|c| c.origin).map_or(PlaneRef::Origin(OriginPlane::XY), |o| PlaneRef::Copy(o, 1));
        let kind = FeatureKind::ComponentOrigin { base, translate: ["0", "0", "0"].map(|v| format!("{v} mm")), angle: "0 deg".into() };
        self.apply(Command::GiveOrigin { component: component.into(), kind }).and_then(|a| a.feature)
    }

    fn body_row(&mut self, ui: &mut egui::Ui, all: &[Component], b: &SceneBody, t: &mut Tree) {
        let (icon, what) = match b.kind {
            SceneBodyKind::Solid { .. } => ("box", ""),
            SceneBodyKind::Mesh => ("meshedit", " (mesh)"),
            SceneBodyKind::Sheet { .. } => ("surf_extrude", " (surface)"),
        };
        let label = format!("{}{what}{}", b.name, if b.problems.is_empty() { "" } else { " (!)" });
        // a row far out of sight only takes its room, as large as it was when it was drawn
        if t.skip
            && let Some(size) = self.row_sizes.1.get(&label)
            && !ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, *size).expand(3.0 * size.y))
        {
            ui.allocate_space(*size);
            return;
        }
        let row = ui.horizontal(|ui| {
            let mut vis = b.visible;
            if eye_toggle(ui, &mut vis).changed() {
                t.acts.push(Act::Show(vec![b.id], vis));
            }
            small_icon(ui, icon);
            let r = ui.selectable_label(self.sel.contains(&Sel::Body(b.id)), &label);
            t.marks.push((format!("row-{}", b.id), r.rect));
            if r.clicked() {
                t.acts.push(Act::Select(vec![b.id], ui.input(|i| i.modifiers.shift)));
            }
            r.context_menu(|ui| {
                // the selection when this body is part of it, else this body
                let sel = self.sel_bodies();
                let these = if sel.contains(&b.id) { sel } else { vec![b.id] };
                let home = self.doc.component_of(b.id).map(|c| c.name.clone()).unwrap_or_default();
                t.isolate(ui, self.isolated.is_some(), &these);
                t.item(ui, "new", "New Component From This", Act::New { parent: home.clone(), bodies: these.clone() });
                let places: Vec<&Component> = all.iter().filter(|c| c.name != home).collect();
                if !places.is_empty() {
                    let r = ui.menu_button("Move To Component", |ui| {
                        for p in places {
                            t.item(ui, &format!("to-{}", p.name), &p.name, Act::Put(these.clone(), p.name.clone()));
                        }
                    });
                    t.marks.push(("comp-to".into(), r.response.rect));
                }
                if !home.is_empty() {
                    t.item(ui, "out", "Take Out of Its Component", Act::Put(these, String::new()));
                }
            });
        });
        self.row_sizes.1.insert(label, row.response.rect.size());
    }

    /// Hides the selected bodies, or shows them where none of them is in sight.
    pub(super) fn toggle_shown(&mut self) {
        let bodies = self.sel_bodies();
        if bodies.is_empty() {
            return;
        }
        let any = self.scene.iter().flat_map(|s| &s.bodies).any(|b| b.visible && bodies.contains(&b.id));
        self.component_act(Act::Show(bodies, !any));
    }

    /// The New Component tool: from the selected bodies, inside the component they share.
    pub(super) fn new_component(&mut self) {
        let bodies = self.sel_bodies();
        let homes: Vec<String> = bodies.iter().map(|b| self.doc.component_of(*b).map(|c| c.name.clone()).unwrap_or_default()).collect();
        let parent = homes.first().filter(|h| homes.iter().all(|o| o == *h)).cloned().unwrap_or_default();
        self.component_act(Act::New { parent, bodies });
    }

    /// How far along x a copy of these bodies goes to stand clear of them.
    fn beside(&self, bodies: &[BodyId]) -> [String; 3] {
        let xs = self.scene.iter().flat_map(|s| &s.bodies).filter(|b| bodies.contains(&b.id)).flat_map(|b| b.mesh.positions.iter().map(|p| f64::from(p[0])));
        let (lo, hi) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
        let by = if hi >= lo { (hi - lo).ceil() + 10.0 } else { 10.0 };
        [format!("{by} mm"), "0 mm".into(), "0 mm".into()]
    }

    /// The Place Again tool: the component of the first selected body, or the selected bodies
    /// where they are in none.
    pub(super) fn place_again(&mut self) {
        let bodies = self.sel_bodies();
        match bodies.first().and_then(|b| self.doc.component_of(*b)).map(|c| c.name.clone()) {
            Some(c) => self.component_act(Act::Again(c)),
            None => {
                let translate = self.beside(&bodies);
                self.open_dialog(FeatureKind::Occurrence { bodies, translate, axis: OriginAxis::Z, angle: "0 deg".into() }, Field::Bodies);
            }
        }
    }

    fn set_components(&mut self, components: Vec<Component>) {
        if components != self.doc.components {
            self.apply(Command::SetComponents { components });
        }
    }

    fn component_act(&mut self, a: Act) {
        let mut all = self.doc.components.clone();
        match a {
            Act::New { parent, bodies } => {
                let name = (1..).map(|i| format!("Component{i}")).find(|n| !all.iter().any(|c| c.name == *n)).unwrap_or_default();
                all.push(Component { name: name.clone(), parent, ..Default::default() });
                component::put(&mut all, &bodies, &name);
                self.set_components(all);
                if bodies.is_empty() {
                    // an empty one is there to be worked in
                    self.active = self.give_origin(&name);
                    self.info(format!("Made {name}, and what you make next belongs to it. Double-click it in the browser to name it."));
                } else {
                    self.info(format!("Made {name}. Double-click it in the browser to name it."));
                }
            }
            Act::Activate(None) => self.active = None,
            Act::Activate(Some(name)) => {
                let has = all.iter().find(|c| c.name == name).and_then(|c| c.origin);
                self.active = has.or_else(|| self.give_origin(&name));
            }
            Act::Ground(name, on) => {
                all.iter_mut().filter(|c| c.name == name).for_each(|c| c.grounded = on);
                self.set_components(all);
            }
            Act::GiveOrigin(name) => {
                if let Some(o) = self.give_origin(&name) {
                    self.edit_feature(o);
                    if let Some(d) = &mut self.dialog {
                        d.made_sketch = Some(self.hist.revision);
                    }
                }
            }
            Act::InPlace(name, p) => self.edit_in_place(&name, &p),
            Act::Open(p) => match beside(&p) {
                Ok(()) => self.info(format!("Opening {}. Saved there, its changes are offered here.", p.display())),
                Err(e) => self.error(format!("{}: {e}", p.display())),
            },
            Act::EditOrigin(o) => self.edit_feature(o),
            Act::Plane(o, n) => {
                if !self.take_plane(PlaneRef::Copy(o, n)) {
                    self.sel = vec![Sel::Feature(o)];
                }
            }
            Act::Point(o) => {
                let joint = match &mut self.dialog {
                    Some(Dialog { kind: FeatureKind::Joint { on_moving, target, .. } | FeatureKind::CloseLoop { a: on_moving, b: target, .. }, field, .. }) => match field {
                        Field::JointA => Some((on_moving, true)),
                        Field::JointB => Some((target, false)),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((at, moving)) = joint {
                    *at = JointOrigin::Origin(o);
                    if moving && let Some(d) = &mut self.dialog {
                        d.field = Field::JointB;
                    }
                    self.want += 1;
                } else if self.wanted().is_some() {
                    self.land(AlignOn::Spot { spot: o });
                } else {
                    self.sel = vec![Sel::Feature(o)];
                }
            }
            Act::Shown(o, visible) => drop(self.apply(Command::SetSketchVisible { sketch: o, visible })),
            Act::Put(bodies, name) => {
                component::put(&mut all, &bodies, &name);
                self.set_components(all);
            }
            Act::Into { name, parent } => {
                if let Some(c) = all.iter_mut().find(|c| c.name == name) {
                    c.parent = parent;
                }
                self.set_components(all);
            }
            Act::Name(of) => {
                self.naming = all.iter().find(|c| c.name == of).map(|c| Naming { name: c.name.clone(), part_number: c.part_number.clone(), properties: c.properties.clone(), of });
            }
            Act::Dissolve(name) => match component::dissolve(&mut all, &name) {
                Ok(()) => self.set_components(all),
                Err(e) => self.error(e),
            },
            Act::Again(component) => {
                let bodies: Vec<BodyId> = component::with_parts(&all, &component).into_iter().flat_map(|c| c.bodies.iter().copied()).collect();
                let cmd = Command::PlaceComponent { component: component.clone(), translate: self.beside(&bodies), axis: OriginAxis::Z, angle: "0 deg".into() };
                if let Some(id) = self.apply(cmd).and_then(|a| a.feature) {
                    self.edit_feature(id);
                    if let Some(d) = &mut self.dialog {
                        d.made_sketch = Some(self.hist.revision);
                    }
                    self.info(format!("{component} once more: say where, or leave it here and join it."));
                }
            }
            Act::Mirror(component) => {
                let bodies: Vec<BodyId> = component::with_parts(&all, &component).into_iter().flat_map(|c| c.bodies.iter().copied()).collect();
                let kind = PatternKind::Mirror { plane: PlaneRef::Origin(OriginPlane::YZ) };
                self.open_dialog(FeatureKind::OccurrencePattern { bodies, kind, skip: vec![] }, Field::PlaneFace);
            }
            Act::Pattern(component) => {
                let bodies: Vec<BodyId> = component::with_parts(&all, &component).into_iter().flat_map(|c| c.bodies.iter().copied()).collect();
                let [spacing, ..] = self.beside(&bodies);
                let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing, second: None, spread: Default::default() };
                self.open_dialog(FeatureKind::OccurrencePattern { bodies, kind, skip: vec![] }, Field::Bodies);
            }
            Act::Isolate(bodies) => {
                self.isolated = Some(Isolated::new(&bodies, self.scene.iter().flat_map(|s| &s.bodies).map(|b| b.id)));
                self.want += 1;
            }
            Act::ShowAll => {
                self.isolated = None;
                self.want += 1;
            }
            Act::Show(mut bodies, visible) => {
                if let Some(i) = &mut self.isolated {
                    let before = bodies.len();
                    bodies.retain(|b| !i.show(*b, visible));
                    if bodies.len() < before {
                        self.want += 1;
                    }
                    if bodies.is_empty() {
                        return;
                    }
                }
                let cmds: Vec<Command> = bodies.into_iter().map(|body| Command::SetBodyVisible { body, visible }).collect();
                match self.hist.apply_all(&mut self.doc, "Show/hide", &cmds) {
                    Ok(_) => self.want += 1,
                    Err(e) => self.error(e.to_string()),
                }
            }
            Act::Select(bodies, add) => {
                if let [b] = bodies[..] {
                    if !self.dialog_body(b) {
                        self.toggle_sel(Sel::Body(b), add);
                    }
                } else {
                    if !add {
                        self.sel.clear();
                    }
                    for b in bodies.into_iter().map(Sel::Body) {
                        if !self.sel.contains(&b) {
                            self.sel.push(b);
                        }
                    }
                }
            }
        }
    }

    /// The window that names a component, while one is being named.
    pub(super) fn component_window(&mut self, ctx: &egui::Context) {
        let Some(mut n) = self.naming.take() else { return };
        let (mut open, mut done, mut marks) = (true, false, Vec::new());
        egui::Window::new("Component").default_pos([260.0, 180.0]).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
            egui::Grid::new("component-name").num_columns(2).show(ui, |ui| {
                for (key, label, text) in [("name", "Name", &mut n.name), ("number", "Part number", &mut n.part_number)] {
                    ui.label(label);
                    marks.push((format!("component-{key}"), ui.text_edit_singleline(text).rect));
                    ui.end_row();
                }
            });
            let name = n.name.trim();
            let taken = name != n.of && self.doc.components.iter().any(|c| c.name == name);
            if taken {
                ui.colored_label(Color32::from_rgb(255, 110, 90), format!("There is a component called {name} already."));
            }
            ui.separator();
            ui.label(RichText::new("Properties").strong()).on_hover_text("In the parts list these go before what its bodies say");
            props::property_rows(ui, &mut n.properties, &mut marks);
            let wrong = construct_model::check_properties(&props::named(&n.properties)).err();
            if let Some(e) = &wrong {
                ui.colored_label(Color32::from_rgb(255, 110, 90), e);
            }
            ui.separator();
            let ok = ui.add_enabled(!name.is_empty() && !taken && wrong.is_none(), egui::Button::new("OK"));
            marks.push(("component-ok".into(), ok.rect));
            done = ok.clicked() || (ok.enabled() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        });
        self.mark_handles(marks);
        if done {
            let mut all = self.doc.components.clone();
            component::rename(&mut all, &n.of, n.name.trim());
            if let Some(c) = all.iter_mut().find(|c| c.name == n.name.trim()) {
                c.part_number = n.part_number.trim().into();
                c.properties = props::named(&n.properties).iter().map(|p| construct_model::Property { name: p.name.trim().into(), value: p.value.trim().into(), listed: p.listed }).collect();
            }
            let origin = all.iter().find(|c| c.name == n.name.trim()).and_then(|c| c.origin);
            self.set_components(all);
            // its origin is called after it
            if let Some(id) = origin.filter(|o| n.of != n.name.trim() && self.doc.feature(*o).is_some_and(|f| f.name == format!("{} origin", n.of))) {
                let _ = self.hist.amend(&mut self.doc, &Command::RenameFeature { id, name: format!("{} origin", n.name.trim()) });
            }
        } else if open && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.naming = Some(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolating_hides_the_rest_and_leaves_the_design_alone() {
        let b = |n| BodyId(FeatureId(n), 0);
        // 2 was hidden and is isolated, 3 was hidden and is not
        let design = std::collections::BTreeSet::from([b(2), b(3)]);
        let mut i = Isolated::new(&[b(2)], [b(1), b(2), b(3)].into_iter());
        let now = |i: &Isolated| {
            let mut h = design.clone();
            i.over(&mut h);
            h.into_iter().map(|b| b.0.0).collect::<Vec<_>>()
        };
        assert_eq!(now(&i), [1, 3]);
        // an eye clicked meanwhile counts only for as long as this lasts
        assert!(i.show(b(1), true) && i.show(b(2), false));
        assert_eq!(now(&i), [2, 3]);
        // a body made since is not its business
        assert!(!i.show(b(9), false));
        assert_eq!(now(&i), [2, 3]);
    }
}

/// Opens a design in another window: the program, started once more.
fn beside(p: &Path) -> Result<(), String> {
    if cfg!(test) {
        // no window in a test, but there has to be a design to open
        return construct_io::load(p).map(|_| ()).map_err(|e| e.to_string());
    }
    std::env::current_exe().and_then(|me| std::process::Command::new(me).arg(p).spawn()).map(|_| ()).map_err(|e| e.to_string())
}
