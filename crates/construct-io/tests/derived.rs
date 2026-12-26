//! What Derive brings of another design besides its solids.
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene, SceneBody, SceneBodyKind};
use construct_model::{BodyId, BodyOp, Document, FeatureId, FeatureKind, OriginAxis, OriginPlane, Placed, PlaneRef, PrimitiveKind};
use construct_model::sketch::Sketch2d;
use glam::DVec3;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

fn named(s: &Scene, of: FeatureId) -> Vec<&SceneBody> {
    s.bodies.iter().filter(|b| b.id.0 == of).collect()
}

fn reach(b: &SceneBody) -> (DVec3, DVec3) {
    b.mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold((DVec3::MAX, DVec3::MIN), |(l, h), p| (l.min(p), h.max(p)))
}

const TRIANGLES: &str = "solid t
facet normal 0 0 -1
outer loop
vertex 0 0 0
vertex 0 6 0
vertex 6 0 0
endloop
endfacet
facet normal 0 -1 0
outer loop
vertex 0 0 0
vertex 6 0 0
vertex 0 0 6
endloop
endfacet
facet normal -1 0 0
outer loop
vertex 0 0 0
vertex 0 0 6
vertex 0 6 0
endloop
endfacet
facet normal 1 1 1
outer loop
vertex 6 0 0
vertex 0 6 0
vertex 0 0 6
endloop
endfacet
endsolid t
";

/// A box, a round wall of 3 by 8 at x = 20 and a pyramid as a mesh.
fn source() -> Document {
    let mut d = Document::new("source");
    let solid = add(&mut d, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
    let mut s = Sketch2d::default();
    s.add_circle([20.0, 0.0], 3.0);
    let sk = add(&mut d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    let wall = add(&mut d, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "8".into(), symmetric: false });
    Command::Attach { name: "a.stl".into(), bytes: TRIANGLES.into() }.apply(&mut d).unwrap();
    let mesh = add(&mut d, FeatureKind::ImportMesh { attachment: "a.stl".into() });
    for (f, name) in [(solid, "Block"), (wall, "Wall"), (mesh, "Scan")] {
        Command::RenameBody { body: BodyId(f, 0), name: name.into() }.apply(&mut d).unwrap();
    }
    d
}

/// Surfaces and meshes come when they are named, in their place; without names it is the solids, as ever, and it is said what
/// stays behind.
#[test]
fn surfaces_and_meshes_come_by_name() {
    let src = source();
    let mut e = engine();
    let s = e.recompute(&src);
    assert_eq!((s.errors(), s.bodies.len()), (0, 3), "{:?}", s.status);
    let mut host = Document::new("host");
    Command::Attach { name: "d.json".into(), bytes: construct_io::derived_copy(&src).unwrap() }.apply(&mut host).unwrap();
    // turned a quarter about z and then moved by 100 along x
    let place = Placed { translate: ["100", "0", "0"].map(String::from), axis: OriginAxis::Z, angle: "90".into() };
    let derive = |bodies: &[&str]| FeatureKind::Derive { attachment: "d.json".into(), bodies: bodies.iter().map(|b| b.to_string()).collect(), source: String::new(), place: Some(place.clone()), params: vec![] };
    let id = add(&mut host, derive(&[]));
    let s = e.recompute(&host);
    assert_eq!((s.errors(), s.bodies.len()), (0, 1), "{:?}", s.status);
    assert!(s.status[&id].warnings[0].contains("Wall, Scan"), "{:?}", s.status[&id]);
    Command::EditFeature { id, kind: derive(&["Wall", "Scan", "Block"]) }.apply(&mut host).unwrap();
    let s = e.recompute(&host);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!(s.status[&id].warnings.is_empty(), "{:?}", s.status[&id]);
    let got = named(&s, id);
    let [block, wall, scan] = got[..] else { panic!("{}", got.len()) };
    // the solid keeps the number it had alone
    assert!(block.id == BodyId(id, 0) && matches!(&block.kind, SceneBodyKind::Solid { mass: Some(m), .. } if (m.volume - 1000.0).abs() < 1e-6));
    let SceneBodyKind::Sheet { area, .. } = &wall.kind else { panic!("{:?}", wall.kind) };
    assert!((area - 48.0 * std::f64::consts::PI).abs() < 1e-6, "{area}");
    assert!(matches!(scan.kind, SceneBodyKind::Mesh) && scan.mesh.indices.len() == 12);
    for (b, lo, hi) in [(block, [90.0, 0.0, 0.0], [100.0, 10.0, 10.0]), (wall, [97.0, 17.0, 0.0], [103.0, 23.0, 8.0]), (scan, [94.0, 0.0, 0.0], [100.0, 6.0, 6.0])] {
        let (l, h) = reach(b);
        assert!(l.distance(lo.into()) < 0.02 && h.distance(hi.into()) < 0.02, "{} {l} {h}", b.name);
    }
    // a mesh alone
    let mut one = host.clone();
    Command::EditFeature { id, kind: derive(&["Scan"]) }.apply(&mut one).unwrap();
    let s = e.recompute(&one);
    assert!(s.errors() == 0 && s.bodies.len() == 1 && matches!(s.bodies[0].kind, SceneBodyKind::Mesh), "{:?}", s.status);
    Command::EditFeature { id, kind: derive(&["Nothing"]) }.apply(&mut one).unwrap();
    assert!(e.recompute(&one).status[&id].errors[0].contains("no body named Nothing"));
    // a surface called as a solid is: the solid is meant, as before
    let mut two = src.clone();
    let wall = two.features.iter().find(|f| matches!(f.kind, FeatureKind::SurfaceExtrude { .. })).unwrap().id;
    Command::RenameBody { body: BodyId(wall, 0), name: "Block".into() }.apply(&mut two).unwrap();
    Command::Attach { name: "d.json".into(), bytes: construct_io::derived_copy(&two).unwrap() }.apply(&mut one).unwrap();
    Command::EditFeature { id, kind: derive(&["Block"]) }.apply(&mut one).unwrap();
    let s = e.recompute(&one);
    assert!(s.errors() == 0 && s.bodies.len() == 1 && matches!(s.bodies[0].kind, SceneBodyKind::Solid { .. }), "{:?}", s.status);
}
