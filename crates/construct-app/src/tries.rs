//! Join, several answers: a study worked out for several materials, ways of making and thicknesses,
//! one after another in the background, and the outcomes side by side.
use super::light::{Growing, Num, wishes_missing};
use super::outcomes::{Order, chart, compared, ordered, picture};
use super::sim::{BAD, DONE, NEED, Step, amount_field, mark, step};
use super::*;
use construct_io::generative::{made_words, SolidPart, outcome_cells, outcome_mesh, outcome_solid, outcome_stress, outcomes_csv, stamp_now, time_a_step, work_out};
use construct_model::generative::{JoinOutcome, JoinStudy, Made, Verdict, Wishes};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;

/// One combination in the queue.
struct Item {
    study: JoinStudy,
    stop: Arc<AtomicBool>,
    progress: Growing,
}

#[derive(Default)]
pub(super) struct TriesUi {
    /// The first runs, the others wait.
    queue: std::collections::VecDeque<Item>,
    /// How many there were to work out when it began, without those stopped while they waited.
    all: usize,
    /// Bring the outcomes into view.
    show: bool,
    rx: Option<Receiver<Option<JoinOutcome>>>,
    /// Seconds a step took, timed for a study, or why that could not be.
    timed: Option<(JoinStudy, Result<f64, String>)>,
    timing: Option<(JoinStudy, Receiver<Result<f64, String>>, Arc<AtomicBool>)>,
    adding: Option<Adding>,
    /// A solid leaves the bodies it lies between as they are.
    keep: bool,
    order: Order,
    /// Only those that hold.
    holding: bool,
    /// The outcomes ticked to be compared, two at most.
    compare: Vec<String>,
    /// The outcome on show in the view, and its shape.
    view: Option<View>,
    /// The shape on show is plain, without the colours of its stress.
    plain: bool,
    /// A small picture of each outcome, once it is made.
    pictures: std::collections::HashMap<String, Picture>,
    /// Which kept outcomes are up to date, at a state of the design.
    fresh: Option<((u64, String), Vec<bool>)>,
    /// What those of older versions have to say, at the same state.
    older: Vec<Option<construct_io::generative::Older>>,
}

/// The outcome whose shape is being made to be added.
struct Adding {
    outcome: usize,
    what: What,
    /// The design it is made for: the numbers of its steps count on that one.
    design: u64,
    stop: Arc<AtomicBool>,
    rx: Receiver<Result<Part, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Show,
    Mesh,
    Solid,
}

enum Picture {
    Making(Receiver<egui::ColorImage>),
    Made(egui::TextureHandle),
    None,
}

/// Tells an outcome from the others: what was tried, and what it was made from.
fn key(o: &JoinOutcome) -> String {
    format!("{}{:?}{}{}", o.material, o.wishes, o.stamp, o.study)
}

/// The stress at each corner of a shape (MPa), and the highest there is in a cell.
pub(super) type Stress = (Vec<f32>, f64);

struct View {
    of: String,
    /// Another one whenever it is to be drawn anew.
    number: u64,
    shape: Arc<construct_mesh::TriMesh>,
    stress: Result<Stress, String>,
    /// The stress comes later than the shape.
    coming: Option<Receiver<Result<Stress, String>>>,
}

enum Part {
    Show(String, construct_mesh::TriMesh, Receiver<Result<Stress, String>>),
    Mesh(construct_mesh::TriMesh),
    Solid(Box<SolidPart>),
}

impl Drop for TriesUi {
    fn drop(&mut self) {
        if let Some(a) = &self.adding {
            a.stop.store(true, Relaxed);
        }
        self.queue.iter().for_each(|i| i.stop.store(true, Relaxed));
        if let Some(t) = &self.timing {
            t.2.store(true, Relaxed);
        }
    }
}

impl TriesUi {
    /// The shape of the outcome on show, while there is that outcome.
    pub fn shown(&self, all: &[JoinOutcome]) -> Option<(u64, Arc<construct_mesh::TriMesh>)> {
        self.view.as_ref().filter(|v| all.iter().any(|o| key(o) == v.of)).map(|v| (2 * v.number + u64::from(self.plain), v.shape.clone()))
    }

