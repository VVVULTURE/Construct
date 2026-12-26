//! Replace Face beside a round: by rules 2 (`ROUNDS_STAY`) the round goes along whole. Before, the face was pulled a
//! millimetre past its new level and cut off there, and the round with it: a small one was gone, of a large one a stump was
//! left. Steps made under older rules keep that shape and say so.

use construct_model::command::Command;
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use std::f64::consts::FRAC_PI_4;

fn add(d: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(d).unwrap().feature.unwrap()
}

/// A block 20 x 20 x 10, some of its top edges rounded, and its top put on a plane.
fn raised(rounded: &[&str], r: f64, def: impl FnOnce(&mut Document) -> FeatureKind) -> Document {
    let mut d = Document::new("x");
    let kind = PrimitiveKind::Box { x: "20".into(), y: "20".into(), z: "10".into() };
    let b = add(&mut d, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0"; 3].map(String::from), op: BodyOp::NewBody, targets: vec![] });
    let body = BodyId(b, 0);
    if !rounded.is_empty() {
        let edges = rounded.iter().map(|s| EdgeRef { body, name: if *s < "+z" { format!("{b}:{s}&{b}:+z") } else { format!("{b}:+z&{b}:{s}") }, hint: None }).collect();
        add(&mut d, FeatureKind::Fillet { edges, radius: r.to_string(), radius_end: String::new(), how: Default::default() });
    }
    let kind = def(&mut d);
    let p = add(&mut d, kind);
    add(&mut d, FeatureKind::ReplaceFace { face: FaceRef { body, name: format!("{b}:+z"), hint: None }, with: SplitTool::Plane(PlaneRef::Construction(p)), also: vec![] });
    d
}

fn level(z: f64) -> impl FnOnce(&mut Document) -> FeatureKind {
    move |_| FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: z.to_string() }
}

/// The volume, the number of faces, and what the last step says.
fn out(d: &Document) -> (f64, usize, Vec<String>) {
    let s = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(d);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies[0].kind else { panic!() };
    (m.volume, s.bodies[0].face_names.len(), s.status[&d.features.last().unwrap().id].warnings.clone())
}

fn old(d: &Document, rules: u32) -> Document {
    let mut d = d.clone();
    d.features.last_mut().unwrap().rules = rules;
    d
}

#[test]
fn a_round_beside_a_raised_face_goes_along_whole() {
    // what the old way made is what 0.1.0.253 made
    for (r, up, was) in [(0.7, 0.1, 4040.0), (0.7, 0.8, 4320.0), (2.0, 0.8, 4318.264545), (4.0, 0.8, 4295.062534)] {
        let d = raised(&["-y"], r, level(10.0 + up));
        let (v, faces, said) = out(&d);
        let want = 400.0 * (10.0 + up) - (1.0 - FRAC_PI_4) * r * r * 20.0;
        assert!((v - want).abs() < 1e-6 && faces == 7 && said.is_empty(), "{r} {up}: {v} for {want}, {said:?}");
        for rules in [0, NO_MARKS] {
            let (v, _, said) = out(&Document::from_json(&old(&d, rules).to_json()).unwrap());
            assert!((v - was).abs() < 1e-3, "{r} {up}: {v} for {was}");
            assert!(said.len() == 1 && said[0].contains("cut off at its new level") && said[0].contains("make it anew"), "{said:?}");
        }
    }
    // rounds all along the top, which meet in the corners
    let (v, faces, said) = out(&raised(&["-y", "+x", "+y", "-x"], 2.0, level(13.0)));
    // (each level of them is a square, drawn in by s: 80 s - 4 s^2 is gone from it)
    let want = 5200.0 - 80.0 * 4.0 * (1.0 - FRAC_PI_4) + 4.0 * 8.0 * (5.0 / 3.0 - 2.0 * FRAC_PI_4);
    assert!((v - want).abs() < 1e-3 && faces == 10 && said.is_empty(), "{v} for {want}, {faces} {said:?}");
}

#[test]
fn without_a_round_nothing_changes() {
    for (rounded, up) in [(&[][..], 0.1), (&[], 3.0), (&[], -4.0), (&["-y"], -0.4), (&["-y"], -3.0)] {
        let d = raised(rounded, 2.0, level(10.0 + up));
        let (new, was) = (out(&d), out(&old(&d, NO_MARKS)));
        assert!(new.0.to_bits() == was.0.to_bits() && new.1 == was.1 && new.2.is_empty() && was.2.is_empty(), "{new:?} {was:?}");
    }
}

/// On a slanted plane the round cannot go along; it is cut off as before, by either rules, and that is said.
#[test]
fn on_a_slanted_plane_the_round_is_cut_off_and_that_is_said() {
    let slanted = |_: &mut Document| {
        let at = |p: [&str; 3]| p.map(String::from);
        FeatureKind::ConstructionPlaneBy { def: PlaneDef::ThreePoints(at(["0", "0", "11"]), at(["20", "0", "13"]), at(["0", "20", "11"])) }
    };
    for (rounded, says) in [(&["-y"][..], true), (&[], false)] {
        let d = raised(rounded, 2.0, slanted);
        for d in [d.clone(), old(&d, NO_MARKS)] {
            let (v, _, said) = out(&d);
            assert!(v > 4700.0 && v <= 4800.0 + 1e-6, "{v}");
            assert_eq!(said.iter().filter(|w| w.contains("slanted")).count(), usize::from(says), "{said:?}");
        }
    }
}

/// Only steps the new rules say something of carry their number: versions that know the rules up to 1 refuse those, and
/// still open all other designs. Those that know no rules refuse it by its format, 4.
#[test]
fn only_such_a_step_asks_for_a_newer_version() {
    let d = raised(&["-y"], 2.0, level(11.0));
    assert_eq!(d.features.iter().map(|f| f.rules).collect::<Vec<_>>(), [NO_MARKS, NO_MARKS, NO_MARKS, ROUNDS_STAY]);
    assert_eq!(d.format_needed(), 4);
    let back = Document::from_json(&d.to_json()).unwrap();
    assert_eq!(back.features.last().unwrap().rules, ROUNDS_STAY);
    // an edit leaves a step under the rules it has
    let mut was = old(&d, NO_MARKS);
    let last = was.features.last().unwrap().clone();
    Command::EditFeature { id: last.id, kind: last.kind }.apply(&mut was).unwrap();
    assert_eq!(was.features.last().unwrap().rules, NO_MARKS);
}
