//! Simulation, Lightest: the least material that still holds. It takes the part, its supports and
//! its loads from the Strength tab and asks only for what is new: how strong, how thick, how made.
use super::sim::{BAD, DONE, NEED, Step, mark, run_button, step};
use super::*;
use construct_generative::{Build, Light, Lightest, Making, Milling, Progress, Why};
use construct_model::{StressStudy, StudyLoad};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

const WAYS: [&str; 4] = ["Any way", "3D printed", "Milled", "Cut from a plate"];
const SIDES: [(&str, usize, bool); 6] = [("+x", 0, true), ("-x", 0, false), ("+y", 1, true), ("-y", 1, false), ("+z", 2, true), ("-z", 2, false)];
const EFFORT: [(&str, usize); 3] = [("Quick", 60), ("Normal", 150), ("Long (lighter, mostly)", 400)];

/// What a body beside the part means to the optimiser.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Region {
    Solid,
    Empty,
}

/// All that is asked for, to tell whether an answer still fits.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ask {
    safety: f64,
    /// Smallest and largest thickness (mm).
    member: f64,
    thickest: Option<f64>,
    way: usize,
    /// Up in the printer, by [`SIDES`], and the overhang (degrees).
    up: usize,
    overhang: f64,
    /// The sides a tool comes from, by [`SIDES`], and its radius (mm).
    tools: [bool; 6],
    radius: f64,
    /// The axis through a plate.
    plate: usize,
    mirror: [bool; 3],
    /// How far the loaded faces may move (mm), and the lowest natural frequency (Hz).
    moves: Option<f64>,
    above: Option<f64>,
    regions: Vec<(BodyId, Region)>,
    /// The other saved studies count too.
    others: bool,
    effort: usize,
}

impl Default for Ask {
    fn default() -> Self {
        Ask { safety: 2.0, member: 4.0, thickest: None, way: 0, up: 4, overhang: 45.0, tools: [false, false, false, false, true, false], radius: 2.0, plate: 2, mirror: [false; 3], moves: None, above: None, regions: vec![], others: false, effort: 1 }
    }
}

impl Ask {
    fn making(&self) -> Making {
        let side = |i: usize| (SIDES[i].1, SIDES[i].2);
        Making {
            mirror: self.mirror,
            plate: (self.way == 3).then_some(self.plate),
            print: (self.way == 1).then(|| Build { axis: side(self.up).0, down: !side(self.up).1, overhang: self.overhang }),
            mill: (self.way == 2).then(|| Milling { sides: (0..6).filter(|i| self.tools[*i]).map(side).collect(), radius: self.radius }),
        }
    }

    /// What keeps it from running, by step, given the cell size (mm) when that is known.
    fn missing(&self, strength: bool, cell: Option<f64>) -> Vec<(u8, &'static str)> {
        let mut out = Vec::new();
        if !strength {
            out.push((1, "finish the study in the Strength tab"));
        }
        if cell.is_some_and(|c| self.member < 1.5 * c * (1.0 - 1e-9)) {
            out.push((3, "the smallest thickness has to be one and a half cells or more: allow thicker, or choose a finer detail in the Strength tab"));
        }
        if self.thickest.is_some_and(|t| t < 1.5 * self.member) {
            out.push((3, "the largest thickness has to be one and a half times the smallest or more"));
        }
        if self.way == 2 && self.tools == [false; 6] {
            out.push((4, "choose a side the tool comes from"));
        }
        if self.way == 2 && (0..3).any(|a| self.mirror[a] && self.tools[2 * a] != self.tools[2 * a + 1]) {
            out.push((4, "a part alike on both sides has to be milled from both"));
        }
        if self.way == 1 && self.mirror[SIDES[self.up].1] {
            out.push((4, "a printed part cannot be alike above and below"));
        }
        out
    }
}

