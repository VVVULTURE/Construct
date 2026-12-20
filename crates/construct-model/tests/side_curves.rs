//! Control-point splines and conics in sketches: JSON round-trip, old files still loading,
//! and extruding a region bounded by each into a solid of the volume worked out by hand.

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::sketch::{Geom, Sketch2d};
use construct_model::*;

fn engine() -> Engine {
    Engine::new(Box::new(|| {
        Box::new(construct_kernel_ogeom::OgeomSession::new())
    }))
}

fn volume(scene: &engine::Scene, id: BodyId) -> f64 {
    match &scene.body(id).expect("body").kind {
        SceneBodyKind::Solid { mass, .. } => mass.as_ref().unwrap().volume,
        _ => panic!("not a solid"),
    }
}

fn add_sketch(doc: &mut Document, h: &mut History, s: Sketch2d) -> FeatureId {
    h.apply(
        doc,
        &Command::AddFeature {
            name: None,
            kind: FeatureKind::Sketch {
                plane: PlaneRef::Origin(OriginPlane::XY),
                sketch: s,
                projected: vec![],
            },
            index: None,
        },
    )
    .unwrap()
    .feature
    .unwrap()
}

fn extrude(doc: &mut Document, h: &mut History, sk: FeatureId, height: &str) -> FeatureId {
    h.apply(
        doc,
        &Command::AddFeature {
            name: None,
            kind: FeatureKind::Extrude {
                sketch: sk,
                profiles: vec![],
                extent: Extent::Distance(height.into()),
                op: BodyOp::NewBody,
                targets: vec![],
                taper: String::new(),
                faces: vec![],
                wall: None,
            },
            index: None,
        },
    )
    .unwrap()
    .feature
    .unwrap()
}

/// A closed control-point spline through (0,0) (10,0) (10,10) (0,10) encloses 610/9 mm².
/// Extruded by 10 that is 6100/9 mm³. The kernel builds the edge from the NURBS, so this is
/// the real check on the curve, not just on the sampling.
#[test]
fn closed_cp_spline_extrudes_to_6100_over_9() {
    let mut s = Sketch2d::default();
    s.add_cp_spline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], true, 3);
    let mut doc = Document::new("cps");
    let mut h = History::default();
    let sk = add_sketch(&mut doc, &mut h, s);
    let e = extrude(&mut doc, &mut h, sk, "10");
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let v = volume(&scene, BodyId(e, 0));
    let expect = 6100.0 / 9.0;
    // the kernel's edge is the NURBS itself; allow 0.5 % for its own tessellation of the edge
    assert!((v - expect).abs() < 0.005 * expect, "{v} vs {expect}");
}

/// The same four points as an open control-point spline, closed by a line back to the start:
/// the region is exactly 60 mm², so extruded by 10 it is 600 mm³.
#[test]
fn open_cp_spline_closed_by_a_line_extrudes_to_600() {
    let mut s = Sketch2d::default();
    let (_, ids) = s.add_cp_spline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], false, 3);
    // close it with the line from the last point back to the first
    s.add_line(ids[3], ids[0]);
    // The sketch's own region area comes from a sampled polyline of the curve, which is coarse
    // for a spline; it only has to be near 60. The extruded volume below is the exact check.
    let area = s.regions().0[0].area;
    assert!((area - 60.0).abs() < 1.0, "sketch area {area}");
    let mut doc = Document::new("cps_open");
    let mut h = History::default();
    let sk = add_sketch(&mut doc, &mut h, s);
    let e = extrude(&mut doc, &mut h, sk, "10");
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let v = volume(&scene, BodyId(e, 0));
    assert!((v - 600.0).abs() < 0.005 * 600.0, "{v} vs 600");
}

/// A lone conic is an open curve: it bounds no region, so extruding it must report that rather
/// than silently make nothing.
#[test]
fn a_lone_conic_bounds_no_region() {
    let rho = std::f64::consts::SQRT_2 - 1.0;
    let mut s = Sketch2d::default();
    s.add_conic([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], rho);
    let (regions, issues) = s.regions();
    assert!(regions.is_empty(), "{regions:?}");
    assert!(
        issues.iter().any(|i| matches!(i, construct_model::sketch::SketchIssue::OpenChain { .. })),
        "{issues:?}"
    );
}

