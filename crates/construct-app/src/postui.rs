//! Which machine milling programs are written for: one of the families that are always there, or
//! a post of one's own, made and changed in a window.

use super::*;
use construct_slice::ownpost::{Comments, Named, OwnPost};
use construct_slice::tools::Post;

/// Kept beside the cutters.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Kept {
    posts: Vec<OwnPost>,
    /// The machine chosen last, by its name.
    machine: String,
}

#[derive(Default)]
pub(super) struct Posts {
    path: Option<PathBuf>,
    own: Vec<OwnPost>,
    /// Why the file could not be read. It is not written over then: what is in it may be put right by hand.
    locked: Option<String>,
    /// The one programs are written with; none: the family itself.
    picked: Option<usize>,
    /// The one being changed, and which it was.
    edit: Option<(OwnPost, Option<usize>)>,
}

impl Posts {
    /// Those kept in a file, and the family programs are to be made for.
    pub fn load(path: Option<PathBuf>) -> (Posts, Post) {
        let read = path.as_deref().map_or(Ok(Kept::default()), |p| match std::fs::read_to_string(p) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{} cannot be read: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
            Err(e) => Err(format!("{} cannot be read: {e}", p.display())),
        });
        let (kept, locked) = match read {
            Ok(k) => (k, None),
            Err(e) => (Kept::default(), Some(e)),
        };
        // one that fails the check stays, to be put right, but is not chosen
        let own = kept.posts;
        let picked = own.iter().position(|p| p.name == kept.machine && p.check().is_ok());
        let base = picked.map(|i| own[i].base).or(Post::parse(&kept.machine)).unwrap_or(Post::Generic);
        (Posts { path, own, locked, picked, edit: None }, base)
    }

    fn save(&self, base: Post) -> Result<(), String> {
        let Some(p) = &self.path else { return Ok(()) };
        if let Some(e) = &self.locked {
            return Err(format!("{e}. It is left as it is: put it right or move it away, then start again"));
        }
        let machine = self.picked().map_or(base.label().to_string(), |o| o.name.clone());
        let text = serde_json::to_string_pretty(&Kept { posts: self.own.clone(), machine }).map_err(|e| e.to_string())?;
        let new = p.with_extension("json.new");
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, p)).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn picked(&self) -> Option<&OwnPost> {
        self.picked.and_then(|i| self.own.get(i))
    }

    /// The program as this machine reads it.
    pub fn write(&self, program: &str, design: &str, cutters: &[Named]) -> Result<String, String> {
        self.picked().map_or_else(|| Ok(program.into()), |p| p.write(program, design, cutters).map_err(|e| format!("{}: {e}", p.name)))
    }

    /// The ending of the file.
    pub fn ending(&self) -> &str {
        self.picked().map_or("nc", |p| &p.ending)
    }
}

