//! The Script window: a script is written or opened, run on a copy of the design in the
//! background, and what it made is put into the design as one step.
//!
//! Nothing runs unless Run is clicked.

use super::*;
use construct_script::{Done, Failed, Script};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};

const FIRST: &str = "// name: Row of posts
// input count = 5 : How many
// input step = 12 mm : From one to the next

let step = value(step);
let plate = block(value(count) * step, step, 3);
for i in 0..value(count).to_int() {
    let post = cylinder(3, 8 + 2 * i, [(i + 0.5) * step, step / 2, 0]);
    plate = join(plate, post);
}
print(`Volume: ${volume(plate)}`);
";

struct Running {
    rx: Receiver<Result<Done, Failed>>,
    stop: Arc<AtomicBool>,
    name: String,
    /// The design it was started on, by its history's revision.
    rev: u64,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// What waits until it is settled what happens to a script that is not saved.
enum Next {
    Text(String, Option<PathBuf>),
    Close,
}

pub(crate) struct ScriptUi {
    pub open: bool,
    text: String,
    file: Option<PathBuf>,
    /// The text as it is in the file, or was before anything was typed.
    kept: String,
    /// The text last read, and what was read from it.
    read: Option<(String, Result<Script, String>)>,
    /// What was put in for the inputs, by their names.
    values: std::collections::HashMap<String, String>,
    run: Option<Running>,
    said: Vec<String>,
    outcome: Option<Result<String, String>>,
    next: Option<Next>,
}

impl Default for ScriptUi {
    fn default() -> Self {
        ScriptUi { open: false, text: FIRST.into(), file: None, kept: FIRST.into(), read: None, values: Default::default(), run: None, said: vec![], outcome: None, next: None }
    }
}

impl ScriptUi {
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The script as it was read, and what is typed for its inputs.
    pub fn as_feature(&self) -> Option<(Script, Vec<(String, String)>)> {
        let (_, Ok(s)) = self.read.as_ref()? else { return None };
        Some((s.clone(), s.inputs.iter().map(|i| (i.name.clone(), self.values.get(&i.name).unwrap_or(&i.default).clone())).collect()))
    }

    fn unsaved(&self) -> bool {
        self.text != self.kept
    }

    /// Whether the app may close. If not, the window asks what is to happen to the script.
    pub fn may_close(&mut self) -> bool {
        if self.unsaved() {
            self.next = Some(Next::Close);
            self.open = true;
        }
        !self.unsaved()
    }

    fn show(&mut self, text: String, file: Option<PathBuf>) {
        *self = ScriptUi { open: true, kept: text.clone(), text, file, run: self.run.take(), ..Default::default() };
    }

    /// Another script in the window, after asking when this one is not saved.
    pub fn put(&mut self, text: String, file: Option<PathBuf>) {
        self.open = true;
        if self.unsaved() {
            self.next = Some(Next::Text(text, file));
        } else {
            self.show(text, file);
        }
    }

    /// What stays when another design is opened: the script, not what it is doing.
    pub fn without_run(self) -> ScriptUi {
        ScriptUi { run: None, outcome: None, ..self }
    }

    fn title(&self) -> String {
        self.file.as_ref().and_then(|p| p.file_stem()).map_or("Script".into(), |n| n.to_string_lossy().into_owned())
    }

    fn save(&mut self, as_new: bool) {
        let to = match &self.file {
            Some(p) if !as_new => Some(p.clone()),
            _ => {
                let mut f = rfd::FileDialog::new().add_filter("Construct script", &["rhai"]).set_file_name(format!("{}.rhai", self.title()));
                if let Some(d) = addin_dir().filter(|d| std::fs::create_dir_all(d).is_ok()) {
                    f = f.set_directory(d);
                }
                f.save_file()
            }
        };
        let Some(p) = to else { return };
        match std::fs::write(&p, &self.text) {
            Ok(()) => (self.kept, self.outcome, self.file) = (self.text.clone(), Some(Ok(format!("Saved {}", p.display()))), Some(p)),
            Err(e) => self.outcome = Some(Err(format!("{}: {e}", p.display()))),
        }
    }
}

/// The scripts in a folder, by name.
pub(crate) fn scan(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_script(p) && p.is_file()).collect();
    all.sort();
    all
}