struct Running {
    rx: Receiver<Result<Lightest, String>>,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Progress>>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[derive(Default)]
pub(super) struct LightUi {
    ask: Ask,
    /// The smallest thickness was set by hand and no longer follows the cells.
    by_hand: bool,
    run: Option<Running>,
    /// The answer, and what it was asked for: the study, the rest and the design.
    answer: Option<(Arc<Lightest>, (StressStudy, Ask, u64))>,
    pending: Option<(StressStudy, Ask, u64)>,
    error: Option<String>,
    show: bool,
    /// The answer was put into the design already.
    added: bool,
}

impl LightUi {
    pub fn running(&self) -> bool {
        self.run.is_some()
    }
}

/// An optional number: a tick, and the number when it is ticked.
fn maybe(ui: &mut egui::Ui, key: &str, label: &str, v: &mut Option<f64>, first: f64, unit: &str, speed: f64) {
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        let r = ui.checkbox(&mut on, label);
        mark(ui, key, &r);
        if r.changed() {
            *v = on.then_some(first);
        }
        if let Some(v) = v {
            ui.add(egui::DragValue::new(v).range(1e-4..=1e6).speed(speed).max_decimals(4).suffix(unit));
        }
    });
}

/// Whether the answer holds, in one line.
fn verdict(r: &Lightest) -> (Color32, &'static str) {
    if r.holds {
        (DONE, "It holds, with the safety asked for")
    } else if r.checked.iter().any(|c| !c.stress.is_finite()) {
        (BAD, "It does not hold: this shape does not carry its loads")
    } else {
        (BAD, "The limits are not met")
    }
}

/// What to try when the limits are not met.
fn advice(r: &Lightest, ask: &Ask) -> Vec<String> {
    let mut out = Vec::new();
    if !r.holds {
        for c in &r.checked {
            if c.safety < ask.safety {
                out.push(format!("{}: safety {:.2} where {} was asked for.", c.name, c.safety, ask.safety));
            }
            if let (Some(most), Some(far)) = (ask.moves, c.still.iter().copied().reduce(f64::max))
                && far > most
            {
                out.push(format!("{}: a loaded face moves {far:.4} mm where {most} mm were allowed.", c.name));
            }
            if let (Some(above), Some(f)) = (ask.above, c.frequency)
                && f < above
            {
                out.push(format!("{}: it swings at {f:.0} Hz where {above:.0} Hz or more were asked for.", c.name));
            }
        }
        if r.too_thick > 0 {
            out.push("Some places are thicker than allowed.".into());
        }
        if r.apart {
            out.push(format!("It is in {} pieces: something is not joined. Let it run longer, or allow thinner.", r.outcome.pieces));
        }
        if r.unreached > 0 {
            out.push("A region that stays empty is out of the tool's reach from these sides.".into());
        }
        out.push("Give it more room (a larger part), a stronger material or milder limits, or let it run longer.".into());
    }
    if r.cramped {
        out.push("The part is hardly thicker than the smallest thickness in places, which makes the shape heavier. Allow thinner, or choose \"Cut from a plate\" if it is one.".into());
    }
    out
}

