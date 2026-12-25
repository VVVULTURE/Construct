//! Designs made with released versions open in this one, come out as they did, and can be worked on.
//!
//! `from_0.1.0.245` holds designs with every kind of step there was, written by that version, and `expected.json` what it
//! made of them and of one change of a size in each. They are not to be changed: where one comes out otherwise, designs of
//! users do too. A step that has to come out otherwise from now on gets new rules (`construct_model::RULES`).
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Expected {
    before: Vec<Body>,
    /// The change of a size, as a script has it.
    edit: Command,
    after: Vec<Body>,
}

/// A body with what steps after it and people go by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Body {
    id: BodyId,
    kind: String,
    volume: f64,
    area: f64,
    /// Weighed by a mesh, where there is no exact sum.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    about: bool,
    /// Faces and edges, or triangles and corners of a mesh.
    parts: [usize; 2],
    /// The names of its faces and edges, which references hold on to.
    names: String,
}

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e.tessellate = false;
    e
}

fn digest(names: impl Iterator<Item = String>) -> String {
    let mut all: Vec<String> = names.collect();
    all.sort();
    let h = all.iter().flat_map(|n| n.bytes().chain([0])).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{h:016x}")
}

/// What a design comes to; none where a step fails.
fn bodies(e: &mut Engine, doc: &Document) -> Result<Vec<Body>, String> {
    for f in &doc.features {
        if let FeatureKind::Custom { script, .. } = &f.kind {
            construct_script::allow(script);
        }
    }
    let s = e.recompute(doc);
    if let Some((id, why)) = s.status.iter().find_map(|(id, s)| s.errors.first().map(|w| (*id, w.clone()))) {
        return Err(format!("{}: {why}", doc.feature(id).map_or("?", |f| f.name.as_str())));
    }
    let all = s.bodies.iter().map(|b| {
        let names = digest(e.face_names(b.id).into_values().chain(e.edge_names(b.id).into_values()));
        let parts = [e.face_names(b.id).len(), e.edge_names(b.id).len()];
        let of = |kind: &str, volume, area, about, parts| Body { id: b.id, kind: kind.into(), volume, area, about, parts, names: names.clone() };
        match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => of("solid", m.volume, m.area, m.about, parts),
            SceneBodyKind::Solid { mass: None, .. } => of("solid", 0.0, 0.0, true, parts),
            SceneBodyKind::Sheet { area, about, .. } => of("surface", 0.0, *area, *about, parts),
            SceneBodyKind::Mesh => {
                let m = e.mesh_body(b.id).unwrap();
                let at = |i: u32| glam::DVec3::from(m.positions[i as usize].map(f64::from));
                let (mut volume, mut area) = (0.0, 0.0);
                for t in m.indices.chunks_exact(3) {
                    let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
                    let n = (b - a).cross(c - a);
                    (volume, area) = (volume + a.dot(n) / 6.0, area + n.length() / 2.0);
                }
                of("mesh", volume, area, false, [m.indices.len() / 3, m.positions.len()])
            }
        }
    }).collect();
    Ok(all)
}

/// The same bodies: to a millionth, or a thousandth where one of the two is weighed by a mesh, which may be a finer one now.
fn same(a: &[Body], b: &[Body]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| {
        let to = if a.about || b.about { 1e-3 } else { 1e-6 };
        let near = |x: f64, y: f64| (x - y).abs() <= to * x.abs().max(1.0);
        near(a.volume, b.volume) && near(a.area, b.area) && (a.id, &a.kind, a.parts, &a.names) == (b.id, &b.kind, b.parts, &b.names)
    })
}

/// The kinds of steps in a design, with what is chosen in them.
fn ways(doc: &Document) -> BTreeSet<String> {
    fn into(all: &mut BTreeSet<String>, at: &str, v: &Value) {
        let word = |s: &str| s.starts_with(|c: char| c.is_ascii_uppercase()) && s.chars().all(|c| c.is_ascii_alphanumeric());
        match v {
            Value::String(s) if word(s) && !at.ends_with(".name") => drop(all.insert(format!("{at}={s}"))),
            Value::Bool(true) => drop(all.insert(at.into())),
            Value::Array(v) => v.iter().for_each(|v| into(all, at, v)),
            Value::Object(o) => for (k, v) in o {
                if word(k) {
                    all.insert(format!("{at}={k}"));
                }
                // (what is in a sketch has tests of its own, and names say nothing)
                if !["sketch", "hint", "body", "bodies", "projected"].contains(&k.as_str()) || at.is_empty() {
                    into(all, &if at.is_empty() { k.clone() } else { format!("{at}.{k}") }, v);
                }
            },
            _ => {}
        }
    }
    let mut all = BTreeSet::new();
    // what it has beside its steps
    if let Value::Object(o) = serde_json::to_value(doc).unwrap() {
        all.extend(o.into_iter().filter(|(_, v)| v.as_array().is_some_and(|a| !a.is_empty()) || v.as_object().is_some_and(|o| !o.is_empty())).map(|(k, _)| format!("a design with {k}")));
    }
    for f in &doc.features {
        all.insert(f.kind.type_name().to_string());
        into(&mut all, "", &serde_json::to_value(&f.kind).unwrap());
    }
    all
}

