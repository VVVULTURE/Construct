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
    let derive = |bodies: &[&str]| FeatureKind::Derive { attachment: "d.json".into(), bodies: bodies.iter().map(|b| b.to_string()).collect(), source: String::new(), place: Some(place.clone()), params: vec![], no_bodies: false };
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

/// A sketch, a plane, an axis and a point come as steps of the design they are brought into, in the place of the Derive; what is
/// made from them follows when the source changes, and nothing else has to come.
#[test]
fn sketches_and_planes_come_and_follow() {
    use construct_model::{AlignOn, AxisDef, Extent, PointDef};
    use std::f64::consts::PI;
    let mut src = Document::new("skeleton");
    Command::SetParam { name: "r".into(), expr: "3 mm".into(), comment: String::new() }.apply(&mut src).unwrap();
    let up = add(&mut src, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "7 * r / 3".into() });
    let axis = add(&mut src, FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints(["5", "0", "0"].map(String::from), ["5", "0", "1"].map(String::from)) });
    let point = add(&mut src, FeatureKind::ConstructionPoint { def: PointDef::On(AlignOn::Place { place: ["1 mm", "2 mm", "3 mm"].map(String::from) }) });
    // a ring whose outer size goes by the parameter
    let mut s = Sketch2d::default();
    let (c, _) = s.add_circle([10.0, 0.0], 3.0);
    s.add_circle([10.0, 0.0], 1.0);
    s.constrain(construct_model::sketch::Kind::Radius { c, value: "r".into() });
    let ring = add(&mut src, FeatureKind::Sketch { plane: PlaneRef::Construction(up), sketch: s, projected: vec![] });
    for (f, n) in [(up, "Deck"), (ring, "Ring")] {
        Command::RenameFeature { id: f, name: n.into() }.apply(&mut src).unwrap();
    }
    assert_eq!(construct_io::geometry(&src).iter().map(|g| g.0).collect::<Vec<_>>(), [up, axis, point, ring]);
    let mut host = Document::new("host");
    let copy = |src: &Document| Command::Attach { name: "d.json".into(), bytes: construct_io::derived_copy(src).unwrap() };
    copy(&src).apply(&mut host).unwrap();
    let place = Placed { translate: ["100", "0", "0"].map(String::from), axis: OriginAxis::Z, angle: "90".into() };
    let kind = |no_bodies| FeatureKind::Derive { attachment: "d.json".into(), bodies: vec![], source: String::new(), place: Some(place.clone()), params: vec![], no_bodies };
    let d = add(&mut host, kind(true));
    let later = add(&mut host, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "1".into(), y: "1".into(), z: "1".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
    let cmds = construct_io::geometry_commands(&host, d, &[up, axis, point, ring]).unwrap();
    for c in &cmds {
        c.apply(&mut host).unwrap();
    }
    // right after the Derive, called as there, and only once
    assert_eq!(host.features.iter().map(|f| f.name.as_str()).skip(1).take(4).collect::<Vec<_>>()[..], ["Deck", &src.feature(axis).unwrap().name, &src.feature(point).unwrap().name, "Ring"]);
    assert!(host.index_of(later) == Some(5) && construct_io::geometry_commands(&host, d, &[up, ring]).unwrap().is_empty());
    let here = |of: FeatureId| construct_io::brought(&host, d).into_iter().find(|b| b.0 == of).unwrap().1;
    let (deck, line, spot, ring2) = (here(up), here(axis), here(point), here(ring));
    assert_eq!(host.format_needed(), 8);
    let mut e = engine();
    let s = e.recompute(&host);
    assert_eq!((s.errors(), s.bodies.len()), (0, 1), "{:?}", s.status);
    // turned a quarter about z: x goes to y, and y to -x
    assert!((s.planes[&deck].origin - DVec3::new(100.0, 0.0, 7.0)).length() < 1e-9 && s.planes[&deck].z().distance(DVec3::Z) < 1e-9);
    assert!(s.points[&spot].distance(DVec3::new(98.0, 1.0, 3.0)) < 1e-9, "{}", s.points[&spot]);
    let (p, dir) = s.axes[&line];
    assert!(dir.normalize().cross(DVec3::Z).length() < 1e-9 && (p - DVec3::new(100.0, 5.0, 0.0)).truncate().length() < 1e-9, "{p} {dir}");
    // pads: the ring by its own number, and the whole of it turned about the axis
    let outer = c + construct_model::sketch::import::DERIVED_ID_BASE;
    assert!(s.sketches[&ring2].sketch.curves.iter().any(|x| x.id == outer) && s.sketches[&ring2].sketch.points.iter().all(|p| p.fixed));
    let pad = add(&mut host, FeatureKind::Extrude { sketch: ring2, profiles: vec![], extent: Extent::Distance("4".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let volume = |s: &Scene, f| match &s.body(BodyId(f, 0)).unwrap_or_else(|| panic!("{:?}", s.status)).kind { SceneBodyKind::Solid { mass: Some(m), .. } => (m.volume, m.centroid), k => panic!("{k:?}") };
    let s = e.recompute(&host);
    let (v, m) = volume(&s, pad);
    let first = v;
    assert!(m.distance(DVec3::new(100.0, 10.0, 9.0)) < 1e-6 && [9.0, 8.0].iter().any(|a| (v - 4.0 * a * PI).abs() < 1e-6), "{v} {m}");
    // the source changes: a thicker ring on a higher deck
    Command::SetParam { name: "r".into(), expr: "6 mm".into(), comment: String::new() }.apply(&mut src).unwrap();
    copy(&src).apply(&mut host).unwrap();
    let s = e.recompute(&host);
    let (v, m) = volume(&s, pad);
    assert!(s.errors() == 0 && m.distance(DVec3::new(100.0, 10.0, 16.0)) < 1e-6 && (v - first - 4.0 * 27.0 * PI).abs() < 1e-6, "{v} {m} {:?}", s.status);
    // drawn beside it in the same sketch
    let k = host.feature(ring2).unwrap().kind.clone();
    if let FeatureKind::Sketch { plane, mut sketch, projected } = k {
        sketch.add_circle([30.0, 0.0], 2.0);
        Command::EditFeature { id: ring2, kind: FeatureKind::Sketch { plane, sketch, projected } }.apply(&mut host).unwrap();
    }
    let s = e.recompute(&host);
    let ids: std::collections::BTreeSet<_> = s.sketches[&ring2].sketch.points.iter().map(|p| p.id).chain(s.sketches[&ring2].sketch.curves.iter().map(|c| c.id)).collect();
    assert!(s.errors() == 0 && ids.len() == s.sketches[&ring2].sketch.points.len() + s.sketches[&ring2].sketch.curves.len() && s.sketches[&ring2].sketch.curves.len() == 3);
    // written and read, and derived once more by another design
    let back: Document = serde_json::from_str(&serde_json::to_string(&host).unwrap()).unwrap();
    assert_eq!(back.features, host.features);
    let mut outer_doc = Document::new("outer");
    copy(&host).apply(&mut outer_doc).unwrap();
    let d2 = add(&mut outer_doc, FeatureKind::Derive { attachment: "d.json".into(), bodies: vec![], source: String::new(), place: None, params: vec![], no_bodies: true });
    for c in construct_io::geometry_commands(&outer_doc, d2, &[ring2]).unwrap() {
        c.apply(&mut outer_doc).unwrap();
    }
    let s = e.recompute(&outer_doc);
    let two = s.sketches.values().next().unwrap();
    assert!(s.errors() == 0 && s.bodies.is_empty() && two.sketch.curves.len() == 3 && two.frame.origin.distance(DVec3::new(100.0, 0.0, 14.0)) < 1e-9, "{:?}", s.status);
    // gone from the source: it is said, and nothing breaks without a word
    Command::DeleteFeatures { ids: vec![ring], cascade: true }.apply(&mut src).unwrap();
    copy(&src).apply(&mut host).unwrap();
    let s = e.recompute(&host);
    assert!(s.status[&ring2].errors[0].contains("not in the derived design any more"), "{:?}", s.status[&ring2]);
}
