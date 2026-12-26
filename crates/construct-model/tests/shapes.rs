//! Every enclosed shape of a sketch can be picked as a profile; naming none still means what it did in 0.1.0.245.

use construct_model::command::Command;
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use std::f64::consts::PI;

/// Volume and problems of all bodies, and the errors.
fn made(profiles: &[&str], kind: impl Fn(FeatureId, Vec<String>) -> FeatureKind) -> (Vec<f64>, Vec<String>) {
    let mut d = Document::new("x");
    let mut s = Sketch2d::default();
    s.add_rectangle([10.0, 0.0], [50.0, 20.0]);
    let ((disc, _), (dot, _)) = (s.add_circle([30.0, 10.0], 6.0), s.add_circle([30.0, 10.0], 2.0));
    let outer = s.regions().0.iter().find(|r| !r.holes.is_empty()).unwrap().key.clone();
    let key = |n: &&str| match *n {
        "plate" => outer.clone(),
        "ring" => format!("{disc}|{dot}"),
        "dot" => dot.to_string(),
        other => other.into(),
    };
    let sketch = Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }.apply(&mut d).unwrap().feature.unwrap();
    Command::AddFeature { name: None, kind: kind(sketch, profiles.iter().map(key).collect()), index: None }.apply(&mut d).unwrap();
    // as saved and opened again
    let d = Document::from_json(&d.to_json()).unwrap();
    let s = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(&d);
    let mut v = vec![];
    for b in &s.bodies {
        assert!(b.problems.is_empty(), "{profiles:?}: {:?}", b.problems);
        let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind else { panic!("{profiles:?}") };
        v.push(m.volume);
    }
    (v, s.status.values().flat_map(|s| s.errors.clone()).collect())
}

fn up(sketch: FeatureId, profiles: Vec<String>) -> FeatureKind {
    FeatureKind::Extrude { sketch, profiles, extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }
}

fn is(got: (Vec<f64>, Vec<String>), want: f64, what: &str) {
    assert!(got.1.is_empty(), "{what}: {:?}", got.1);
    let all: f64 = got.0.iter().sum();
    assert!((all - want).abs() < 1e-6 * want, "{what}: {:?} for {want}", got.0);
}

#[test]
fn each_shape_is_extruded_alone_and_with_others() {
    let (plate, ring, dot) = (800.0 - 36.0 * PI, 32.0 * PI, 4.0 * PI);
    is(made(&["plate"], up), 5.0 * plate, "plate");
    is(made(&["ring"], up), 5.0 * ring, "ring");
    is(made(&["dot"], up), 5.0 * dot, "dot");
    is(made(&["ring", "dot"], up), 5.0 * 36.0 * PI, "a whole disc");
    is(made(&["plate", "ring"], up), 5.0 * (800.0 - 4.0 * PI), "a small hole");
    is(made(&["plate", "ring", "dot"], up), 4000.0, "no hole");
    // none named: every other one, as ever
    is(made(&[], up), 5.0 * (plate + dot), "all");
    let gone = made(&["99"], up);
    assert!(gone.0.is_empty() && gone.1[0].contains("no longer exists"), "{gone:?}");
}

#[test]
fn a_shape_within_is_turned_about_an_axis() {
    let turned = |sketch, profiles| FeatureKind::Revolve { sketch, profiles, axis: AxisRef::Origin(OriginAxis::Y), angle: "360".into(), op: BodyOp::NewBody, targets: vec![], faces: vec![] };
    // Pappus: the area times the way of its middle
    is(made(&["ring"], turned), 32.0 * PI * 60.0 * PI, "a tube bent to a ring");
}

/// Two bars that cross, and two discs that do, taken shape by shape: alone, and together as one body.
#[test]
fn shapes_between_curves_that_cross() {
    let design = |s: Sketch2d, take: &dyn Fn(&construct_model::sketch::profile::Region) -> bool| {
        let profiles: Vec<String> = s.shapes().picks().filter(|r| take(r)).map(|r| r.key.clone()).collect();
        let mut d = Document::new("x");
        let sketch = Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }.apply(&mut d).unwrap().feature.unwrap();
        Command::AddFeature { name: None, kind: up(sketch, profiles.clone()), index: None }.apply(&mut d).unwrap();
        let s = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(&d);
        let mut v = vec![];
        for b in &s.bodies {
            assert!(b.problems.is_empty(), "{profiles:?}: {:?}", b.problems);
            let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind else { panic!() };
            v.push(m.volume);
        }
        (profiles.len(), (v, s.status.values().flat_map(|s| s.errors.clone()).collect::<Vec<_>>()))
    };
    let mut cross = Sketch2d::default();
    cross.add_rectangle([0.0, 8.0], [30.0, 14.0]);
    cross.add_rectangle([10.0, 0.0], [18.0, 25.0]);
    let (n, got) = design(cross.clone(), &|_| true);
    assert_eq!(n, 5);
    is(got, 5.0 * (180.0 + 200.0 - 48.0), "a cross");
    let (n, got) = design(cross, &|r| (r.area - 48.0).abs() < 1e-9);
    assert_eq!(n, 1);
    is(got, 240.0, "its middle");

    let mut discs = Sketch2d::default();
    discs.add_circle([0.0, 0.0], 5.0);
    discs.add_circle([6.0, 0.0], 5.0);
    let lens = 50.0 * (0.6f64).acos() - 24.0;
    let (n, got) = design(discs.clone(), &|r| r.area < 30.0);
    assert_eq!(n, 1);
    is(got, 5.0 * lens, "the lens");
    let (n, got) = design(discs.clone(), &|r| r.area > 30.0);
    assert_eq!(n, 2);
    is(got, 10.0 * (25.0 * PI - lens), "both moons");
    let (n, got) = design(discs, &|_| true);
    assert_eq!(n, 3);
    is(got, 5.0 * (50.0 * PI - lens), "all three");

    // a plate with a line across, which made no profile at all
    let mut plate = Sketch2d::default();
    plate.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    plate.add_line_xy([0.0, 0.0], [40.0, 20.0]);
    let (n, got) = design(plate.clone(), &|r| r.centroid[0] > 20.0);
    assert_eq!(n, 1);
    is(got, 2000.0, "a half");
    let (n, got) = design(plate, &|_| true);
    assert_eq!(n, 2);
    is(got, 4000.0, "both halves");
}
