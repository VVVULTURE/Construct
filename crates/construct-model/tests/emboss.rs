//! Sketch profiles raised on faces and sunk into them, against volumes worked out by hand.

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use std::f64::consts::PI;

struct Part {
    eng: Engine,
    doc: Document,
    h: History,
    body: BodyId,
    wrap: bool,
}

impl Part {
    fn new(kind: PrimitiveKind) -> Part {
        let eng = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        let mut p = Part { eng, doc: Document::new("emboss"), h: History::new(), body: BodyId(FeatureId(0), 0), wrap: false };
        p.body = BodyId(p.put(kind, [0.0; 3], BodyOp::NewBody), 0);
        p
    }
    fn add(&mut self, kind: FeatureKind) -> FeatureId {
        self.h.apply(&mut self.doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    }
    fn put(&mut self, kind: PrimitiveKind, at: [f64; 3], op: BodyOp) -> FeatureId {
        self.add(FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(|v| v.to_string()), op, targets: vec![] })
    }
    fn scene(&mut self) -> Scene {
        self.eng.recompute(&self.doc)
    }
    /// The faces whose meshes come nearest to the points.
    fn faces(&mut self, at: &[[f32; 3]]) -> Vec<FaceRef> {
        let s = self.scene();
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let b = s.body(self.body).unwrap();
        let m = &b.mesh;
        at.iter()
            .map(|p| {
                let mid = |t: &[u32]| (0..3).map(|k| (t.iter().map(|i| m.positions[*i as usize][k]).sum::<f32>() / 3.0 - p[k]).powi(2)).sum::<f32>();
                let k = m.indices.chunks(3).enumerate().min_by(|a, b| mid(a.1).total_cmp(&mid(b.1))).unwrap().0;
                FaceRef { body: self.body, name: b.face_names[m.tri_face[k] as usize].clone(), hint: None }
            })
            .collect()
    }
    fn sketch(&mut self, plane: OriginPlane, offset: f64, draw: impl Fn(&mut Sketch2d)) -> FeatureId {
        let mut sketch = Sketch2d::default();
        draw(&mut sketch);
        let plane = self.add(FeatureKind::ConstructionPlane { base: PlaneRef::Origin(plane), offset: offset.to_string() });
        self.add(FeatureKind::Sketch { plane: PlaneRef::Construction(plane), sketch, projected: vec![] })
    }
    /// How much an emboss adds.
    fn emboss(&mut self, sketch: FeatureId, faces: Vec<FaceRef>, depth: &str, flip: bool, shift: [&str; 2], turn: &str) -> Result<f64, String> {
        let before = volume(&self.scene(), self.body);
        let f = self.add(FeatureKind::Emboss { sketch, profiles: vec![], faces, depth: depth.into(), flip, shift: shift.map(String::from), turn: turn.into(), wrap: self.wrap });
        let s = self.scene();
        match s.errors() {
            0 => Ok(volume(&s, self.body) - before),
            _ => Err(s.status[&f].errors.join("; ")),
        }
    }
}

fn volume(s: &Scene, id: BodyId) -> f64 {
    match &s.body(id).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
        _ => panic!("not a solid"),
    }
}

fn mm(v: f64) -> String {
    v.to_string()
}

fn near(got: Result<f64, String>, want: f64) {
    assert!(got.as_ref().is_ok_and(|g| (g - want).abs() < 2e-3), "{got:?}, not {want}");
}

fn refused(got: Result<f64, String>, why: &str) {
    assert!(got.as_ref().is_err_and(|e| e.contains(why)), "{got:?}, not {why}");
}

/// A cylinder of 20 about z, from 0 to 40, and rectangles before its side.
fn round(draw: impl Fn(&mut Sketch2d)) -> (Part, FeatureId, Vec<FaceRef>) {
    let mut p = Part::new(PrimitiveKind::Cylinder { radius: mm(20.0), height: mm(40.0) });
    let faces = p.faces(&[[0.0, -20.0, 20.0]]);
    // the plane's normal is -y: it stands at y = -30 and looks away from the cylinder
    let s = p.sketch(OriginPlane::XZ, 30.0, draw);
    (p, s, faces)
}

