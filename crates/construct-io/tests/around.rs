//! Bodies of the design round a part, used in the part (`FeatureKind::Around`).
use construct_geom::Frame3;
use construct_model::command::{Command, History};
use construct_model::engine::{Scene, SceneBodyKind};
use construct_model::{AxisDef, BodyId, BodyOp, Document, EdgeRef, Extent, FaceRef, FeatureId, FeatureKind, OriginPlane, PlaneRef, PrimitiveKind, ProjectRef};
use construct_model::engine::Engine;
use glam::DVec3;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

fn three(v: [f64; 3]) -> [String; 3] {
    v.map(|v| v.to_string())
}

fn volume(s: &Scene) -> f64 {
    s.bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { panic!("{:?}", b.kind) }).sum()
}

/// A block of 40 x 30 x 10 with a bore of 8 right through it, 100 along x; and the part that stands there on its side: what is
/// up in the part runs along y.
fn whole(bore: &str) -> (Document, BodyId, Frame3) {
    let mut doc = Document::new("whole");
    let b = add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "40".into(), y: "30".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: three([100.0, 0.0, 0.0]), op: BodyOp::NewBody, targets: vec![] });
    add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: bore.into(), height: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: three([120.0, 15.0, 0.0]), op: BodyOp::Cut, targets: vec![BodyId(b, 0)] });
    (doc, BodyId(b, 0), Frame3 { origin: DVec3::new(100.0, 0.0, 10.0), x: DVec3::X, y: DVec3::Z })
}

/// What the part keeps of the block: the feature, and the bytes of its file.
fn around(file: &str, bore: &str) -> (FeatureKind, Vec<u8>) {
    let (doc, of, at) = whole(bore);
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let (text, faces) = e.seen_from(of, &at).unwrap();
    assert_eq!(faces.len(), 7);
    (FeatureKind::Around { attachment: file.into(), faces, called: "Block".into(), of, design: "whole.construct".into() }, text.into_bytes())
}