#[test]
fn designs_of_0_1_0_245_open_and_can_be_edited() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/from_0.1.0.245");
    let expected: BTreeMap<String, Expected> = serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    let files = std::fs::read_dir(&dir).unwrap().filter(|f| f.as_ref().unwrap().path().extension().is_some_and(|x| x == "construct")).count();
    assert!(files == expected.len() && files >= 50, "{files} files");
    let wrong = std::sync::Mutex::new(vec![]);
    let next = std::sync::Mutex::new(expected.iter());
    std::thread::scope(|s| {
        for _ in 0..4 {
            std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(s, || {
                loop {
                    let Some((name, x)) = next.lock().unwrap().next() else { break };
                    if let Err(why) = holds(&dir.join(format!("{name}.construct")), x) {
                        wrong.lock().unwrap().push(format!("{name}: {why}"));
                    }
                }
            }).unwrap();
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} of {files} come out otherwise:\n{}", wrong.len(), wrong.join("\n"));
}

/// What is in the first and not in the second.
fn missing(old: &Value, new: &Value, at: &str) -> Option<String> {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => a.iter().find_map(|(k, v)| {
            let at = format!("{at}.{k}");
            match b.get(k) {
                Some(w) => missing(v, w, &at),
                None => Some(at),
            }
        }),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().find_map(|(i, (v, w))| missing(v, w, &format!("{at}[{i}]"))),
        _ => (old != new).then(|| format!("{at}: {old} is {new}")),
    }
}

fn holds(file: &Path, x: &Expected) -> Result<(), String> {
    let is = |what: &str, e: &mut Engine, doc: &Document, want: &[Body]| {
        let now = bodies(e, doc).map_err(|w| format!("{what}: {w}"))?;
        if same(want, &now) { Ok(()) } else { Err(format!("{what}: {now:?}\n   for {want:?}")) }
    };
    let (mut e, mut h) = (engine(), History::new());
    let mut doc = construct_io::load(file).map_err(|e| format!("cannot be opened: {e}"))?;
    let was = doc.clone();
    is("opened", &mut e, &doc, &x.before)?;
    // saved again, it is the design it was, for the versions that could open it, with all that was in the file
    let written = |bytes: Vec<u8>| -> Value {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        serde_json::from_reader(zip.by_name("document.json").unwrap()).unwrap()
    };
    if let Some(gone) = missing(&written(std::fs::read(file).unwrap()), &written(construct_io::to_bytes(&doc).unwrap()), "") {
        return Err(format!("saving loses {gone}"));
    }
    let again = |doc: &Document| construct_io::to_bytes(doc).and_then(|b| construct_io::from_bytes(&b)).map_err(|e| format!("saved and opened: {e}"));
    if again(&doc)? != doc || doc.format_needed() > 3 {
        return Err("not the same after saving".into());
    }
    h.apply(&mut doc, &x.edit).map_err(|e| format!("cannot be edited: {e}"))?;
    is("edited", &mut e, &doc, &x.after)?;
    let saved = again(&doc)?;
    if saved != doc {
        return Err("not the same after an edit and saving".into());
    }
    is("edited, saved and opened", &mut engine(), &saved, &x.after)?;
    h.undo(&mut doc);
    if doc != was {
        return Err("undone it is not what it was".into());
    }
    is("undone", &mut e, &doc, &x.before)
}

/// Another size somewhere in a design, as early as there is one, so that much comes after it.
fn edit(doc: &Document, before: &[Body]) -> Option<(Command, Vec<Body>)> {
    fn sizes(v: &mut Value, n: &mut usize, by: f64) -> bool {
        match v {
            Value::String(s) => {
                let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(s.len());
                let unit = s[end..].trim();
                let Ok(x) = s[..end].parse::<f64>() else { return false };
                if x == 0.0 || !["", "mm", "deg", "in"].contains(&unit) {
                    return false;
                }
                if *n > 0 {
                    *n -= 1;
                    return false;
                }
                let new = (x * by * 1e3).round() / 1e3;
                *s = if unit.is_empty() { new.to_string() } else { format!("{new} {unit}") };
                true
            }
            Value::Array(v) => v.iter_mut().any(|v| sizes(v, n, by)),
            Value::Object(o) => o.iter_mut().filter(|(k, _)| !["sketch", "name", "hint", "script", "source", "attachment"].contains(&k.as_str())).any(|(_, v)| sizes(v, n, by)),
            _ => false,
        }
    }
    let mut tried = 0;
    for f in doc.features.iter().filter(|f| !f.suppressed) {
        for n in 0..4 {
            for by in [1.1, 0.9] {
                let mut v = serde_json::to_value(&f.kind).unwrap();
                if !sizes(&mut v, &mut n.clone(), by) || tried > 40 {
                    break;
                }
                tried += 1;
                let Ok(kind) = serde_json::from_value(v) else { continue };
                let (c, mut new) = (Command::EditFeature { id: f.id, kind }, doc.clone());
                if History::new().apply(&mut new, &c).is_err() {
                    continue;
                }
                let Ok(a) = bodies(&mut engine(), &new) else { continue };
                // (the same from an engine that has the design before)
                let mut e = engine();
                let _ = bodies(&mut e, doc);
                if a.iter().map(|b| (b.id, b.about)).eq(before.iter().map(|b| (b.id, b.about))) && !same(&a, before) && bodies(&mut e, &new).is_ok_and(|b| same(&a, &b)) {
                    return Some((c, a));
                }
            }
        }
    }
    None
}

