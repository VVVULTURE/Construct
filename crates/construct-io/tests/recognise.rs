//! Features found again in bodies that have lost them.

use construct_io::recognise::{Found, commands, find};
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

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

fn primitive(kind: PrimitiveKind, op: BodyOp, at: [&str; 3], targets: Vec<BodyId>) -> FeatureKind {
    FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets }
}

fn block(doc: &mut Document, size: [&str; 3]) -> BodyId {
    let [x, y, z] = size.map(String::from);
    BodyId(add(doc, primitive(PrimitiveKind::Box { x, y, z }, BodyOp::NewBody, ["0", "0", "0"], vec![])), 0)
}

fn face(b: BodyId, side: &str) -> FaceRef {
    FaceRef { body: b, name: format!("{}:{side}", b.0), hint: None }
}

fn edge(b: BodyId, x: &str, y: &str) -> EdgeRef {
    let mut n = [format!("{}:{x}", b.0), format!("{}:{y}", b.0)];
    n.sort();
    EdgeRef { body: b, name: n.join("&"), hint: None }
}

fn hole(b: BodyId, at: &[[f64; 3]], kind: HoleKind, diameter: &str, depth: Option<&str>, tip: &str) -> FeatureKind {
    let place = HolePlace { face: face(b, "+z"), at: HoleAt::Over(at.iter().map(|p| AlignOn::Place { place: p.map(|v| v.to_string()) }).collect()) };
    let depth = depth.map_or(HoleDepth::ThroughAll, |d| HoleDepth::Distance(d.into()));
    FeatureKind::Hole { sketch: FeatureId(0), place: Some(place), points: vec![], kind, diameter: diameter.into(), depth, tip_angle: tip.into(), targets: vec![b], thread: String::new() }
}

fn volume(e: &mut Engine, doc: &Document, b: BodyId) -> f64 {
    let s = e.recompute(doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    match &s.body(b).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
        k => panic!("{k:?}"),
    }
}