    /// The stress in it, when that is known and wanted.
    pub fn stress(&self) -> Option<&Stress> {
        self.view.as_ref().filter(|_| !self.plain)?.stress.as_ref().ok()
    }
    /// The shape of the one that runs, as it grows.
    pub fn grown(&self) -> Option<(u64, Arc<construct_mesh::TriMesh>)> {
        self.queue.front().filter(|_| self.rx.is_some())?.progress.shape()
    }
    pub fn running(&self) -> bool {
        self.rx.is_some() || self.timing.is_some() || self.adding.is_some() || self.view.as_ref().is_some_and(|v| v.coming.is_some()) || !self.queue.is_empty()
    }
}

/// How large the pictures are made; they are shown at half of it, for sharp screens.
const PICTURE: [usize; 2] = [240, 160];

impl TriesUi {
    /// The small picture of an outcome, which is made on a thread of its own the first time.
    fn picture(&mut self, ctx: &egui::Context, o: &JoinOutcome) -> Option<egui::TextureHandle> {
        let k = key(o);
        let p = self.pictures.entry(k.clone()).or_insert_with(|| {
            let (tx, rx) = channel();
            let (o, ctx) = (o.clone(), ctx.clone());
            std::thread::spawn(move || {
                if let Some(m) = outcome_cells(&o) {
                    let _ = tx.send(picture(&m, PICTURE));
                }
                drop(tx);
                ctx.request_repaint();
            });
            Picture::Making(rx)
        });
        if let Picture::Making(rx) = p {
            match rx.try_recv() {
                Ok(i) => *p = Picture::Made(ctx.load_texture(format!("outcome:{k}"), i, egui::TextureOptions::LINEAR)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => *p = Picture::None,
                Err(_) => {}
            }
        }
        if let Picture::Made(t) = p { Some(t.clone()) } else { None }
    }
}

/// Threads for runs in the background: one stays for the rest of the computer.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).clamp(1, 8))
}

/// How a material or way counts among those to try, ticked or not.
fn tick<T: PartialEq + Clone>(ui: &mut egui::Ui, key: &str, all: &mut Vec<T>, one: &T, label: &str) {
    let mut on = all.contains(one);
    let r = ui.checkbox(&mut on, label);
    mark(ui, key, &r);
    if r.changed() {
        all.retain(|a| a != one);
        if on {
            all.push(one.clone());
        }
    }
}

/// "3 min" and the like.
pub(super) fn while_words(seconds: f64) -> String {
    if seconds < 90.0 { format!("{} s", seconds.ceil()) } else if seconds < 5400.0 { format!("{} min", (seconds / 60.0).ceil()) } else { format!("{:.1} h", seconds / 3600.0) }
}

impl TriesUi {
    /// Works these out, one after the other.
    pub fn begin(&mut self, all: Vec<JoinStudy>) {
        self.all = all.len();
        self.queue.extend(all.into_iter().map(|v| Item { study: v, stop: Default::default(), progress: Default::default() }));
    }

    pub fn busy(&self) -> bool {
        !self.queue.is_empty()
    }
}