pub(crate) fn is_script(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rhai"))
}

impl App {
    /// Shows a script file in the window. It is not run.
    pub(super) fn open_script(&mut self, p: PathBuf) {
        match construct_script::read_file(&p) {
            Ok(t) => self.script.put(t, Some(p)),
            Err(e) => self.error(format!("{}: {e}", p.display())),
        }
    }

    fn start_script(&mut self) {
        if self.sketch.is_some() || self.dialog.is_some() {
            self.script.outcome = Some(Err("Finish the current command first.".into()));
            return;
        }
        let Some((_, Ok(s))) = &self.script.read else { return };
        let s = s.clone();
        let values: Vec<String> = s.inputs.iter().map(|i| self.script.values.get(&i.name).unwrap_or(&i.default).clone()).collect();
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.script.run = Some(Running { rx, stop: stop.clone(), name: s.name.clone(), rev: self.hist.revision });
        (self.script.said, self.script.outcome) = (vec![], None);
        let doc = self.doc.clone();
        std::thread::spawn(move || {
            let make = || {
                let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
                construct_io::wire_engine(&mut e);
                e
            };
            let _ = tx.send(s.run(&values, &doc, make, &stop));
        });
    }

    /// Takes what a script made once it is done.
    pub(super) fn poll_script(&mut self) {
        let Some(r) = &self.script.run else { return };
        let done = match r.rx.try_recv() {
            Ok(d) => d,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(Failed { why: "it broke down".into(), line: None, printed: vec![] }),
        };
        let (name, rev) = (r.name.clone(), r.rev);
        self.script.run = None;
        let outcome = match done {
            Err(e) => {
                let why = format!("{e}. The design is unchanged.");
                self.script.said = e.printed;
                Err(why)
            }
            Ok(d) => {
                self.script.said = d.printed;
                if d.commands.is_empty() {
                    Ok("Done; it changed nothing.".into())
                } else if self.hist.revision != rev || self.sketch.is_some() || self.dialog.is_some() {
                    Err("The design was worked on while the script ran, so nothing of it was put in. Run it again.".into())
                } else {
                    self.stop_joint();
                    match self.hist.apply_all(&mut self.doc, &name, &d.commands) {
                        Ok(_) => {
                            self.want += 1;
                            self.drop_lost();
                            Ok(format!("Done: {} steps, undone as one.", d.commands.len()))
                        }
                        Err(e) => Err(format!("refused, nothing changed: {e}")),
                    }
                }
            }
        };
        match &outcome {
            Ok(m) => self.info(format!("{name}: {m}")),
            Err(m) => self.error(format!("{name}: {m}")),
        }
        self.script.outcome = Some(outcome);
    }

