//! Sizes, tolerances and notes on the model itself: how they are made, drawn in the view,
//! moved and changed. Where they stand and what they measure comes with the scene.

use super::*;
use construct_drawing::{AnnotationKind, Characteristic, Item, Pen, Removal, Spec, Standard, WeldKind, sheet};
use construct_model::callout::{Callout, On, Placed, Says, SizeOf, Spot};

#[derive(Default)]
pub(super) struct CalloutUi {
    hidden: bool,
    /// The numbers of those shown, if not all are.
    pub only: Option<Vec<u32>>,
    /// The one selected, by its place in the design's list.
    pub sel: Option<usize>,
    /// While one is dragged: which, where the pointer took it, and its offset then and now.
    moving: Option<(usize, DVec3, DVec3, DVec3)>,
    /// Its first field takes the keyboard.
    focus: bool,
    /// While its fields are typed in: the design's list as it will be.
    draft: Option<Vec<Callout>>,
    /// A file just imported, whose annotations are to be taken over.
    pub awaits: Option<FeatureId>,
}

/// Pixels to a millimetre of the symbols, which are as large as on a sheet.
const SCALE: f64 = 3.6;

/// The colour of those that point at the far side.
const FAINT: Color32 = Color32::from_rgb(122, 132, 148);

/// What a tool puts on the model.
fn symbol(tool: &str, letter: char) -> Option<AnnotationKind> {
    Some(match tool {
        "m_note" => AnnotationKind::Note { text: "NOTE".into() },
        "m_frame" => AnnotationKind::FeatureControl { characteristic: Characteristic::Flatness, tolerance: "0.1".into(), diameter: false, condition: None, datums: vec![] },
        "m_datum" => AnnotationKind::Datum { letter: letter.to_string() },
        "m_texture" => AnnotationKind::SurfaceTexture { roughness: "Ra 3.2".into(), removal: Removal::Required },
        "m_weld" => AnnotationKind::Weld { kind: WeldKind::Fillet, size: "3".into(), arrow_side: true, other_side: false, all_around: false },
        _ => return None,
    })
}

/// The first letter no datum of the model has.
fn next_letter(all: &[Callout]) -> char {
    let used = |c: char| all.iter().any(|x| matches!(&x.says, Says::Symbol(AnnotationKind::Datum { letter }) if letter.eq_ignore_ascii_case(&c.to_string())));
    ('A'..='Z').filter(|c| !"IOQ".contains(*c)).find(|c| !used(*c)).unwrap_or('A')
}

/// What one is called in lists.
fn title(c: &Callout, p: Option<&Result<Placed, String>>, unit: construct_params::LengthUnit) -> String {
    match &c.says {
        Says::Size { of, .. } => {
            let name = SizeOf::ALL.iter().find(|x| x.0 == *of).map_or("", |x| x.1);
            match p.and_then(|p| p.as_ref().ok()?.value) {
                Some(v) if *of == SizeOf::Angle => format!("{name} {}°", (v * 1e3).round() / 1e3),
                Some(v) => format!("{name} {} {}", (v / unit.factor() * 1e3).round() / 1e3, unit.symbol()),
                None => name.into(),
            }
        }
        Says::Symbol(k) => match k {
            AnnotationKind::Note { text } => format!("Note: {}", text.lines().next().unwrap_or("").chars().take(24).collect::<String>()),
            AnnotationKind::FeatureControl { characteristic, tolerance, .. } => format!("{} {tolerance}", drawsheet::shape_name(*characteristic)),
            AnnotationKind::Datum { letter } => format!("Datum {letter}"),
            AnnotationKind::SurfaceTexture { roughness, .. } => format!("Finish {roughness}"),
            _ => "Weld".into(),
        },
    }
}

/// Whether the face or edge runs flat or straight, and which way.
fn way(s: &Scene, sel: &Sel) -> Option<(DVec3, bool)> {
    let v = |p: [f32; 3]| DVec3::from_array(p.map(f64::from));
    match sel {
        Sel::Face { body, name, .. } => {
            let b = s.body(*body)?;
            let f = b.face_names.iter().position(|n| n == name)?;
            let mut all = b.mesh.indices.chunks_exact(3).zip(&b.mesh.tri_face).filter(|t| *t.1 as usize == f).filter_map(|(t, _)| {
                let [p, q, r] = [0, 1, 2].map(|k| v(b.mesh.positions[t[k] as usize]));
                (q - p).cross(r - p).try_normalize()
            });
            let n = all.next()?;
            all.all(|m| m.dot(n) > 1.0 - 1e-5).then_some((n, true))
        }
        Sel::Edge { body, name, .. } => {
            let b = s.body(*body)?;
            let line = &b.mesh.edges.get(b.edge_names.iter().position(|n| n == name)?)?.1;
            let (p, q) = (v(*line.first()?), v(*line.last()?));
            let d = (q - p).try_normalize()?;
            line.iter().all(|x| (v(*x) - p).cross(d).length() < 1e-4 * (1.0 + p.distance(q))).then_some((d, false))
        }
        _ => None,
    }
}