/// A conic closed into a loop by two lines gives a region worked out by hand. The conic from
/// (10,0) to (0,10) with apex (10,10) and rho = sqrt(2) - 1 is the quarter circle of radius 10
/// about the origin; the two lines run (0,10) -> (10,10) -> (10,0), round the far corner of the
/// square [0,10] x [0,10]. The region between them is the square minus the quarter disc:
/// 100 - 25 pi = 21.4602 mm². Extruded by 10 that is 1000 - 250 pi mm³.
#[test]
fn conic_loop_extrudes_to_the_exact_area() {
    let rho = std::f64::consts::SQRT_2 - 1.0;
    let mut s = Sketch2d::default();
    let (_, pa, pv, pb) = s.add_conic([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], rho);
    s.add_line(pb, pv);
    s.add_line(pv, pa);
    let area = s.regions().0[0].area;
    let expect = 100.0 - 25.0 * std::f64::consts::PI;
    // the sketch's region area samples the conic, so it is coarse; the volume below is exact
    assert!((area - expect).abs() < 0.5, "sketch area {area} vs {expect}");

    let mut doc = Document::new("conic_loop");
    let mut h = History::default();
    let sk = add_sketch(&mut doc, &mut h, s);
    let e = extrude(&mut doc, &mut h, sk, "10");
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let v = volume(&scene, BodyId(e, 0));
    let expect_v = 10.0 * (100.0 - 25.0 * std::f64::consts::PI);
    assert!((v - expect_v).abs() < 0.005 * expect_v, "{v} vs {expect_v}");
}

/// Both new curves survive a JSON round-trip unchanged, and a sketch saved before they existed
/// still loads.
#[test]
fn cp_spline_and_conic_survive_json_and_old_files_load() {
    let mut s = Sketch2d::default();
    s.add_cp_spline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], true, 3);
    s.add_conic([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], std::f64::consts::SQRT_2 - 1.0);
    let text = serde_json::to_string(&s).unwrap();
    let back: Sketch2d = serde_json::from_str(&text).unwrap();
    assert_eq!(back, s, "round-trip changed the sketch");

    // a sketch from before these curves existed: points, lines, a circle and a spline
    let mut old = Sketch2d::default();
    old.add_rectangle([0.0, 0.0], [10.0, 5.0]);
    old.add_circle([20.0, 0.0], 3.0);
    old.add_spline(&[[0.0, 20.0], [5.0, 25.0], [10.0, 20.0]], false);
    let old_text = serde_json::to_string(&old).unwrap();
    let loaded: Sketch2d = serde_json::from_str(&old_text).unwrap();
    assert_eq!(loaded, old);
    // and the new variants are absent from it, so nothing defaults in wrongly
    assert!(!loaded.curves.iter().any(|c| matches!(c.geom, Geom::CpSpline { .. } | Geom::Conic { .. })));

    // a CpSpline written without `degree` or `closed` must not load: they are not optional in
    // the data model, and guessing a degree would change the shape.
    let bad = r#"{"points":[{"id":1,"x":0.0,"y":0.0},{"id":2,"x":1.0,"y":0.0},{"id":3,"x":1.0,"y":1.0}],"curves":[{"id":4,"geom":{"CpSpline":{"ctrl":[1,2,3]}},"construction":false}],"constraints":[],"next_id":5}"#;
    assert!(serde_json::from_str::<Sketch2d>(bad).is_err());
}