/// Between a cylinder of `r` and one of `r + d`, over x from `a` to `b`, `l` long.
fn on_round(r: f64, d: f64, a: f64, b: f64, l: f64) -> f64 {
    let area = |r: f64, x: f64| (x * (r * r - x * x).sqrt() + r * r * (x / r).asin()) / 2.0;
    l * (area(r + d, b) - area(r + d, a) - area(r, b) + area(r, a))
}

#[test]
fn a_round_side() {
    let rect = |s: &mut Sketch2d| {
        s.add_rectangle([-5.0, 15.0], [5.0, 25.0]);
    };
    // the other side of the cylinder, behind the first, stays as it is
    let (mut p, s, f) = round(rect);
    near(p.emboss(s, f, "1", true, [""; 2], ""), on_round(20.0, 1.0, -5.0, 5.0, 10.0));
    let (mut p, s, f) = round(rect);
    near(p.emboss(s, f, "-1", true, [""; 2], ""), on_round(20.0, -1.0, -5.0, 5.0, 10.0));
    let (mut p, s, f) = round(rect);
    refused(p.emboss(s, f, "1", false, [""; 2], ""), "does not meet");
    let (mut p, s, f) = round(rect);
    refused(p.emboss(s, f, "0", true, [""; 2], ""), "zero");
    // two profiles, one with a hole in it
    let (mut p, s, f) = round(|s| {
        s.add_rectangle([-10.0, 5.0], [-2.0, 11.0]);
        s.add_rectangle([1.0, 20.0], [13.0, 32.0]);
        s.add_rectangle([4.0, 23.0], [7.0, 30.0]);
    });
    let hole = s;
    let keys: Vec<String> = p.scene().sketches[&hole].regions.iter().filter(|r| (r.area - 21.0).abs() > 1e-6).map(|r| r.key.clone()).collect();
    assert_eq!(keys.len(), 2);
    let before = volume(&p.scene(), p.body);
    p.add(FeatureKind::Emboss { sketch: s, profiles: keys, faces: f, depth: mm(0.5), flip: true, shift: Default::default(), turn: String::new(), wrap: false });
    let sc = p.scene();
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let want = on_round(20.0, 0.5, -10.0, -2.0, 6.0) + on_round(20.0, 0.5, 1.0, 13.0, 12.0) - on_round(20.0, 0.5, 4.0, 7.0, 7.0);
    near(Ok(volume(&sc, p.body) - before), want);
}

#[test]
fn moved_and_turned() {
    // 10 wide and 4 high; turned a quarter about its middle, 4 wide and 10 high
    let rect = |s: &mut Sketch2d| {
        s.add_rectangle([1.0, 18.0], [11.0, 22.0]);
    };
    let (mut p, s, f) = round(rect);
    near(p.emboss(s, f, "1", true, [""; 2], ""), on_round(20.0, 1.0, 1.0, 11.0, 4.0));
    let (mut p, s, f) = round(rect);
    near(p.emboss(s, f, "1", true, [""; 2], "90 deg"), on_round(20.0, 1.0, 4.0, 8.0, 10.0));
    let (mut p, s, f) = round(rect);
    near(p.emboss(s, f, "1", true, ["-6", "3"], ""), on_round(20.0, 1.0, -5.0, 5.0, 4.0));
    let (mut p, s, f) = round(rect);
    near(p.emboss(s, f, "1", true, ["2", ""], "90 deg"), on_round(20.0, 1.0, 6.0, 10.0, 10.0));
}

