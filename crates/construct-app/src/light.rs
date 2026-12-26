//! Simulation, Lightest: the least material that still holds. It takes the part, its supports and
//! its loads from the Strength tab and asks only for what is new: how strong, how thick, how made.
use super::sim::{BAD, DONE, NEED, Step, amount_field, mark, run_button, step};
use super::*;
use construct_generative::{Light, Lightest, Measured, Progress, Why};
use construct_mesh::TriMesh;
use construct_model::generative::{LightestStudy, Made, Way, Wishes};
use construct_model::{StressStudy, StudyLoad};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use construct_params::Dim;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

/// The ways of making to choose from, in the order they are shown, and what each means for the shape.
const WAYS: [(&str, &str); 8] = [
    ("CNC, 2D", "Milled in one go from one side: one outline all the way through, with straight walls. Inner corners are as round as the tool."),
    ("CNC, 3 axis", "Milled from the sides you tick. Nothing is designed where a straight tool from there does not get to."),
    ("CNC, 4 axis", "The part turns round one axis, and the tool comes from any side round it. 16 directions are looked at: what is only reached from between them stays solid, which is heavier, but can be made."),
    ("CNC, 5 axis", "The tool comes from any side, tilted as well. 26 directions are looked at: what is only reached from between them stays solid, which is heavier, but can be made."),
    ("3D print", "Printed without supports. The lowest end lies on the bed."),
    ("Cut from a sheet", "By laser, water jet or plasma: one outline all the way through. Inner corners and slots are no narrower than the cut."),
    ("Two-part mould or casting", "Both halves come off: nothing is undercut. The walls have NO DRAFT: add it to the finished part, or it sticks in the mould."),
    ("Unrestricted", "No limit of any machine: hollows, undercuts, anything. The only limit left is the cells: nothing thinner than one and a half of them. It may be impossible to make."),
];

fn kind(m: &Made) -> Option<usize> {
    Some(match m {
        Made::Unset => return None,
        Made::Flat { .. } => 0,
        Made::Milled { .. } => 1,
        Made::Turned { .. } => 2,
        Made::AnySide { .. } => 3,
        Made::Printed { .. } => 4,
        Made::Sheet { .. } => 5,
        Made::Mould { .. } => 6,
        Made::Unrestricted => 7,
    })
}

/// What is wrong with the numbers of a way of making, once they are there.
fn made_wrong(m: &Made, mirror: [bool; 3], num: Num) -> Option<&'static str> {
    let long = |t: &str| num(t, Dim::LENGTH).is_some_and(|d| d > 0.0);
    match m {
        Made::Flat { tool, .. } | Made::Milled { tool, .. } | Made::Turned { tool, .. } | Made::AnySide { tool } if !long(tool) => Some("enter the diameter of the tool"),
        Made::Sheet { cut, .. } if !long(cut) => Some("enter the width of the cut"),
        Made::Milled { from, .. } if (0..3u8).any(|a| mirror[a as usize] && from.iter().filter(|w| w.axis == a).count() == 1) => Some("a part alike on both sides has to be milled from both"),
        Made::Printed { up, lowest, across } => match num(lowest, Dim::ANGLE).map(f64::to_degrees) {
            None => Some("enter the lowest angle from the bed that prints without supports"),
            Some(a) if !(-1e-9..=90.0 + 1e-9).contains(&a) => Some("the lowest angle is between 0 deg, flat on the bed, and 90 deg, upright"),
            Some(a) if a < 10.0 - 1e-9 => Some("walls lower than 10 deg are as good as flat, and nothing holds them up: enter 10 deg or more, or choose Unrestricted"),
            _ if mirror[up.axis as usize % 3] => Some("a printed part cannot be alike above and below"),
            _ if !across.trim().is_empty() && !num(across, Dim::NONE).is_some_and(|s| s > 0.0 && s <= 100.0) => Some("the strength across the layers is more than 0 and up to 100 %: leave it empty if you do not know it"),
            _ => None,
        },
        _ => None,
    }
}