    pub(super) fn script_window(&mut self, ctx: &egui::Context) {
        self.poll_script();
        if self.script.run.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if !self.script.open {
            return;
        }
        if self.script.read.as_ref().is_none_or(|(t, _)| *t != self.script.text) {
            self.script.read = Some((self.script.text.clone(), Script::parse(&self.script.text, &self.script.title())));
        }
        let mut marks = vec![];
        let (mut go, mut open, mut file, mut settled) = (false, true, None, None);
        let mut feature = false;
        let s = &mut self.script;
        let title = format!("{}{}", s.title(), if s.unsaved() { " *" } else { "" });
        egui::Window::new(title).id(egui::Id::unique("script-window")).default_pos([240.0, 150.0]).default_width(520.0).collapsible(false).open(&mut open).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("New").clicked() {
                    file = Some(None);
                }
                if ui.button("Open…").clicked() {
                    file = rfd::FileDialog::new().add_filter("Construct script", &["rhai"]).pick_file().map(Some);
                }
                if ui.button("Save").clicked() {
                    s.save(false);
                }
                if ui.button("Save as…").clicked() {
                    s.save(true);
                }
            });
            if s.next.is_some() {
                ui.horizontal(|ui| {
                    ui.colored_label(Color32::from_rgb(255, 200, 90), "This script is not saved.");
                    let r = ui.button("Go on without it");
                    marks.push(("script-discard".to_string(), r.rect));
                    if r.clicked() {
                        settled = Some(true);
                    }
                    if ui.button("Keep it").clicked() {
                        settled = Some(false);
                    }
                });
            }
            egui::ScrollArea::vertical().id_salt("script-text").max_height(300.0).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::multiline(&mut s.text).code_editor().desired_rows(16).desired_width(f32::INFINITY));
                marks.push(("script-text".into(), r.rect));
            });
            let read = s.read.as_ref().map(|(_, r)| r);
            if let Some(Ok(p)) = read {
                if !p.about.is_empty() {
                    ui.label(&p.about);
                }
                if !p.inputs.is_empty() {
                    egui::Grid::new("script-inputs").num_columns(2).show(ui, |ui| {
                        for i in &p.inputs {
                            ui.label(if i.label.is_empty() { &i.name } else { &i.label });
                            let r = ui.text_edit_singleline(s.values.entry(i.name.clone()).or_insert_with(|| i.default.clone()));
                            marks.push((format!("script-input-{}", i.name), r.rect));
                            ui.end_row();
                        }
                    });
                }
            }
            ui.horizontal(|ui| {
                if let Some(r) = &s.run {
                    let b = ui.button("Stop");
                    marks.push(("script-stop".into(), b.rect));
                    if b.clicked() {
                        r.stop.store(true, Relaxed);
                    }
                    ui.spinner();
                } else {
                    let b = ui.add_enabled(matches!(read, Some(Ok(_))), egui::Button::new("Run"));
                    marks.push(("script-run".into(), b.rect));
                    go = b.clicked();
                    let b = ui.add_enabled(matches!(read, Some(Ok(_))), egui::Button::new("Add as a feature")).on_hover_text("a step of the timeline that makes this anew whenever a value it uses changes; it starts from an empty design");
                    marks.push(("script-feature".into(), b.rect));
                    feature = b.clicked();
                }
                ui.label(RichText::new("Works on a copy; what it makes is one step to undo.").small().weak());
            });
            match (read, &s.outcome) {
                (Some(Err(e)), _) | (_, Some(Err(e))) => drop(ui.colored_label(Color32::from_rgb(255, 110, 100), e)),
                (_, Some(Ok(m))) => drop(ui.label(m)),
                _ => {}
            }
            if !s.said.is_empty() {
                ui.separator();
                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                egui::ScrollArea::both().id_salt("script-said").max_height(140.0).auto_shrink([false, true]).show_rows(ui, row, s.said.len(), |ui, rows| {
                    for l in &s.said[rows] {
                        ui.add(egui::Label::new(RichText::new(l.lines().next().unwrap_or_default()).monospace()).extend());
                    }
                });
            }
        });
        if let Some(p) = file {
            match p {
                Some(p) => self.open_script(p),
                None => self.script.put(FIRST.into(), None),
            }
        }
        match (settled, self.script.next.take()) {
            (Some(true), Some(Next::Text(t, f))) => self.script.show(t, f),
            (Some(true), Some(Next::Close)) => {
                self.script.kept = self.script.text.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            (Some(false), _) => {}
            (_, n) => self.script.next = n,
        }
        self.script.open &= open;
        self.mark_handles(marks);
        if go {
            self.start_script();
        }
        if feature {
            self.script_as_feature();
        }
    }
}

#[cfg(test)]
impl App {
    pub(super) fn script_said(&self) -> (Vec<String>, Option<Result<String, String>>) {
        (self.script.said.clone(), self.script.outcome.clone())
    }
    pub(super) fn script_set(&mut self, t: &str) {
        self.script.text = t.into();
    }
    pub(super) fn script_text(&self) -> &str {
        &self.script.text
    }
}
