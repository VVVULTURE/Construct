//! Steps that a mistake had given a wrong shape, in designs saved before it was mended: they come out right, and say so
//! until the design is saved again.

use construct_model::command::Command;
use construct_model::engine::Engine;
use construct_model::sketch::Sketch2d;
use construct_model::*;

fn add(d: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(d).unwrap().feature.unwrap()
}

/// What the last step says, and how many faces the first body has.
fn read(d: &Document) -> (Vec<String>, usize) {
    let s = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(d);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    (s.status[&d.features.last().unwrap().id].warnings.clone(), s.bodies[0].face_names.len())
}

/// As a version from before the mends would have written it.
fn saved_before(d: &Document) -> Document {
    let mut v: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
    for f in v["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("mends").unwrap();
    }
    Document::from_json(&v.to_string()).unwrap()
}

/// As a version that had the first `n` mends would have written it.
fn saved_with(d: &Document, n: u32) -> Document {
    let mut v: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
    for f in v["features"].as_array_mut().unwrap() {
        f["mends"] = n.into();
    }
    Document::from_json(&v.to_string()).unwrap()
}

/// `word` is said by the last step of the older design alone, until that is saved or the step is edited.
fn says_once(d: &Document, word: &str) {
    let (new, faces) = read(d);
    assert!(new.is_empty(), "{new:?}");
    let mut old = saved_before(d);
    let (said, same) = read(&old);
    assert!(said.len() == 1 && said[0].contains(word) && same == faces, "{said:?}");
    assert_eq!(read(&Document::from_json(&old.to_json()).unwrap()), (vec![], faces));
    let last = old.features.last().unwrap().clone();
    Command::EditFeature { id: last.id, kind: last.kind }.apply(&mut old).unwrap();
    assert_eq!(read(&old), (vec![], faces));
}

fn swept(d: &mut Document, twist: &str) -> BodyId {
    let mut s = Sketch2d::default();
    s.add_polygon(&[[-1.4, -4.0], [1.4, -4.0], [1.4, 4.0], [-1.4, 4.0]]);
    let sketch = add(d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    let mut s = Sketch2d::default();
    s.add_line_xy([0.0, 0.0], [0.0, 9.4]);
    let path = PathRef { sketch: add(d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XZ), sketch: s, projected: vec![] }), curves: vec![], edges: vec![] };
    let way = SweepWay { twist: twist.into(), ..Default::default() };
    BodyId(add(d, FeatureKind::Sweep { sketch, profiles: vec![], path, way, op: BodyOp::NewBody, targets: vec![] }), 0)
}

fn names(d: &Document) -> Vec<String> {
    Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(d).bodies[0].face_names.clone()
}

#[test]
fn a_hollow_body_that_was_inside_out_says_that_it_is_right_now() {
    for (twist, touched) in [("-109.9 deg", true), ("0 deg", false)] {
        let mut d = Document::new("x");
        let body = swept(&mut d, twist);
        add(&mut d, FeatureKind::Shell { body, open_faces: vec![], thickness: "0.6".into() });
        let faces = names(&d).into_iter().map(|name| FaceRef { body, name, hint: None }).collect();
        add(&mut d, FeatureKind::SplitFace { faces, sketch: None, curves: vec![], way: CurveWay::Normal, by: Some(FaceCutter::Plane(PlaneRef::Origin(OriginPlane::YZ))) });
        if touched {
            says_once(&d, "inside out");
        } else {
            assert!(read(&saved_before(&d)).0.is_empty());
        }
    }
}

#[test]
fn a_cut_through_corners_says_that_it_is_right_now() {
    let mut d = Document::new("x");
    let body = swept(&mut d, "-23.9 deg");
    let mut s = Sketch2d::default();
    s.add_circle([-0.4, -0.5], 2.1);
    let sketch = add(&mut d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    // the walls first, then the ends
    let mut all = names(&d);
    all.sort_by_key(|n| n.contains("start") || n.contains("end") || n.contains("new"));
    let split = |faces: Vec<String>| FeatureKind::SplitFace { faces: faces.into_iter().map(|name| FaceRef { body, name, hint: None }).collect(), sketch: Some(sketch), curves: vec![], way: CurveWay::Normal, by: None };
    let id = add(&mut d, split(all.clone()));
    says_once(&d, "corner");
    // saved by 0.1.0.260, which cut it right already
    assert!(read(&saved_with(&d, 1)).0.is_empty());
    // one end alone was always cut right, and says nothing
    Command::EditFeature { id, kind: split(vec![all.last().unwrap().clone()]) }.apply(&mut d).unwrap();
    assert!(read(&saved_before(&d)).0.is_empty());
}

/// A ring cut by a plane, and one divided where it turns away: up to 0.1.0.260 a part of the line was missing.
#[test]
fn a_divided_ring_says_that_it_is_right_now() {
    let plane = |p| FaceCutter::Plane(PlaneRef::Origin(p));
    for (cut, along, wrong) in [(Some(OriginPlane::YZ), None, true), (Some(OriginPlane::XY), None, false), (None, Some(OriginAxis::Y), true)] {
        let mut d = Document::new("x");
        let kind = PrimitiveKind::Torus { major: "16".into(), minor: "6".into() };
        let body = BodyId(add(&mut d, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0"; 3].map(String::from), op: BodyOp::NewBody, targets: vec![] }), 0);
        let faces = names(&d).into_iter().map(|name| FaceRef { body, name, hint: None }).collect();
        add(&mut d, match along {
            Some(axis) => FeatureKind::SilhouetteSplit { body, along: AxisRef::Origin(axis), faces_only: true },
            None => FeatureKind::SplitFace { faces, sketch: None, curves: vec![], way: Default::default(), by: cut.map(plane) },
        });
        if wrong {
            says_once(&d, "round face at the wrong place");
            assert_eq!(read(&saved_with(&d, 1)).0.len(), 1);
        } else {
            assert!(read(&saved_before(&d)).0.is_empty());
        }
        assert!(read(&saved_with(&d, 2)).0.is_empty());
    }
}