/// Writes such a set with the version at hand: from the designs in CONSTRUCT_DESIGNS (files, and `DerivedSource`s as JSON)
/// so many (CONSTRUCT_MANY) as have every kind of step between them, into the empty folder CONSTRUCT_SET.
#[test]
#[ignore]
fn write_a_set() {
    let env = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set"));
    let (from, to, many) = (env("CONSTRUCT_DESIGNS"), env("CONSTRUCT_SET"), env("CONSTRUCT_MANY").parse::<usize>().unwrap());
    let mut all: Vec<(Document, BTreeSet<String>, usize)> = vec![];
    for dir in from.split(';') {
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        for f in files {
            let doc = if f.extension().is_some_and(|x| x == "json") {
                serde_json::from_slice::<DerivedSource>(&std::fs::read(&f).unwrap()).map(|s| Document { attachments: s.attachments, ..s.document }).ok()
            } else {
                construct_io::load(&f).ok()
            };
            let Some(mut doc) = doc else { continue };
            // a name, a path or a time of whoever made it is nobody's business
            for f in &mut doc.features {
                if let FeatureKind::Insert { source, .. } | FeatureKind::Derive { source, .. } = &mut f.kind {
                    source.clear();
                }
            }
            let text = doc.to_json();
            let own = |t: &str| [":\\\\", ":/", "/home/", "/Users/", "\\Users\\"].iter().any(|p| t.contains(p));
            if own(&text) || doc.attachments.values().any(|b| own(&String::from_utf8_lossy(b))) || doc.active().len() != doc.features.len() {
                continue;
            }
            doc.format_version = FORMAT_VERSION;
            doc.meta = Meta { name: "design".into(), description: String::new() };
            let size = text.len() + doc.attachments.values().map(Vec::len).sum::<usize>();
            if size < 120_000 {
                all.push((doc.clone(), ways(&doc), size));
            }
        }
    }
    println!("{} designs to choose from", all.len());
    let (mut expected, mut have) = (BTreeMap::new(), BTreeSet::new());
    let mut every: BTreeSet<String> = all.iter().flat_map(|a| a.1.iter().cloned()).collect();
    // the kinds of steps first, then what is chosen in them
    let worth = |w: &BTreeSet<String>, have: &BTreeSet<String>| w.difference(have).map(|w| if w.contains(['.', '=']) { 1 } else { 100 }).sum::<usize>();
    while expected.len() < many {
        let Some(k) = (0..all.len()).max_by_key(|k| (worth(&all[*k].1, &have), std::cmp::Reverse(all[*k].2))) else { break };
        let (doc, ways, _) = all.swap_remove(k);
        if worth(&ways, &have) == 0 {
            break;
        }
        let t = std::time::Instant::now();
        let before = match bodies(&mut engine(), &doc) {
            Ok(b) => b,
            Err(why) => {
                println!("(not: {why})");
                continue;
            }
        };
        // (a kind of step that nothing else has may take its time)
        let (new, exact) = (worth(&ways, &have) >= 100, before.iter().all(|b| !b.about));
        let long = if new { 6000 } else { 700 };
        if !(exact || new) || t.elapsed().as_millis() > long || before.is_empty() || before.iter().any(|b| b.kind != "surface" && b.volume <= 0.0) {
            println!("(not: exact {exact}, {} ms, {before:?})", t.elapsed().as_millis());
            continue;
        }
        let back = construct_io::to_bytes(&doc).and_then(|b| construct_io::from_bytes(&b)).unwrap();
        if back != doc || !bodies(&mut engine(), &back).is_ok_and(|b| same(&before, &b)) {
            println!("(not: another after saving)");
            continue;
        }
        let Some((edit, after)) = edit(&doc, &before) else {
            println!("(not: no size to change)");
            continue;
        };
        let name = format!("d{:03}", expected.len() + 1);
        construct_io::save_fresh(&doc, &Path::new(&to).join(format!("{name}.construct"))).unwrap();
        println!("{name} {:>4} ms {:?} with {} new ways, {edit:?}", t.elapsed().as_millis(), doc.features.iter().map(|f| f.kind.type_name()).collect::<Vec<_>>(), ways.difference(&have).count());
        have.extend(ways);
        expected.insert(name, Expected { before, edit, after });
    }
    std::fs::write(Path::new(&to).join("expected.json"), serde_json::to_string_pretty(&expected).unwrap()).unwrap();
    every.retain(|w| !have.contains(w));
    println!("{} designs, {} ways; not among them: {every:#?}", expected.len(), have.len());
}
