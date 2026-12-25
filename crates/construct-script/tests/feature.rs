//! Scripts as features: what they make follows the values, and what was not allowed does not run.
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, NOT_ALLOWED, Scene, SceneBodyKind};
use construct_model::*;
use std::sync::atomic::Ordering::Relaxed;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
    e.scripts = Some(construct_script::SCRIPTS);
    e
}

fn volume(s: &Scene) -> f64 {
    s.bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum()
}

fn custom(script: &str, values: &[(&str, &str)], op: BodyOp, targets: Vec<BodyId>) -> FeatureKind {
    FeatureKind::Custom { name: "Part".into(), script: script.into(), values: values.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), on: PlaneRef::Origin(OriginPlane::XY), op, targets }
}

fn add(doc: &mut Document, h: &mut History, kind: FeatureKind) -> FeatureId {
    h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
}

fn param(doc: &mut Document, h: &mut History, name: &str, expr: &str) {
    h.apply(doc, &Command::SetParam { name: name.into(), expr: expr.into(), comment: String::new() }).unwrap();
}

#[test]
fn it_follows_its_values() {
    // a row of pins, and a word that decides on their shape
    let text = "// input n = 3 : How many\n// input wide = 4 mm : Each\n// input shape = round : round or square\nfor i in 0..value(n).to_int() {\n if shape == \"round\" { cylinder(value(wide) / 2, 10, [i * 10, 0, 0]); } else { block(wide, wide, 10, [i * 10, 0, 0]); }\n}\n";
    construct_script::allow(text);
    let (mut doc, mut h) = (Document::new("x"), History::new());
    param(&mut doc, &mut h, "d", "6 mm");
    let id = add(&mut doc, &mut h, custom(text, &[("n", "2 + 2"), ("wide", "d / 2"), ("shape", "round")], BodyOp::NewBody, vec![]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let pin = |d: f64| std::f64::consts::PI * d * d / 4.0 * 10.0;
    assert!((volume(&s) / (4.0 * pin(3.0)) - 1.0).abs() < 1e-9 && s.bodies.len() == 4, "{}", volume(&s));
    let names: Vec<_> = s.bodies.iter().map(|b| (b.id, b.face_names.clone())).collect();
    // another size: the same bodies and faces by name, so what refers to them holds
    param(&mut doc, &mut h, "d", "8 mm");
    let s = e.recompute(&doc);
    assert!((volume(&s) / (4.0 * pin(4.0)) - 1.0).abs() < 1e-9);
    assert_eq!(names, s.bodies.iter().map(|b| (b.id, b.face_names.clone())).collect::<Vec<_>>());
    assert!(names[0].1.iter().all(|n| n.starts_with(&format!("{id}:"))), "{names:?}");
    // a parameter in use stays, and is renamed along
    assert!(h.apply(&mut doc, &Command::RemoveParam { name: "d".into() }).is_err());
    h.apply(&mut doc, &Command::RenameParam { from: "d".into(), to: "size".into() }).unwrap();
    let FeatureKind::Custom { values, .. } = &doc.feature(id).unwrap().kind else { panic!() };
    assert_eq!(values.iter().map(|v| v.1.as_str()).collect::<Vec<_>>(), ["2 + 2", "size / 2", "round"]);
    assert!((volume(&e.recompute(&doc)) / (4.0 * pin(4.0)) - 1.0).abs() < 1e-9);
    // kept in the file, worked out again by another engine to the same
    let back = Document::from_json(&doc.to_json()).unwrap();
    assert!((volume(&engine().recompute(&back)) - volume(&e.recompute(&doc))).abs() < 1e-9);
    // nothing given: what the script starts with; words that make nothing: said
    h.apply(&mut doc, &Command::EditFeature { id, kind: custom(text, &[("shape", "square")], BodyOp::NewBody, vec![]) }).unwrap();
    assert!((volume(&e.recompute(&doc)) - 3.0 * 160.0).abs() < 1e-6);
    h.apply(&mut doc, &Command::EditFeature { id, kind: custom(text, &[("n", "0")], BodyOp::NewBody, vec![]) }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.status[&id].errors[0].contains("no bodies"), "{:?}", s.status[&id]);
}

#[test]
fn it_is_joined_to_and_cut_from_bodies() {
    let text = "// input deep = 5 mm : How deep\nblock(4, 4, value(deep), [3, 3, 0]);\n// for the test of joining\n";
    construct_script::allow(text);
    let (mut doc, mut h) = (Document::new("x"), History::new());
    let plate = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "5".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] });
    let on = BodyId(plate, 0);
    let id = add(&mut doc, &mut h, custom(text, &[("deep", "2 mm")], BodyOp::Cut, vec![on]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && s.bodies.len() == 1 && (volume(&s) - 468.0).abs() < 1e-6, "{} {:?}", volume(&s), s.status);
    // on the top, joined: what stands on a face goes with it
    let mut k = custom(text, &[("deep", "2 mm")], BodyOp::Join, vec![on]);
    if let FeatureKind::Custom { on, .. } = &mut k {
        *on = PlaneRef::Face(FaceRef { body: BodyId(plate, 0), name: format!("{plate}:+z"), hint: None });
    }
    h.apply(&mut doc, &Command::EditFeature { id, kind: k }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s) - 532.0).abs() < 1e-6, "{} {:?}", volume(&s), s.status);
}

