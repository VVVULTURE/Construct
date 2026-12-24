//! The appearance library in the Render workspace: pick a body and then an appearance, or an
//! appearance and then the bodies to give it to. Or single faces, over their body's.

use super::*;
use construct_model::look::{Look, Named, Surface, library};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

/// Pixels a swatch is drawn at, and its size on screen.
const PIXELS: usize = 72;
const SIDE: f32 = 36.0;

#[derive(Default)]
pub struct LooksUi {
    /// The appearance clicked bodies are given.
    pub brush: Option<Named>,
    /// Appearances go on single faces, not whole bodies.
    single: bool,
    /// Pictures of appearances on a ball, by what they are.
    balls: HashMap<String, egui::TextureHandle>,
    asked: HashSet<String>,
    inbox: Option<(mpsc::Sender<Ball>, mpsc::Receiver<Ball>)>,
    /// A drag on a slider or colour is under way, and is one undo step.
    dragging: bool,
    name: String,
    search: String,
}

type Ball = (String, Vec<u8>);

/// What an appearance goes on: a body, or one of its faces.
type Target = (BodyId, Option<String>);

fn key(l: &Look) -> String {
    format!("{l:?}")
}

/// A button that shows a colour as bodies do (sRGB) and changes it only when it is edited.
pub(super) fn colour_button(ui: &mut egui::Ui, rgb: &mut [f32; 3]) -> egui::Response {
    let mut c = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let r = ui.color_edit_button_srgb(&mut c);
    if r.changed() {
        *rgb = c.map(|v| f32::from(v) / 255.0);
    }
    r
}

/// A ball of 20 mm with an appearance on it, small.
fn ball(l: &Look) -> Vec<u8> {
    let (rings, around) = (24u32, 48u32);
    let mut positions = Vec::new();
    for i in 0..=rings {
        let a = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=around {
            let b = std::f32::consts::TAU * j as f32 / around as f32;
            positions.push([a.sin() * b.cos() * 20.0, a.sin() * b.sin() * 20.0, a.cos() * 20.0]);
        }
    }
    let mut indices = Vec::new();
    for i in 0..rings {
        for j in 0..around {
            let (a, b) = (i * (around + 1) + j, (i + 1) * (around + 1) + j);
            indices.extend([a, b, b + 1, a, b + 1, a + 1]);
        }
    }
    let meshes = [construct_render::Mesh { positions, indices, color: l.rgb.map(|c| c.powf(2.2)), finish: construct_io::look_finish(l), cover: None, layers: vec![], place: Default::default() }];
    let mut cam = construct_render::Camera::fit(&meshes, 45.0, 25.0);
    cam.fov_y *= 0.66;
    let st = construct_render::Settings { width: PIXELS, height: PIXELS, samples: 24, ground: false, background: Some(glam::Vec3::new(0.15, 0.16, 0.19)), threads: 2, ..Default::default() };
    construct_render::render(&meshes, &cam, &st, None).rgba
}

impl App {
    /// The appearance a body has now, whether from its material or chosen.
    fn look_of(&self, id: BodyId) -> Look {
        let f = construct_io::body_finish(&self.doc, id);
        Look {
            rgb: self.body_colour(id, self.body_index(id).unwrap_or(0)),
            surface: Surface { metal: f.metal, roughness: f.roughness, clear: f.transmission },
            texture: f.pattern.name().into(),
        }
    }

    /// What is selected, as the panel gives appearances: bodies or faces.
    fn look_targets(&self) -> Vec<Target> {
        if self.looks.single { self.sel_faces().into_iter().map(|f| (f.body, Some(f.name))).collect() } else { self.sel_bodies().into_iter().map(|b| (b, None)).collect() }
    }

    fn own_face_look(&self, (body, face): &Target) -> Option<&Look> {
        self.doc.face_looks.get(body)?.get(face.as_ref()?)
    }

    fn look_command((body, face): &Target, look: Option<&Look>) -> Command {
        let (body, look) = (*body, look.cloned());
        match face {
            Some(f) => Command::SetFaceLook { body, face: f.clone(), look },
            None => Command::SetBodyLook { body, look },
        }
    }