impl App {
    pub(super) fn light_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("What is the least material that still holds? Takes away from a part all it does not need for the loads of the Strength tab.").weak());
        let st = self.strength_study();
        let part = st.as_ref().and_then(|st| self.part_size(st.body));
        let ready = st.as_ref().is_some_and(|st| self.strength_missing(st) == 0);
        let sc = self.scene.clone();
        let cell = st.as_ref().and_then(|st| sc.as_ref()?.params.eval_field(&st.cell, construct_params::Dim::LENGTH).ok()).filter(|c| c.is_finite() && *c > 0.0);
        let mut l = std::mem::take(&mut self.sim.light);
        if let (false, Some(c)) = (l.by_hand, cell) {
            // two cells, to half a millimetre
            l.ask.member = ((4.0 * c).ceil() / 2.0).max(1.5 * c);
        }
        let ask = &mut l.ask;
        let missing = ask.missing(ready, cell);
        let state = |n: u8| missing.iter().find(|m| m.0 == n).map_or(Step::Done, |m| Step::Need(m.1));

        let mut go = false;
        step(ui, 1, "What it has to carry", state(1), |ui| {
            if let (Some(st), true) = (&st, ready) {
                let held: usize = st.fixed.len() + st.sliding.iter().map(|s| s.faces.len()).sum::<usize>();
                ui.label(format!("As in the Strength tab: {held} held face{}, {} load{}.", if held == 1 { "" } else { "s" }, st.loads.len(), if st.loads.len() == 1 { "" } else { "s" }));
                let more = self.doc.studies.len().saturating_sub(1);
                if more > 0 {
                    ui.checkbox(&mut ask.others, format!("also the other {more} saved stud{}", if more == 1 { "y" } else { "ies" })).on_hover_text("they have to be about the same part, material and cell size; the shape then holds in every one of them");
                }
            }
            let r = ui.button("Open Strength");
            mark(ui, "light-strength", &r);
            go = r.clicked();
        });
        step(ui, 2, "How strong?", state(2), |ui| {
            ui.horizontal(|ui| {
                ui.label("Safety factor");
                let r = ui.add(egui::DragValue::new(&mut ask.safety).range(1.0..=100.0).speed(0.05).max_decimals(2));
                mark(ui, "light-safety", &r);
            });
            ui.label(RichText::new("2 means it could take twice the stress before it bends for good.").weak().small());
        });
        step(ui, 3, "How thick?", state(3), |ui| {
            ui.horizontal(|ui| {
                ui.label("Nothing thinner than");
                let r = ui.add(egui::DragValue::new(&mut ask.member).range(0.01..=1e4).speed(0.1).max_decimals(2).suffix(" mm"));
                mark(ui, "light-member", &r);
                l.by_hand |= r.changed();
            });
            let first = 3.0 * ask.member;
            maybe(ui, "light-thickest", "nothing thicker than", &mut ask.thickest, first, " mm", 0.1);
        });
        step(ui, 4, "How will it be made?", state(4), |ui| {
            let r = egui::ComboBox::from_id_salt("light-way").selected_text(WAYS[ask.way]).show_ui(ui, |ui| {
                for (i, w) in WAYS.iter().enumerate() {
                    let r = ui.selectable_value(&mut ask.way, i, *w);
                    mark(ui, &format!("light-way-{i}"), &r);
                }
            });
            mark(ui, "light-way", &r.response);
            match ask.way {
                1 => {
                    ui.horizontal(|ui| {
                        ui.label("Up is");
                        egui::ComboBox::from_id_salt("light-up").selected_text(SIDES[ask.up].0).width(50.0).show_ui(ui, |ui| {
                            for (i, s) in SIDES.iter().enumerate() {
                                ui.selectable_value(&mut ask.up, i, s.0);
                            }
                        });
                        ui.label("overhangs up to");
                        ui.add(egui::DragValue::new(&mut ask.overhang).range(45.0..=70.0).speed(0.5).suffix("°"));
                    });
                    ui.label(RichText::new("Measured from straight up. It needs no supports; the lowest end of the part lies on the bed.").weak().small());
                }
                2 => {
                    ui.horizontal(|ui| {
                        ui.label("Tool comes from");
                        for (i, s) in SIDES.iter().enumerate() {
                            ui.checkbox(&mut ask.tools[i], s.0);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Smallest tool radius");
                        ui.add(egui::DragValue::new(&mut ask.radius).range(0.0..=100.0).speed(0.1).max_decimals(2).suffix(" mm"));
                    });
                }
                3 => {
                    ui.horizontal(|ui| {
                        ui.label("Cut through along");
                        for (i, a) in ["x", "y", "z"].iter().enumerate() {
                            ui.selectable_value(&mut ask.plate, i, *a);
                        }
                    });
                }
                _ => {}
            }
        });
        step(ui, 5, "Other wishes", Step::Optional, |ui| {
            maybe(ui, "light-moves", "loaded faces move no more than", &mut ask.moves, 0.1, " mm", 0.01);
            maybe(ui, "light-above", "swings no slower than", &mut ask.above, 100.0, " Hz", 1.0);
            ui.horizontal(|ui| {
                ui.label("Alike on both sides across");
                for (a, on) in ["x", "y", "z"].iter().zip(&mut ask.mirror) {
                    ui.checkbox(on, *a);
                }
            });
            // other bodies can mark what stays and what has to be clear
            let others: Vec<(BodyId, String)> = self.scene.iter().flat_map(|s| &s.bodies).filter(|b| Some(b.id) != st.as_ref().map(|s| s.body) && matches!(b.kind, SceneBodyKind::Solid { .. })).map(|b| (b.id, b.name.clone())).collect();
            ask.regions.retain(|r| others.iter().any(|o| o.0 == r.0));
            for (id, name) in others {
                let now = ask.regions.iter().find(|r| r.0 == id).map(|r| r.1);
                let mut to = now;
                ui.horizontal(|ui| {
                    ui.label(format!("Where {name} is:"));
                    ui.selectable_value(&mut to, None, "free");
                    ui.selectable_value(&mut to, Some(Region::Solid), "stays solid");
                    ui.selectable_value(&mut to, Some(Region::Empty), "stays empty");
                });
                if to != now {
                    ask.regions.retain(|r| r.0 != id);
                    ask.regions.extend(to.map(|t| (id, t)));
                }
            }
            ui.horizontal(|ui| {
                ui.label("Effort");
                for (i, (t, _)) in EFFORT.iter().enumerate() {
                    let r = ui.selectable_value(&mut ask.effort, i, *t);
                    mark(ui, &format!("light-effort-{i}"), &r);
                }
            });
        });

        let missing = l.ask.missing(ready, cell);
        // while it runs, how far it is and Stop are where the button was, so they are in view
        let hit = if let Some(r) = &l.run {
            let p = r.progress.lock().ok().and_then(|p| p.clone());
            let (part, text) = match p {
                _ if r.stop.load(Relaxed) => (1.0, "Stopping…".to_string()),
                Some(p) if p.step >= p.steps => (1.0, "Checking the finished shape…".to_string()),
                Some(p) => (p.step as f32 / p.steps as f32, format!("Step {} of {}, {:.0}% left", p.step, p.steps, p.kept * 100.0)),
                None => (0.0, "Getting ready…".to_string()),
            };
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let b = ui.add(egui::Button::new("Stop").min_size(egui::vec2(60.0, 32.0)));
                mark(ui, "sim-stop", &b);
                if b.clicked() {
                    r.stop.store(true, Relaxed);
                }
                ui.add(egui::ProgressBar::new(part).desired_height(32.0).text(text));
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            false
        } else {
            run_button(ui, &missing, false, "Find the lightest shape", None)
        };
        if hit && let Some(st) = &st {
            let h = self.design_hash();
            l.error = None;
            l.pending = Some((st.clone(), l.ask.clone(), h));
            l.run = Some(self.light_run(st.clone(), l.ask.clone(), ui.ctx().clone()));
        }
        if let Some(r) = l.run.as_ref().and_then(|r| r.rx.try_recv().ok()) {
            l.run = None;
            match r {
                Ok(r) => {
                    l.answer = l.pending.take().map(|p| (Arc::new(r), p));
                    (l.show, l.added) = (true, false);
                }
                Err(e) if e == construct_fea::STOPPED => self.info("Stopped."),
                Err(e) => l.error = Some(e),
            }
        }
        self.light_answer(ui, &mut l, st.as_ref(), part.map(|p| p.0));
        self.sim.light = l;
        if go {
            self.sim.tab = 0;
        }
    }

    fn light_run(&self, st: StressStudy, ask: Ask, ctx: egui::Context) -> Running {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(None));
        let (doc, halt, told) = (self.doc.clone(), stop.clone(), progress.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let sc = super::sim::fresh_scene(&doc);
                let mut studies = vec![st.clone()];
                if ask.others {
                    studies.extend(doc.studies.iter().skip(1).cloned());
                }
                let of = |what: Region| ask.regions.iter().filter(|r| r.1 == what).map(|r| r.0).collect::<Vec<_>>();
                let p = construct_io::optimisation(&sc, &doc, &studies, &of(Region::Solid), &of(Region::Empty))?;
                let mut still = Vec::new();
                if let Some(most) = ask.moves {
                    for l in &st.loads {
                        if let StudyLoad::Force { faces, .. } | StudyLoad::Pressure { faces, .. } | StudyLoad::Remote { faces, .. } = l {
                            still.push((construct_io::faces_of(&sc, st.body, faces)?, most));
                        }
                    }
                }
                let l = Light { safety: ask.safety, still, still_in: vec![], above: ask.above, making: ask.making(), member: ask.member, thickest: ask.thickest, steps: EFFORT[ask.effort].1, threads: 0 };
                construct_generative::lightest(&p, &l, &halt, &mut |g| {
                    if let Ok(mut p) = told.lock() {
                        *p = Some(g.clone());
                    }
                    ctx.request_repaint();
                    true
                })
            }));
            let _ = tx.send(r.unwrap_or_else(|_| Err("the calculation failed; try another detail or thickness".into())));
            ctx.request_repaint();
        });
        Running { rx, stop, progress }
    }

    fn light_answer(&mut self, ui: &mut egui::Ui, l: &mut LightUi, st: Option<&StressStudy>, volume: Option<f64>) {
        if let Some(e) = &l.error {
            ui.colored_label(BAD, format!("No shape was found: {e}"));
        }
        let Some((r, of)) = l.answer.clone() else { return };
        ui.separator();
        let head = ui.strong("Result");
        if std::mem::take(&mut l.show) {
            head.scroll_to_me(Some(egui::Align::Min));
        }
        let h = self.design_hash();
        // the shape itself, once added, is a change to the design that takes nothing from the answer
        if !l.added && (Some(&of.0) != st || of.1 != l.ask || of.2 != h) {
            ui.colored_label(NEED, "Out of date: the study, the wishes or the design changed. Run it again.");
        }
        let (col, text) = verdict(&r);
        ui.colored_label(col, RichText::new(text).strong().size(15.0));
        for a in advice(&r, &of.1) {
            ui.colored_label(NEED, a);
        }
        let o = &r.outcome;
        let mut rows = vec![("Weight".to_string(), format!("{:.2} g", r.mass))];
        if let Some(v) = volume {
            let left = o.solid.iter().filter(|s| **s).count() as f64 * o.cell.powi(3);
            rows.push(("Of the part".into(), format!("{:.0}% is left", 100.0 * left / v)));
        }
        for c in &r.checked {
            let name = if r.checked.len() > 1 { format!("{}: ", c.name) } else { String::new() };
            if c.stress.is_finite() {
                rows.push((format!("{name}Highest stress"), format!("{:.1} MPa, safety {:.2}", c.stress, c.safety)));
                rows.push((format!("{name}Moves at most"), format!("{:.4} mm", c.movement)));
            }
            if let Some(f) = c.frequency {
                rows.push((format!("{name}Swings at"), format!("{f:.0} Hz")));
            }
        }
        rows.push(("Thinnest".into(), format!("{:.2} mm, measured to about a cell", o.thinnest(of.1.member))));
        rows.push(("Steps".into(), format!("{}{}", o.steps, if o.why == Why::Settled { "" } else { ", all it was allowed: a longer run may be lighter" })));
        egui::Grid::new("light-numbers").num_columns(2).show(ui, |ui| {
            for (a, b) in rows {
                ui.label(a);
                ui.label(b);
                ui.end_row();
            }
        });
        let b = ui.add_enabled(!l.added, egui::Button::new(if l.added { "Added to the design" } else { "Add the shape to the design" })).on_hover_text("as a mesh body of its own, and hides the part it came from; one Undo takes both back");
        mark(ui, "light-add", &b);
        if b.clicked() {
            l.added = self.light_add(&r, of.0.body);
        }
        ui.label(RichText::new("Checked by a stress study of this shape with the same cells. It still has their steps: smooth it, model over it, and check the final part again with a finer detail.").weak().small());
    }

    /// Puts the shape into the design as a mesh body and hides the part round it, as one step.
    fn light_add(&mut self, r: &Lightest, part: BodyId) -> bool {
        let bytes = construct_mesh::write_stl_binary(&r.outcome.shape(), "Construct lightest shape");
        let name = (1..).map(|n| if n == 1 { "lightest.stl".to_string() } else { format!("lightest-{n}.stl") }).find(|n| !self.doc.attachments.contains_key(n)).expect("some number is free");
        let cmds = [Command::Attach { name: name.clone(), bytes }, Command::AddFeature { name: Some("Lightest shape".into()), kind: FeatureKind::ImportMesh { attachment: name }, index: None }, Command::SetBodyVisible { body: part, visible: false }];
        match self.hist.apply_all(&mut self.doc, "Lightest shape", &cmds) {
            Ok(_) => {
                self.want += 1;
                self.info("The lightest shape is in the design as a mesh body. The part it came from is hidden: show it again in the browser on the left.");
                true
            }
            Err(e) => {
                self.error(e.to_string());
                false
            }
        }
    }

    pub(super) fn light_report(&self) {
        let l = &self.sim.light;
        println!("sim light: asked {:?} error {:?}", l.ask, l.error);
        if let Some((r, _)) = &l.answer {
            println!("sim light answer: {:.3} g holds {} {:?} added {}", r.mass, r.holds, r.checked, l.added);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wishes_say_what_they_still_need() {
        let a = Ask::default();
        assert!(a.missing(true, Some(2.0)).is_empty());
        let steps = |a: &Ask, ready, cell| a.missing(ready, cell).iter().map(|m| m.0).collect::<Vec<_>>();
        assert_eq!(steps(&a, false, None), [1]);
        // 4 mm are one and a half cells of 2.667 mm, and not of 3
        assert_eq!((steps(&a, true, Some(4.0 / 1.5)), steps(&a, true, Some(3.0))), (vec![], vec![3]));
        assert_eq!(steps(&Ask { thickest: Some(5.0), ..a.clone() }, true, None), [3]);
        assert_eq!(steps(&Ask { way: 2, tools: [false; 6], ..a.clone() }, true, None), [4]);
        assert_eq!(steps(&Ask { way: 2, mirror: [false, false, true], ..a.clone() }, true, None), [4]);
        assert_eq!(steps(&Ask { way: 1, mirror: [false, false, true], ..a.clone() }, true, None), [4]);
        // the same wishes with nothing of the kind in the way
        assert!(steps(&Ask { way: 1, mirror: [true, true, false], ..a.clone() }, true, None).is_empty());
    }

    #[test]
    fn only_the_chosen_way_of_making_counts() {
        let a = Ask { up: 1, overhang: 50.0, ..Ask::default() };
        assert_eq!(a.making(), Making::default());
        assert_eq!(Ask { way: 1, ..a.clone() }.making().print, Some(Build { axis: 0, down: true, overhang: 50.0 }));
        assert_eq!(Ask { way: 2, ..a.clone() }.making().mill, Some(Milling { sides: vec![(2, true)], radius: 2.0 }));
        assert_eq!(Ask { way: 3, plate: 1, ..a }.making(), Making { plate: Some(1), ..Making::default() });
    }
}