/// How a part is made, chosen and with its numbers. Nothing is chosen beforehand.
pub(super) fn made_ui(ui: &mut egui::Ui, m: &mut Made, key: &str) {
    let now = kind(m);
    let mut to = now;
    let r = egui::ComboBox::from_id_salt((key, "way")).width(190.0).height(300.0).selected_text(now.map_or("Choose…", |k| WAYS[k].0)).show_ui(ui, |ui| {
        for (i, w) in WAYS.iter().enumerate() {
            let r = ui.selectable_value(&mut to, Some(i), w.0).on_hover_text(w.1);
            mark(ui, &format!("{key}-way-{i}"), &r);
        }
    });
    mark(ui, &format!("{key}-way"), &r.response);
    if let (true, Some(k)) = (to != now, to) {
        // the tool in hand is the same for another machine
        let tool = match m { Made::Flat { tool, .. } | Made::Milled { tool, .. } | Made::Turned { tool, .. } | Made::AnySide { tool } => std::mem::take(tool), _ => String::new() };
        *m = match k {
            0 => Made::Flat { from: way(4), tool },
            1 => Made::Milled { from: vec![way(4)], tool },
            2 => Made::Turned { axis: 0, tool },
            3 => Made::AnySide { tool },
            4 => Made::Printed { up: way(4), lowest: String::new(), across: String::new() },
            5 => Made::Sheet { axis: 2, cut: String::new() },
            6 => Made::Mould { axis: 2 },
            _ => Made::Unrestricted,
        };
    }
    let axes = |ui: &mut egui::Ui, label: &str, axis: &mut u8| {
        ui.horizontal(|ui| {
            ui.label(label);
            for (i, a) in ["x", "y", "z"].iter().enumerate() {
                ui.selectable_value(axis, i as u8, *a);
            }
        });
    };
    let one = |ui: &mut egui::Ui, label: &str, w: &mut Way| {
        ui.horizontal(|ui| {
            ui.label(label);
            egui::ComboBox::from_id_salt((key, label)).selected_text(SIDES[side(w)].0).width(50.0).show_ui(ui, |ui| {
                for (i, s) in SIDES.iter().enumerate() {
                    ui.selectable_value(w, way(i), s.0);
                }
            });
        });
    };
    let size = |ui: &mut egui::Ui, label: &str, text: &mut String| {
        ui.horizontal(|ui| {
            ui.label(label);
            let r = amount_field(ui, text, 60.0);
            mark(ui, &format!("{key}-size"), &r);
        });
    };
    match m {
        Made::Unset | Made::Unrestricted => {}
        Made::Flat { from, tool } => {
            one(ui, "Tool comes from", from);
            size(ui, "Tool diameter", tool);
        }
        Made::Milled { from, tool } => {
            ui.horizontal(|ui| {
                ui.label("Tool comes from");
                for (i, s) in SIDES.iter().enumerate() {
                    let mut on = from.contains(&way(i));
                    if ui.checkbox(&mut on, s.0).changed() {
                        from.retain(|w| *w != way(i));
                        if on {
                            from.push(way(i));
                            from.sort_by_key(side);
                        }
                    }
                }
            });
            size(ui, "Tool diameter", tool);
        }
        Made::Turned { axis, tool } => {
            axes(ui, "Turns round", axis);
            size(ui, "Tool diameter", tool);
        }
        Made::AnySide { tool } => size(ui, "Tool diameter", tool),
        Made::Printed { up, lowest, across } => {
            one(ui, "Up in the printer is", up);
            ui.horizontal(|ui| {
                ui.label("Lowest overhang angle");
                let r = amount_field(ui, lowest, 60.0);
                mark(ui, &format!("{key}-size"), &r);
                let v = lowest.trim().trim_end_matches("deg").trim_end_matches('°').trim().parse::<f64>().ok();
                angle_picture(ui, v);
            });
            ui.label(RichText::new("From the bed: 0 lies flat on it, 90 stands upright. No wall gets lower than this, so nothing needs a support.").weak().small());
            ui.horizontal_wrapped(|ui| {
                ui.label("Strength across the layers");
                let r = amount_field(ui, across, 50.0);
                mark(ui, &format!("{key}-across"), &r);
                ui.label("%").on_hover_text("of the material's own strength");
            });
            if across.trim().is_empty() {
                ui.label(RichText::new("Not known: the safety is that of solid material. Prints are weaker between their layers, so pulled apart along the way up this one can break earlier.").color(NEED).small());
            } else {
                ui.label(RichText::new("It is made for that against being pulled apart along the way up. How layers slide on each other is not looked at.").weak().small());
            }
        }
        Made::Sheet { axis, cut } => {
            axes(ui, "Cut through along", axis);
            size(ui, "Width of the cut", cut);
        }
        Made::Mould { axis } => axes(ui, "Opens along", axis),
    }
    if let Some(k) = kind(m) {
        let text = RichText::new(WAYS[k].1).small();
        ui.label(if k >= 6 { text.color(NEED) } else { text.weak() });
    }
}

/// The bed, and a wall at an angle from it.
fn angle_picture(ui: &mut egui::Ui, angle: Option<f64>) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(64.0, 40.0), egui::Sense::hover());
    let p = ui.painter();
    let ink = ui.visuals().text_color();
    let foot = egui::pos2(r.left() + 16.0, r.bottom() - 5.0);
    p.line_segment([egui::pos2(r.left() + 2.0, foot.y), egui::pos2(r.right() - 2.0, foot.y)], egui::Stroke::new(3.0, ui.visuals().weak_text_color()));
    let Some(a) = angle.filter(|a| (0.0..=90.0).contains(a)) else { return };
    let a = (a as f32).to_radians();
    let at = |far: f32, a: f32| foot + egui::vec2(a.cos(), -a.sin()) * far;
    p.line_segment([foot, at(32.0, a)], egui::Stroke::new(3.0, DONE));
    let arc: Vec<egui::Pos2> = (0..=12).map(|k| at(14.0, a * k as f32 / 12.0)).collect();
    p.add(egui::Shape::line(arc, egui::Stroke::new(1.0, ink)));
}

const SIDES: [(&str, usize, bool); 6] = [("+x", 0, true), ("-x", 0, false), ("+y", 1, true), ("-y", 1, false), ("+z", 2, true), ("-z", 2, false)];
/// Steps a run may take.
pub(super) type Effort = [(&'static str, u32); 3];
const EFFORT: Effort = [("Quick", 60), ("Normal", 150), ("Long (lighter, mostly)", 400)];

/// What a body beside the part means to the optimiser.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Region {
    Solid,
    Empty,
}

/// A number out of an expression, when it is one.
pub(super) type Num<'a> = &'a dyn Fn(&str, Dim) -> Option<f64>;

fn way(i: usize) -> Way {
    Way { axis: SIDES[i].1 as u8, up: SIDES[i].2 }
}

fn side(w: &Way) -> usize {
    SIDES.iter().position(|s| s.1 == w.axis as usize && s.2 == w.up).unwrap_or(4)
}

/// What keeps wishes from being worked out, by the step they are asked in: how strong, how thick
/// and how made come after each other from `first`, then the other wishes. `cell` is the cell size
/// (mm) when that is known.
pub(super) fn wishes_missing(w: &Wishes, first: u8, cell: Option<f64>, num: Num) -> Vec<(u8, &'static str)> {
    let mut out = Vec::new();
    let above = |t: &str, d: Dim| num(t, d).is_some_and(|v| v > 0.0);
    let asked = |t: &str| !t.trim().is_empty();
    if asked(&w.weighs) && !above(&w.weighs, Dim::NONE) {
        out.push((first, "enter the most it may weigh"));
    } else if asked(&w.fills) && !num(&w.fills, Dim::NONE).is_some_and(|s| s > 0.0 && s <= 100.0) {
        out.push((first, "enter how much of its room it may fill, up to 100 %"));
    } else if !w.strongest() && !above(&w.safety, Dim::NONE) {
        out.push((first, if asked(&w.safety) { "enter a safety factor above 0" } else { "enter a safety factor above 0, or the most it may weigh" }));
    }
    let member = num(&w.member, Dim::LENGTH).filter(|m| *m > 0.0);
    if member.is_none() && !(w.made == Made::Unrestricted && !asked(&w.member)) {
        out.push((first + 1, "enter the smallest thickness"));
    }
    if let (Some(m), Some(c)) = (member, cell)
        && m < 1.5 * c * (1.0 - 1e-9)
    {
        out.push((first + 1, "the smallest thickness has to be one and a half cells or more: allow thicker, or choose a finer detail"));
    }
    if asked(&w.thickest) && !num(&w.thickest, Dim::LENGTH).is_some_and(|t| member.is_none_or(|m| t >= 1.5 * m)) {
        out.push((first + 1, "the largest thickness has to be one and a half times the smallest or more"));
    }
    if let Some(m) = w.made.missing().or_else(|| made_wrong(&w.made, w.mirror, num)) {
        out.push((first + 2, m));
    }
    if asked(&w.moves) && !above(&w.moves, Dim::LENGTH) {
        out.push((first + 3, "enter how far it may move"));
    }
    if asked(&w.above) && !above(&w.above, Dim::NONE) {
        out.push((first + 3, "enter the lowest frequency"));
    }
    out
}

/// The yield stress at a temperature, and what is not known without it.
pub(super) fn warm_ui(ui: &mut egui::Ui, key: &str, yields: &mut String) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Yield stress at that temperature");
        let r = amount_field(ui, yields, 50.0);
        mark(ui, key, &r);
        ui.label("MPa");
    });
    let said = if yields.trim().is_empty() { "The material's figures are those of room temperature, and warm it is weaker: look the figure up and enter it. Empty, that of room temperature is taken, and the part can be too weak." } else { "All other figures of the material stay those of room temperature." };
    ui.label(RichText::new(said).color(NEED).small());
}

