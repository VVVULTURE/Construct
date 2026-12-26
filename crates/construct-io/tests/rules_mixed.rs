//! Designs with steps of old rules and of new ones (`RULES`), through what copies steps, turns them on and off or makes them.
use construct_io::recognise::{commands, find};
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use std::sync::atomic::AtomicBool;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e.tessellate = false;
    e
}

fn add(doc: &mut Document, kind: PrimitiveKind, at: [&str; 3], op: BodyOp) -> FeatureId {
    let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets: vec![] };
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

fn rod(r: &str) -> PrimitiveKind {
    PrimitiveKind::Cylinder { radius: r.into(), height: "6".into() }
}

/// A plate with a rod that only touches its top, both old, and a new one beside it that only touches too.
fn mixed() -> (Document, BodyId, FeatureId) {
    let mut doc = Document::new("x");
    Command::SetParam { name: "r".into(), expr: "4 mm".into(), comment: String::new() }.apply(&mut doc).unwrap();
    let b = BodyId(add(&mut doc, PrimitiveKind::Box { x: "30".into(), y: "25".into(), z: "12".into() }, ["0"; 3], BodyOp::NewBody), 0);
    let old = add(&mut doc, rod("r"), ["9", "12", "12"], BodyOp::Cut);
    doc.features.iter_mut().for_each(|f| f.rules = 0);
    add(&mut doc, rod("r / 2"), ["22", "12", "12"], BodyOp::Cut);
    (doc, b, old)
}

/// The faces of each body and its volume, from this engine, a new one, and out of a file.
fn bodies(e: &mut Engine, doc: &Document) -> Vec<(BodyId, usize, f64)> {
    let of = |e: &mut Engine, doc: &Document| -> Vec<(BodyId, usize, f64)> {
        let s = e.recompute(doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        s.bodies.iter().map(|b| (b.id, e.face_names(b.id).len(), if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { (m.volume * 1e6).round() / 1e6 } else { 0.0 })).collect()
    };
    let all = of(e, doc);
    assert_eq!(all, of(&mut engine(), doc));
    assert_eq!(all, of(&mut engine(), &construct_io::from_bytes(&construct_io::to_bytes(doc).unwrap()).unwrap()));
    all
}

fn rules(doc: &Document) -> Vec<u32> {
    doc.features.iter().map(|f| f.rules).collect()
}

#[test]
fn configurations_leave_the_rules() {
    let (mut doc, b, old) = mixed();
    let mut h = History::new();
    let mut e = engine();
    let mut run = |doc: &mut Document, c: Command| drop(h.apply(doc, &c).unwrap());
    run(&mut doc, Command::CaptureConfiguration { name: "small".into() });
    run(&mut doc, Command::SetParam { name: "r".into(), expr: "5 mm".into(), comment: String::new() });
    run(&mut doc, Command::CaptureConfiguration { name: "large".into() });
    run(&mut doc, Command::SuppressFeature { id: old, suppressed: true });
    run(&mut doc, Command::CaptureConfiguration { name: "without".into() });
    for (name, faces) in [("small", 7), ("without", 6), ("large", 7), ("small", 7)] {
        run(&mut doc, Command::ApplyConfiguration { name: name.into() });
        assert_eq!(rules(&doc), [0, 0, NO_MARKS], "{name}");
        assert_eq!(bodies(&mut e, &doc), [(b, faces, 9000.0)], "{name}");
    }
}

/// A copy of a component has what the original has, old outlines too; a new cut into the copies leaves none.
#[test]
fn copies_of_components_are_like_the_original() {
    let (mut doc, b, _) = mixed();
    let mut e = engine();
    Command::SetComponents { components: vec![Component { name: "Plate".into(), bodies: vec![b], ..Default::default() }] }.apply(&mut doc).unwrap();
    let id = Command::PlaceComponent { component: "Plate".into(), translate: ["0", "50", "0"].map(String::from), axis: OriginAxis::Z, angle: "0".into() }.apply(&mut doc).unwrap().feature.unwrap();
    let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing: "50".into(), second: None, spread: Default::default() };
    Command::AddFeature { name: None, kind: FeatureKind::OccurrencePattern { bodies: vec![BodyId(id, 0)], kind, skip: vec![] }, index: None }.apply(&mut doc).unwrap();
    let all = bodies(&mut e, &doc);
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|x| x.1 == 7 && x.2 == 9000.0), "{all:?}");
    add(&mut doc, rod("1"), ["2", "2", "12"], BodyOp::Cut);
    add(&mut doc, rod("1"), ["2", "52", "12"], BodyOp::Cut);
    assert_eq!(rules(&doc)[..3], [0, 0, NO_MARKS]);
    assert_eq!(bodies(&mut e, &doc), all);
}

/// What is repeated or found again is a new step; the old ones before it stay old.
#[test]
fn steps_made_of_others_are_new() {
    let (mut doc, b, _) = mixed();
    let mut e = engine();
    let pocket = add(&mut doc, rod("2"), ["4", "4", "8"], BodyOp::Cut);
    doc.feature_mut(pocket).unwrap().rules = 0;
    let was = bodies(&mut e, &doc);
    assert_eq!(was[0].1, 9);
    let mut found_again = doc.clone();
    let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing: "10".into(), second: None, spread: Default::default() };
    Command::AddFeature { name: None, kind: FeatureKind::FeaturePattern { feature: pocket, body: b, kind, faces: None, also: vec![], skip: vec![] }, index: None }.apply(&mut doc).unwrap();
    assert_eq!(rules(&doc), [0, 0, NO_MARKS, 0, NO_MARKS]);
    let now = bodies(&mut e, &doc);
    let one = 9000.0 - was[0].2;
    assert!(now[0].1 == 13 && (9000.0 - now[0].2 - 3.0 * one).abs() < 1e-5, "{now:?} after {was:?}");
    // without its history, and the pocket found in it again
    let doc = &mut found_again;
    let s = e.recompute(doc);
    let bake = construct_io::bake_commands(&mut e, &s, doc).unwrap();
    History::new().apply_all(doc, "Bake", &bake).unwrap();
    let (found, _) = find(&mut e, doc, b, &AtomicBool::new(false)).unwrap();
    let (cmds, left) = commands(&mut e, doc, b, &found, &AtomicBool::new(false)).unwrap();
    assert_eq!((found.len(), left.len()), (1, 0), "{:?}", found.iter().map(|f| &f.what).collect::<Vec<_>>());
    History::new().apply_all(doc, "Find Features", &cmds).unwrap();
    assert!(doc.features.len() > 1 && rules(doc).iter().all(|r| *r == NO_MARKS));
    let again = bodies(&mut e, doc);
    assert!(again.len() == 1 && (again[0].2 - was[0].2).abs() < 1e-5, "{again:?}");
}