/// A design with a script in it that nobody allowed: it is not run, whatever else is in it, and
/// one letter more is another script.
#[test]
fn what_was_not_allowed_is_not_run() {
    let text = "block(1, 2, 3);\n// nobody has allowed this one\n";
    let (mut doc, mut h) = (Document::new("x"), History::new());
    let id = add(&mut doc, &mut h, custom(text, &[], BodyOp::NewBody, vec![]));
    let mut e = engine();
    let told = |e: &mut Engine, doc: &Document| e.recompute(doc).status[&id].errors.clone();
    assert_eq!(told(&mut e, &doc), [NOT_ALLOWED]);
    construct_script::allow(&format!("{text} "));
    assert_eq!(told(&mut e, &doc), [NOT_ALLOWED]);
    // nor within a design that is inserted, or without anything that runs scripts
    let mut plain = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
    assert_eq!(told(&mut plain, &doc), [NOT_ALLOWED]);
    // allowed later, the same engine runs it
    construct_script::allow(text);
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s) - 6.0).abs() < 1e-9, "{:?}", s.status);
}

#[test]
fn faults_and_endless_ones_end() {
    let (mut doc, mut h) = (Document::new("x"), History::new());
    let wrong = "// a fault in the third line\nlet a = 1;\nblock(a, b, 3);\n";
    construct_script::allow(wrong);
    let id = add(&mut doc, &mut h, custom(wrong, &[], BodyOp::NewBody, vec![]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert!(s.status[&id].errors[0].starts_with("line 3:"), "{:?}", s.status[&id]);
    // one that makes itself again and again
    let own = "let me = design().features;\nloop { }\n";
    construct_script::allow(own);
    h.apply(&mut doc, &Command::EditFeature { id, kind: custom(own, &[], BodyOp::NewBody, vec![]) }).unwrap();
    let stop = e.stop.clone();
    let end = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); stop.store(true, Relaxed); });
    let t = std::time::Instant::now();
    let s = e.recompute(&doc);
    end.join().unwrap();
    // stopped from outside, or refused for what it is
    assert!(s.stopped || !s.status[&id].errors.is_empty());
    assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
}

/// A script is run anew each time, and what it makes goes by the rules of the step that has it, not by the newest: the
/// outline of a tool that only touches is there in an old step and not in a new one.
#[test]
fn what_it_makes_goes_by_the_rules_of_its_step() {
    let text = "cut(block(30, 25, 12, [0, 0, 0]), cylinder(4, 6, [14, 12, 12]));\n// for the test of rules\n";
    construct_script::allow(text);
    let (mut doc, mut h) = (Document::new("x"), History::new());
    let id = add(&mut doc, &mut h, custom(text, &[], BodyOp::NewBody, vec![]));
    let mut e = engine();
    for (rules, faces) in [(RULES, 6), (0, 7), (RULES, 6)] {
        doc.feature_mut(id).unwrap().rules = rules;
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        assert_eq!(s.bodies[0].face_names.len(), faces, "rules {rules}");
        assert!((volume(&s) - 9000.0).abs() < 1e-6);
    }
}