/// An optional amount: a tick, and the amount when it is ticked.
pub(super) fn maybe(ui: &mut egui::Ui, key: &str, label: &str, text: &mut String, first: &str, unit: &str) {
    ui.horizontal(|ui| {
        // an empty text is not asked for; one being typed anew stays open
        let id = ui.scope_id().with(key);
        let mut on = !text.is_empty() || ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let r = ui.checkbox(&mut on, label);
        mark(ui, key, &r);
        if r.changed() {
            *text = if on { first.to_string() } else { String::new() };
            ui.data_mut(|d| d.insert_temp(id, on));
        }
        if on {
            let r = amount_field(ui, text, 50.0);
            mark(ui, &format!("{key}-amount"), &r);
            ui.label(unit);
        }
    });
}

/// How strong, how thick, how made and the other wishes, as steps from `first`. `pushed` names what
/// a limit on movement is for, `more` adds to the last step. True when the thickness was typed.
pub(super) fn wishes_ui(ui: &mut egui::Ui, w: &mut Wishes, first: u8, missing: &[(u8, &'static str)], pushed: &str, effort: &Effort, unloaded: bool, more: impl FnOnce(&mut egui::Ui)) -> bool {
    let state = |n: u8| missing.iter().find(|m| m.0 == n).map_or(Step::Done, |m| Step::Need(m.1));
    let mut typed = false;
    step(ui, first, if unloaded { "How much material?" } else { "How strong?" }, state(first), |ui| {
        if unloaded {
            ui.horizontal_wrapped(|ui| {
                for (k, (name, share)) in [("little", "8"), ("some", "15"), ("much", "30")].into_iter().enumerate() {
                    let r = ui.selectable_label(w.fills.trim() == share, name);
                    mark(ui, &format!("light-fills-{k}"), &r);
                    if r.clicked() {
                        w.fills = share.into();
                    }
                }
                let r = amount_field(ui, &mut w.fills, 40.0);
                mark(ui, "light-fills", &r);
                ui.label("% of its full room");
            });
            ui.label(RichText::new("Two amounts are tried, this one and about half of it, each with members as thick as you say below and with thinner ones.").weak().small());
            return;
        }
        // emptied while it is being typed, the weight is still what is asked for: no safety factor stands there then
        let now = w.strongest() || w.safety.is_empty();
        let mut to = now;
        ui.horizontal_wrapped(|ui| {
            let r = ui.radio_value(&mut to, false, "Lightest that holds");
            mark(ui, "light-lightest", &r);
            let r = ui.radio_value(&mut to, true, "Strongest for its weight");
            mark(ui, "light-strongest", &r);
        });
        if to != now {
            (w.weighs, w.fills) = (String::new(), String::new());
            if to { (w.safety, w.fills) = (String::new(), "30".into()) } else { w.safety = "2".into() }
        }
        if to {
            let grams = !w.weighs.is_empty() || ui.data(|d| d.get_temp::<bool>(egui::Id::unique("light-grams"))).unwrap_or(false) && w.fills.is_empty();
            let mut in_grams = grams;
            ui.horizontal_wrapped(|ui| {
                ui.label("It may weigh no more than");
                let r = amount_field(ui, if grams { &mut w.weighs } else { &mut w.fills }, 50.0);
                mark(ui, "light-weighs", &r);
                let r = ui.selectable_value(&mut in_grams, true, "g");
                mark(ui, "light-weighs-g", &r);
                ui.selectable_value(&mut in_grams, false, "% of its full room");
            });
            if in_grams != grams {
                ui.data_mut(|d| d.insert_temp(egui::Id::unique("light-grams"), in_grams));
                (w.weighs, w.fills) = (String::new(), String::new());
            }
            ui.label(RichText::new("With all that has to stay. It gets the highest safety factor that was found for that weight, over all load cases; read below whether that is enough. It is looked for in several ways, which takes about five times as long as the lightest. Stop gives the best so far.").weak().small());
        } else {
            ui.horizontal(|ui| {
                ui.label("Safety factor");
                let r = amount_field(ui, &mut w.safety, 50.0);
                mark(ui, "light-safety", &r);
                // (emptied, it is still the lightest that is asked for)
                if w.safety.is_empty() {
                    w.safety = " ".into();
                }
            });
            ui.label(RichText::new("2 means it could take twice the stress before it bends for good.").weak().small());
        }
    });
    step(ui, first + 1, "How thick?", state(first + 1), |ui| {
        ui.horizontal(|ui| {
            ui.label("Nothing thinner than");
            let r = amount_field(ui, &mut w.member, 60.0);
            mark(ui, "light-member", &r);
            typed = r.changed();
        });
        maybe(ui, "light-thickest", "nothing thicker than", &mut w.thickest, "20 mm", "");
    });
    step(ui, first + 2, "How will it be made?", state(first + 2), |ui| {
        made_ui(ui, &mut w.made, "light");
    });
    step(ui, first + 3, "Other wishes", if missing.iter().any(|m| m.0 == first + 3) { state(first + 3) } else { Step::Optional }, |ui| {
        // both would be of loads and holds that were made up
        if !unloaded {
            maybe(ui, "light-moves", &format!("{pushed} move no more than"), &mut w.moves, "0.1 mm", "");
            maybe(ui, "light-above", "swings no slower than", &mut w.above, "100", "Hz");
        }
        ui.horizontal(|ui| {
            ui.label("Alike on both sides across");
            for (a, on) in ["x", "y", "z"].iter().zip(&mut w.mirror) {
                ui.checkbox(on, *a);
            }
        });
        more(ui);
        ui.horizontal(|ui| {
            ui.label("Effort");
            for (i, (t, n)) in effort.iter().enumerate() {
                let r = ui.selectable_value(&mut w.steps, *n, *t);
                mark(ui, &format!("light-effort-{i}"), &r);
            }
        });
    });
    typed
}

/// Makes the shape to add of what was found, and may put its own figures in the place of those of the
/// cells.
pub(super) type Finish = Box<dyn FnOnce(&mut Lightest, &AtomicBool) -> Result<Finished, String>>;

/// The shape, how it was checked, and what to say in the place of "it holds" when that is less sure.
pub(super) struct Finished {
    pub shape: TriMesh,
    pub said: String,
    pub unsure: Option<&'static str>,
    /// The finished shape against the machine that makes it.
    pub measured: Vec<Measured>,
}

/// A smooth part in the place of its cells, with its own figures.
pub(super) fn finished(r: &mut Lightest, s: construct_generative::Smooth, measured: Vec<Measured>) -> Finished {
    let mut said = format!("The shape is smooth, up to {:.2} mm from the cells it was found with. {}", s.off, s.judge.said(&s.checked));
    if !s.thicker.is_empty() {
        said += &format!(" It was made thicker in {} place{} where the stress was too high.", s.thicker.len(), if s.thicker.len() == 1 { "" } else { "s" });
    }
    if s.fuller > 0.0 {
        said += &format!(" It was made {:.2} mm fuller than they are{}", s.fuller, if s.holds { ", to keep the limits." } else { ", and still does not keep the limits." });
    }
    if let Some(f) = construct_io::generative::least_safety(&s) {
        said += &format!(" With cells half as large the safety is {f:.2}: those see higher peaks in corners, and at the steps cells have on a slope. Check the final part again.");
    }
    (r.mass, r.holds, r.checked, r.judged) = (s.mass, s.holds, s.checked, s.judge.on_surface());
    Finished { shape: s.mesh, said, unsure: super::joinui::unsure(s.finer_holds), measured }
}

/// What was said of a shape that has the steps of its cells.
pub(super) const STEPS: &str = "Checked by a stress study of this shape with the same cells. It still has their steps: smooth it, model over it, and check the final part again with a finer detail.";

/// What a run found: the figures, what they were asked to be, and the shape to add.
pub(super) struct Found {
    pub light: Lightest,
    pub asked: Light,
    pub shape: TriMesh,
    /// How the shape was checked.
    pub said: String,
    pub unsure: Option<&'static str>,
    pub measured: Vec<Measured>,
}

/// A run in the background, of a study `Q`, and its answer.
pub(super) struct Work<Q> {
    run: Option<Running>,
    /// What runs now was asked for, and at which state of the design.
    pending: Option<(Q, u64)>,
    answer: Option<(Arc<Found>, (Q, u64))>,
    error: Option<String>,
    show: bool,
    /// The answer was put into the design already.
    added: bool,
}

impl<Q> Default for Work<Q> {
    fn default() -> Self {
        Work { run: None, pending: None, answer: None, error: None, show: false, added: false }
    }
}

struct Running {
    rx: Receiver<Result<Found, String>>,
    stop: Arc<AtomicBool>,
    /// What was found until it was stopped is made ready all the same, unless this says no.
    drop: Arc<AtomicBool>,
    progress: Growing,
}

/// How far a run is, as it tells: its last step, how long steps take, and now and then its shape.
#[derive(Clone, Default)]
pub(super) struct Growing(Arc<Mutex<Grown>>);

#[derive(Default)]
struct Grown {
    last: Option<Progress>,
    /// When the last few steps ended.
    at: std::collections::VecDeque<std::time::Instant>,
    shape: Option<(u64, Arc<TriMesh>, std::time::Instant)>,
}

/// How often the shape is made anew to be shown.
const SHOWN: std::time::Duration = std::time::Duration::from_millis(400);

impl Growing {
    pub fn tell(&self, g: &Progress) {
        let now = std::time::Instant::now();
        let due = self.0.lock().is_ok_and(|p| p.shape.as_ref().is_none_or(|s| now - s.2 > SHOWN));
        // made on the run's own thread, and not while the window waits for the lock
        let shape = due.then(|| Arc::new(g.look.shape()));
        let Ok(mut p) = self.0.lock() else { return };
        if let Some(m) = shape {
            // as long again as it took at the least, for a large part
            p.shape = Some((SHAPES.fetch_add(1, Relaxed), m, std::time::Instant::now() + now.elapsed() * 4));
        }
        p.at.push_back(now);
        if p.at.len() > 10 {
            p.at.pop_front();
        }
        p.last = Some(g.clone());
    }

    pub fn last(&self) -> Option<(usize, usize, f64)> {
        self.0.lock().ok()?.last.as_ref().map(|p| (p.step, p.steps, p.kept))
    }

    pub fn shape(&self) -> Option<(u64, Arc<TriMesh>)> {
        self.0.lock().ok()?.shape.as_ref().map(|s| (s.0, s.1.clone()))
    }

    /// Seconds the steps that may still come take, at the pace of the last ones. It may settle sooner.
    pub fn left(&self) -> Option<f64> {
        let p = self.0.lock().ok()?;
        let (first, last) = (p.at.front()?, p.at.back()?);
        let g = p.last.as_ref()?;
        (p.at.len() > 3).then(|| (*last - *first).as_secs_f64() / (p.at.len() - 1) as f64 * g.steps.saturating_sub(g.step) as f64)
    }
}

/// Tells the shapes of all runs apart.
static SHAPES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(super) fn next_shape() -> u64 {
    SHAPES.fetch_add(1, Relaxed)
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        self.drop.store(true, Relaxed);
    }
}

/// Works something out on a thread of its own, from a design and its model as they are now.
fn start(doc: Document, ctx: egui::Context, work: impl FnOnce(&Scene, &Document) -> Result<(construct_generative::Problem, Light, Finish), String> + Send + 'static) -> Running {
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let progress = Growing::default();
    let drop = Arc::new(AtomicBool::new(false));
    let (halt, told, no) = (stop.clone(), progress.clone(), drop.clone());
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let sc = super::sim::fresh_scene(&doc);
            let (p, asked, shape) = work(&sc, &doc)?;
            let mut light = construct_generative::lightest(&p, &asked, &halt, &mut |g| {
                told.tell(g);
                ctx.request_repaint();
                true
            })?;
            let early = light.outcome.why == Why::Stopped;
            let Finished { shape, mut said, unsure, measured } = shape(&mut light, &no)?;
            if early {
                said = format!("You stopped it: this is the best that was found until then. {said}");
            }
            Ok(Found { light, asked, shape, said, unsure, measured })
        }));
        let _ = tx.send(r.unwrap_or_else(|_| Err("the calculation failed; try another detail or thickness".into())));
        ctx.request_repaint();
    });
    Running { rx, stop, drop, progress }
}