impl App {
    /// The machines to choose from.
    pub(super) fn machine_ui(&mut self, ui: &mut egui::Ui) {
        let mut marks = vec![];
        let was = (self.posts.picked, self.camlib.post);
        let mut wrong = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Machine");
            for p in Post::ALL {
                let r = ui.selectable_label(self.posts.picked.is_none() && self.camlib.post == p, p.label());
                marks.push((format!("mill-post-{}", p.label()), r.rect));
                if r.clicked() {
                    (self.posts.picked, self.camlib.post) = (None, p);
                }
            }
            for (i, p) in self.posts.own.iter().enumerate() {
                if let Err(e) = p.check() {
                    let r = ui.button(RichText::new(format!("{} !", p.name)).color(Color32::from_rgb(255, 180, 80))).on_hover_text(format!("cannot be used as it is. {e}. Click to change it"));
                    marks.push((format!("mill-own-{i}"), r.rect));
                    if r.clicked() {
                        wrong = Some(i);
                    }
                    continue;
                }
                let r = ui.selectable_label(self.posts.picked == Some(i), &p.name).on_hover_text(format!("your own, on {}", p.base.label()));
                marks.push((format!("mill-own-{i}"), r.rect));
                if r.clicked() {
                    (self.posts.picked, self.camlib.post) = (Some(i), p.base);
                }
            }
            let (text, tip) = if self.posts.picked.is_some() { ("Change…", "the lines of your own machine") } else { ("Own…", "a machine of your own: its lines at the start, the change of cutter and the end") };
            let r = ui.button(text).on_hover_text(tip);
            marks.push(("post-edit".into(), r.rect));
            if r.clicked() {
                let mine = self.posts.picked().cloned().unwrap_or(OwnPost { base: self.camlib.post, end: if self.camlib.post == Post::LinuxCnc { "M2" } else { "M30" }.into(), ..Default::default() });
                self.posts.edit = Some((mine, self.posts.picked));
            }
        });
        self.mark_handles(marks);
        if let Some(i) = wrong {
            self.posts.edit = self.posts.own.get(i).map(|p| (p.clone(), Some(i)));
        }
        let says = self.camlib.post.says();
        if self.posts.picked.is_none() && !says.is_empty() {
            ui.label(RichText::new(format!("{}: {says}", self.camlib.post.label())).weak().small());
        }
        if let Some(e) = &self.posts.locked {
            ui.add(egui::Label::new(RichText::new(format!("Your own machines are not here: {e}. The file is left as it is.")).color(Color32::from_rgb(255, 180, 80))).wrap());
        }
        if was != (self.posts.picked, self.camlib.post) {
            self.keep_posts();
        }
    }

    fn keep_posts(&mut self) {
        if let Err(e) = self.posts.save(self.camlib.post) {
            self.error(format!("The machine is not kept: {e}"));
        }
    }

    pub(super) fn post_window(&mut self, ctx: &egui::Context) {
        let Some((mut p, of)) = self.posts.edit.take() else { return };
        let (mut open, mut marks, mut save, mut drop) = (true, vec![], false, false);
        egui::Window::new("Your own machine").default_pos([260.0, 180.0]).open(&mut open).collapsible(false).default_width(460.0).show(ctx, |ui| {
            ui.label(RichText::new("The moves are made and checked as for the machine it is based on. These lines go round them; {design}, {number}, {name} and {diameter} stand for the design and the cutter.").weak().small());
            egui::Grid::new("own-post").num_columns(2).show(ui, |ui| {
                ui.label("Name");
                marks.push(("post-name".to_string(), ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(320.0)).rect));
                ui.end_row();
                ui.label("Based on");
                ui.horizontal(|ui| {
                    for b in Post::ALL {
                        ui.selectable_value(&mut p.base, b, b.label());
                    }
                });
                ui.end_row();
                for (key, label, tip, text) in [
                    ("start", "Start", "after the units and the zero are set, such as G91 G28 Z0 and in the next line G90", &mut p.start),
                    ("change", "Cutter change", "in place of the program's own: T{number} M6, or M0 to do it by hand, then G43 H{number}. Not used on GRBL, whose programs have one cutter each", &mut p.change),
                    ("on", "Spindle on", "after the spindle starts: M8 for coolant, G4 P2 to wait for two seconds (on Fanuc G4 P2000)", &mut p.spindle_on),
                    ("off", "Spindle off", "before it stops: M9", &mut p.spindle_off),
                    ("end", "End", "in place of M30", &mut p.end),
                ] {
                    ui.label(label).on_hover_text(tip);
                    let rows = text.lines().count().clamp(1, 6);
                    marks.push((format!("post-{key}"), ui.add(egui::TextEdit::multiline(text).code_editor().desired_rows(rows).desired_width(320.0).hint_text(tip)).rect));
                    ui.end_row();
                }
                let tip = "Lowest safe Z of the machine, in its own coordinates: where nothing can be hit, with the longest cutter in. Lines with G53 go no lower. Not set, only G53 G0 Z0 is allowed";
                ui.label("Lowest safe Z").on_hover_text(tip);
                ui.horizontal(|ui| {
                    let mut on = p.lowest_z.is_some();
                    let r = ui.checkbox(&mut on, "in the machine's own coordinates").on_hover_text(tip);
                    marks.push(("post-lowest".into(), r.rect));
                    if r.changed() {
                        p.lowest_z = on.then_some(0.0);
                    }
                    if let Some(z) = &mut p.lowest_z {
                        ui.add(egui::DragValue::new(z).speed(1.0).suffix(" mm")).on_hover_text(tip);
                    }
                });
                ui.end_row();
                ui.label("Comments");
                ui.horizontal(|ui| {
                    for (c, t) in [(Comments::Round, "(like this)"), (Comments::Semicolon, "; like this"), (Comments::None, "none")] {
                        ui.selectable_value(&mut p.comments, c, t);
                    }
                });
                ui.end_row();
                ui.label("Line numbers");
                ui.add(egui::DragValue::new(&mut p.numbers).range(0..=100).prefix("by ").custom_formatter(|n, _| if n == 0.0 { "0: none".into() } else { format!("{n}") }));
                ui.end_row();
                ui.label("File ending");
                ui.add(egui::TextEdit::singleline(&mut p.ending).desired_width(60.0));
                ui.end_row();
            });
            let twice = self.posts.own.iter().enumerate().any(|(i, o)| Some(i) != of && o.name.eq_ignore_ascii_case(p.name.trim()));
            let wrong = p.check().err().or(twice.then(|| format!("there is one called {} already", p.name.trim())));
            match &wrong {
                Some(e) => ui.colored_label(Color32::from_rgb(255, 180, 80), e),
                None => ui.label(RichText::new("These lines are your own risk. Only what is known to leave the machine as the program needs it is let through, but nothing here has run on yours: try it without a cutter and with your hand on the stop first.").weak()),
            };
            ui.horizontal(|ui| {
                let r = ui.add_enabled(wrong.is_none(), egui::Button::new("Save"));
                marks.push(("post-save".into(), r.rect));
                save = r.clicked();
                if of.is_some() {
                    let r = ui.button("Delete");
                    marks.push(("post-delete".into(), r.rect));
                    drop = r.clicked();
                }
            });
        });
        self.mark_handles(marks);
        if save {
            p.name = p.name.trim().into();
            self.camlib.post = p.base;
            let at = of.unwrap_or(self.posts.own.len());
            if at < self.posts.own.len() {
                self.posts.own[at] = p;
            } else {
                self.posts.own.push(p);
            }
            self.posts.picked = Some(at);
            self.keep_posts();
        } else if let Some(i) = of.filter(|_| drop) {
            self.posts.own.remove(i);
            self.posts.picked = None;
            self.keep_posts();
        } else if open {
            self.posts.edit = Some((p, of));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    #[test]
    fn a_machine_of_ones_own_is_made_by_clicks_and_kept() {
        let mut r = Run::new();
        r.size = egui::vec2(1800.0, 1400.0);
        let p = std::env::temp_dir().join(format!("construct-posts-{}.json", std::process::id()));
        r.a.posts = Posts::load(Some(p.clone())).0;
        r.add("20");
        r.shown();
        r.a.run_tool("mill");
        r.a.camlib.tab = 1;
        let click = |r: &mut Run, name: &str| {
            (0..12).for_each(|_| r.frame(vec![]));
            r.click(name);
            r.frame(vec![]);
        };
        let write = |r: &mut Run, name: &str, text: &str| {
            click(r, name);
            r.frame(vec![egui::Event::Text(text.into())]);
        };
        click(&mut r, "mill-without");
        click(&mut r, "post-edit");
        write(&mut r, "post-on", "G0 X5");
        write(&mut r, "post-name", "Router");
        // a move nothing follows: it cannot be saved
        click(&mut r, "post-save");
        assert!(r.a.posts.own.is_empty() && r.a.posts.edit.is_some());
        r.a.posts.edit.as_mut().unwrap().0.spindle_on = "M8".into();
        click(&mut r, "post-save");
        assert!(r.a.posts.edit.is_none());
        // it is there again at the next start, and chosen
        let (again, base) = Posts::load(Some(p.clone()));
        assert_eq!((again.picked().map(|p| p.name.as_str()), base), (Some("Router"), Post::Generic));
        assert_eq!(again.write("G21 G90 G17 G94\nM3 S100\nM5\nM30\n", "d", &[]).unwrap(), "G21 G90 G17 G94\nM3 S100\nM8\nM5\nM30\n");
        click(&mut r, "mill-post-GRBL");
        assert!(matches!(Posts::load(Some(p.clone())), (Posts { picked: None, own, .. }, Post::Grbl) if own.len() == 1));
        // one that an older version let through is kept and shown, but not chosen, and can be put right
        let old = std::fs::read_to_string(&p).unwrap().replace("\"start\": \"\"", "\"start\": \"G28 Z0\"").replace("\"machine\": \"GRBL\"", "\"machine\": \"Router\"");
        std::fs::write(&p, &old).unwrap();
        r.a.posts = Posts::load(Some(p.clone())).0;
        assert!(r.a.posts.own.len() == 1 && r.a.posts.picked.is_none() && old.contains("G28 Z0") && old.contains("Router\"\n"));
        click(&mut r, "mill-own-0");
        r.frame(vec![]);
        assert!(r.a.posts.picked.is_none() && r.a.posts.edit.as_ref().is_some_and(|e| e.1 == Some(0)));
        click(&mut r, "post-save");
        assert!(r.a.posts.edit.is_some(), "it cannot be saved as it is");
        r.a.posts.edit.as_mut().unwrap().0.start = "G91 G28 Z0\nG90".into();
        click(&mut r, "post-save");
        assert!(r.a.posts.picked == Some(0) && std::fs::read_to_string(&p).unwrap().contains("G91 G28 Z0"));
        // how low it may go: until that is said it cannot be saved with a lower place
        click(&mut r, "post-edit");
        r.a.posts.edit.as_mut().unwrap().0.end = "G53 G0 Z-20\nM30".into();
        click(&mut r, "post-save");
        assert!(r.a.posts.edit.is_some());
        click(&mut r, "post-lowest");
        assert_eq!(r.a.posts.edit.as_ref().unwrap().0.lowest_z, Some(0.0));
        click(&mut r, "post-save");
        assert!(r.a.posts.edit.is_some(), "0 is not as low");
        r.a.posts.edit.as_mut().unwrap().0.lowest_z = Some(-25.0);
        click(&mut r, "post-save");
        assert!(r.a.posts.edit.is_none() && Posts::load(Some(p.clone())).0.own[0].lowest_z == Some(-25.0));
        // a file that cannot be read is never written over
        let whole = std::fs::read_to_string(&p).unwrap();
        let torn = &whole[..whole.len() / 2];
        std::fs::write(&p, torn).unwrap();
        r.a.posts = Posts::load(Some(p.clone())).0;
        assert!(r.a.posts.own.is_empty() && r.a.posts.locked.as_ref().is_some_and(|e| e.contains("cannot be read")));
        click(&mut r, "mill-post-Fanuc");
        assert!(r.a.posts.save(Post::Generic).unwrap_err().contains("left as it is"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), torn);
        std::fs::write(&p, &whole).unwrap();
        r.a.posts = Posts::load(Some(p.clone())).0;
        click(&mut r, "mill-own-0");
        click(&mut r, "post-edit");
        click(&mut r, "post-delete");
        assert!(Posts::load(Some(p.clone())).0.own.is_empty());
        std::fs::remove_file(&p).unwrap();
    }
}