impl App {
    /// What one is called, by its place in the design's list.
    pub(super) fn callout_name(&self, i: usize) -> String {
        self.doc.callouts.get(i).map_or(String::new(), |c| title(c, self.scene.as_ref().and_then(|s| s.callouts.get(i)), self.doc.units))
    }

    /// The design's annotations as they are shown: with what is being typed.
    fn callouts_now(&self) -> &[Callout] {
        self.callouts.draft.as_deref().unwrap_or(&self.doc.callouts)
    }

    /// Whether one is to be seen: chosen, or selected.
    fn callout_seen(&self, i: usize, id: u32) -> bool {
        self.callouts.only.as_ref().is_none_or(|o| o.contains(&id)) || self.callouts.sel == Some(i)
    }

    /// The annotations shown, as a view keeps them.
    pub(super) fn callouts_chosen(&self) -> Option<Vec<u32>> {
        let all = self.doc.callouts.iter().map(|c| c.id);
        self.callouts.only.as_ref().map(|o| all.filter(|id| o.contains(id)).collect())
    }

    /// Keeps what was typed, as one step.
    fn callouts_done(&mut self) {
        if let Some(callouts) = self.callouts.draft.take().filter(|d| *d != self.doc.callouts) {
            self.apply(Command::SetCallouts { callouts });
        }
    }

    /// Takes over the annotations of a file that was just imported, as a step of its own.
    pub(super) fn callouts_offered(&mut self) {
        let Some(o) = self.scene.as_mut().and_then(|s| s.offered.take()) else { return };
        // (a design that is opened reads its files again)
        if self.callouts.awaits.take_if(|f| *f == o.feature).is_none() {
            return;
        }
        let n = o.callouts.len();
        if n > 0 {
            let callouts = self.doc.callouts.iter().cloned().chain(o.callouts).collect();
            self.apply(Command::SetCallouts { callouts });
            self.info(format!("The file has {n} annotation{} that can be shown on the model", if n == 1 { "" } else { "s" }));
        }
        if !o.left.is_empty() {
            self.error(format!("Annotations of the file that were not taken over: {}", o.left.join("; ")));
        }
    }

    /// Puts a size or a symbol on what is selected.
    pub(super) fn callout_tool(&mut self, tool: &str) {
        self.callouts_done();
        let Some(s) = self.scene.clone() else { return };
        let on: Vec<(Sel, Spot)> = self
            .sel
            .iter()
            .filter_map(|x| {
                let (body, face, name, hint) = match x {
                    Sel::Face { body, name, hint } => (*body, true, name, hint),
                    Sel::Edge { body, name, hint } => (*body, false, name, hint),
                    _ => return None,
                };
                let b = s.body(body)?;
                let i = if face { &b.face_names } else { &b.edge_names }.iter().position(|n| n == name)?;
                let what = if face { On::Face(FaceRef { body, name: name.clone(), hint: Some(hint.clone()) }) } else { On::Edge(EdgeRef { body, name: name.clone(), hint: Some(hint.clone()) }) };
                Some((x.clone(), s.spot(body, face, i, hint.point, what)?))
            })
            .collect();
        let ways: Vec<_> = on.iter().map(|x| way(&s, &x.0)).collect();
        let says = match (symbol(tool, next_letter(&self.doc.callouts)), &ways[..]) {
            (Some(k), [_]) => Says::Symbol(k),
            (Some(_), _) => return self.error("Select one face or edge first: that is what it points at."),
            (None, [Some((_, true))]) => return self.error("A flat face has no size of its own: select two for the distance or the angle between them."),
            (None, [one]) => self.size_of(if one.is_some() { SizeOf::Length } else { SizeOf::Diameter }),
            (None, [Some((a, f)), Some((b, g))]) => {
                let level = if f == g { a.cross(*b).length() < 1e-5 } else { a.dot(*b).abs() < 1e-5 };
                self.size_of(if level { SizeOf::Distance } else { SizeOf::Angle })
            }
            (None, [_, _]) => self.size_of(SizeOf::Distance),
            _ => return self.error("Select a round face or an edge, or two faces or edges, first."),
        };
        // beside the model, on the side it stands on, and up as it is seen now
        let out = match ways.first() {
            Some(Some((n, true))) if on.len() == 1 => *n,
            _ => DVec3::ZERO,
        };
        let up = self.cam.view_proj(1.0).inverse().transform_vector3(DVec3::Y).normalize_or(DVec3::Z);
        let far = f64::from(self.model_extent) * 0.12;
        let mut all = self.doc.callouts.clone();
        all.push(Callout { id: 0, on: on.into_iter().map(|x| x.1).collect(), says, offset: (out + up * 0.8) * far });
        self.callouts.sel = Some(all.len() - 1);
        self.callouts.focus = true;
        self.callouts.hidden = false;
        self.sel.clear();
        self.apply(Command::SetCallouts { callouts: all });
        if let (Some(only), Some(c)) = (&mut self.callouts.only, self.doc.callouts.last()) {
            only.push(c.id);
        }
    }