    fn give_look(&mut self, to: &[Target], look: Option<&Look>) {
        let cmds: Vec<Command> = to.iter().map(|t| Self::look_command(t, look)).collect();
        match self.hist.apply_all(&mut self.doc, "Appearance", &cmds) {
            Ok(_) => self.want += 1,
            Err(e) => self.error(format!("Appearance: {e}")),
        }
    }

    /// A change that may be one of many in a drag: those after the first join its undo step.
    pub(super) fn apply_drag(&mut self, ui: &egui::Ui, cmd: Command) {
        if self.looks.dragging && self.hist.amend(&mut self.doc, &cmd).is_ok() {
            self.want += 1;
        } else {
            self.apply(cmd);
        }
        self.looks.dragging = ui.input(|i| i.pointer.any_down());
    }

    /// Ends the undo step of a drag once nothing is held down.
    pub(super) fn end_drag(&mut self, ui: &egui::Ui) {
        if !ui.input(|i| i.pointer.any_down()) {
            self.looks.dragging = false;
        }
    }

    /// A click in the viewport while an appearance is held. Returns whether it was used.
    pub(super) fn look_click(&mut self, hit: &Option<Hit>) -> bool {
        if self.ui_cfg.space != Space::Render {
            return false;
        }
        let Some(b) = self.looks.brush.clone() else { return false };
        let to = match hit.as_ref().and_then(|h| self.hit_to_sel(h)) {
            Some(Sel::Face { body, name, .. }) if self.looks.single => (body, Some(name)),
            Some(Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Body(body)) if !self.looks.single => (body, None),
            _ => return true,
        };
        self.give_look(&[to], Some(&b.look));
        true
    }