#[test]
fn past_the_side_is_refused() {
    let (mut p, s, f) = round(|s| {
        s.add_rectangle([10.0, 15.0], [25.0, 25.0]);
    });
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "twice");
    let (mut p, s, f) = round(|s| {
        s.add_rectangle([30.0, 15.0], [40.0, 25.0]);
    });
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "does not meet");
    // the plane cuts through the side where the profile is
    let mut p = Part::new(PrimitiveKind::Cylinder { radius: mm(20.0), height: mm(40.0) });
    let f = p.faces(&[[0.0, -20.0, 20.0]]);
    let s = p.sketch(OriginPlane::XZ, 15.0, |s| {
        s.add_rectangle([8.0, 15.0], [18.0, 25.0]);
    });
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "in front");
}

#[test]
fn flat_faces() {
    // on the sketch's own plane, both ways and whichever way it looks
    for (depth, flip) in [("2", true), ("2", false), ("-2", true), ("-2", false)] {
        let mut p = Part::new(PrimitiveKind::Box { x: mm(40.0), y: mm(20.0), z: mm(10.0) });
        let f = p.faces(&[[20.0, 10.0, 10.0]]);
        let s = p.sketch(OriginPlane::XY, 10.0, |s| {
            s.add_circle([20.0, 10.0], 4.0);
        });
        near(p.emboss(s, f, depth, flip, [""; 2], ""), PI * 16.0 * depth.parse::<f64>().unwrap());
        let s = p.scene();
        let SceneBodyKind::Solid { .. } = &s.body(p.body).unwrap().kind else { panic!() };
    }
    // all through it
    let mut p = Part::new(PrimitiveKind::Box { x: mm(40.0), y: mm(20.0), z: mm(10.0) });
    let f = p.faces(&[[20.0, 10.0, 10.0]]);
    let s = p.sketch(OriginPlane::XY, 15.0, |s| {
        s.add_rectangle([15.0, -5.0], [25.0, 25.0]);
    });
    refused(p.emboss(s, f, "-10", true, [""; 2], ""), "apart");
}

#[test]
fn a_step_and_two_bodies() {
    // tops at 10 and 20; the profile lies over both
    let step = || {
        let mut p = Part::new(PrimitiveKind::Box { x: mm(40.0), y: mm(20.0), z: mm(10.0) });
        p.put(PrimitiveKind::Box { x: mm(20.0), y: mm(20.0), z: mm(10.0) }, [0.0, 0.0, 10.0], BodyOp::Join);
        let f = p.faces(&[[10.0, 10.0, 20.0], [30.0, 10.0, 10.0]]);
        let s = p.sketch(OriginPlane::XY, 30.0, |s| {
            s.add_rectangle([15.0, 5.0], [27.0, 15.0]);
        });
        (p, s, f)
    };
    let (mut p, s, f) = step();
    near(p.emboss(s, f, "1", true, [""; 2], ""), 120.0);
    let (mut p, s, f) = step();
    near(p.emboss(s, f, "-1", true, [""; 2], ""), -120.0);
    // only the lower
    let (mut p, s, f) = step();
    near(p.emboss(s, f[1..].to_vec(), "1", true, [""; 2], ""), 70.0);
    let (mut p, s, mut f) = step();
    f[1].body = BodyId(p.put(PrimitiveKind::Sphere { radius: mm(3.0) }, [90.0, 0.0, 0.0], BodyOp::NewBody), 0);
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "one body");
}

#[test]
fn a_ball_and_a_cone() {
    for d in [1.0, -1.0] {
        let mut p = Part::new(PrimitiveKind::Sphere { radius: mm(20.0) });
        let f = p.faces(&[[0.0, 0.0, 20.0]]);
        let s = p.sketch(OriginPlane::XY, 30.0, |s| {
            s.add_circle([0.0, 0.0], 6.0);
        });
        let cap = |r: f64| (r.powi(3) - (r * r - 36.0).powf(1.5)) * 2.0 / 3.0 * PI;
        near(p.emboss(s, f, &mm(d), true, [""; 2], ""), cap(20.0 + d) - cap(20.0));
        // from 20 to 10 over 20: seen from above, a skin d thick is d sqrt(5) high
        let mut p = Part::new(PrimitiveKind::Cone { r1: mm(20.0), r2: mm(10.0), height: mm(20.0) });
        let f = p.faces(&[[15.0, 0.0, 10.0]]);
        let s = p.sketch(OriginPlane::XY, 30.0, |s| {
            s.add_circle([15.0, 0.0], 2.0);
        });
        near(p.emboss(s, f, &mm(d), true, [""; 2], ""), d * 5f64.sqrt() * PI * 4.0);
    }
}