    fn size_of(&self, of: SizeOf) -> Says {
        Says::Size { of, prefix: String::new(), suffix: String::new(), tolerance: None }
    }

    /// Deletes the one selected. Whether there was one.
    pub(super) fn callout_delete(&mut self) -> bool {
        let Some(i) = self.callouts.sel.take().filter(|i| *i < self.doc.callouts.len()) else { return false };
        self.callouts.draft = None;
        let mut all = self.doc.callouts.clone();
        all.remove(i);
        self.apply(Command::SetCallouts { callouts: all });
        true
    }

    /// Draws them over the model, and lets them be taken and moved.
    pub(super) fn callout_canvas(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(s) = self.scene.clone().filter(|_| !self.callouts.hidden && !self.doc.callouts.is_empty()) else { return };
        let all = self.callouts_now().to_vec();
        if s.callouts.len() != all.len() {
            // just made or taken away: the next scene has them
            return;
        }
        let onto = crate::near::Onto { m: self.cam.view_proj(size.x / size.y), size };
        let px = |p: DVec3| onto.at(p).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let free = self.dialog.is_none() && self.sketch.is_none() && !self.measuring.on;
        let look = self.cam.ray(size / 2.0, size).1.normalize();
        let hit = |cam: &Camera, p: egui::Pos2, on: DVec3| {
            let (o, d) = cam.ray(DVec2::new(f64::from(p.x - rect.min.x), f64::from(p.y - rect.min.y)), size);
            o + d * ((on - o).dot(look) / d.dot(look))
        };
        let spec = Spec { unit: self.doc.units.symbol().into(), ..Default::default() };
        let (mut marks, mut taken, mut done) = (vec![], false, None);
        for (i, (c, p)) in all.iter().zip(&s.callouts).enumerate() {
            let Ok(p) = p else { continue };
            if !self.callout_seen(i, c.id) {
                continue;
            }
            let offset = self.callouts.moving.as_ref().filter(|m| m.0 == i).map_or(c.offset, |m| m.3);
            // a distance is written on its line, which stands off square to it
            let from = p.span.map_or(p.tips[0], |[a, b]| (a + b) / 2.0);
            let label = from + offset;
            let (Some(tip), Some(at)) = (px(from), px(label)) else { continue };
            let sel = self.callouts.sel == Some(i);
            // fainter where all it points at is behind the model
            let behind = !sel && p.tips.iter().all(|t| self.covered(&s, *t));
            let ink = if sel { Color32::from_rgb(255, 196, 90) } else if behind { FAINT } else { Color32::from_rgb(214, 232, 255) };
            let off = DVec2::new(f64::from(at.x - tip.x), f64::from(tip.y - at.y)) / SCALE;
            let to = |q: DVec2| tip + egui::vec2((q.x * SCALE) as f32, (-q.y * SCALE) as f32);
            let mm = |q: egui::Pos2| DVec2::new(f64::from(q.x - tip.x), f64::from(tip.y - q.y)) / SCALE;
            let drawn = match (&c.says, p.value) {
                (Says::Symbol(k), _) => sheet::mark(Standard::Plain, Some(DVec2::ZERO), i, off, k).map(|(items, b)| (items, b.centre, b.half + 1.0)),
                (Says::Size { of, prefix, suffix, tolerance }, Some(v)) => {
                    let sign = match of { SizeOf::Diameter => "Ø", SizeOf::Radius => "R", _ => "" };
                    let fits = matches!(of, SizeOf::Diameter | SizeOf::Distance);
                    sheet::size_text(&spec, sign, v, *of == SizeOf::Angle, fits, prefix, suffix, tolerance, off).map(|(mut items, half)| {
                        let line = |a: DVec2, b: DVec2| Item::Line { pts: vec![a, b], pen: Pen::Thin };
                        let arrow = |tip: DVec2, from: DVec2| {
                            let d = (from - tip).normalize_or(DVec2::X);
                            Item::Fill { pts: vec![tip, tip + d * 3.0 + d.perp() * 0.5, tip + d * 3.0 - d.perp() * 0.5] }
                        };
                        if let Some([a, b]) = p.span {
                            let dir = (b - a).normalize_or_zero();
                            let shift = offset - dir * offset.dot(dir);
                            if let [Some(a), Some(b), Some(x), Some(y)] = [a, b, a + shift, b + shift].map(px) {
                                let [a, b, x, y] = [a, b, x, y].map(mm);
                                items.extend([line(a, x), line(b, y), arrow(x, y), arrow(y, x)]);
                                // the line, left open where the words are, and on to them where they are beside it
                                let ends = [x, y].into_iter().filter_map(|e| entry(e, off, half).map(|q| line(e, q)));
                                let beside = (off - x).dot(y - x) < 0.0 || (off - x).dot(y - x) > (y - x).length_squared();
                                if beside { items.push(line(x, y)) }
                                items.extend(ends);
                            }
                        } else {
                            for t in p.tips.iter().filter_map(|t| px(*t)).map(mm) {
                                if let Some(q) = entry(t, off, half) {
                                    items.extend([line(t, q), arrow(t, q)]);
                                }
                            }
                        }
                        (items, off, half)
                    })
                }
                _ => continue,
            };
            let Ok((items, centre, half)) = drawn else { continue };
            let words = egui::Rect::from_two_pos(to(centre - half), to(centre + half));
            painter.rect_filled(words, 2.0, Color32::from_rgba_unmultiplied(22, 25, 32, 170));
            drawsheet::paint_items(painter, Standard::Plain, &items, ink, SCALE, &to);
            marks.push((format!("callout{i}"), words));
            if !free {
                continue;
            }
            let r = ui.interact(words, egui::Id::unique(("callout", i)), egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Move);
            taken |= r.hovered() || r.dragged();
            if r.clicked() || r.drag_started() {
                self.callouts_done();
                self.sel.clear();
                self.callouts.sel = Some(i);
            }
            if r.drag_started()
                && let Some(q) = ui.input(|i| i.pointer.press_origin())
            {
                // (from where it was taken: a drag is one only after some pixels)
                self.callouts.moving = Some((i, hit(&self.cam, q, label), c.offset, c.offset));
            }
            if let (Some(m), Some(q), true) = (&mut self.callouts.moving, r.interact_pointer_pos(), r.dragged()) {
                m.3 = m.2 + hit(&self.cam, q, m.1) - m.1;
            }
            if r.drag_stopped() {
                done = self.callouts.moving.take();
            }
        }
        self.mark_handles(marks);
        if let Some((i, _, was, now)) = done
            && was != now
        {
            let mut all = self.doc.callouts.clone();
            all[i].offset = now;
            self.apply(Command::SetCallouts { callouts: all });
        }
        if !taken && ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))) {
            self.callouts_done();
            self.callouts.sel = None;
        }
    }

    /// Whether some of the model is between the eye and a place on it.
    fn covered(&self, s: &Scene, p: DVec3) -> bool {
        let size = self.viewport_size;
        let Some(px) = self.cam.project(p, size) else { return false };
        let (o, d) = self.cam.ray(px, size);
        let far = (p - o).dot(d) / d.length_squared();
        // (the place is on a face itself, and edges have two)
        let room = 2e-3 * f64::from(self.model_extent) / d.length();
        matches!(pick::pick_face(s, o, d), Some(Hit::Face { t, .. }) if t < far - room)
    }

    /// The panel of the one selected. Whether there is one.
    pub(super) fn callout_panel(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(i) = self.callouts.sel.filter(|i| *i < self.callouts_now().len() && self.sel.is_empty()) else {
            self.callouts_done();
            self.callouts.sel = None;
            return false;
        };
        let mut all = self.callouts_now().to_vec();
        let mut marks = vec![];
        let mut gone = false;
        let placed = self.scene.as_ref().and_then(|s| s.callouts.get(i).cloned());
        ui.heading("Annotation");
        match &placed {
            Some(Err(e)) => drop(ui.colored_label(Color32::from_rgb(255, 150, 100), format!("Not shown: {e}."))),
            Some(Ok(_)) if matches!(all[i].says, Says::Size { .. }) => drop(ui.label(title(&all[i], placed.as_ref(), self.doc.units))),
            _ => {}
        }
        let focus = std::mem::take(&mut self.callouts.focus);
        match &mut all[i].says {
            Says::Symbol(k) => drawsheet::symbol_ui(ui, k, &mut marks, focus),
            Says::Size { of, prefix, suffix, tolerance } => {
                let n = of.takes();
                ui.horizontal(|ui| {
                    for (k, l) in SizeOf::ALL.into_iter().filter(|k| k.0.takes() == n) {
                        let r = ui.selectable_label(*of == k, l);
                        marks.push((format!("callout-{}", l.to_lowercase()), r.rect));
                        if r.clicked() && *of != k {
                            // a fit is for a diameter or a width, degrees are no millimetres
                            *tolerance = None;
                            *of = k;
                        }
                    }
                });
                for (l, key, t) in [("Before", "callout-before", prefix), ("After", "callout-after", suffix)] {
                    ui.horizontal(|ui| {
                        ui.add_sized([46.0, 18.0], egui::Label::new(l));
                        marks.push((key.into(), ui.add(egui::TextEdit::singleline(t).desired_width(120.0)).rect));
                    });
                }
                drawsheet::tolerance_ui(ui, tolerance, *of == SizeOf::Angle, matches!(of, SizeOf::Diameter | SizeOf::Distance), self.doc.units.symbol(), &mut marks);
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let r = ui.button("Delete");
            marks.push(("callout-delete".into(), r.rect));
            gone = r.clicked();
            let r = ui.button("Done");
            marks.push(("callout-done".into(), r.rect));
            if r.clicked() {
                self.callouts.sel = None;
            }
        });
        ui.label(RichText::new("Drag it in the view to move it. It stays with its face or edge, and a size is always the model's own.").weak().small());
        self.mark_handles(marks);
        if all != self.callouts_now() {
            self.callouts.draft = Some(all);
        }
        if gone {
            self.callout_delete();
        } else if !ui.ctx().egui_wants_keyboard_input() && !ui.input(|i| i.pointer.any_down()) {
            // a field was left, or a choice made
            self.callouts_done();
        }
        true
    }

    /// The folder in the browser.
    pub(super) fn callouts_folder(&mut self, ui: &mut egui::Ui) {
        if self.doc.callouts.is_empty() {
            return;
        }
        let mut marks = vec![];
        let placed = self.scene.as_ref().map(|s| s.callouts.clone()).unwrap_or_default();
        let all = self.callouts_now().to_vec();
        let head = egui::CollapsingHeader::new(format!("Annotations ({})", all.len())).id_salt("Annotations").default_open(false).show(ui, |ui| {
            let mut on = !self.callouts.hidden;
            let r = ui.checkbox(&mut on, "Show in the view");
            marks.push(("callouts-shown".into(), r.rect));
            self.callouts.hidden = !on;
            let mut only = self.callouts.only.clone();
            if only.is_some() {
                let r = ui.small_button("Show all");
                marks.push(("callouts-all".into(), r.rect));
                if r.clicked() {
                    only = None;
                }
            }
            for (i, c) in all.iter().enumerate() {
                let p = placed.get(i);
                let bad = matches!(p, Some(Err(_)));
                let text = RichText::new(format!("{}{}", title(c, p, self.doc.units), if bad { " (!)" } else { "" }));
                let r = ui.horizontal(|ui| {
                    let mut shown = only.as_ref().is_none_or(|o| o.contains(&c.id));
                    let r = ui.checkbox(&mut shown, "").on_hover_text("Shown in the view. A named view keeps which are.");
                    marks.push((format!("callout-seen{i}"), r.rect));
                    if r.changed() {
                        let mut o = only.take().unwrap_or_else(|| all.iter().map(|c| c.id).collect());
                        if shown { o.push(c.id) } else { o.retain(|id| *id != c.id) }
                        // (with all of them again nothing is chosen)
                        only = Some(o).filter(|o| !all.iter().all(|c| o.contains(&c.id)));
                    }
                    ui.selectable_label(self.callouts.sel == Some(i), if bad { text.color(Color32::from_rgb(255, 150, 100)) } else { text })
                }).inner;
                marks.push((format!("callout-row{i}"), r.rect));
                if r.clicked() {
                    self.callouts_done();
                    self.sel.clear();
                    self.callouts.sel = Some(i);
                }
                if let Some(Err(e)) = p {
                    r.on_hover_text(e);
                }
            }
            self.callouts.only = only;
        });
        marks.push(("callouts".into(), head.header_response.rect));
        self.mark_handles(marks);
    }
}