    fn swatch(&mut self, ui: &mut egui::Ui, n: &Named, on: bool) -> egui::Response {
        let k = key(&n.look);
        if !self.looks.balls.contains_key(&k) && self.looks.asked.insert(k.clone()) {
            let tx = self.looks.inbox.get_or_insert_with(mpsc::channel).0.clone();
            let look = n.look.clone();
            // one at a time, so a whole library does not take the machine over
            static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _one = TURN.lock();
                let _ = tx.send((key(&look), ball(&look)));
                ctx.request_repaint();
            });
        }
        let (rect, r) = ui.allocate_exact_size(egui::vec2(SIDE + 6.0, SIDE + 6.0), egui::Sense::click());
        let inner = rect.shrink(3.0);
        match self.looks.balls.get(&k) {
            Some(t) => {
                let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(t.id(), inner, whole, Color32::WHITE);
            }
            None => {
                let c = n.look.rgb.map(|v| (v * 255.0) as u8);
                ui.painter().circle_filled(inner.center(), SIDE * 0.42, Color32::from_rgb(c[0], c[1], c[2]));
            }
        }
        if on || r.hovered() {
            let c = if on { Color32::from_rgb(0, 130, 230) } else { Color32::from_gray(130) };
            ui.painter().rect_stroke(rect.shrink(1.0), 4.0, egui::Stroke::new(if on { 2.0 } else { 1.0 }, c), egui::StrokeKind::Inside);
        }
        r.on_hover_text(&n.name)
    }

    pub(super) fn looks_ui(&mut self, ui: &mut egui::Ui) {
        if let Some((_, rx)) = &self.looks.inbox {
            for (k, rgba) in rx.try_iter().collect::<Vec<_>>() {
                let t = ui.ctx().load_texture("look", egui::ColorImage::from_rgba_unmultiplied([PIXELS, PIXELS], &rgba), egui::TextureOptions::LINEAR);
                self.looks.balls.insert(k, t);
            }
        }
        self.end_drag(ui);
        let mut marks: Vec<(String, egui::Rect)> = Vec::new();
        ui.horizontal(|ui| {
            ui.label("On");
            for (v, t, key) in [(false, "whole bodies", "look-bodies"), (true, "single faces", "look-faces")] {
                marks.push((key.into(), ui.selectable_value(&mut self.looks.single, v, t).rect));
            }
        });
        let what = if self.looks.single { "face" } else { "body" };
        let many = if self.looks.single { "faces" } else { "bodies" };
        let chosen = self.look_targets();
        let now = chosen.first().map(|t| self.own_face_look(t).cloned().unwrap_or_else(|| self.look_of(t.0)));
        match (&self.looks.brush, chosen.len()) {
            (Some(b), _) => {
                let name = b.name.clone();
                ui.colored_label(Color32::from_rgb(90, 180, 255), format!("{name}: click the {many} to give it to."));
                let r = ui.button("Done (Esc)");
                marks.push(("look-done".into(), r.rect));
                if r.clicked() {
                    self.looks.brush = None;
                }
            }
            (None, 0) => {
                ui.label(RichText::new(format!("Click a {what} and then an appearance, or an appearance and then {many}.")).small().weak());
            }
            (None, n) => {
                let name = self.scene.as_ref().and_then(|s| s.body(chosen[0].0)).map(|b| b.name.clone()).unwrap_or_default();
                ui.label(match &chosen[0].1 {
                    Some(f) if n == 1 => format!("For face {f} of {name}"),
                    None if n == 1 => format!("For {name}"),
                    _ => format!("For {n} {many}"),
                });
            }
        }
        ui.add(egui::TextEdit::singleline(&mut self.looks.search).hint_text("Search appearances").desired_width(f32::INFINITY));
        let find = self.looks.search.trim().to_lowercase();
        let mut groups: Vec<(String, Vec<Named>)> = library().into_iter().map(|(g, n)| (g.to_string(), n)).collect();
        if !self.ui_cfg.looks.is_empty() {
            groups.insert(0, ("My appearances".into(), self.ui_cfg.looks.clone()));
        }
        let (mut picked, mut drop) = (None, None);
        for (g, mut names) in groups {
            let mine = g == "My appearances";
            if !find.is_empty() && !g.to_lowercase().contains(&find) {
                names.retain(|n| n.name.to_lowercase().contains(&find));
            }
            if names.is_empty() {
                continue;
            }
            let head = egui::CollapsingHeader::new(&g).id_salt(("looks", &g)).default_open(mine || g == "Metal").open((!find.is_empty()).then_some(true)).show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                ui.horizontal_wrapped(|ui| {
                    for n in &names {
                        let on = match &self.looks.brush {
                            Some(b) => b == n,
                            None => now.as_ref() == Some(&n.look),
                        };
                        let r = self.swatch(ui, n, on);
                        marks.push((format!("look-{}", n.name), r.rect));
                        if r.clicked() {
                            picked = Some(n.clone());
                        }
                        if mine {
                            r.context_menu(|ui| {
                                if ui.button("Delete").clicked() {
                                    drop = Some(n.name.clone());
                                    ui.close();
                                }
                            });
                        }
                    }
                });
            });
            marks.push((format!("looks-{g}"), head.header_response.rect));
        }
        if let Some(n) = drop {
            self.ui_cfg.looks.retain(|x| x.name != n);
            self.save_ui();
        }
        if let Some(n) = picked {
            if !chosen.is_empty() && self.looks.brush.is_none() {
                self.give_look(&chosen, Some(&n.look));
            } else {
                // the same one again puts it down
                self.looks.brush = if self.looks.brush.as_ref() == Some(&n) { None } else { Some(n) };
            }
        } else if let (Some(mut l), None) = (now, &self.looks.brush) {
            ui.add_space(4.0);
            let mut changed = false;
            egui::Grid::new("look-edit").num_columns(2).show(ui, |ui| {
                ui.label("Colour");
                changed |= colour_button(ui, &mut l.rgb).changed();
                ui.end_row();
                for (t, v, tip) in [
                    ("Metal", &mut l.surface.metal, "0 paint or plastic, 1 bare metal"),
                    ("Roughness", &mut l.surface.roughness, "0 a mirror, 1 fully matt"),
                    ("Clear", &mut l.surface.clear, "how much light passes through; seen in a render"),
                ] {
                    ui.label(t);
                    let mut x = *v;
                    let r = ui.add(egui::Slider::new(&mut x, 0.0..=1.0).fixed_decimals(2)).on_hover_text(tip);
                    marks.push((format!("look-{}", t.to_lowercase()), r.rect));
                    if r.changed() {
                        *v = x;
                        changed = true;
                    }
                    ui.end_row();
                }
                ui.label("Texture");
                let r = egui::ComboBox::from_id_salt("look-texture").selected_text(&l.texture).show_ui(ui, |ui| {
                    for t in construct_model::TEXTURES {
                        changed |= ui.selectable_value(&mut l.texture, t.into(), t).changed();
                    }
                });
                marks.push(("look-texture".into(), r.response.rect));
                ui.end_row();
            });
            if changed {
                if let [one] = &chosen[..] {
                    self.apply_drag(ui, Self::look_command(one, Some(&l)));
                } else {
                    self.give_look(&chosen, Some(&l));
                }
            }
            let own = chosen.iter().any(|t| match t {
                (_, Some(_)) => self.own_face_look(t).is_some(),
                (b, None) => self.doc.body_finishes.contains_key(b) || self.doc.body_appearance.contains_key(b) || self.doc.body_textures.contains_key(b),
            });
            let (label, tip) = if self.looks.single { ("As its body", "drop the face's appearance and look like the rest of the body") } else { ("As its material", "drop the appearance and look like what it is made of") };
            let r = ui.add_enabled(own, egui::Button::new(label)).on_hover_text(tip);
            marks.push(("look-none".into(), r.rect));
            if r.clicked() {
                self.give_look(&chosen, None);
            }
            ui.horizontal(|ui| {
                marks.push(("look-name".into(), ui.add(egui::TextEdit::singleline(&mut self.looks.name).hint_text("name").desired_width(120.0)).rect));
                let r = ui.button("Keep as mine").on_hover_text("adds it to My appearances, for every design");
                marks.push(("look-keep".into(), r.rect));
                if r.clicked() {
                    match self.ui_cfg.keep_look(Named { name: self.looks.name.trim().into(), look: l }) {
                        Ok(()) => {
                            self.looks.name.clear();
                            self.save_ui();
                        }
                        Err(e) => self.error(e),
                    }
                }
            });
        }
        self.mark_handles(marks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn showing_a_colour_does_not_change_it() {
        let ctx = egui::Context::default();
        let mut rgb = [0.62, 0.123_456, 0.9];
        for _ in 0..3 {
            let mut out = None;
            let mut shown = ctx.run_ui(egui::RawInput::default(), |ui| out = Some(colour_button(ui, &mut rgb).changed()));
            // nothing draws this, so its textures go nowhere
            shown.textures_delta.clear();
            assert_eq!(out, Some(false));
        }
        assert_eq!(rgb, [0.62, 0.123_456, 0.9]);
    }

    #[test]
    fn a_ball_shows_the_appearance_on_it() {
        let mid = |n: &str| {
            let b = ball(&construct_model::look::by_name(n).unwrap());
            assert_eq!(b.len(), PIXELS * PIXELS * 4);
            // the mean of the middle, and the corner left as the panel
            let mut s = [0u32; 3];
            for y in PIXELS / 3..PIXELS * 2 / 3 {
                for x in PIXELS / 3..PIXELS * 2 / 3 {
                    (0..3).for_each(|c| s[c] += u32::from(b[(y * PIXELS + x) * 4 + c]));
                }
            }
            (s.map(|v| v / (PIXELS / 3 * (PIXELS / 3)) as u32), [b[0], b[1], b[2]])
        };
        let (red, corner) = mid("Gloss red");
        assert!(red[0] > 2 * red[1] && red[0] > 2 * red[2], "{red:?}");
        assert!(corner.iter().all(|v| *v < 60), "{corner:?}");
        let (blue, _) = mid("Matt blue");
        assert!(blue[2] > blue[0] + 30, "{blue:?}");
    }
}