impl<Q: Clone + PartialEq> Work<Q> {
    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    /// The shape as it grows.
    pub fn grown(&self) -> Option<(u64, Arc<TriMesh>)> {
        self.run.as_ref()?.progress.shape()
    }

    /// The button to run it with what is still missing; while it runs, how far it is and Stop are in
    /// its place, so that they are in view. True when it is to be run.
    pub fn button(&self, ui: &mut egui::Ui, missing: &[(u8, &'static str)], label: &str) -> bool {
        let Some(r) = &self.run else { return run_button(ui, missing, false, label, None, None) };
        let (part, text) = match r.progress.last() {
            _ if r.drop.load(Relaxed) => (1.0, "Stopping…".to_string()),
            _ if r.stop.load(Relaxed) => (1.0, "Finishing the best so far…".to_string()),
            Some((step, steps, _)) if step >= steps => (1.0, "Checking the finished shape…".to_string()),
            Some((step, steps, kept)) => (step as f32 / steps as f32, match r.progress.left() {
                Some(s) => format!("Step {step} of {steps}, {} at most", super::tries::while_words(s)),
                None => format!("Step {step} of {steps}, fills {:.0}%", kept * 100.0),
            }),
            None => (0.0, "Getting ready…".to_string()),
        };
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let b = ui.add(egui::Button::new("Stop").min_size(egui::vec2(60.0, 32.0)));
            mark(ui, "sim-stop", &b);
            if b.clicked() {
                // once ends the search, twice all of it
                if r.stop.swap(true, Relaxed) {
                    r.drop.store(true, Relaxed);
                }
            }
            ui.add(egui::ProgressBar::new(part).desired_height(32.0).text(text));
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        false
    }

    #[allow(clippy::type_complexity)]
    pub fn begin(&mut self, of: Q, design: u64, doc: &Document, ctx: &egui::Context, work: impl FnOnce(&Scene, &Document) -> Result<(construct_generative::Problem, Light, Finish), String> + Send + 'static) {
        self.error = None;
        self.pending = Some((of, design));
        self.run = Some(start(doc.clone(), ctx.clone(), work));
    }

    /// Takes the answer when there is one. True when the run was stopped.
    pub fn take(&mut self) -> bool {
        let Some(r) = self.run.as_ref().and_then(|r| r.rx.try_recv().ok()) else { return false };
        self.run = None;
        match r {
            Ok(r) => {
                self.answer = self.pending.take().map(|p| (Arc::new(r), p));
                (self.show, self.added) = (true, false);
            }
            Err(e) if e == construct_fea::STOPPED => return true,
            Err(e) => self.error = Some(e),
        }
        false
    }

    pub fn report(&self) {
        println!("sim work: error {:?}", self.error);
        if let Some((f, _)) = &self.answer {
            println!("sim work answer: {:.3} g holds {} pieces {} {:?} added {}", f.light.mass, f.light.holds, f.light.outcome.pieces, f.light.checked, self.added);
        }
    }

    /// The answer in words and figures. The shape to add, when that is clicked.
    pub fn answer(&mut self, ui: &mut egui::Ui, now: Option<&Q>, design: u64, volume: Option<f64>, tip: &str) -> Option<Arc<Found>> {
        if let Some(e) = &self.error {
            ui.colored_label(BAD, format!("No shape was found: {e}"));
        }
        let (f, of) = self.answer.clone()?;
        ui.separator();
        let head = ui.strong("Result");
        if std::mem::take(&mut self.show) {
            head.scroll_to_me(Some(egui::Align::Min));
        }
        // the shape itself, once added, is a change to the design that takes nothing from the answer
        if !self.added && (Some(&of.0) != now || of.1 != design) {
            ui.colored_label(NEED, "Out of date: the study, the wishes or the design changed. Run it again.");
        }
        let r = &f.light;
        let (col, text) = match f.unsure {
            Some(t) if r.holds => (NEED, t),
            None if r.bent_words(&f.asked).is_some() => (NEED, "It holds by its cubes: not certain for its thin members"),
            _ => verdict(r, &f.asked),
        };
        ui.colored_label(col, RichText::new(text).strong().size(15.0));
        // two questions, two answers
        if f.measured.iter().any(|m| m.supports) {
            ui.colored_label(NEED, RichText::new("Needs supports in the printer").strong().size(15.0));
        }
        for a in advice(r, &f.asked) {
            ui.colored_label(NEED, a);
        }
        for m in &f.measured {
            ui.colored_label(if m.keeps { DONE } else { NEED }, &m.said);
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
                if let Some(h) = c.heat_alone {
                    rows.push((format!("{name}The temperature alone"), format!("{h:.1} MPa")));
                }
                rows.push((format!("{name}Moves at most"), format!("{:.4} mm", c.movement)));
            }
            if let Some(f) = c.frequency {
                rows.push((format!("{name}Swings at"), format!("{f:.0} Hz")));
            }
        }
        if !f.measured.iter().any(|m| m.thinnest.is_some()) {
            rows.push(("Thinnest".into(), format!("{:.2} mm, measured to about a cell", o.thinnest(f.asked.member))));
        }
        rows.push(("Steps".into(), format!("{}{}", o.steps, if o.why == Why::Settled { "" } else { ", all it was allowed: a longer run may be lighter" })));
        egui::Grid::new("light-numbers").num_columns(2).show(ui, |ui| {
            for (a, b) in rows {
                ui.label(a);
                ui.label(b);
                ui.end_row();
            }
        });
        let b = ui.add_enabled(!self.added, egui::Button::new(if self.added { "Added to the design" } else { "Add the shape to the design" })).on_hover_text(tip);
        mark(ui, "light-add", &b);
        ui.label(RichText::new(&f.said).weak().small());
        b.clicked().then_some(f)
    }

    pub fn was_added(&mut self, yes: bool) {
        self.added = yes;
    }
}

#[derive(Default)]
pub(super) struct LightUi {
    /// The wishes as they are being set; the design has them from the last run on.
    draft: Option<LightestStudy>,
    /// The smallest thickness was typed and no longer follows the cells.
    by_hand: bool,
    work: Work<(StressStudy, LightestStudy)>,
}

impl LightUi {
    pub fn running(&self) -> bool {
        self.work.running()
    }
}

/// A smallest thickness for cells of this size: two of them, to half a millimetre.
pub(super) fn thickness_for(cell: f64) -> String {
    format!("{} mm", ((4.0 * cell).ceil() / 2.0).max(1.5 * cell))
}

/// Whether the answer holds, in one line.
fn verdict(r: &Lightest, asked: &Light) -> (Color32, &'static str) {
    if r.holds && asked.weighs.is_some() {
        (DONE, "The strongest that was found for its weight: read its safety")
    } else if r.holds {
        (DONE, "It holds, with the safety asked for")
    } else if r.checked.iter().any(|c| !c.stress.is_finite()) {
        (BAD, "It does not hold: this shape does not carry its loads")
    } else {
        (BAD, "The limits are not met")
    }
}

/// What to try when the limits are not met.
fn advice(r: &Lightest, asked: &Light) -> Vec<String> {
    let mut out = Vec::new();
    if !r.holds {
        let most: Vec<f64> = asked.still.iter().map(|s| s.1).chain(asked.still_in.iter().map(|s| s.1)).collect();
        for c in &r.checked {
            if c.safety < asked.asks() {
                out.push(if asked.weighs.is_some() { format!("{}: safety {:.2}. Below 1 it bends for good: allow more weight.", c.name, c.safety) } else { format!("{}: safety {:.2} where {} was asked for.", c.name, c.safety, asked.safety) });
            }
            if let Some(h) = c.heat_alone.filter(|h| *h * asked.asks() > c.safety * c.stress) {
                out.push(format!("{}: the temperature alone makes {h:.0} MPa, more than is allowed. No amount of material helps against that: let it grow somewhere, or keep it cooler.", c.name));
            }
            if let Some((far, most)) = c.still.iter().zip(&most).find(|(a, b)| a > b) {
                out.push(format!("{}: a loaded place moves {far:.4} mm where {most} mm were allowed.", c.name));
            }
            if let (Some(above), Some(f)) = (asked.above, c.frequency)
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
        out.push("Give it more room, a stronger material or milder limits, or let it run longer.".into());
    }
    out.extend(r.bent_words(asked));
    out.extend(r.missing_words().map(|m| m + "."));
    if r.cramped {
        out.push("The room is hardly thicker than the smallest thickness in places, which makes the shape heavier. Allow thinner, or choose \"Cut from a plate\" if it is one.".into());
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
        let num = |t: &str, d: Dim| sc.as_ref().and_then(|s| s.params.eval_field(t, d).ok()).filter(|v| v.is_finite());
        let cell = st.as_ref().and_then(|st| num(&st.cell, Dim::LENGTH)).filter(|c| *c > 0.0);
        let mut l = std::mem::take(&mut self.sim.light);
        let mut ask = l.draft.take().unwrap_or_else(|| {
            l.by_hand = self.doc.lightest.is_some();
            self.doc.lightest.clone().unwrap_or_default()
        });
        if let (false, Some(c)) = (l.by_hand, cell) {
            ask.wishes.member = thickness_for(c);
        }
        let needs = |ask: &LightestStudy| {
            let mut m = wishes_missing(&ask.wishes, 2, cell, &num);
            if !ready {
                m.insert(0, (1, "finish the study in the Strength tab"));
            }
            m
        };
        let missing = needs(&ask);

        let mut go = false;
        step(ui, 1, "What it has to carry", if ready { Step::Done } else { Step::Need("finish the study in the Strength tab") }, |ui| {
            if let (Some(st), true) = (&st, ready) {
                let held: usize = st.fixed.len() + st.sliding.iter().map(|s| s.faces.len()).sum::<usize>();
                ui.label(format!("As in the Strength tab: {held} held face{}, {} load{}.", if held == 1 { "" } else { "s" }, st.loads.len(), if st.loads.len() == 1 { "" } else { "s" }));
                let more = self.doc.studies.len().saturating_sub(1);
                if more > 0 {
                    ui.checkbox(&mut ask.all, format!("also the other {more} saved stud{}", if more == 1 { "y" } else { "ies" })).on_hover_text("they have to be about the same part, material and cell size; the shape then holds in every one of them");
                }
            }
            let r = ui.button("Open Strength");
            mark(ui, "light-strength", &r);
            go = r.clicked();
        });
        // other bodies can mark what stays and what has to be clear
        let others: Vec<(BodyId, String)> = self.scene.iter().flat_map(|s| &s.bodies).filter(|b| Some(b.id) != st.as_ref().map(|s| s.body) && matches!(b.kind, SceneBodyKind::Solid { .. })).map(|b| (b.id, b.name.clone())).collect();
        // a temperature in the Strength tab is a load as any other
        let hot = |s: &StressStudy| s.thermal.is_some() || !s.delta_t.trim().is_empty() && num(&s.delta_t, Dim::NONE) != Some(0.0);
        let warm = st.as_ref().is_some_and(hot) || ask.all && self.doc.studies.iter().skip(1).any(hot);
        if warm {
            warm_ui(ui, "light-yields", &mut ask.yields);
            if st.as_ref().is_some_and(|s| s.thermal.is_some()) {
                ui.label(RichText::new("The temperatures are those of the whole part. With less material it gets warm in another way: work out the temperatures of the new part again.").color(NEED).small());
            }
        } else {
            ask.yields.clear();
        }
        let LightestStudy { wishes, solid, empty, .. } = &mut ask;
        l.by_hand |= wishes_ui(ui, wishes, 2, &missing, "loaded faces", &EFFORT, false, |ui| {
            for (id, name) in &others {
                let now = if solid.contains(id) { Some(Region::Solid) } else if empty.contains(id) { Some(Region::Empty) } else { None };
                let mut to = now;
                ui.horizontal(|ui| {
                    ui.label(format!("Where {name} is:"));
                    ui.selectable_value(&mut to, None, "free");
                    ui.selectable_value(&mut to, Some(Region::Solid), "stays solid");
                    ui.selectable_value(&mut to, Some(Region::Empty), "stays empty");
                });
                if to != now {
                    solid.retain(|b| b != id);
                    empty.retain(|b| b != id);
                    match to {
                        Some(Region::Solid) => solid.push(*id),
                        Some(Region::Empty) => empty.push(*id),
                        None => {}
                    }
                }
            }
        });

        let missing = needs(&ask);
        let h = self.design_hash();
        if l.work.button(ui, &missing, "Find the lightest shape")
            && let Some(st) = &st
        {
            // the wishes stay with the design from here on
            if self.doc.lightest.as_ref() != Some(&ask) {
                self.apply(Command::SetLightest { study: Some(ask.clone()) });
            }
            let (st, a) = (st.clone(), ask.clone());
            l.work.begin((st.clone(), ask.clone()), h, &self.doc, ui.ctx(), move |sc, doc| {
                let mut studies = vec![st.clone()];
                if a.all {
                    studies.extend(doc.studies.iter().skip(1).cloned());
                }
                let mut p = construct_io::optimisation(sc, doc, &studies, &a.solid, &a.empty)?;
                let yields = construct_io::generative::yields(sc, &a.yields)?;
                p.cases.iter_mut().filter_map(|c| c.heat.as_mut()).for_each(|h| h.yield_strength = yields);
                let mut w = construct_io::generative::wishes(sc, &a.wishes)?;
                if let Some(most) = w.moves {
                    for l in &st.loads {
                        if let StudyLoad::Force { faces, .. } | StudyLoad::Pressure { faces, .. } | StudyLoad::Remote { faces, .. } | StudyLoad::Square { faces, .. } = l {
                            w.light.still.push((construct_io::faces_of(sc, st.body, faces)?, most));
                        }
                    }
                }
                if w.light.member <= 0.0 {
                    w.light.member = construct_io::generative::thinnest_for(p.cell);
                }
                let asked = w.light.clone();
                let of = p.clone();
                Ok((p, w.light, Box::new(move |r: &mut Lightest, stop: &AtomicBool| {
                    r.only_all_there();
                    let Some(s) = construct_io::generative::smooth_part_if(&of, &asked, r, stop, &mut |_| true)? else {
                        return Ok(Finished { shape: r.outcome.shape(), said: format!("{STEPS} Made smooth it would not keep the limits here."), unsure: None, measured: construct_generative::measure_cells(&r.outcome, &asked) });
                    };
                    let measured = construct_generative::measure_part(&of, &asked, &r.outcome, &s.mesh);
                    Ok(finished(r, s, measured))
                })))
            });
        }
        if l.work.take() {
            self.info("Stopped.");
        }
        let now = st.clone().map(|st| (st, ask.clone()));
        if let Some(f) = l.work.answer(ui, now.as_ref(), h, part.map(|p| p.0), "as a mesh body of its own, and hides the part it came from; one Undo takes both back") {
            let hide: Vec<Command> = st.iter().map(|s| Command::SetBodyVisible { body: s.body, visible: false }).collect();
            let done = self.add_shape(&f.shape, "Lightest shape", hide, "The lightest shape is in the design as a mesh body. The part it came from is hidden: show it again in the browser on the left.");
            l.work.was_added(done);
        }
        l.draft = Some(ask);
        self.sim.light = l;
        if go {
            self.sim.tab = 0;
        }
    }

    /// Puts a shape into the design as a mesh body, with what else belongs to it, as one step.
    pub(super) fn add_shape(&mut self, shape: &TriMesh, name: &str, more: Vec<Command>, said: &str) -> bool {
        let bytes = construct_mesh::write_stl_binary(shape, &format!("Construct {}", name.to_lowercase()));
        let stem = name.to_lowercase().replace(' ', "-");
        let file = (1..).map(|n| if n == 1 { format!("{stem}.stl") } else { format!("{stem}-{n}.stl") }).find(|n| !self.doc.attachments.contains_key(n)).expect("some number is free");
        let mut cmds = vec![Command::Attach { name: file.clone(), bytes }, Command::AddFeature { name: Some(name.into()), kind: FeatureKind::ImportMesh { attachment: file }, index: None }];
        cmds.extend(more);
        match self.hist.apply_all(&mut self.doc, name, &cmds) {
            Ok(_) => {
                self.want += 1;
                self.info(said);
                true
            }
            Err(e) => {
                self.error(e.to_string());
                false
            }
        }
    }

    pub(super) fn light_report(&self) {
        println!("sim light: asked {}", serde_json::to_string(&self.sim.light.draft).unwrap_or_default());
        self.sim.light.work.report();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plain numbers with an optional unit, as much as these texts need.
    fn num(t: &str, d: Dim) -> Option<f64> {
        let v: f64 = t.split_whitespace().next()?.parse().ok()?;
        Some(if d == Dim::ANGLE { v.to_radians() } else { v })
    }

    #[test]
    fn the_wishes_say_what_they_still_need() {
        let a = Wishes { made: Made::Mould { axis: 0 }, member: "4 mm".into(), ..Default::default() };
        let steps = |w: &Wishes, cell| wishes_missing(w, 2, cell, &num).iter().map(|m| m.0).collect::<Vec<_>>();
        let none: Vec<u8> = vec![];
        assert_eq!(steps(&a, Some(2.0)), none);
        // 4 mm are one and a half cells of 2.667 mm, and not of 3
        assert_eq!((steps(&a, Some(4.0 / 1.5)), steps(&a, Some(3.0))), (vec![], vec![3]));
        let with = |f: &dyn Fn(&mut Wishes)| { let mut w = a.clone(); f(&mut w); steps(&w, None) };
        assert_eq!(with(&|w| w.safety = "0".into()), [2]);
        // the strongest needs no safety factor, but the weight
        let strong = |g: &str, p: &str| with(&|w| (w.safety, w.weighs, w.fills) = (String::new(), g.into(), p.into()));
        assert_eq!([strong("50", ""), strong("", "30"), strong("", "100")], [none.clone(), none.clone(), none.clone()]);
        assert_eq!([strong("", ""), strong("0", ""), strong("x", ""), strong("", "101"), strong("", "0")], [[2], [2], [2], [2], [2]]);
        assert_eq!(with(&|w| w.member.clear()), [3]);
        assert_eq!((with(&|w| w.thickest = "5.9".into()), with(&|w| w.thickest = "6".into())), (vec![3], none.clone()));
        let milled = |from: &[usize]| Made::Milled { from: from.iter().map(|i| way(*i)).collect(), tool: "6".into() };
        assert_eq!((with(&|w| w.made = milled(&[])), with(&|w| w.made = milled(&[4]))), (vec![4], none.clone()));
        let alike = |w: &mut Wishes, m: Made| { w.mirror = [false, false, true]; w.made = m };
        assert_eq!((with(&|w| alike(w, milled(&[4]))), with(&|w| alike(w, milled(&[4, 5]))), with(&|w| alike(w, milled(&[0])))), (vec![4], none.clone(), none.clone()));
        let printed = |up: usize, a: &str| Made::Printed { up: way(up), lowest: a.into(), across: String::new() };
        assert_eq!((with(&|w| alike(w, printed(4, "45"))), with(&|w| alike(w, printed(0, "45")))), (vec![4], none.clone()));
        // any angle from 10 to 90 degrees from the bed, and nothing chosen or typed beforehand
        let at = |a: &str| with(&|w| w.made = printed(4, a));
        assert_eq!([at("10"), at("44"), at("90"), at("9"), at("91"), at(""), at("x")], [vec![], vec![], vec![], vec![4], vec![4], vec![4], vec![4]]);
        assert!(wishes_missing(&Wishes { made: printed(4, "9"), ..a.clone() }, 2, None, &num)[0].1.contains("Unrestricted"));
        let across = |t: &str| with(&|w| w.made = Made::Printed { up: way(4), lowest: "45".into(), across: t.into() });
        assert_eq!([across("60"), across("100"), across("0"), across("120")], [vec![], vec![], vec![4], vec![4]]);
        assert_eq!(wishes_missing(&Wishes { member: "4".into(), ..Default::default() }, 2, None, &num), [(4, "choose how it will be made")]);
        let tools = |t: &str| [Made::Flat { from: way(4), tool: t.into() }, Made::Turned { axis: 0, tool: t.into() }, Made::AnySide { tool: t.into() }, Made::Sheet { axis: 2, cut: t.into() }].map(|m| with(&|w| w.made = m.clone()));
        assert_eq!((tools(""), tools("0"), tools("6")), (std::array::from_fn(|_| vec![4]), std::array::from_fn(|_| vec![4]), std::array::from_fn(|_| vec![])));
        // without a machine even the thickness can be left out
        assert_eq!(with(&|w| { w.made = Made::Unrestricted; w.member.clear() }), none);
        assert_eq!((with(&|w| w.moves = "0".into()), with(&|w| w.above = "x".into())), (vec![5], vec![5]));
    }

    #[test]
    fn ways_and_their_names_belong_together() {
        assert!((0..6).all(|i| side(&way(i)) == i));
        assert_eq!((way(4), way(1)), (Way { axis: 2, up: true }, Way { axis: 0, up: false }));
        assert_eq!((thickness_for(2.0), thickness_for(1.1)), ("4 mm".into(), "2.5 mm".into()));
    }

    /// From the button to the shape in the design: smooth, with the part's own corners, and gone with one Undo.
    #[test]
    fn a_part_is_made_lighter_by_clicks() {
        use super::super::logic::Run;
        let mut r = Run::new();
        r.size = egui::vec2(1800.0, 3000.0);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "40".into(), y: "10".into(), z: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
        let f = r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        r.shown();
        let body = BodyId(f, 0);
        let face = |n: &str| FaceRef { body, name: format!("{f}:{n}"), hint: None };
        let study = StressStudy { name: "s".into(), body, cell: "2 mm".into(), material: "Steel".into(), fixed: vec![face("-x")], sliding: vec![], loads: vec![StudyLoad::Force { faces: vec![face("+x")], force: ["0", "0", "-500"].map(String::from) }], delta_t: String::new(), thermal: None, elements: Default::default(), beyond: Default::default(), event: None };
        r.a.apply(Command::SetStudies { studies: vec![study] });
        r.a.set_space(crate::workspace::Space::Simulation);
        r.a.run_tool("lightest");
        (0..12).for_each(|_| r.frame(vec![]));
        let mut ask = LightestStudy::default();
        (ask.wishes.member, ask.wishes.steps) = ("4 mm".into(), 25);
        (r.a.sim.light.draft, r.a.sim.light.by_hand) = (Some(ask), true);
        let click = |r: &mut Run, name: &str| {
            (0..12).for_each(|_| r.frame(vec![]));
            r.click(name);
            r.frame(vec![]);
        };
        // not before it is said how it is made
        click(&mut r, "sim-run");
        assert!(!r.a.sim.light.work.running());
        click(&mut r, "light-way");
        (0..3).for_each(|_| r.frame(vec![]));
        r.click("light-way-7");
        click(&mut r, "sim-run");
        assert!(r.a.sim.light.work.running());
        let since = std::time::Instant::now();
        while r.a.sim.light.work.running() {
            r.frame(vec![]);
            assert!(since.elapsed().as_secs() < 200);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let found = r.a.sim.light.work.answer.as_ref().unwrap().0.clone();
        assert!(found.light.holds && found.said.starts_with("The shape is smooth"), "{}", found.said);
        click(&mut r, "light-add");
        r.shown();
        let s = r.a.scene.clone().unwrap();
        assert!(!s.body(body).unwrap().visible);
        let new = s.bodies.iter().find(|b| b.id != body).unwrap();
        let has = |c: [f64; 3]| new.mesh.positions.iter().any(|p| glam::DVec3::from(p.map(f64::from)).distance(glam::DVec3::from(c)) < 1e-3);
        assert!(has([0.0, 0.0, 0.0]) && has([0.0, 10.0, 20.0]) && has([40.0, 0.0, 0.0]) && has([40.0, 10.0, 20.0]));
        // cubes would have all their corners on whole cells
        let off = new.mesh.positions.iter().filter(|p| p.iter().any(|v| (v / 2.0 - (v / 2.0).round()).abs() > 0.02)).count();
        assert!(off * 2 > new.mesh.positions.len(), "{off} of {}", new.mesh.positions.len());
        r.a.undo();
        r.shown();
        assert!(r.a.scene.as_ref().unwrap().bodies.len() == 1 && r.a.scene.as_ref().unwrap().bodies[0].visible);
    }
}