/// Where the line from `from` to the middle of a box comes to the box; none from inside it.
fn entry(from: DVec2, centre: DVec2, half: DVec2) -> Option<DVec2> {
    let d = from - centre;
    let t = (half / d.abs().max(DVec2::splat(1e-12))).min_element();
    (t < 1.0).then(|| centre + d * t)
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    fn frames(r: &mut Run) {
        r.shown();
        (0..4).for_each(|_| r.frame(vec![]));
    }

    /// The face or edge of the cube there, as a click selects it.
    fn pick(r: &Run, face: bool, at: [f64; 3]) -> Sel {
        let s = r.a.scene.as_ref().unwrap();
        let b = &s.bodies[0];
        let at = DVec3::from(at);
        let v = |p: [f32; 3]| DVec3::from_array(p.map(f64::from));
        let mid = |ps: Vec<DVec3>| ps.iter().copied().fold(DVec3::INFINITY, DVec3::min).midpoint(ps.iter().copied().fold(DVec3::NEG_INFINITY, DVec3::max));
        let hint = Hint { point: at, dir: DVec3::Z, of: 0 };
        if face {
            let i = (0..b.face_names.len()).find(|i| mid(b.mesh.indices.chunks(3).zip(&b.mesh.tri_face).filter(|t| *t.1 as usize == *i).flat_map(|t| t.0.iter().map(|k| v(b.mesh.positions[*k as usize]))).collect()).distance(at) < 1e-3).unwrap();
            Sel::Face { body: b.id, name: b.face_names[i].clone(), hint }
        } else {
            let i = b.mesh.edges.iter().position(|e| mid(e.1.iter().map(|p| v(*p)).collect()).distance(at) < 1e-3).unwrap();
            Sel::Edge { body: b.id, name: b.edge_names[i].clone(), hint }
        }
    }

    fn value(r: &Run, i: usize) -> f64 {
        r.a.scene.as_ref().unwrap().callouts[i].as_ref().unwrap().value.unwrap()
    }

    /// The tools put on what is selected what suits it; a label is dragged, typed in and
    /// deleted, each one step back.
    #[test]
    fn annotations_are_made_moved_changed_and_deleted() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None });
        r.a.cam.target = DVec3::splat(5.0);
        r.a.cam.distance = 60.0;
        frames(&mut r);
        // nothing selected, or a flat face alone: it says what to do and makes nothing
        r.a.run_tool("m_size");
        r.a.sel = vec![pick(&r, true, [5.0, 5.0, 10.0])];
        r.a.run_tool("m_size");
        assert!(r.a.doc.callouts.is_empty() && r.a.log.iter().filter(|l| l.1).count() == 2);
        let kind = |r: &Run, i: usize| if let Says::Size { of, .. } = r.a.doc.callouts[i].says { of } else { panic!("no size") };
        // an edge: its length; two faces across: 10; two that meet: 90 degrees; a face and an
        // edge across from it: 10
        for (sel, of, by_hand) in [(vec![pick(&r, false, [5.0, 0.0, 10.0])], SizeOf::Length, 10.0), (vec![pick(&r, true, [0.0, 5.0, 5.0]), pick(&r, true, [10.0, 5.0, 5.0])], SizeOf::Distance, 10.0), (vec![pick(&r, true, [0.0, 5.0, 5.0]), pick(&r, true, [5.0, 5.0, 10.0])], SizeOf::Angle, 90.0), (vec![pick(&r, true, [0.0, 5.0, 5.0]), pick(&r, false, [10.0, 0.0, 5.0])], SizeOf::Distance, 10.0)] {
            r.a.sel = sel;
            r.a.run_tool("m_size");
            frames(&mut r);
            let i = r.a.doc.callouts.len() - 1;
            assert_eq!((kind(&r, i), r.a.callouts.sel), (of, Some(i)));
            assert!((value(&r, i) - by_hand).abs() < 1e-6, "{i}: {}", value(&r, i));
        }
        // datums take the next letter
        for want in ["A", "B"] {
            r.a.sel = vec![pick(&r, true, [5.0, 5.0, 10.0])];
            r.a.run_tool("m_datum");
            frames(&mut r);
            assert!(matches!(&r.a.doc.callouts.last().unwrap().says, Says::Symbol(AnnotationKind::Datum { letter }) if letter == want));
        }
        assert_eq!(r.a.doc.callouts.len(), 6);
        // typed: one step, however many letters
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        for t in ["C", "1"] {
            r.frame(vec![egui::Event::Text(t.into())]);
        }
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        frames(&mut r);
        let letter = |r: &Run| if let Says::Symbol(AnnotationKind::Datum { letter }) = &r.a.doc.callouts[5].says { letter.clone() } else { panic!() };
        assert_eq!(letter(&r), "C1");
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        frames(&mut r);
        assert_eq!(letter(&r), "B");
        // dragged by 40 pixels to the right and 30 up: so far it stands from where it was
        let was = r.a.doc.callouts[5].offset;
        let at = r.a.handle_rects["callout5"].center();
        r.drag(at, at + egui::vec2(40.0, -30.0), egui::Modifiers::NONE);
        frames(&mut r);
        let now = r.a.handle_rects["callout5"].center();
        assert!((now - at - egui::vec2(40.0, -30.0)).length() < 1.5, "{at} {now}");
        assert!(r.a.doc.callouts[5].offset.distance(was) > 1.0 && r.a.callouts.sel == Some(5));
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        frames(&mut r);
        assert_eq!(r.a.doc.callouts[5].offset, was);
        // deleted, and back
        r.key(egui::Key::Delete, egui::Modifiers::NONE);
        frames(&mut r);
        assert!(r.a.doc.callouts.len() == 5 && r.a.scene.as_ref().unwrap().bodies.len() == 1);
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        frames(&mut r);
        assert_eq!(r.a.doc.callouts.len(), 6);
        // what is seen from here and what is not, from both sides
        let s = r.a.scene.clone().unwrap();
        let places = [([5.0, 5.0, 10.0], [5.0, 5.0, 0.0]), ([5.0, 0.0, 5.0], [5.0, 10.0, 5.0]), ([5.0, 0.0, 10.0], [5.0, 10.0, 0.0])];
        for (yaw, pitch) in [(r.a.cam.yaw, r.a.cam.pitch), (r.a.cam.yaw + 2.0, -r.a.cam.pitch)] {
            (r.a.cam.yaw, r.a.cam.pitch) = (yaw, pitch);
            let eye = r.a.cam.eye_dir();
            for (a, b) in places.map(|(a, b)| (DVec3::from(a), DVec3::from(b))) {
                // of two places across the cube the one nearer the eye is seen
                let (near, far) = if (a - b).dot(eye) > 0.0 { (a, b) } else { (b, a) };
                if (a - b).dot(eye).abs() > 3.0 {
                    assert!(!r.a.covered(&s, near) && r.a.covered(&s, far), "{near} {far} from {eye}");
                }
            }
        }
        // the cube grows: sizes follow, where they are not they say why
        let id = r.a.doc.features[0].id;
        r.a.apply(Command::EditFeature { id, kind: sized("12") });
        frames(&mut r);
        assert!((value(&r, 0) - 12.0).abs() < 1e-6 && (value(&r, 1) - 12.0).abs() < 1e-6);
    }

    /// A STEP file brings its annotations, as a step of its own; opened again the design has
    /// them once.
    #[test]
    fn an_imported_file_brings_its_annotations() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None });
        frames(&mut r);
        r.a.sel = vec![pick(&r, true, [0.0, 5.0, 5.0]), pick(&r, true, [10.0, 5.0, 5.0])];
        r.a.run_tool("m_size");
        r.a.sel = vec![pick(&r, true, [5.0, 5.0, 10.0])];
        r.a.run_tool("m_datum");
        frames(&mut r);
        let mut engine = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        let scene = engine.recompute(&r.a.doc);
        let (bytes, left) = construct_io::export_noted(&mut engine, &scene, &r.a.doc, None, ExportFormat::Step).unwrap();
        assert!(left.is_empty());
        let file = super::super::logic::folder("notes").join("cube.step");
        std::fs::write(&file, bytes).unwrap();

        let mut r = Run::new();
        r.a.import_file(&file);
        frames(&mut r);
        frames(&mut r);
        assert_eq!((r.a.doc.features.len(), r.a.doc.callouts.len()), (1, 2), "{:?}", r.a.log);
        assert!((value(&r, 1) - 10.0).abs() < 1e-6);
        // opened again it is what it was
        let doc = r.a.doc.clone();
        r.a.reset_doc(doc.clone(), None);
        frames(&mut r);
        assert_eq!(r.a.doc.callouts, doc.callouts);
        // two steps back
        let mut r = Run::new();
        r.a.import_file(&file);
        frames(&mut r);
        frames(&mut r);
        r.a.undo();
        frames(&mut r);
        assert_eq!((r.a.doc.features.len(), r.a.doc.callouts.len()), (1, 0));
        r.a.undo();
        assert!(r.a.doc.features.is_empty());
    }

    /// A named view keeps which annotations it shows, by numbers that stay when others go; one
    /// made later is not in it, and a view from before shows them all.
    #[test]
    fn a_named_view_shows_the_annotations_it_was_kept_with() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None });
        frames(&mut r);
        for at in [[5.0, 5.0, 10.0], [10.0, 5.0, 5.0], [5.0, 0.0, 5.0]] {
            r.a.sel = vec![pick(&r, true, at)];
            r.a.run_tool("m_note");
            frames(&mut r);
        }
        r.a.callouts.sel = None;
        let ids = |r: &Run| r.a.doc.callouts.iter().map(|c| c.id).collect::<Vec<_>>();
        let seen = |r: &Run| r.a.doc.callouts.iter().enumerate().filter(|(i, c)| r.a.callout_seen(*i, c.id)).map(|(_, c)| c.id).collect::<Vec<_>>();
        assert_eq!((ids(&r), seen(&r)), (vec![1, 2, 3], vec![1, 2, 3]));
        (r.click("views"), r.click("callouts"));
        (0..30).for_each(|_| r.frame(vec![]));
        r.click("view-add");
        assert_eq!((r.a.doc.named_views[0].shows.clone(), r.a.doc.format_needed()), (None, 2));
        r.frame(vec![]);
        r.click("callout-seen0");
        r.frame(vec![]);
        assert_eq!(seen(&r), [2, 3]);
        r.click("view-add");
        assert_eq!((r.a.doc.named_views[1].shows.clone(), r.a.doc.format_needed()), (Some(vec![2, 3]), 3));
        r.frame(vec![]);
        // that of before shows all, this one its own
        r.click("view-View 1");
        assert_eq!(seen(&r), [1, 2, 3]);
        // the second goes, another comes: it is not the one that went
        r.a.callouts.sel = Some(1);
        assert!(r.a.callout_delete());
        frames(&mut r);
        r.a.sel = vec![pick(&r, true, [0.0, 5.0, 5.0])];
        r.a.run_tool("m_note");
        frames(&mut r);
        r.a.callouts.sel = None;
        assert_eq!(ids(&r), [1, 3, 4]);
        r.click("view-View 2");
        assert_eq!(seen(&r), [3]);
        // one made while some are hidden is seen
        r.a.sel = vec![pick(&r, true, [5.0, 10.0, 5.0])];
        r.a.run_tool("m_note");
        frames(&mut r);
        r.a.callouts.sel = None;
        assert_eq!(seen(&r), [3, 5]);
        r.click("callouts-all");
        r.frame(vec![]);
        assert_eq!(seen(&r), [1, 3, 4, 5]);
        // kept in the file; and one from before there were numbers gets them
        let text = r.a.doc.to_json();
        assert_eq!(Document::from_json(&text).unwrap(), r.a.doc);
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        old["format_version"] = 2.into();
        old["named_views"].as_array_mut().unwrap().pop();
        old["callouts"].as_array_mut().unwrap().iter_mut().for_each(|c| drop(c.as_object_mut().unwrap().remove("id")));
        let old = Document::from_json(&old.to_string()).unwrap();
        assert_eq!((old.callouts.iter().map(|c| c.id).collect::<Vec<_>>(), old.format_needed()), (vec![1, 2, 3, 4], 2));
    }
}
