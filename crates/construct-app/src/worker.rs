//! The recompute worker: owns the kernel session on its own thread so the UI never blocks.

use construct_io::ExportFormat;
use construct_model::Document;
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene};
use std::path::PathBuf;
use construct_kernel_ogeom::Stop;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Bodies that stand round the part being measured, see [`BESIDE`].
pub struct Round {
    pub doc: Document,
    /// Where the part stands in it.
    pub at: construct_geom::Frame3,
    /// Those that were fetched before.
    pub had: Vec<(construct_model::BodyId, SeenBody)>,
}

/// Added to the number of a body in a pick: it is one of the design round the part, not of the part's own.
pub const BESIDE: u32 = 1 << 31;

/// The body of the design round the part that a pick is on.
pub fn beside(p: &construct_model::measure::Pick) -> Option<construct_model::BodyId> {
    use construct_model::measure::Pick;
    let b = match p {
        Pick::Corner(e, _) | Pick::Edge(e) => e.body,
        Pick::Face(f) => f.body,
        Pick::Body(b) => *b,
    };
    (b.0.0 & BESIDE != 0).then_some(construct_model::BodyId(construct_model::FeatureId(b.0.0 & !BESIDE), b.1))
}

/// Puts the bodies round the part that are picked at the end of a copy of its design, and the picks on those. Nothing of this
/// comes into the design itself. Gives back the bodies as they were fetched.
fn put_round(engine: &mut Engine, doc: &mut Document, picks: &mut [construct_model::measure::Pick], round: Round) -> Result<Vec<(construct_model::BodyId, SeenBody)>, String> {
    use construct_model::measure::Pick;
    let mut had = round.had;
    let mut there = false;
    let mut put: Vec<(construct_model::BodyId, construct_model::BodyId)> = vec![];
    for p in picks.iter_mut() {
        let Some(of) = beside(p) else { continue };
        if !had.iter().any(|h| h.0 == of) {
            if !there {
                engine.recompute(&round.doc);
                there = true;
            }
            had.push((of, engine.seen_from(of, &round.at)));
        }
        let now = match put.iter().find(|x| x.0 == of) {
            Some(x) => x.1,
            None => {
                let (text, faces) = had.iter().find(|h| h.0 == of).expect("just put there").1.clone()?;
                let mut name = String::from("measured.og");
                while doc.attachments.contains_key(&name) {
                    name.insert(0, '_');
                }
                Command::Attach { name: name.clone(), bytes: text.into_bytes() }.apply(doc).map_err(|e| e.to_string())?;
                let kind = construct_model::FeatureKind::Around { attachment: name, faces, called: String::new(), of, design: String::new() };
                let id = Command::AddFeature { name: None, kind, index: None }.apply(doc).map_err(|e| e.to_string())?.feature.ok_or("no body came of it")?;
                put.push((of, construct_model::BodyId(id, 0)));
                construct_model::BodyId(id, 0)
            }
        };
        match p {
            Pick::Corner(e, _) | Pick::Edge(e) => e.body = now,
            Pick::Face(f) => f.body = now,
            Pick::Body(b) => *b = now,
        }
    }
    Ok(had)
}

pub enum Job {
    Measure {
        number: u64,
        doc: Box<Document>,
        picks: Vec<construct_model::measure::Pick>,
        /// The design round a part that is edited in place, where a pick is of that.
        round: Option<Box<Round>>,
    },
    Analyse {
        number: u64,
        doc: Box<Document>,
        ask: construct_io::analysis::Ask,
    },
    /// A body as a mesh that stands off it by no more than `chord`.
    Fine {
        number: u64,
        doc: Box<Document>,
        body: construct_model::BodyId,
        chord: f64,
    },
    /// What puts the last step of a design without history into its base feature.
    Settle {
        rev: u64,
        doc: Box<Document>,
    },
    /// Bodies of a design as a part sees them that stands so in it.
    Seen {
        doc: Box<Document>,
        bodies: Vec<construct_model::BodyId>,
        at: construct_geom::Frame3,
        /// What the part has of them already: one that is still so is not told of.
        had: Vec<(construct_model::BodyId, String, Vec<String>)>,
    },
    /// What the body of a face is as a sheet.
    Sheet {
        doc: Box<Document>,
        face: construct_model::FaceRef,
    },
    Recompute {
        rev: u64,
        doc: Box<Document>,
    },
    Export {
        doc: Box<Document>,
        path: PathBuf,
        format: ExportFormat,
        /// Open the file in this program once it is written.
        open_with: Option<std::path::PathBuf>,
        chord: f64,
    },
}

