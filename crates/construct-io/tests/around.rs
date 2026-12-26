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

/// A chain of two bars from a point is closed onto the bore of the block, which stays where it is; and a cube is put on the block
/// and beside its bore by constraints.
#[test]
fn a_chain_ends_on_what_stands_round_it() {
    use construct_model::{AsmConstraint, AsmKind, GeoRef, JointKind, JointOrigin};
    let (whole, of, _) = whole("4");
    let mut e = engine();
    e.recompute(&whole);
    // from the middle of the bore's upper rim, with the block upright
    let (text, faces) = e.seen_from(of, &Frame3 { origin: DVec3::new(120.0, 15.0, 10.0), x: DVec3::X, y: DVec3::Y }).unwrap();
    let mut doc = Document::new("arm");
    Command::Attach { name: "around.og".into(), bytes: text.into_bytes() }.apply(&mut doc).unwrap();
    let block = BodyId(add(&mut doc, FeatureKind::Around { attachment: "around.og".into(), faces, called: "Block".into(), of, design: "whole.construct".into() }), 0);
    let prim = |kind, at: [f64; 3], op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: three(at), op, targets };
    let cube = |x: f64, y: f64, z: f64| PrimitiveKind::Box { x: x.to_string(), y: y.to_string(), z: z.to_string() };
    // a bar along x with holes of 4 at its ends, from the one at `x`
    let mut bar = |x: f64, z: f64, long: f64| {
        let b = BodyId(add(&mut doc, prim(cube(long + 8.0, 8.0, 4.0), [x - 4.0, -4.0, z], BodyOp::NewBody, vec![])), 0);
        for at in [x, x + long] {
            add(&mut doc, prim(PrimitiveKind::Cylinder { radius: "2".into(), height: "4".into() }, [at, 0.0, z], BodyOp::Cut, vec![b]));
        }
        b
    };
    let (crank, rod) = (bar(-30.0, 0.0, 20.0), bar(-10.0, 4.0, 30.0));
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let rim = |body: BodyId, at: DVec3, r: f64| {
        let b = s.bodies.iter().chain(&s.around).find(|b| b.id == body).unwrap();
        let far = |l: &[[f32; 3]]| l.iter().map(|p| (DVec3::from(p.map(f64::from)).distance(at) - r).abs()).fold(0.0, f64::max);
        let i = (0..b.edge_names.len()).find(|i| far(&b.mesh.edges[*i].1) < 0.01).unwrap();
        EdgeRef { body, name: b.edge_names[i].clone(), hint: None }
    };
    let point = |x: f64, z: f64| JointOrigin::Point(three([x, 0.0, z]));
    let joint = |moving, on_moving, target| FeatureKind::Joint { moving, on_moving, target, kind: JointKind::Revolute, angle: String::new(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: Default::default(), link: None, as_built: true, along: None };
    let ends = (rim(rod, DVec3::new(20.0, 0.0, 4.0), 2.0), rim(block, DVec3::ZERO, 4.0));
    let pin = rim(crank, DVec3::new(-10.0, 0.0, 4.0), 2.0);
    add(&mut doc, joint(crank, point(-30.0, 0.0), point(-30.0, 0.0)));
    add(&mut doc, joint(rod, point(-10.0, 4.0), JointOrigin::Circle(pin)));
    let before = s.around[0].mesh.positions.clone();
    let mut closed = doc.clone();
    add(&mut closed, FeatureKind::CloseLoop { a: JointOrigin::Circle(ends.0), b: JointOrigin::Circle(ends.1.clone()), kind: JointKind::Cylindrical });
    let s = e.recompute(&closed);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!(s.around[0].mesh.positions, before);
    // the pin between the bars is 20 from (-30, 0) and 30 from the bore
    let x = -1400.0 / 60.0;
    let y = (900.0f64 - x * x).sqrt();
    let mid = |b: BodyId| s.body(b).unwrap().mass().unwrap();
    let (c, d) = (mid(crank), mid(rod));
    for (got, want) in [(c, DVec3::new((x - 30.0) / 2.0, y, 2.0)), (d, DVec3::new(x / 2.0, y, 6.0))] {
        assert!((got.x - want.x).abs() < 1e-6 && (got.y.abs() - want.y / 2.0).abs() < 1e-6 && (got.z - want.z).abs() < 1e-6, "{got} for {want}");
    }
    assert!(c.y * d.y > 0.0, "{c} {d}");

    // a cube with a hole, its lower face on the block's top and its hole over the bore
    let b = BodyId(add(&mut doc, prim(cube(6.0, 6.0, 6.0), [50.0, 50.0, 50.0], BodyOp::NewBody, vec![])), 0);
    add(&mut doc, prim(PrimitiveKind::Cylinder { radius: "1".into(), height: "6".into() }, [52.0, 53.0, 50.0], BodyOp::Cut, vec![b]));
    let s = e.recompute(&doc);
    let face = |body: BodyId, z: f64, up: f32| {
        let b = s.bodies.iter().chain(&s.around).find(|b| b.id == body).unwrap();
        let t = b.mesh.indices.chunks_exact(3).position(|t| t.iter().all(|i| (f64::from(b.mesh.positions[*i as usize][2]) - z).abs() < 1e-5 && b.mesh.normals[*i as usize][2] * up > 0.9)).unwrap();
        FaceRef { body, name: b.face_names[b.mesh.tri_face[t] as usize].clone(), hint: None }
    };
    let hole = {
        let b = s.body(b).unwrap();
        let far = |l: &[[f32; 3]]| l.iter().map(|p| (DVec3::from(p.map(f64::from)).distance(DVec3::new(52.0, 53.0, 50.0)) - 1.0).abs()).fold(0.0, f64::max);
        EdgeRef { body: b.id, name: b.edge_names[(0..b.edge_names.len()).find(|i| far(&b.mesh.edges[*i].1) < 0.01).unwrap()].clone(), hint: None }
    };
    let on = |kind, a, b| AsmConstraint { kind, a, b, value: String::new() };
    let id = add(&mut doc, FeatureKind::Constrain { moving: b, constraints: vec![on(AsmKind::Mate, GeoRef::Face(face(b, 50.0, -1.0)), GeoRef::Face(face(block, 0.0, 1.0))), on(AsmKind::Concentric, GeoRef::Edge(hole), GeoRef::Edge(ends.1))] });
    let s = e.recompute(&doc);
    assert!(s.errors() == 0, "{:?}", s.status[&id]);
    let c = s.body(b).unwrap().mass().unwrap();
    // the hole is 1 beside the middle: so far the centre of the rest stands off the bore's axis, whichever way it is turned
    let off = 36.0 * 6.0 / (36.0 * 6.0 - 6.0 * std::f64::consts::PI);
    assert!((c.z - 3.0).abs() < 1e-6 && (c.truncate().length() - off).abs() < 1e-6, "{c} {off}");
}

trait Middle {
    fn mass(&self) -> Option<DVec3>;
}
impl Middle for construct_model::engine::SceneBody {
    fn mass(&self) -> Option<DVec3> {
        if let SceneBodyKind::Solid { mass: Some(m), .. } = &self.kind { Some(m.centroid) } else { None }
    }
}

/// The part of a name that says which feature made the face.
fn block_feature(face: &str) -> String {
    face.split(':').next().unwrap().to_string() + ":"
}
