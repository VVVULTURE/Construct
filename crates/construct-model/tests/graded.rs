//! Geometric patterns on real bodies.
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::graded::*;
use construct_model::*;

fn engine() -> Engine {
    Engine::new(Box::new(|| Box::new(OgeomSession::new())))
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

fn solid(kind: PrimitiveKind, z: &str) -> FeatureKind {
    FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), z.into()], op: BodyOp::NewBody, targets: vec![] }
}

fn volume(s: &Scene, i: usize) -> f64 {
    let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies[i].kind else { panic!("{:?}", s.bodies[i].kind) };
    m.volume
}

fn count(s: &Scene, id: FeatureId) -> f64 {
    s.status[&id].notes[0].split(' ').next().unwrap().parse().unwrap()
}

fn pattern(face: FaceRef, object: PatternObject, layout: PatternLayout, spacing: &str, sizes: [&str; 2], depth: &str, op: BodyOp) -> FeatureKind {
    FeatureKind::GeometricPattern { face, object, layout, spacing: spacing.into(), spokes: String::new(), sizes: sizes.map(String::from), grade: PatternGrade::Middle, spread: String::new(), angle: String::new(), offset: Default::default(), facing: false, margin: String::new(), over: false, depth: depth.into(), op }
}

/// A plate of 100 by 60 by 4: every object by its area, cut in, cut through, standing on it, alone.
#[test]
fn objects_are_cut_and_stand_by_their_areas() {
    let mut doc = Document::new("x");
    let plate = BodyId(add(&mut doc, solid(PrimitiveKind::Box { x: "100".into(), y: "60".into(), z: "4".into() }, "0")), 0);
    let top = FaceRef { body: plate, name: format!("{}:+z", plate.0), hint: None };
    let id = add(&mut doc, pattern(top.clone(), PatternObject::Circle, PatternLayout::Rectangular, "10", ["4", "4"], "", BodyOp::Cut));
    let mut e = engine();
    for object in [PatternObject::Circle, PatternObject::Square, PatternObject::Hexagon, PatternObject::Triangle] {
        for (depth, op) in [("", BodyOp::Cut), ("1.5", BodyOp::Cut), ("3", BodyOp::Join), ("3", BodyOp::NewBody)] {
            Command::EditFeature { id, kind: pattern(top.clone(), object, PatternLayout::Rectangular, "10", ["4", "4"], depth, op) }.apply(&mut doc).unwrap();
            let s = e.recompute(&doc);
            assert_eq!(s.errors(), 0, "{object:?} {op:?}: {:?}", s.status);
            assert_eq!(count(&s, id), 45.0);
            let all = 45.0 * object.area(4.0);
            let (body, want) = match (op, depth) {
                (BodyOp::Cut, "") => (0, 24000.0 - 4.0 * all),
                (BodyOp::Cut, _) => (0, 24000.0 - 1.5 * all),
                (BodyOp::Join, _) => (0, 24000.0 + 3.0 * all),
                _ => (1, 3.0 * all),
            };
            assert!((volume(&s, body) - want).abs() < 1e-5 * want, "{object:?} {op:?} {depth}: {} {want}", volume(&s, body));
            assert!(s.bodies.iter().all(|b| b.problems.is_empty()), "{object:?} {op:?}: {:?}", s.bodies[0].problems);
        }
    }
    // it is a step like any other: parameters, saving, undo
    let j = doc.to_json();
    assert_eq!(Document::from_json(&j).unwrap().to_json(), j);
}

/// On a round plate with a hole through its middle, honeycomb, growing outwards: all on it, none
/// over a rim, and with the rim allowed only what lies on it is taken away.
#[test]
fn a_round_face_with_a_hole() {
    let mut doc = Document::new("x");
    let disc = BodyId(add(&mut doc, solid(PrimitiveKind::Cylinder { radius: "50".into(), height: "3".into() }, "0")), 0);
    add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "12".into(), height: "9".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "-3".into()], op: BodyOp::Cut, targets: vec![disc] });
    let top = FaceRef { body: disc, name: format!("{}:top", disc.0), hint: None };
    let mut k = pattern(top, PatternObject::Hexagon, PatternLayout::Hexagonal, "7", ["1", "6"], "", BodyOp::Cut);
    let id = add(&mut doc, k.clone());
    let mut e = engine();
    let whole = std::f64::consts::PI * (2500.0 - 144.0) * 3.0;
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let n = count(&s, id);
    // each takes six sides
    let faces = s.bodies[0].face_names.len();
    assert!(n > 60.0 && faces >= 6 * n as usize + 4, "{n} {faces}");
    assert!(s.bodies[0].problems.is_empty() && volume(&s, 0) < whole);
    if let FeatureKind::GeometricPattern { over, .. } = &mut k {
        *over = true;
    }
    let was = volume(&s, 0);
    Command::EditFeature { id, kind: k }.apply(&mut doc).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!(count(&s, id) > n && volume(&s, 0) < was, "{} {n}", count(&s, id));
    assert!(s.bodies[0].problems.is_empty(), "{:?}", s.bodies[0].problems);
}

#[test]
fn what_cannot_be_laid_out_says_why() {
    let mut doc = Document::new("x");
    let pin = BodyId(add(&mut doc, solid(PrimitiveKind::Cylinder { radius: "20".into(), height: "30".into() }, "0")), 0);
    let face = |n: &str| FaceRef { body: pin, name: format!("{}:{n}", pin.0), hint: None };
    let id = add(&mut doc, pattern(face("side"), PatternObject::Circle, PatternLayout::Circular, "5", ["2", "2"], "", BodyOp::Cut));
    let mut e = engine();
    let mut told = |kind: FeatureKind| { Command::EditFeature { id, kind }.apply(&mut doc).unwrap(); let s = e.recompute(&doc); s.status[&id].errors.join("; ") };
    assert!(told(pattern(face("side"), PatternObject::Circle, PatternLayout::Circular, "5", ["2", "2"], "", BodyOp::Cut)).contains("flat face"));
    assert!(told(pattern(face("top"), PatternObject::Circle, PatternLayout::Circular, "5", ["2", "2"], "", BodyOp::Join)).contains("height"));
    assert!(told(pattern(face("top"), PatternObject::Circle, PatternLayout::Circular, "5", ["6", "6"], "", BodyOp::Cut)).contains("run into each other"));
    assert!(told(pattern(face("top"), PatternObject::Circle, PatternLayout::Circular, "5", ["2", "2"], "", BodyOp::Cut)).is_empty());
}

/// How long many of them take: for `--ignored --nocapture`.
#[test]
#[ignore]
fn how_long_many_take() {
    for (spacing, size) in [("10", "4"), ("5", "3"), ("3", "2"), ("2", "1.2")] {
        for op in [BodyOp::Cut, BodyOp::Join] {
            let mut doc = Document::new("x");
            let plate = BodyId(add(&mut doc, solid(PrimitiveKind::Box { x: "100".into(), y: "60".into(), z: "4".into() }, "0")), 0);
            let top = FaceRef { body: plate, name: format!("{}:+z", plate.0), hint: None };
            let id = add(&mut doc, pattern(top, PatternObject::Circle, PatternLayout::Triangular, spacing, [size, size], if op == BodyOp::Cut { "" } else { "2" }, op));
            let t = std::time::Instant::now();
            let s = engine().recompute(&doc);
            println!("{} {op:?}: {:.2} s, {:?}", count(&s, id), t.elapsed().as_secs_f64(), s.status[&id].errors);
        }
    }
}