pub enum Done {
    Scene { rev: u64, scene: Box<Scene> },
    /// A recompute that was stopped: there is nothing of it.
    Stopped { rev: u64 },
    Message(Result<String, String>),
    Sheet { face: construct_model::FaceRef, result: Result<construct_model::engine::SheetCheck, String> },
    Seen(Vec<(construct_model::BodyId, SeenBody)>),
    Settled { rev: u64, result: Result<Option<construct_model::command::Command>, String> },
    Fine { number: u64, result: Result<construct_mesh::TriMesh, String> },
    Analysed { number: u64, result: Result<construct_io::analysis::Found, String> },
    /// With what was fetched of the design round the part.
    Measured { number: u64, result: Result<construct_model::measure::Measured, String>, round: Vec<(construct_model::BodyId, SeenBody)> },
}

/// A body as text, and what its faces are called.
pub type SeenBody = Result<(String, Vec<String>), String>;

pub struct Worker {
    tx: Sender<Job>,
    pub rx: Receiver<Done>,
    now: Arc<Mutex<Now>>,
}

/// The recompute under way, and up to which number they are stopped.
#[derive(Default)]
struct Now {
    upto: u64,
    at: Option<(u64, Stop)>,
}

impl Worker {
    /// One that does nothing.
    pub fn idle() -> Worker {
        Worker { tx: channel().0, rx: channel().1, now: Default::default() }
    }

    pub fn spawn(ctx: egui::Context) -> Worker {
        let (tx, jobs) = channel::<Job>();
        let (done, rx) = channel::<Done>();
        let now = Arc::<Mutex<Now>>::default();
        let at = now.clone();
        std::thread::Builder::new()
            .name("construct-recompute".into())
            .spawn(move || {
                let mut engine = Engine::new(Box::new(|| {
                    Box::new(construct_kernel_ogeom::OgeomSession::new())
                }));
                construct_io::wire_engine(&mut engine);
                while let Ok(mut job) = jobs.recv() {
                    // Coalesce: only the latest pending recompute matters.
                    while let Ok(next) = jobs.try_recv() {
                        match (&job, &next) {
                            (Job::Recompute { .. }, Job::Recompute { .. }) => job = next,
                            _ => {
                                run(&mut engine, job, &done, &at);
                                job = next;
                            }
                        }
                    }
                    run(&mut engine, job, &done, &at);
                    ctx.request_repaint();
                }
            })
            .expect("spawn worker");
        Worker { tx, rx, now }
    }

    /// Ends the recomputes up to number `upto`, the one under way as soon as it listens.
    pub fn stop(&self, upto: u64) {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        now.upto = now.upto.max(upto);
        if let Some((_, s)) = now.at.as_ref().filter(|(rev, _)| *rev <= upto) {
            s.stop();
        }
    }

    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
    }
}