/// Without its history, what is found in it, and the design with that made of it.
fn again(doc: &mut Document, b: BodyId) -> (Vec<Found>, Vec<(String, String)>) {
    let mut e = engine();
    let s = e.recompute(doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let was = volume(&mut e, doc, b);
    let bake = construct_io::bake_commands(&mut e, &s, doc).unwrap();
    History::new().apply_all(doc, "Bake", &bake).unwrap();
    let (found, not) = find(&mut e, doc, b, &AtomicBool::new(false)).unwrap();
    let (cmds, left) = commands(&mut e, doc, b, &found, &AtomicBool::new(false)).unwrap();
    assert_eq!(left, Vec::<String>::new());
    History::new().apply_all(doc, "Find features", &cmds).unwrap();
    let now = volume(&mut engine(), doc, b);
    assert!((now - was).abs() < 1e-6 * was, "{now} {was}");
    (found, not)
}

fn said(f: &[Found]) -> Vec<&str> {
    f.iter().map(|f| f.what.as_str()).collect()
}

fn of(doc: &Document, name: &str) -> usize {
    doc.features.iter().filter(|f| f.kind.type_name() == name).count()
}

#[test]
fn holes_of_every_sort() {
    let mut doc = Document::new("d");
    let b = block(&mut doc, ["80", "50", "20"]);
    add(&mut doc, hole(b, &[[10.0, 10.0, 0.0], [25.0, 10.0, 0.0], [40.0, 10.0, 0.0]], HoleKind::Simple, "6", None, ""));
    add(&mut doc, hole(b, &[[60.0, 12.0, 0.0]], HoleKind::Simple, "8", Some("9"), "118 deg"));
    add(&mut doc, hole(b, &[[12.0, 35.0, 0.0]], HoleKind::Counterbore { diameter: "11".into(), depth: "4".into() }, "6", None, ""));
    add(&mut doc, hole(b, &[[35.0, 35.0, 0.0]], HoleKind::Countersink { diameter: "12".into(), angle: "90 deg".into() }, "6", None, ""));
    add(&mut doc, hole(b, &[[60.0, 35.0, 0.0]], HoleKind::Simple, "10", Some("5"), ""));
    let (found, not) = again(&mut doc, b);
    assert_eq!(not, []);
    let mut all = said(&found);
    all.sort();
    assert_eq!(all, ["3 holes Ø6 through", "Hole Ø10 5 deep", "Hole Ø6 through, counterbored", "Hole Ø6 through, countersunk", "Hole Ø8 9 deep"]);
    assert_eq!((of(&doc, "Hole"), doc.features.len()), (5, 1 + 1 + 5));
    // they are features again: a wider hole, by its field
    let i = doc.features.iter().position(|f| matches!(&f.kind, FeatureKind::Hole { place: Some(p), .. } if matches!(&p.at, HoleAt::Over(v) if v.len() == 3))).unwrap();
    let mut e = engine();
    let was = volume(&mut e, &doc, b);
    let (id, mut kind) = (doc.features[i].id, doc.features[i].kind.clone());
    if let FeatureKind::Hole { diameter, .. } = &mut kind {
        *diameter = "7".into();
    }
    Command::EditFeature { id, kind }.apply(&mut doc).unwrap();
    let gone = 3.0 * std::f64::consts::PI * (3.5f64.powi(2) - 9.0) * 20.0;
    assert!((was - volume(&mut e, &doc, b) - gone).abs() < 1e-5);
}

#[test]
fn rounded_edges_and_chamfers() {
    let mut doc = Document::new("d");
    let b = block(&mut doc, ["60", "40", "20"]);
    let upright = [("+x", "+y"), ("+x", "-y"), ("-x", "+y"), ("-x", "-y")].map(|(x, y)| edge(b, x, y)).to_vec();
    add(&mut doc, FeatureKind::Fillet { edges: upright, radius: "5".into(), radius_end: String::new(), how: Default::default() });
    add(&mut doc, FeatureKind::Chamfer { edges: vec![edge(b, "+x", "-z"), edge(b, "-x", "-z")], distance: "2".into(), kind: ChamferType::Equal, second: String::new(), flip: false });
    let (found, not) = again(&mut doc, b);
    assert_eq!(not, []);
    let mut all = said(&found);
    all.sort();
    assert_eq!(all, ["Chamfer, 2 wide", "Chamfer, 2 wide", "Rounded edge, radius 5", "Rounded edge, radius 5", "Rounded edge, radius 5", "Rounded edge, radius 5"]);
    // rounded edges that end on a chamfer do not go without it
    let mut e = engine();
    let mut plain = doc.clone();
    Command::DeleteFeatures { ids: doc.features[1..].iter().map(|f| f.id).collect(), cascade: true }.apply(&mut plain).unwrap();
    let round: Vec<Found> = found.iter().filter(|f| f.sort() == "Fillet").cloned().collect();
    let (cmds, left) = commands(&mut e, &plain, b, &round, &AtomicBool::new(false)).unwrap();
    assert!(cmds.is_empty() && left.len() == 4, "{left:?}");
    assert!(commands(&mut e, &plain, b, &found, &AtomicBool::new(true)).is_err());
}

/// A rim all round, with its corners, and a boss with a rounded foot and a chamfered top.
#[test]
fn a_boss_and_a_rim() {
    let mut doc = Document::new("d");
    let b = block(&mut doc, ["60", "40", "10"]);
    let boss = add(&mut doc, primitive(PrimitiveKind::Cylinder { radius: "8".into(), height: "25".into() }, BodyOp::Join, ["30", "20", "0"], vec![b]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0);
    // the boss's foot and top by where they are
    let at = |e: &mut Engine, z: f64| {
        let mut of: Vec<_> = e.edge_names(b).into_iter().filter(|(h, _)| e.kernel().edge_info(*h).unwrap().circle.is_some_and(|c| (c.0.z - z).abs() < 1e-9)).map(|x| x.1).collect();
        of.sort();
        of.into_iter().map(|name| EdgeRef { body: b, name, hint: None }).collect::<Vec<_>>()
    };
    let (foot, top) = (at(&mut e, 10.0), at(&mut e, 25.0));
    assert!(!foot.is_empty() && !top.is_empty(), "{boss}");
    add(&mut doc, FeatureKind::Fillet { edges: foot, radius: "3".into(), radius_end: String::new(), how: Default::default() });
    add(&mut doc, FeatureKind::Chamfer { edges: top, distance: "1.5".into(), kind: ChamferType::Equal, second: String::new(), flip: false });
    let (found, not) = again(&mut doc, b);
    let mut all = said(&found);
    all.sort();
    assert_eq!(all, ["Chamfer, 1.5 wide", "Rounded edge, radius 3"], "{not:?}");
}

/// What only looks like one is not taken for one, or comes out as the same body.
#[test]
fn a_plain_body_has_none() {
    let mut doc = Document::new("d");
    let b = block(&mut doc, ["60", "40", "10"]);
    let mut e = engine();
    e.recompute(&doc);
    let (found, not) = find(&mut e, &doc, b, &AtomicBool::new(false)).unwrap();
    assert!(found.is_empty(), "{:?} {not:?}", said(&found));
    assert_eq!(find(&mut e, &doc, b, &AtomicBool::new(true)).unwrap().0.len(), 0);
}

/// Three equal blind holes in a body that has lost its history are found, and made again: the same Delete Face on the same
/// body failed the second time, after something was cut from what the first had made, as in undoing and trying once more.
#[test]
fn several_holes_go_as_often_as_one_likes() {
    let mut doc = Document::new("d");
    let b = block(&mut doc, ["30", "25", "12"]);
    for x in ["4", "14", "24"] {
        add(&mut doc, primitive(PrimitiveKind::Cylinder { radius: "2".into(), height: "6".into() }, BodyOp::Cut, [x, "4", "8"], vec![]));
    }
    let mut e = engine();
    let s = e.recompute(&doc);
    let bake = construct_io::bake_commands(&mut e, &s, &doc).unwrap();
    History::new().apply_all(&mut doc, "Bake", &bake).unwrap();
    let faces = ["f2:side", "f2:bottom", "f3:side", "f3:bottom", "f4:side", "f4:bottom"].map(|n| FaceRef { body: b, name: n.into(), hint: None });
    let mut e = engine();
    for _ in 0..3 {
        let mut less = doc.clone();
        add(&mut less, FeatureKind::DeleteFace { faces: faces.to_vec() });
        assert!((volume(&mut e, &less, b) - 9000.0).abs() < 1e-6);
        add(&mut less, primitive(PrimitiveKind::Cylinder { radius: "2".into(), height: "6".into() }, BodyOp::Cut, ["4", "4", "8"], vec![]));
        assert!((volume(&mut e, &less, b) - 9000.0 + 16.0 * std::f64::consts::PI).abs() < 1e-6);
        volume(&mut e, &doc, b);
    }
    let (found, not) = again(&mut doc, b);
    assert_eq!((said(&found), not.len()), (vec!["3 holes Ø4 4 deep"], 0));
}