#[test]
fn kept_in_the_file_and_undone() {
    let (mut p, s, f) = round(|s| {
        s.add_rectangle([-5.0, 15.0], [5.0, 25.0]);
    });
    let kind = FeatureKind::Emboss { sketch: s, profiles: vec![], faces: f, depth: "deep".into(), flip: true, shift: ["deep".into(), String::new()], turn: "10 deg".into(), wrap: false };
    assert!(p.h.apply(&mut p.doc, &Command::AddFeature { name: None, kind: FeatureKind::Emboss { sketch: p.body.0, profiles: vec![], faces: vec![], depth: mm(1.0), flip: false, shift: Default::default(), turn: String::new(), wrap: false }, index: None }).is_err());
    p.h.apply(&mut p.doc, &Command::SetParam { name: "deep".into(), expr: "1 mm".into(), comment: String::new() }).unwrap();
    let before = serde_json::to_string(&p.doc.features).unwrap();
    p.add(kind.clone());
    let text = serde_json::to_string(&kind).unwrap();
    assert_eq!(serde_json::from_str::<FeatureKind>(&text).unwrap(), kind);
    // a renamed parameter is renamed here too
    p.h.apply(&mut p.doc, &Command::RenameParam { from: "deep".into(), to: "sunk".into() }).unwrap();
    let FeatureKind::Emboss { depth, shift, .. } = &p.doc.features.last().unwrap().kind else { panic!() };
    assert_eq!((depth.as_str(), shift[0].as_str()), ("sunk", "sunk"));
    assert_eq!(p.scene().errors(), 0);
    p.h.undo(&mut p.doc);
    p.h.undo(&mut p.doc);
    assert_eq!(serde_json::to_string(&p.doc.features).unwrap(), before);
}

/// Laid round the side in its true size: a skin from r to r + d over an area A of the sketch holds
/// A ((r + d)^2 - r^2) / 2r, wherever it lies and however it is turned.
#[test]
fn wrapped_round_a_side() {
    let skin = |a: f64, d: f64| a * ((20.0 + d).powi(2) - 400.0) / 40.0;
    let bar = |s: &mut Sketch2d| {
        s.add_rectangle([-40.0, 15.0], [40.0, 25.0]);
    };
    // 80 wide goes 229 degrees round a post 40 wide; straight on that is refused
    let (mut p, s, f) = round(bar);
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "twice");
    for (d, shift, turn) in [("1", [""; 2], ""), ("-1", [""; 2], ""), ("0.5", ["7", "-3"], ""), ("-2", ["", ""], "8 deg")] {
        let (mut p, s, f) = round(bar);
        p.wrap = true;
        near(p.emboss(s, f, d, true, shift, turn), skin(800.0, d.parse().unwrap()));
        let s = p.scene();
        assert!(s.body(p.body).unwrap().problems.is_empty(), "{:?}", s.body(p.body).unwrap().problems);
    }
    // round ones
    let (mut p, s, f) = round(|s| {
        s.add_circle([-14.0, 20.0], 9.0);
        s.add_circle([12.0, 20.0], 5.0);
    });
    p.wrap = true;
    near(p.emboss(s, f, "1.5", true, [""; 2], ""), skin(PI * 106.0, 1.5));
    // in a hole, seen from its middle: towards the axis is out of the wall
    for d in [1.0, -1.0] {
        let mut p = Part::new(PrimitiveKind::Box { x: mm(60.0), y: mm(60.0), z: mm(40.0) });
        p.put(PrimitiveKind::Cylinder { radius: mm(20.0), height: mm(40.0) }, [30.0, 30.0, 0.0], BodyOp::Cut);
        let f = p.faces(&[[30.0, 10.0, 20.0]]);
        let s = p.sketch(OriginPlane::XZ, -30.0, |s| {
            s.add_rectangle([10.0, 15.0], [50.0, 25.0]);
        });
        p.wrap = true;
        near(p.emboss(s, f, &mm(d), false, [""; 2], ""), -skin(400.0, -d));
    }
}