impl App {
    /// The step that says what to try.
    pub(super) fn tries_step(&self, ui: &mut egui::Ui, s: &mut JoinStudy, cell: Option<f64>, num: Num) {
        let needs: Vec<(u8, &str)> = s.variants().iter().flat_map(|v| wishes_missing(&v.wishes, 0, cell, num)).collect();
        let bad = if needs.iter().any(|m| m.0 == 1) { Some("one of the thicknesses cannot be: see step 6") } else { needs.iter().find(|m| m.0 == 2).map(|m| m.1) };
        step(ui, 9, "Compare several", match bad { Some(why) if !s.tries.is_empty() => Step::Need(why), _ => Step::Optional }, |ui| {
            ui.label(RichText::new("Every ticked material with every way of making and every thickness here. Where there is none, what is set above counts.").weak().small());
            egui::CollapsingHeader::new(format!("Materials ({})", s.tries.materials.len())).id_salt("tries-mat").show(ui, |ui| {
                for m in self.doc.materials.iter().chain(construct_model::material::LIBRARY) {
                    tick(ui, &format!("try-{}", m.name), &mut s.tries.materials, &m.name.to_string(), &m.name);
                }
            });
            let mut gone = None;
            for (i, m) in s.tries.made.iter_mut().enumerate() {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(format!("Way {}", i + 1));
                    if ui.small_button("Remove").clicked() {
                        gone = Some(i);
                    }
                });
                super::light::made_ui(ui, m, &format!("try-{i}"));
            }
            if let Some(i) = gone {
                s.tries.made.remove(i);
            }
            let r = ui.small_button("+ Way of making").on_hover_text("each with its own numbers; what is chosen above is only tried as well if you add it here");
            mark(ui, "try-way", &r);
            if r.clicked() {
                // the first is the one chosen above, to be compared with others
                s.tries.made.push(if s.tries.made.is_empty() { s.wishes.made.clone() } else { Made::Unset });
            }
            ui.separator();
            let mut gone = None;
            for (i, m) in s.tries.members.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label("nothing thinner than");
                    amount_field(ui, m, 50.0);
                    if ui.small_button("Remove").clicked() {
                        gone = Some(i);
                    }
                });
            }
            if let Some(i) = gone {
                s.tries.members.remove(i);
            }
            let r = ui.small_button("+ Thickness");
            mark(ui, "try-member", &r);
            if r.clicked() {
                let next = s.tries.members.last().unwrap_or(&s.wishes.member).clone();
                s.tries.members.push(next);
            }
        });
    }

    /// The buttons that time and start all combinations, and the outcomes. `ready`: the study needs
    /// nothing more and is saved as it is shown.
    pub(super) fn tries_ui(&mut self, ui: &mut egui::Ui, s: &JoinStudy, ready: bool) {
        let mut t = std::mem::take(&mut self.sim.tries);
        let variants = s.variants();
        if let Some((of, rx, _)) = &t.timing
            && let Ok(r) = rx.try_recv()
        {
            t.timed = Some((of.clone(), r));
            t.timing = None;
        }
        if let Some(v) = &mut t.view
            && let Some(Ok(r)) = v.coming.as_ref().map(|c| c.try_recv())
        {
            (v.stress, v.coming, v.number) = (r, None, super::light::next_shape());
        }
        let made = t.adding.as_ref().and_then(|a| match a.rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            r => Some(r.unwrap_or_else(|_| Err("making it failed".into()))),
        });
        if let Some(r) = made {
            let design = t.adding.take().map(|a| a.design);
            match r {
                Ok(Part::Solid(..)) if design != Some(self.design_hash()) => self.error("The design changed while the solid was made: add it again."),
                Ok(Part::Solid(f)) => match {
                    // it would lie in the solid
                    t.view = None;
                    self.hist.apply_all(&mut self.doc, "Joining part as a solid", &f.steps)
                } {
                    Ok(_) => {
                        self.want += 1;
                        self.info(solid_words(&f));
                    }
                    Err(e) => self.error(e.to_string()),
                },
                Ok(Part::Show(of, m, rx)) => t.view = Some(View { of, number: super::light::next_shape(), shape: Arc::new(m), stress: Err("working out the stress…".into()), coming: Some(rx) }),
                Ok(Part::Mesh(m)) => drop(self.add_shape(&m, "Joining part", vec![], "The new part is in the design as a mesh body. The places it joins stay bodies of their own.")),
                Err(e) => self.error(format!("This shape cannot be added: {e}.")),
            }
        }
        if let Some(first) = t.queue.front() {
            // in the place of the button, so that it is in view
            let at = first.progress.last().map(|p| (p.0, p.1));
            let one = at.map_or(0.0, |(a, b)| a as f32 / b.max(1) as f32);
            let done = t.all.saturating_sub(t.queue.len());
            let mut stop = false;
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let b = ui.button("Stop all");
                mark(ui, "try-stop-all", &b);
                stop = b.clicked();
                ui.add(egui::ProgressBar::new((done as f32 + one) / t.all.max(1) as f32).text(format!("{} of {}{}", done + 1, t.all, at.map_or(String::new(), |(a, b)| format!(", step {a} of {b}")))));
            });
            if stop {
                first.stop.store(true, Relaxed);
                t.queue.truncate(1);
                t.all = done + 1;
            }
        } else if variants.len() > 1 {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let r = ui.add_enabled(ready && t.rx.is_none() && t.timing.is_none(), egui::Button::new(RichText::new(format!("Work out all {}", variants.len())).strong()));
                let r = r.on_disabled_hover_text("the study has to be finished and saved, and nothing else running");
                mark(ui, "try-all", &r);
                if r.clicked() {
                    t.begin(variants.clone());
                }
                let r = ui.add_enabled(ready && t.rx.is_none() && t.timing.is_none(), egui::Button::new("How long?")).on_hover_text("does the first few steps and measures them");
                mark(ui, "try-time", &r);
                if r.clicked() {
                    let (tx, rx) = channel();
                    let stop = Arc::new(AtomicBool::new(false));
                    let (doc, halt, v, ctx) = (self.doc.clone(), stop.clone(), variants.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let sc = super::sim::fresh_scene(&doc);
                            let mut last = Err("nothing to time".to_string());
                            for v in &v {
                                last = time_a_step(&sc, &doc, v, threads(), &halt);
                                if last.is_ok() {
                                    break;
                                }
                            }
                            last
                        }));
                        let _ = tx.send(r.unwrap_or_else(|_| Err("the calculation failed".into())));
                        ctx.request_repaint();
                    });
                    t.timing = Some((s.clone(), rx, stop));
                }
                if t.timing.is_some() {
                    ui.spinner();
                }
            });
            match &t.timed {
                Some((of, Ok(step))) if of == s => {
                    let all = step * f64::from(s.wishes.steps) * variants.len() as f64;
                    ui.label(RichText::new(format!("{} or more for all, from {:.2} s a step measured now. Steps get slower as the part gets thin.", while_words(all), step)).small());
                }
                Some((of, Err(e))) if of == s => drop(ui.colored_label(BAD, format!("It cannot be timed: {e}"))),
                _ => {}
            }
        }

        // the next one begins when nothing runs
        if t.rx.is_none()
            && let Some(i) = t.queue.front()
        {
            let (tx, rx) = channel();
            let (doc, study, stop, told, ctx) = (self.doc.clone(), i.study.clone(), i.stop.clone(), i.progress.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let sc = super::sim::fresh_scene(&doc);
                    work_out(&sc, &doc, &study, threads(), &stop, &mut |g| {
                        told.tell(g);
                        ctx.request_repaint();
                        true
                    })
                }));
                let failed = JoinOutcome { study: study.name.clone(), material: study.material.clone(), wishes: study.wishes.clone(), failed: "the calculation failed".into(), ..Default::default() };
                let _ = tx.send(r.unwrap_or(Some(failed)));
                ctx.request_repaint();
            });
            t.rx = Some(rx);
        }
        if let Some(Ok(r)) = t.rx.as_ref().map(|rx| rx.try_recv()) {
            t.rx = None;
            t.queue.pop_front();
            t.show = t.queue.is_empty();
            if let Some(o) = r {
                // it takes the place of an older one of the same combination
                let mut all = self.doc.outcomes.clone();
                all.retain(|q| (&q.study, &q.material, &q.wishes) != (&o.study, &o.material, &o.wishes));
                all.push(o);
                self.apply(Command::SetOutcomes { outcomes: all });
            }
        }
        if !t.queue.is_empty() {
            ui.separator();
            ui.strong(format!("{} to work out", t.queue.len()));
            let mut out = None;
            for (i, q) in t.queue.iter().enumerate() {
                ui.horizontal(|ui| {
                    let r = ui.small_button("Stop");
                    mark(ui, &format!("try-stop-{i}"), &r);
                    if r.clicked() {
                        q.stop.store(true, Relaxed);
                        // one that waits just goes; the one that runs ends by itself
                        out = (i > 0).then_some(i);
                    }
                    let p = q.progress.last();
                    ui.label(short(&q.study.material, &q.study.wishes));
                    ui.label(RichText::new(match p {
                        _ if q.stop.load(Relaxed) => "stopping".to_string(),
                        Some((step, steps, _)) => format!("step {step} of {steps}{}", q.progress.left().map_or(String::new(), |s| format!(", at most {} to go", while_words(s)))),
                        None if i == 0 => "getting ready".into(),
                        None => "waits".into(),
                    }).weak());
                });
            }
            if let Some(i) = out {
                t.queue.remove(i);
                t.all -= 1;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
        self.outcomes_ui(ui, &mut t, &s.name);
        self.sim.tries = t;
    }

    fn outcomes_ui(&mut self, ui: &mut egui::Ui, t: &mut TriesUi, study: &str) {
        let all = self.doc.outcomes.clone();
        if !all.iter().any(|o| o.study == study) {
            return;
        }
        let now = (self.design_hash(), format!("{:?}{}", self.doc.joins, all.iter().map(|o| o.stamp.as_str()).collect::<String>()));
        if t.fresh.as_ref().is_none_or(|f| f.0 != now) {
            let Some(sc) = self.scene.clone() else { return };
            t.older = all.iter().map(|o| construct_io::generative::older(&sc, &self.doc, o)).collect();
            t.fresh = Some((now, all.iter().map(|o| o.failed.is_empty() && stamp_now(&sc, &self.doc, o).as_ref() == Some(&o.stamp)).collect()));
        }
        let fresh = t.fresh.as_ref().map(|f| f.1.clone()).unwrap_or_default();
        ui.separator();
        let head = ui.strong("Outcomes");
        if std::mem::take(&mut t.show) {
            head.scroll_to_me(Some(egui::Align::Min));
        }
        let (mut remove, mut add) = (None, None);
        let many = all.iter().filter(|o| o.study == study).count();
        if many > 1 {
            ui.horizontal_wrapped(|ui| {
                for (o, words) in Order::ALL {
                    let r = ui.selectable_value(&mut t.order, o, words);
                    mark(ui, &format!("try-order-{words}"), &r);
                }
                let r = ui.checkbox(&mut t.holding, "only what holds");
                mark(ui, "try-holding", &r);
            });
        }
        let list = ordered(&all, study, t.order, t.holding);
        let on_show = t.view.as_ref().and_then(|v| all.iter().position(|o| key(o) == v.of));
        if on_show.is_some() {
            ui.horizontal(|ui| {
                let mut on = !t.plain;
                let r = ui.checkbox(&mut on, "stress on the shape").on_hover_text("everywhere the highest of all load cases, with the cells it was found with");
                mark(ui, "try-stress", &r);
                t.plain = !on;
                if let (true, Some(Err(e))) = (on, t.view.as_ref().map(|v| &v.stress)) {
                    ui.label(RichText::new(e).weak().small());
                }
            });
        }
        let mut show = chart(ui, &all, &list, on_show);
        if list.is_empty() {
            ui.label(RichText::new("None of them holds.").weak());
        }
        if list.iter().any(|i| all[*i].holds) {
            ui.label(RichText::new("Safety is worked out with cubes. Where a thin member is bent, the true stress can be higher: twice with two cubes across it, half as much again with three. Check the one you choose in the Strength tab.").color(NEED).small());
        }
        for (i, o) in list.iter().map(|i| (*i, &all[*i])) {
            let best = all.iter().enumerate().find(|(_, q)| q.study == study && q.beats(o));
            egui::Frame::new().fill(Color32::from_rgb(38, 41, 49)).corner_radius(6.0).inner_margin(6.0).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong(format!("{}. {}", i + 1, short(&o.material, &o.wishes)));
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                if !o.failed.is_empty() {
                    ui.colored_label(BAD, format!("No shape: {}", o.failed));
                    return;
                }
                if let Some(tex) = t.picture(ui.ctx(), o) {
                    let r = ui.add(egui::Button::image(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(PICTURE[0] as f32 / 2.0, PICTURE[1] as f32 / 2.0))).selected(on_show == Some(i))).on_hover_text(if on_show == Some(i) { "click to take it out of the view" } else { "click to see it in the view" });
                    mark(ui, &format!("try-show-{i}"), &r);
                    if r.clicked() {
                        show = Some(i);
                    }
                }
                let words = match o.worst() {
                    Some((s, m)) => format!("{:.2} g   safety {s:.2}   moves {m:.4} mm", o.mass),
                    None if o.unloaded => format!("{:.2} g   {}", o.mass, if o.wishes.member.trim().is_empty() { String::new() } else { format!("nothing thinner than {}", o.wishes.member.trim()) }),
                    None => format!("{:.2} g", o.mass),
                };
                ui.label(words).on_hover_text(o.asked());
                let (col, said) = if o.unloaded && o.holds { (NEED, o.result()) } else if o.holds { (if o.verdict() == Verdict::Holds && !o.supports { DONE } else { NEED }, o.result()) } else if o.pieces > 1 { (BAD, format!("does not hold: it is in {} pieces", o.pieces)) } else { (BAD, "the limits are not met".into()) };
                // (what is told of an older one goes before whether it holds)
                let older = t.older.get(i).cloned().flatten();
                if let Some(a) = older.as_ref().filter(|a| a.useless) {
                    ui.colored_label(BAD, &a.said);
                } else {
                    ui.colored_label(col, said);
                }
                if let Some(a) = older.filter(|a| !a.useless) {
                    ui.colored_label(NEED, a.said);
                }
                for m in &o.process {
                    ui.colored_label(if o.process_off { NEED } else { DONE }, m);
                }
                if !fresh.get(i).copied().unwrap_or(false) {
                    ui.colored_label(NEED, "Out of date: the study or the design changed.");
                }
                if let Some((_, b)) = best {
                    ui.colored_label(NEED, format!("Beaten in everything by {}", short(&b.material, &b.wishes)));
                }
                ui.label(RichText::new(format!("{} mm³, thinnest {:.2} mm, {} steps{}, {}{}", grouped(o.volume.round() as usize), o.thinnest, o.steps, if o.settled { "" } else { " (its limit)" }, while_words(o.seconds), if o.hanging > 0 { format!(", {} cells hang free if printed upwards", o.hanging) } else { String::new() })).weak().small());
                if let Some(s) = &o.smooth {
                    let finer = s.finer.map_or(String::new(), |f| format!(", safety {f:.2} with cells half as large"));
                    let fuller = if s.fuller > 0.0 { format!(", made {:.2} mm fuller{}", s.fuller, if o.holds { " to hold" } else { " in vain" }) } else { String::new() };
                    ui.label(RichText::new(format!("smooth, up to {:.2} mm from its cells{fuller}{finer}", s.off)).weak().small());
                    if !o.unloaded {
                        let from = if s.judge.is_empty() { "The figures are from cubes, made by an older version; the highest stress can be a third higher, and twice as high where a wall is only a cell or two thick." } else { s.judge.as_str() };
                        ui.label(RichText::new(from).weak().small());
                    }
                } else {
                    ui.label(RichText::new("with the steps of its cells").weak().small());
                }
                let making = t.adding.as_ref().map(|a| (a.outcome, a.what));
                let mut ticked = t.compare.contains(&key(o));
                let r = ui.checkbox(&mut ticked, "compare");
                mark(ui, &format!("try-compare-{i}"), &r);
                if r.changed() {
                    t.compare.retain(|k| *k != key(o));
                    if ticked {
                        t.compare.push(key(o));
                        // the last two
                        let from = t.compare.len().saturating_sub(2);
                        t.compare.drain(..from);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    let r = ui.add_enabled(making.is_none(), egui::Button::new(if making == Some((i, What::Mesh)) { "Making the shape…" } else { "Add the shape to the design" }).small());
                    mark(ui, &format!("try-add-{i}"), &r);
                    if r.clicked() {
                        add = Some((i, What::Mesh));
                    }
                    if o.smooth.is_some() && !matches!(o.wishes.made, Made::Sheet { .. } | Made::Flat { .. }) {
                        let r = ui.add_enabled(making.is_none(), egui::Button::new(if making == Some((i, What::Solid)) { "Making the solid…" } else { "Add as a solid" }).small()).on_hover_text("as a form whose cage can be worked on, joined with the places it lies between into one solid; takes some seconds");
                        mark(ui, &format!("try-solid-{i}"), &r);
                        if r.clicked() {
                            add = Some((i, What::Solid));
                        }
                    }
                });
            });
        }
        let two: Vec<usize> = t.compare.iter().filter_map(|k| all.iter().position(|o| o.study == study && key(o) == *k)).collect();
        if let [a, b] = two[..] {
            ui.separator();
            ui.strong("Compared");
            egui::Grid::new("try-compared").num_columns(3).striped(true).show(ui, |ui| {
                ui.label("");
                for i in [a, b] {
                    ui.strong(format!("{}", i + 1)).on_hover_text(short(&all[i].material, &all[i].wishes));
                }
                ui.end_row();
                for (name, v, better) in compared(&all[a], &all[b]) {
                    ui.label(name);
                    for (k, v) in v.into_iter().enumerate() {
                        if better == Some(k) { ui.colored_label(DONE, v) } else { ui.label(v) };
                    }
                    ui.end_row();
                }
            });
        }
        if let Some(i) = show.filter(|_| t.adding.is_none() && add.is_none()) {
            if on_show == Some(i) {
                t.view = None;
            } else {
                add = Some((i, What::Show));
            }
        }
        let r = ui.checkbox(&mut t.keep, "solids leave the places as bodies of their own").on_hover_text("the solid takes copies of them, and the study still fits the design");
        mark(ui, "try-keep", &r);
        let r = ui.button("Save the figures as CSV…");
        if r.clicked()
            // the window asks before it replaces a file
            && let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("{study}.csv")).save_file()
        {
            let these: Vec<JoinOutcome> = all.iter().filter(|o| o.study == study).cloned().collect();
            let sc = self.scene.clone();
            let text = outcomes_csv(&these, &|o| sc.as_ref().and_then(|sc| stamp_now(sc, &self.doc, o)));
            match std::fs::write(&p, text) {
                Ok(()) => self.info(format!("Saved {}", p.display())),
                Err(e) => self.error(format!("{}: {e}", p.display())),
            }
        }
        if let Some(i) = remove {
            let mut all = all.clone();
            all.remove(i);
            self.apply(Command::SetOutcomes { outcomes: all });
        } else if let Some((i, what)) = add {
            // a quarter of a second for a bracket of 40,000 cells, seconds for a large part
            let (tx, rx) = channel();
            let (doc, o, ctx) = (self.doc.clone(), all[i].clone(), ui.ctx().clone());
            let stop = Arc::new(AtomicBool::new(false));
            let halt = stop.clone();
            let keep = t.keep;
            std::thread::spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let sc = super::sim::fresh_scene(&doc);
                    match what {
                        What::Solid => outcome_solid(&sc, &doc, &o, keep, &halt, &super::sim::fresh_scene).map(|f| Part::Solid(Box::new(f))),
                        What::Mesh => outcome_mesh(&sc, &doc, &o).map(Part::Mesh),
                        // out of date it can still be looked at, with the steps of its cells
                        What::Show => outcome_mesh(&sc, &doc, &o).or_else(|e| outcome_cells(&o).ok_or(e)).map(|m| {
                            let (later, coming) = channel();
                            let (doc, of, shape, ctx) = (doc.clone(), o.clone(), m.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    let f = outcome_stress(&super::sim::fresh_scene(&doc), &doc, &of, &shape)?;
                                    Ok((shape.positions.iter().map(|p| f.at(DVec3::from(p.map(f64::from))).unwrap_or(0.0) as f32).collect(), f.high))
                                }));
                                let _ = later.send(r.unwrap_or_else(|_| Err("the stress could not be worked out".into())));
                                ctx.request_repaint();
                            });
                            Part::Show(key(&o), m, coming)
                        }),
                    }
                }));
                let _ = tx.send(r.unwrap_or_else(|_| Err("making it failed".into())));
                ctx.request_repaint();
            });
            t.adding = Some(Adding { outcome: i, what, design: self.design_hash(), stop, rx });
        }
    }

    pub(super) fn tries_report(&self) {
        let t = &self.sim.tries;
        println!("sim tries: {} queued, timed {:?}", t.queue.len(), t.timed.as_ref().map(|t| &t.1));
        for (i, o) in self.doc.outcomes.iter().enumerate() {
            println!("sim outcome: {} {} {:.2} g holds {} {:?} failed {:?} fresh {:?}", o.study, short(&o.material, &o.wishes), o.mass, o.verdict().words(), o.worst(), o.failed, t.fresh.as_ref().and_then(|f| f.1.get(i)));
        }
    }
}