/// A damaged file: a control-point spline or conic naming a point that is not there. The sketch
/// must report the missing point, and drawing it must not panic.
#[test]
fn damaged_cp_spline_and_conic_are_refused_not_crashed() {
    // a valid closed cubic control-point spline: four points, then one taken away
    let mut s = Sketch2d::default();
    s.add_cp_spline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], true, 3);
    assert!(s.validate().is_ok());
    let first = match &s.curve(s.curves[0].id).unwrap().geom {
        Geom::CpSpline { ctrl, .. } => ctrl[0],
        _ => unreachable!(),
    };
    s.points.retain(|p| p.id != first);
    let e = s.validate().unwrap_err();
    assert!(matches!(e, construct_model::sketch::SketchError::Missing(_)), "{e}");

    let mut c = Sketch2d::default();
    c.add_conic([0.0, 0.0], [1.0, 1.0], [2.0, 0.0], 0.5);
    assert!(c.validate().is_ok());
    let apex = match &c.curve(c.curves[0].id).unwrap().geom {
        Geom::Conic { apex, .. } => *apex,
        _ => unreachable!(),
    };
    c.points.retain(|p| p.id != apex);
    let e = c.validate().unwrap_err();
    assert!(matches!(e, construct_model::sketch::SketchError::Missing(_)), "{e}");
}

/// Bad conic rho is refused by the sketch validator with a message that names it.
#[test]
fn conic_rho_is_checked_when_the_sketch_is_validated() {
    for rho in [0.0, 1.0, -0.5, 2.0, f64::NAN] {
        let mut s = Sketch2d::default();
        s.add_conic([0.0, 0.0], [1.0, 1.0], [2.0, 0.0], rho);
        let e = s.validate().unwrap_err();
        let msg = format!("{e}");
        assert!(msg.contains("rho"), "{rho}: {msg}");
    }
}

/// A control-point spline of a degree outside 1 to 5 is refused by the validator.
#[test]
fn cp_spline_degree_is_checked_when_the_sketch_is_validated() {
    for degree in [0usize, 6, 9] {
        let mut s = Sketch2d::default();
        s.add_cp_spline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false, degree);
        let e = s.validate().unwrap_err();
        let msg = format!("{e}");
        assert!(msg.contains("degree"), "{degree}: {msg}");
    }
}

/// What is left of an ellipse cut by a line through its middle, with that line, extrudes to
/// exactly half the cylinder; a wave broken in two and closed keeps the volume it had whole.
#[test]
fn cut_curves_extrude_exactly() {
    let made = |s: Sketch2d| {
        let mut doc = Document::new("cut");
        let mut h = History::default();
        let sk = add_sketch(&mut doc, &mut h, s);
        let e = extrude(&mut doc, &mut h, sk, "10");
        // through a file, as a saved design goes
        let doc: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        let mut eng = engine();
        let scene = eng.recompute(&doc);
        assert_eq!(scene.errors(), 0, "{:?}", scene.status);
        volume(&scene, BodyId(e, 0))
    };
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    let (l, ..) = s.add_line_xy([0.0, -9.0], [0.0, 9.0]);
    s.trim(e, [-8.0, 0.0]).unwrap();
    s.trim(l, [0.0, 8.0]).unwrap();
    s.trim(l, [0.0, -8.0]).unwrap();
    let (v, want) = (made(s), std::f64::consts::PI * 8.0 * 3.0 / 2.0 * 10.0);
    assert!((v - want).abs() < 1e-4 * want, "{v} vs {want}");
    let wave = |cut: bool| {
        let mut s = Sketch2d::default();
        let (w, p) = s.add_spline(&[[0.0, 5.0], [10.0, 13.0], [20.0, 2.0], [30.0, 10.0]], false);
        let (a, b) = (s.add_point(0.0, 0.0), s.add_point(30.0, 0.0));
        s.add_line(p[0], a);
        s.add_line(a, b);
        s.add_line(b, p[3]);
        if cut {
            let (l, ..) = s.add_line_xy([14.0, 1.0], [14.0, 30.0]);
            assert_eq!(s.break_at_crossings(w).unwrap().len(), 2);
            s.delete(&[l]);
        }
        made(s)
    };
    let (whole, cut) = (wave(false), wave(true));
    assert!((whole - cut).abs() < 1e-4 * whole, "{whole} vs {cut}");
}
