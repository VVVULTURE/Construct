//! A side of a joined body lies in the pieces it was joined from, and looks like one face. One click on it moves
//! all of it.

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    History::new().apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
}

/// Two boxes of 30 x 20 x 10 that overlap by 10: 50 long, each side in up to three pieces.
fn joined() -> (Document, BodyId) {
    let mut doc = Document::new("joined");
    let mut f = FeatureId(0);
    for (x, op) in [("0", BodyOp::NewBody), ("20", BodyOp::Join)] {
        let kind = PrimitiveKind::Box { x: "30".into(), y: "20".into(), z: "10".into() };
        let id = add(&mut doc, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op, targets: vec![] });
        if op == BodyOp::NewBody {
            f = id;
        }
    }
    (doc, BodyId(f, 0))
}

fn scene(doc: &Document) -> Scene {
    Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(doc)
}

fn volume(s: &Scene, b: BodyId) -> f64 {
    let b = s.body(b).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    match &b.kind { SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => panic!("no solid") }
}

/// The piece whose mesh has its middle nearest.
fn face(doc: &Document, body: BodyId, at: [f32; 3]) -> FaceRef {
    let s = scene(doc);
    let b = s.body(body).unwrap();
    let mid = |t: &[u32]| (0..3).map(|k| (t.iter().map(|i| b.mesh.positions[*i as usize][k]).sum::<f32>() / 3.0 - at[k]).powi(2)).sum::<f32>();
    let k = b.mesh.indices.chunks(3).enumerate().min_by(|p, q| mid(p.1).total_cmp(&mid(q.1))).unwrap().0;
    FaceRef { body, name: b.face_names[b.mesh.tri_face[k] as usize].clone(), hint: None }
}

#[test]
fn one_click_moves_the_whole_side() {
    for x in [10.0, 25.0, 40.0] {
        for d in ["2", "-3"] {
            let (mut doc, b) = joined();
            let f = face(&doc, b, [x, 10.0, 10.0]);
            add(&mut doc, FeatureKind::PressPull { faces: vec![f.clone()], distance: d.into() });
            let s = scene(&doc);
            assert_eq!(s.errors(), 0, "{x} {d}: {:?}", s.status);
            assert!((volume(&s, b) - 1000.0 * (10.0 + d.parse::<f64>().unwrap())).abs() < 1e-6, "{x} {d}");
            let (mut doc, b) = joined();
            add(&mut doc, FeatureKind::MoveFaces { faces: vec![f], translate: ["0", "0", d].map(String::from), axis: OriginAxis::Z, angle: "0".into() });
            let s = scene(&doc);
            assert_eq!(s.errors(), 0, "moved {x} {d}: {:?}", s.status);
            assert!((volume(&s, b) - 1000.0 * (10.0 + d.parse::<f64>().unwrap())).abs() < 1e-6, "moved {x} {d}");
        }
        // the long side leaned out by 10 degrees about its foot
        let (mut doc, b) = joined();
        let f = face(&doc, b, [x, 0.0, 5.0]);
        add(&mut doc, FeatureKind::Draft { faces: vec![f], plane: PlaneRef::Origin(OriginPlane::XY), angle: "10 deg".into(), flip: false });
        let s = scene(&doc);
        assert_eq!(s.errors(), 0, "drafted {x}: {:?}", s.status);
        let wedge = 50.0 * 100.0 * 10f64.to_radians().tan() / 2.0;
        assert!(((volume(&s, b) - 10000.0).abs() - wedge).abs() < 1e-6, "drafted {x}: {}", volume(&s, b));
    }
}

/// A face divided on purpose stays divided: its pieces do not go along unasked.
#[test]
fn a_split_face_is_not_taken_for_one() {
    let mut doc = Document::new("split");
    let kind = PrimitiveKind::Box { x: "30".into(), y: "20".into(), z: "10".into() };
    let b = BodyId(add(&mut doc, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }), 0);
    let mut sketch = Sketch2d::default();
    let (p, q) = (sketch.add_point(12.0, -5.0), sketch.add_point(12.0, 25.0));
    sketch.add_line(p, q);
    let sketch = add(&mut doc, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch, projected: vec![] });
    let top = face(&doc, b, [15.0, 10.0, 10.0]);
    add(&mut doc, FeatureKind::SplitFace { faces: vec![top], sketch: Some(sketch), curves: vec![], way: Default::default(), by: None });
    let half = face(&doc, b, [5.0, 10.0, 10.0]);
    let f = add(&mut doc, FeatureKind::PressPull { faces: vec![half], distance: "2".into() });
    let s = scene(&doc);
    // half of it alone, or not at all: never all of it
    match s.errors() {
        0 => assert!((volume(&s, b) - 6000.0 - 480.0).abs() < 1e-6, "{}", volume(&s, b)),
        _ => assert!(s.status[&f].errors.join(" ").contains("pick all its pieces"), "{:?}", s.status[&f].errors),
    }
}
