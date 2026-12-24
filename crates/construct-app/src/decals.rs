//! Decals in the Render workspace: a picture from a file on the face that is selected, and
//! where it stands on it.

use super::*;
use construct_model::decal::{Decal, PREFIX};

#[derive(Default)]
pub struct DecalsUi {
    /// The one being edited, outlined in the view.
    open: Option<usize>,
    /// Sizes of pictures read, by file and its length; none for one that cannot be read.
    sizes: std::collections::HashMap<(String, usize), Option<[f64; 2]>>,
}

impl App {
    fn picture_size(&mut self, file: &str) -> Option<[f64; 2]> {
        let bytes = self.doc.attachments.get(file)?;
        *self.decals.sizes.entry((file.into(), bytes.len())).or_insert_with(|| construct_render::Picture::read(bytes).ok().map(|p| p.size().map(|n| n as f64)))
    }

    /// Embeds a picture and puts it on a face, half as wide as the model is large.
    fn add_decal(&mut self, on: &FaceRef, path: &std::path::Path) {
        let read = std::fs::metadata(path).map_err(|e| e.to_string()).and_then(|m| {
            // looked at before it is read, which a file of any size would be
            if m.len() > construct_render::picture::MOST_BYTES as u64 {
                return Err(format!("a picture of {} MB; {} are the most", m.len() >> 20, construct_render::picture::MOST_BYTES >> 20));
            }
            let b = std::fs::read(path).map_err(|e| e.to_string())?;
            construct_render::Picture::read(&b).map(|_| b)
        });
        let bytes = match read {
            Ok(b) => b,
            Err(e) => return self.error(format!("{}: {e}", path.display())),
        };
        let name = path.file_stem().unwrap_or_default().to_string_lossy().chars().filter(|c| !c.is_control()).collect::<String>();
        let plain: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).take(60).collect();
        let kind = if bytes.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        // the same picture again is embedded once
        let known = self.doc.attachments.iter().find(|(n, b)| n.starts_with(PREFIX) && **b == bytes).map(|(n, _)| n.clone());
        let file = known.clone().unwrap_or_else(|| (1..).map(|i| if i == 1 { format!("{PREFIX}{plain}.{kind}") } else { format!("{PREFIX}{plain}-{i}.{kind}") }).find(|n| !self.doc.attachments.contains_key(n)).expect("some number is free"));
        let width = (f64::from(self.model_extent) / 4.0).clamp(1.0, 1e4).round();
        let mut decals = self.doc.decals.clone();
        decals.push(Decal { name: if name.trim().is_empty() { "Decal".into() } else { name }, picture: file.clone(), body: on.body, face: on.name.clone(), width, at: [0.0; 2], angle: 0.0, opacity: 1.0 });
        let mut cmds = vec![];
        if known.is_none() {
            cmds.push(Command::Attach { name: file, bytes });
        }
        self.decals.open = Some(decals.len() - 1);
        cmds.push(Command::SetDecals { decals });
        match self.hist.apply_all(&mut self.doc, "Decal", &cmds) {
            Ok(_) => self.want += 1,
            Err(e) => self.error(format!("Decal: {e}")),
        }
    }

    pub(super) fn decals_ui(&mut self, ui: &mut egui::Ui) {
        self.end_drag(ui);
        let mut marks: Vec<(String, egui::Rect)> = vec![];
        let faces = self.sel_faces();
        let mut add = None;
        ui.horizontal(|ui| {
            let r = ui.add_enabled(faces.len() == 1, egui::Button::new("Add a decal…")).on_hover_text("a PNG or JPEG picture on the selected face").on_disabled_hover_text("click a face first");
            marks.push(("decal-add".into(), r.rect));
            if r.clicked() {
                // CONSTRUCT_PICTURE stands in for the file window in scripted runs, which open none
                let file = std::env::var_os("CONSTRUCT_PICTURE").map(std::path::PathBuf::from);
                add = file.or_else(|| if self.shot.is_some() { None } else { rfd::FileDialog::new().set_title("Decal").add_filter("Picture", &["png", "jpg", "jpeg"]).pick_file() });
            }
            if faces.len() != 1 {
                ui.label(RichText::new("Click a face to put a picture on it.").small().weak());
            }
        });
        if let Some(p) = add {
            self.add_decal(&faces[0], &p);
        }
        let mut all = self.doc.decals.clone();
        let (mut changed, mut drop) = (false, None);
        for (i, d) in all.iter_mut().enumerate() {
            let there = self.scene.as_ref().and_then(|s| s.body(d.body)).is_some_and(|b| b.face_names.contains(&d.face));
            let size = self.picture_size(&d.picture);
            let open = self.decals.open == Some(i);
            ui.horizontal(|ui| {
                let r = ui.selectable_label(open, &d.name);
                marks.push((format!("decal{i}"), r.rect));
                if r.clicked() {
                    self.decals.open = (!open).then_some(i);
                }
                let r = ui.small_button("×").on_hover_text("delete");
                marks.push((format!("decal-delete{i}"), r.rect));
                if r.clicked() {
                    drop = Some(i);
                }
                if !there {
                    ui.colored_label(Color32::from_rgb(255, 170, 60), "its face is gone");
                } else if size.is_none() {
                    ui.colored_label(Color32::from_rgb(255, 170, 60), "its picture cannot be read");
                }
            });
            if !open {
                continue;
            }
            let far = f64::from(self.model_extent).max(1.0);
            let [right, up] = &mut d.at;
            ui.indent(("decal", i), |ui| {
                for (t, v, range, log) in [
                    ("Width, mm", &mut d.width, 0.1..=far * 2.0, true),
                    ("To the right, mm", right, -far..=far, false),
                    ("Up, mm", up, -far..=far, false),
                    ("Turned °", &mut d.angle, -180.0..=180.0, false),
                    ("Opacity", &mut d.opacity, 0.0..=1.0, false),
                ] {
                    let mut x = *v;
                    let r = ui.add(egui::Slider::new(&mut x, range).logarithmic(log).max_decimals(2).clamping(egui::SliderClamping::Never).text(t));
                    marks.push((format!("decal-{}{i}", t.split([' ', ',']).next().unwrap_or_default().to_lowercase()), r.rect));
                    if r.changed() {
                        *v = x;
                        changed = true;
                    }
                }
                d.width = d.width.clamp(0.01, 1e5);
                d.opacity = d.opacity.clamp(0.0, 1.0);
                if let Some([w, h]) = size {
                    ui.label(RichText::new(format!("{:.1} × {:.1} mm, {w} × {h} pixels", d.width, d.width * h / w)).small().weak());
                }
            });
        }
        if let Some(i) = drop {
            all.remove(i);
            self.decals.open = None;
            self.apply(Command::SetDecals { decals: all });
        } else if changed {
            self.apply_drag(ui, Command::SetDecals { decals: all });
        }
        if !self.doc.decals.is_empty() {
            ui.label(RichText::new("Seen in a render; the view shows the outline of the one chosen here.").small().weak());
        }
        self.mark_handles(marks);
    }

    /// The outline of the decal being edited, on its face, a tick at its top.
    pub(super) fn decal_outline(&mut self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        // not over a finished render, which shows the picture itself
        if self.ui_cfg.space != Space::Render || self.raytrace.session.is_some() {
            return;
        }
        let Some(d) = self.decals.open.and_then(|i| self.doc.decals.get(i)).cloned() else { return };
        let Some([w, h]) = self.picture_size(&d.picture) else { return };
        let Some((_, p)) = self.scene.as_ref().and_then(|s| s.body(d.body)).and_then(|b| construct_io::decal_place(b, &d)) else { return };
        let half = DVec2::new(d.width, d.width * h / w) / 2.0;
        let turn = DVec2::from_angle(d.angle.to_radians());
        let to = |q: DVec2| self.cam.project(p.on(DVec2::from(d.at) + turn.rotate(q * half)), size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let corners = [DVec2::new(-1.0, 1.0), DVec2::ONE, DVec2::new(1.0, -1.0), -DVec2::ONE];
        let side = |a: DVec2, b: DVec2| (0..=24).filter_map(|k| to(a.lerp(b, f64::from(k) / 24.0))).collect::<Vec<_>>();
        let line = egui::Stroke::new(1.5, Color32::from_rgb(90, 180, 255));
        for i in 0..4 {
            painter.add(egui::Shape::line(side(corners[i], corners[(i + 1) % 4]), line));
        }
        painter.add(egui::Shape::line(side(DVec2::new(0.0, 1.0), DVec2::new(0.0, 0.7)), line));
    }
}