/// What is to be said of a part that was added as a solid: its figures are its own.
fn solid_words(p: &SolidPart) -> String {
    let f = &p.form;
    let safety = |c: &[construct_generative::Checked]| c.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min);
    let finer = f.finer.as_ref().map_or(String::new(), |c| format!(", {:.2} with cells half as large", safety(c)));
    let sure = Verdict::new(f.holds, f.finer_holds).words();
    let how = if let Some(why) = &p.apart { format!("Added as a form beside its places, not joined ({why})") } else { "Added as a form joined with its places".into() };
    let made: String = p.measured.iter().map(|m| format!(" {}", m.said)).collect();
    format!("{how}: {:.2} g, safety {:.2}{finer}: {sure}. Up to {:.2} mm from the smooth part.{made} Edit the step \"Joining part\" to work on it.", f.mass, safety(&f.checked), f.off)
}

fn short(material: &str, w: &Wishes) -> String {
    let fills = if w.fills.trim().is_empty() { String::new() } else { format!(", {} % of its room", w.fills.trim()) };
    format!("{}, {}, {}{fills}", if material.is_empty() { "own material" } else { material }, made_words(&w.made), w.member)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_in_fitting_units() {
        assert_eq!([0.4, 89.0, 91.0, 5399.0, 7200.0].map(while_words), ["1 s", "89 s", "2 min", "90 min", "2.0 h"]);
    }
}