/// What runs past the end of the face ends with the face, raised or sunk in.
#[test]
fn wrapped_past_the_end() {
    for d in [1.0, -1.0] {
        let (mut p, s, f) = round(|s| {
            s.add_rectangle([-30.0, 30.0], [30.0, 50.0]);
        });
        p.wrap = true;
        near(p.emboss(s, f, &mm(d), true, [""; 2], ""), 600.0 * ((20.0 + d).powi(2) - 400.0) / 40.0);
        assert_eq!(p.scene().body(p.body).unwrap().mesh.positions.iter().map(|q| q[2]).fold(0.0, f32::max), 40.0);
    }
}

#[test]
fn what_cannot_be_wrapped_is_refused() {
    let (mut p, s, f) = round(|s| {
        s.add_rectangle([-70.0, 15.0], [70.0, 25.0]);
    });
    p.wrap = true;
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "round the back");
    let mut p = Part::new(PrimitiveKind::Cylinder { radius: mm(20.0), height: mm(40.0) });
    p.wrap = true;
    let f = p.faces(&[[0.0, -20.0, 20.0]]);
    let top = p.faces(&[[0.0, 0.0, 40.0]]);
    let s = p.sketch(OriginPlane::XY, 50.0, |s| {
        s.add_circle([0.0, 0.0], 4.0);
    });
    refused(p.emboss(s, f, "1", true, [""; 2], ""), "along its axis");
    p.doc.features.pop();
    refused(p.emboss(s, top, "1", true, [""; 2], ""), "only a round face");
}

/// Over the seam between a flat top and the round beside it: raised and sunk in on both alike. With only one of the two, only
/// that one gets it; and one more face than is needed changes nothing.
#[test]
fn from_a_flat_face_on_to_a_round_one() {
    let part = || {
        let mut p = Part::new(PrimitiveKind::Box { x: mm(40.0), y: mm(20.0), z: mm(20.0) });
        let s = p.scene();
        let b = s.body(p.body).unwrap();
        let on = |q: &[f32; 3]| (q[0] - 40.0).abs() < 1e-4 && (q[2] - 20.0).abs() < 1e-4;
        let i = b.mesh.edges.iter().position(|e| e.1.iter().all(on)).unwrap();
        let edge = EdgeRef { body: p.body, name: b.edge_names[i].clone(), hint: None };
        p.add(FeatureKind::Fillet { edges: vec![edge], radius: mm(8.0), radius_end: String::new(), how: Default::default() });
        // its middle is at x = 32, z = 12
        let faces = p.faces(&[[10.0, 10.0, 20.0], [37.7, 10.0, 17.7], [40.0, 10.0, 5.0]]);
        let sk = p.sketch(OriginPlane::XY, 30.0, |s| {
            s.add_rectangle([25.0, 5.0], [36.0, 15.0]);
        });
        (p, sk, faces)
    };
    let round = |d: f64| on_round(8.0, d, 0.0, 4.0, 10.0);
    for depth in [1.0, -1.0] {
        let (mut p, s, f) = part();
        near(p.emboss(s, f[..2].to_vec(), &mm(depth), true, [""; 2], ""), 70.0 * depth + round(depth));
        let (mut p, s, f) = part();
        near(p.emboss(s, f, &mm(depth), true, [""; 2], ""), 70.0 * depth + round(depth));
    }
    // all of it on the flat part, moved there: the round beside it is chosen as well, and gets nothing
    let (mut p, s, f) = part();
    near(p.emboss(s, f[..2].to_vec(), "1", true, ["-10", ""], ""), 110.0);
}