/// A pin on the block, drawn by projecting the bore's edge onto the block's top: with nothing of the block in the part.
#[test]
fn a_part_is_drawn_after_what_stands_round_it() {
    let (kind, bytes) = around("around.og", "4");
    let mut doc = Document::new("pin");
    Command::Attach { name: "around.og".into(), bytes }.apply(&mut doc).unwrap();
    let a = add(&mut doc, kind);
    let block = BodyId(a, 0);
    let mut e = engine();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && s.bodies.is_empty() && s.around.len() == 1 && s.around[0].name == "Block", "{:?}", s.status);
    // it stands as the part sees it: what is up in the block is y in the part
    let (lo, hi) = s.around[0].mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold((DVec3::MAX, DVec3::MIN), |(l, h), p| (l.min(p), h.max(p)));
    assert!((lo - DVec3::new(0.0, -10.0, -30.0)).length() < 1e-5 && (hi - DVec3::new(40.0, 0.0, 0.0)).length() < 1e-5, "{lo} {hi}");
    let top = s.around[0].face_names.iter().find(|n| n.ends_with(":+z")).unwrap().clone();
    let round = s.around[0].face_names.iter().find(|n| !n.starts_with(&block_feature(&top))).unwrap().clone();
    // (the bore's rim is two halves)
    let rim: Vec<_> = s.around[0].edge_names.iter().filter(|n| n.contains(&top) && n.contains(&round)).map(|n| EdgeRef { body: block, name: n.clone(), hint: None }).collect();
    assert_eq!(rim.len(), 2);
    let face = FaceRef { body: block, name: top, hint: None };
    let sk = add(&mut doc, FeatureKind::Sketch { plane: PlaneRef::Face(face.clone()), sketch: Default::default(), projected: rim.iter().cloned().map(ProjectRef::Edge).collect() });
    let pin = add(&mut doc, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let pi = std::f64::consts::PI;
    assert!((volume(&s) - 80.0 * pi).abs() < 1e-6 && s.bodies.len() == 1 && s.bodies[0].id == BodyId(pin, 0), "{}", volume(&s));
    // on the block's top, over its bore
    let mid = |s: &Scene| if let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies[0].kind { m.centroid } else { panic!() };
    assert!((mid(&s) - DVec3::new(20.0, 2.5, -15.0)).length() < 1e-6, "{}", mid(&s));
    // by its axis a plane, an axis or a point goes there too
    let axis = add(&mut doc, FeatureKind::ConstructionAxis { def: AxisDef::ThroughFace(FaceRef { body: block, name: round, hint: None }) });
    let s = e.recompute(&doc);
    let (p, d) = s.axes[&axis];
    assert!(d.cross(DVec3::Y).length() < 1e-9 && (p - DVec3::new(20.0, p.y, -15.0)).length() < 1e-9, "{p} {d}");

    // a post from under the block up to its underside, 10 below its top
    let mut post = doc.clone();
    let under = FaceRef { body: block, name: face.name.replace(":+z", ":-z"), hint: None };
    let mut square = construct_model::sketch::Sketch2d::default();
    square.add_rectangle([2.0, 2.0], [5.0, 5.0]);
    let low = Frame3 { origin: DVec3::new(0.0, -30.0, -30.0), x: DVec3::Z, y: DVec3::X };
    let sk = add(&mut post, FeatureKind::Sketch { plane: PlaneRef::Fixed(low), sketch: square, projected: vec![] });
    add(&mut post, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::ToFace { face: under, reverse: false }, op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let s = e.recompute(&post);
    assert!(s.errors() == 0 && (volume(&s) - 80.0 * pi - 9.0 * 20.0).abs() < 1e-6, "{} {:?}", volume(&s), s.status);

    // it is written so that older versions refuse it, and opens again by itself
    assert_eq!(doc.format_needed(), 7);
    let dir = std::env::temp_dir().join(format!("construct-around-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("pin.construct");
    construct_io::save(&doc, &file).unwrap();
    let back = construct_io::load(&file).unwrap();
    assert_eq!(back, doc);
    let s = engine().recompute(&back);
    assert!(s.errors() == 0 && (volume(&s) - 80.0 * pi).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(&dir);

    // nothing works on it: a fillet, a cut through all bodies, a combine
    let mut wrong = doc.clone();
    let f = add(&mut wrong, FeatureKind::Fillet { edges: rim, radius: "1".into(), radius_end: String::new(), how: Default::default() });
    let s = e.recompute(&wrong);
    assert!(s.status[&f].errors[0].contains("measured from, not worked on"), "{:?}", s.status[&f]);
    let mut cut = doc.clone();
    add(&mut cut, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "100".into(), y: "2".into(), z: "100".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-50", "0", "-50"].map(String::from), op: BodyOp::Cut, targets: vec![] });
    let s = e.recompute(&cut);
    assert!(s.errors() == 0 && (volume(&s) - 48.0 * pi).abs() < 1e-6 && s.around.len() == 1, "{} {:?}", volume(&s), s.status);

    // the block got a wider bore since: the pin follows, by the same names
    let (kind, bytes) = around("around-2.og", "6");
    let mut h = History::new();
    let was = doc.clone();
    h.apply_all(&mut doc, "Take over what stands round", &[Command::Attach { name: "around-2.og".into(), bytes }, Command::EditFeature { id: a, kind }]).unwrap();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s) - 180.0 * pi).abs() < 1e-6, "{} {:?}", volume(&s), s.status);
    h.undo(&mut doc);
    assert_eq!(doc, was);

    // and with the history baked the pin stays as it is, and needs the block no more
    let s = e.recompute(&doc);
    let cmds = construct_io::bake_commands(&mut e, &s, &doc).unwrap();
    History::new().apply_all(&mut doc, "Bake", &cmds).unwrap();
    let s = e.recompute(&doc);
    assert!(s.around.is_empty() && doc.features.len() == 1 && (volume(&s) - 80.0 * pi).abs() < 1e-6 && doc.format_needed() < 7);
}

/// The part of a name that says which feature made the face.
fn block_feature(face: &str) -> String {
    face.split(':').next().unwrap().to_string() + ":"
}