fn run(engine: &mut Engine, job: Job, done: &Sender<Done>, now: &Mutex<Now>) {
    match job {
        Job::Measure { number, mut doc, mut picks, round } => {
            // everything is still cached unless an export came between
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let had = match round.map(|r| put_round(engine, &mut doc, &mut picks, *r)).transpose() {
                    Ok(had) => had.unwrap_or_default(),
                    Err(e) => return (Err(e), vec![]),
                };
                engine.recompute(&doc);
                (engine.measure(&picks), had)
            }));
            let (result, round) = r.unwrap_or_else(|_| {
                engine.reset();
                (Err("the geometry kernel failed".into()), vec![])
            });
            let _ = done.send(Done::Measured { number, result, round });
        }
        Job::Analyse { number, doc, ask } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let scene = engine.recompute(&doc);
                construct_io::analysis::analyse(engine, &scene, &ask)
            }));
            let result = r.map_err(|_| {
                engine.reset();
                "the geometry kernel failed".to_string()
            });
            let _ = done.send(Done::Analysed { number, result });
        }
        Job::Fine { number, doc, body, chord } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| construct_io::scan::fine(engine, &doc, body, chord)));
            let result = r.unwrap_or_else(|_| {
                engine.reset();
                Err("the geometry kernel failed".into())
            });
            let _ = done.send(Done::Fine { number, result });
        }
        Job::Settle { rev, doc } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let scene = engine.recompute(&doc);
                construct_io::settle_commands(engine, &scene, &doc)
            }));
            let result = r.unwrap_or_else(|_| {
                engine.reset();
                Err("the geometry kernel failed".into())
            });
            let _ = done.send(Done::Settled { rev, result });
        }
        Job::Seen { doc, bodies, at, had } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine.recompute(&doc);
                let mut found: Vec<_> = bodies.iter().map(|b| (*b, engine.seen_from(*b, &at))).collect();
                found.retain(|(b, got)| {
                    let Ok((text, faces)) = got else { return true };
                    let mut of = had.iter().filter(|h| h.0 == *b).peekable();
                    of.peek().is_none() || !of.all(|h| engine.same_seen((&h.1, &h.2), (text, faces)))
                });
                found
            }));
            let found = r.unwrap_or_else(|_| {
                engine.reset();
                bodies.iter().map(|b| (*b, Err("the geometry kernel failed".into()))).collect()
            });
            let _ = done.send(Done::Seen(found));
        }
        Job::Sheet { doc, face } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine.recompute(&doc);
                engine.check_sheet(&face)
            }));
            let result = r.unwrap_or_else(|_| {
                engine.reset();
                Err("the geometry kernel failed".into())
            });
            let _ = done.send(Done::Sheet { face, result });
        }
        Job::Recompute { rev, doc } => {
            let stop = Stop::default();
            {
                let mut now = now.lock().unwrap_or_else(|e| e.into_inner());
                if rev <= now.upto {
                    let _ = done.send(Done::Stopped { rev });
                    return;
                }
                now.at = Some((rev, stop.clone()));
            }
            engine.stop = stop.asked();
            // A panic in geometry code must not take the application (and unsaved work) down.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stop.over(|| engine.recompute(&doc))));
            now.lock().unwrap_or_else(|e| e.into_inner()).at = None;
            engine.stop = Default::default();
            match r {
                Ok(scene) if scene.stopped => {
                    let _ = done.send(Done::Stopped { rev });
                }
                Ok(scene) => {
                    let _ = done.send(Done::Scene {
                        rev,
                        scene: Box::new(scene),
                    });
                }
                Err(_) => {
                    engine.reset();
                    let _ = done.send(Done::Message(Err("the geometry kernel failed during recompute; the last good result is still shown. Undo the last change or report the file.".into())));
                }
            }
        }
        Job::Export {
            doc,
            path,
            format,
            chord,
            open_with,
        } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> Result<String, String> {
                    let old = engine.quality;
                    engine.quality.chord = chord;
                    let scene = engine.recompute(&doc);
                    engine.quality = old;
                    let (bytes, left) = construct_io::export_noted(engine, &scene, &doc, None, format)?;
                    let left = if left.is_empty() { String::new() } else { format!(". Not in it: {}", left.join("; ")) };
                    let tmp = path.with_extension("construct-export-tmp");
                    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
                    if let Some(program) = &open_with {
                        crate::slicer::open(program, &path)?;
                        return Ok(format!("Sent {} to {}", path.display(), program.file_stem().unwrap_or_default().to_string_lossy()));
                    }
                    Ok(format!(
                        "Exported {} ({} KB){left}",
                        path.display(),
                        bytes.len() / 1024
                    ))
                },
            ));
            let msg = r.unwrap_or_else(|_| Err("export failed inside the kernel".into()));
            // Restore display tessellation for the next recompute.
            engine.reset();
            let _ = done.send(Done::Message(msg));
        }
    }
}
