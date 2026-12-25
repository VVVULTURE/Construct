//! Lofts and sweeps against volumes and places worked out by hand.

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use std::f64::consts::PI;

struct Part {
    eng: Engine,
    doc: Document,
    h: History,
}

fn square(half: f64, first: usize, back: bool) -> Sketch2d {
    let mut p = [[-half, -half], [half, -half], [half, half], [-half, half]];
    p.rotate_left(first);
    if back {
        p.reverse();
    }
    let mut s = Sketch2d::default();
    s.add_polygon(&p);
    s
}

fn round(r: f64) -> Sketch2d {
    let mut s = Sketch2d::default();
    s.add_circle([0.0, 0.0], r);
    s
}

impl Part {
    fn new() -> Part {
        Part { eng: Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))), doc: Document::new("lofts"), h: History::new() }
    }
    fn add(&mut self, kind: FeatureKind) -> FeatureId {
        self.h.apply(&mut self.doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    }
    fn on(&mut self, plane: PlaneRef, sketch: Sketch2d) -> LoftSection {
        LoftSection::of(self.add(FeatureKind::Sketch { plane, sketch, projected: vec![] }), None)
    }
    fn up(&mut self, z: f64, sketch: Sketch2d) -> LoftSection {
        let p = self.add(FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: z.to_string() });
        self.on(PlaneRef::Construction(p), sketch)
    }
    fn scene(&mut self) -> Scene {
        self.eng.recompute(&self.doc)
    }
    /// The volume of what the feature made, or why there is none.
    fn made(&mut self, f: FeatureId) -> Result<f64, String> {
        let s = self.scene();
        if s.errors() > 0 {
            return Err(s.status.values().flat_map(|f| f.errors.clone()).collect::<Vec<_>>().join("; "));
        }
        let b = s.body(BodyId(f, 0)).ok_or("no body")?;
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => Ok(m.volume),
            _ => Err("no solid".into()),
        }
    }
    fn loft(&mut self, sections: Vec<LoftSection>, ruled: bool) -> Result<f64, String> {
        let f = self.add(FeatureKind::Loft { sections, ruled, way: Default::default(), op: BodyOp::NewBody, targets: vec![] });
        self.made(f)
    }
}

fn near(got: Result<f64, String>, want: f64, rel: f64, what: &str) {
    match got {
        Ok(v) => assert!((v / want - 1.0).abs() < rel, "{what}: {v} for {want}"),
        Err(e) => panic!("{what}: {e}"),
    }
}

#[test]
fn a_loft_does_not_twist_with_how_it_was_drawn() {
    for ruled in [true, false] {
        for first in 0..4 {
            for back in [false, true] {
                let mut p = Part::new();
                let a = p.up(0.0, square(5.0, 0, false));
                let b = p.up(10.0, square(10.0, first, back));
                near(p.loft(vec![a, b], ruled), 7000.0 / 3.0, 1e-9, &format!("ruled {ruled}, from corner {first}, back {back}"));
            }
        }
        // a plane that looks the other way
        let mut p = Part::new();
        let a = p.up(0.0, square(5.0, 0, false));
        let block = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "40".into(), y: "40".into(), z: "5".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-20", "-20", "10"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
        let over = p.add(block);
        let b = p.on(PlaneRef::Face(FaceRef { body: BodyId(over, 0), name: format!("{over}:-z"), hint: None }), square(10.0, 1, false));
        near(p.loft(vec![a, b], ruled), 7000.0 / 3.0, 1e-9, "onto a face from below");
    }
}

impl Part {
    fn way(&mut self, sections: Vec<LoftSection>, way: LoftWay) -> Result<(f64, BodyId), String> {
        let f = self.add(FeatureKind::Loft { sections, ruled: false, way, op: BodyOp::NewBody, targets: vec![] });
        self.made(f).map(|v| (v, BodyId(f, 0)))
    }
    /// A sketch on a plane through the origin, as a path.
    fn path(&mut self, plane: OriginPlane, draw: impl Fn(&mut Sketch2d)) -> PathRef {
        let mut s = Sketch2d::default();
        draw(&mut s);
        PathRef { sketch: self.on(PlaneRef::Origin(plane), s).sketch, curves: vec![], edges: vec![] }
    }
    fn swept(&mut self, profile: LoftSection, path: PathRef, way: SweepWay) -> Result<(f64, BodyId), String> {
        let f = self.add(FeatureKind::Sweep { sketch: profile.sketch, profiles: vec![], path, way, op: BodyOp::NewBody, targets: vec![] });
        self.made(f).map(|v| (v, BodyId(f, 0)))
    }
    /// The places of the mesh of a body.
    fn places(&mut self, b: BodyId) -> Vec<[f64; 3]> {
        self.scene().body(b).unwrap().mesh.positions.iter().map(|p| p.map(f64::from)).collect()
    }
}

fn widest(p: &[[f64; 3]], axis: usize) -> (f64, f64) {
    p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| (a.min(q[axis]), b.max(q[axis])))
}

#[test]
fn a_loft_takes_holes_along() {
    let mut p = Part::new();
    let ring = |half: f64, hole: f64, first: usize| {
        let mut s = square(half, first, first % 2 == 1);
        let mut h = [[-hole, -hole], [hole, -hole], [hole, hole], [-hole, hole]];
        h.rotate_left(3 - first);
        s.add_polygon(&h);
        s
    };
    let (a, b) = (p.up(0.0, ring(5.0, 2.0, 0)), p.up(12.0, ring(10.0, 6.0, 1)));
    let frustum = |a: f64, b: f64, h: f64| h / 3.0 * (a * a + a * b + b * b);
    near(p.loft(vec![a.clone(), b.clone()], true), frustum(10.0, 20.0, 12.0) - frustum(4.0, 12.0, 12.0), 1e-9, "a square tube");
    // two holes keep to their sides, though the second sketch has them the other way round
    let two = |s: f64, swap: bool| {
        let mut k = square(10.0 * s, 0, false);
        for x in if swap { [5.0, -5.0] } else { [-5.0, 5.0] } {
            k.add_circle([x * s, 0.0], if x < 0.0 { 1.0 } else { 2.0 } * s);
        }
        k
    };
    let (c, d) = (p.up(20.0, two(1.0, false)), p.up(30.0, two(1.5, true)));
    let round = |r: f64| PI * 10.0 / 3.0 * r * r * (1.0 + 1.5 + 2.25);
    near(p.loft(vec![c, d], true), frustum(20.0, 30.0, 10.0) - round(1.0) - round(2.0), 1e-6, "two holes");
    // as many holes in each
    let plain = p.up(40.0, square(5.0, 0, false));
    assert!(p.loft(vec![a, plain], true).unwrap_err().contains("every profile needs as many"));
}

#[test]
fn a_loft_follows_rails() {
    let mut p = Part::new();
    let (a, b) = (p.up(0.0, round(5.0)), p.up(10.0, round(5.0)));
    // on both sides an arc through (5, 0), (8, 5) and (5, 10), one of them drawn downwards
    let bulge = |s: &mut Sketch2d, side: f64| {
        // of radius (25 + 9) / 6 about (8 - r, 5)
        let r = 34.0 / 6.0;
        let half = f64::asin(5.0 / r);
        if side > 0.0 { s.add_arc([8.0 - r, 5.0], r, -half, half); } else { s.add_arc([r - 8.0, 5.0], r, PI - half, PI + half); }
    };
    let rails: Vec<PathRef> = [1.0, -1.0].map(|side| p.path(OriginPlane::XZ, |s| bulge(s, side))).into();
    let (v, id) = p.way(vec![a.clone(), b.clone()], LoftWay { rails: rails.clone(), ..Default::default() }).unwrap();
    let at = p.places(id);
    for side in [1.0, -1.0] {
        // along the arcs the skin is as wide as they are; between them it bulges a little more
        let r = 34.0 / 6.0;
        for q in at.iter().filter(|q| q[1].abs() < 0.02 && q[0] * side > 0.0 && q[2] > 0.0 && q[2] < 10.0) {
            assert!((q[0] * side - (8.0 - r) - (r * r - (q[2] - 5.0).powi(2)).sqrt()).abs() < 2e-3, "{q:?}");
        }
        assert!(at.iter().any(|q| q[1].abs() < 0.02 && (q[0] * side - 8.0).abs() < 0.05));
    }
    // more than the straight one and less than one as wide all round
    assert!(v > PI * 25.0 * 10.0 && v < PI * 64.0 * 10.0, "{v}");
    // profiles with corners want one through every corner, and that is said
    let (c, d) = (p.up(0.0, square(5.0, 0, false)), p.up(10.0, square(5.0, 2, true)));
    let e = p.way(vec![c, d], LoftWay { rails: rails.clone(), ..Default::default() }).unwrap_err();
    assert!(e.contains("corner") || e.contains("misses"), "{e}");
    let mut p = Part::new();
    let (c, d) = (p.up(0.0, square(5.0, 0, false)), p.up(10.0, square(5.0, 2, true)));
    let mut corners = vec![];
    for turn in ["45 deg", "135 deg", "225 deg", "315 deg"] {
        // a plane through the z axis, its x to a corner
        let axis = AxisRef::Origin(OriginAxis::Z);
        let plane = p.add(FeatureKind::ConstructionPlaneBy { def: PlaneDef::AtAngle { axis, reference: PlaneRef::Origin(OriginPlane::XZ), angle: turn.into() } });
        let f = p.scene().planes[&plane];
        let mut s = Sketch2d::default();
        // out from (5√2, 0) by 2 and back
        let out = 5.0 * 2f64.sqrt();
        let place = |r: f64, z: f64| { let a = turn.trim_end_matches(" deg").parse::<f64>().unwrap().to_radians(); let q = f.to_local(glam::DVec3::new(r * a.cos(), r * a.sin(), z)); [q.x, q.y] };
        s.add_spline(&[place(out, 0.0), place(out + 2.0, 5.0), place(out, 10.0)], false);
        corners.push(PathRef { sketch: p.on(PlaneRef::Construction(plane), s).sketch, curves: vec![], edges: vec![] });
    }
    let (_, id) = p.way(vec![c.clone(), d.clone()], LoftWay { rails: corners, ..Default::default() }).unwrap();
    let at = p.places(id);
    let far = at.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f64::max);
    assert!((far - (5.0 * 2f64.sqrt() + 2.0)).abs() < 1e-2, "{far}");
    // what does not go together is said
    let e = p.way(vec![c, d], LoftWay { closed: true, ..Default::default() }).unwrap_err();
    assert!(e.contains("at least three"), "{e}");
}

/// Between flat faces of two bodies, on from what is beside them. Where both lean the same way as
/// the line from one to the other, that is a plain cone or pyramid.
#[test]
fn a_loft_goes_on_from_the_faces_beside() {
    let part = |z: f64, a: f64, b: f64| FeatureKind::Primitive {
        kind: if a == b { PrimitiveKind::Cylinder { radius: a.to_string(), height: "10".into() } } else { PrimitiveKind::Cone { r1: a.to_string(), r2: b.to_string(), height: "10".into() } },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["0".into(), "0".into(), z.to_string()],
        op: BodyOp::NewBody,
        targets: vec![],
    };
    let both = || LoftWay { ends: [Some("1".into()), Some("1".into())], on: [true, true], ..Default::default() };
    let flat = |p: &mut Part, f: FeatureId, top: bool| {
        let s = p.scene();
        let b = s.body(BodyId(f, 0)).unwrap();
        let level = |n: usize| (0..b.mesh.tri_face.len()).filter(|t| b.mesh.tri_face[*t] as usize == n).flat_map(|t| b.mesh.indices[3 * t..3 * t + 3].to_vec()).map(|i| b.mesh.positions[i as usize][2]).fold((f32::MAX, f32::MIN), |a, z| (a.0.min(z), a.1.max(z)));
        let n = (0..b.face_names.len()).filter(|n| level(*n).0 == level(*n).1).max_by(|x, y| if top { level(*x).0.total_cmp(&level(*y).0) } else { level(*y).0.total_cmp(&level(*x).0) }).unwrap();
        LoftSection::on(FaceRef { body: BodyId(f, 0), name: b.face_names[n].clone(), hint: None })
    };
    let frustum = |a: f64, b: f64, h: f64| PI * h / 3.0 * (a * a + a * b + b * b);
    let mut p = Part::new();
    let (low, high) = (p.add(part(0.0, 10.0, 8.0)), p.add(part(30.0, 4.0, 2.0)));
    let (a, b) = (flat(&mut p, low, true), flat(&mut p, high, false));
    let (v, _) = p.way(vec![a.clone(), b.clone()], both()).unwrap();
    assert!((v / frustum(8.0, 4.0, 20.0) - 1.0).abs() < 1e-6, "{v}");
    // the other way round too
    let (v, _) = p.way(vec![b, a.clone()], both()).unwrap();
    assert!((v / frustum(8.0, 4.0, 20.0) - 1.0).abs() < 1e-6, "{v}");
    // to a straight cylinder: it leaves the cone leaning as the cone does, by 0.2 for 1, where
    // one square to the face would go straight up, and comes to the cylinder upright
    let rod = p.add(part(30.0, 4.0, 4.0));
    let c = flat(&mut p, rod, false);
    for (on, want) in [(true, 7.94), (false, 8.0)] {
        let (_, id) = p.way(vec![a.clone(), c.clone()], LoftWay { on: [on, on], ..both() }).unwrap();
        let m = p.scene().body(id).unwrap().mesh.clone();
        assert!(off(&m, [want, 0.0, 10.3]) < 0.025 && off(&m, [0.0, -want, 10.3]) < 0.025, "{on}: {}", off(&m, [want, 0.0, 10.3]));
        assert!(off(&m, [4.0, 0.0, 29.7]) < 0.025, "{on}: {}", off(&m, [4.0, 0.0, 29.7]));
    }
    // and with corners: a pyramid of 16 mm leaning in by 1 in 5 on all sides
    let mut p = Part::new();
    let (low, high) = (p.up(0.0, square(10.0, 0, false)).sketch, p.up(30.0, square(4.0, 1, true)).sketch);
    let lean = |s: FeatureId| FeatureKind::Extrude { sketch: s, profiles: vec![], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: "atan(0.2)".into(), faces: vec![], wall: None };
    let (low, high) = (p.add(lean(low)), p.add(lean(high)));
    let v = p.made(low).unwrap();
    assert!((v - 10.0 / 3.0 * (400.0 + 320.0 + 256.0)).abs() < 1e-6, "{v}");
    let (a, b) = (flat(&mut p, low, true), flat(&mut p, high, false));
    let (v, _) = p.way(vec![a.clone(), b.clone()], both()).unwrap();
    assert!((v - 20.0 / 3.0 * (256.0 + 128.0 + 64.0)).abs() < 1e-6, "{v}");
    // a sketch has nothing beside it
    let c = p.up(60.0, square(3.0, 0, false));
    let bad = p.add(FeatureKind::Loft { sections: vec![a.clone(), c], ruled: false, way: both(), op: BodyOp::NewBody, targets: vec![] });
    let e = p.made(bad).unwrap_err();
    assert!(e.contains("only from a face"), "{e}");
    p.h.undo(&mut p.doc).unwrap();
    // joined it is one body: a pyramid all the way up, from 20 to 4 mm over 40
    let f = p.add(FeatureKind::Loft { sections: vec![a.clone(), b], ruled: false, way: both(), op: BodyOp::Join, targets: vec![] });
    let s = p.scene();
    assert_eq!(s.errors(), 0, "{:?}", s.status[&f]);
    let all: Vec<f64> = s.bodies.iter().filter_map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { Some(m.volume) } else { None }).collect();
    assert!(all.iter().any(|v| (v - 40.0 / 3.0 * (400.0 + 80.0 + 16.0)).abs() < 1e-5), "{all:?}");
}

/// How far a place is from a body's surface.
fn off(m: &construct_geom::BodyMesh, q: [f64; 3]) -> f64 {
    let q = glam::DVec3::from(q);
    let at = |i: u32| glam::DVec3::from(m.positions[i as usize].map(f64::from));
    let piece = |a: glam::DVec3, b: glam::DVec3| (a + (b - a) * ((q - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0) - q).length();
    let one = |t: &[u32]| {
        let [a, b, c] = [at(t[0]), at(t[1]), at(t[2])];
        let n = (b - a).cross(c - a).normalize_or_zero();
        let within = [(a, b), (b, c), (c, a)].iter().all(|(s, e)| (*e - *s).cross(q - *s).dot(n) >= 0.0);
        if within && n != glam::DVec3::ZERO { (q - a).dot(n).abs() } else { piece(a, b).min(piece(b, c)).min(piece(c, a)) }
    };
    m.indices.chunks_exact(3).map(one).fold(f64::INFINITY, f64::min)
}

/// Two rails that mirror each other give a skin that does, without a crease along either.
#[test]
fn rails_that_mirror_each_other_make_a_loft_that_does() {
    let mut p = Part::new();
    let (a, b) = (p.up(0.0, round(5.0)), p.up(10.0, round(5.0)));
    let r = 34.0 / 6.0;
    let half = f64::asin(5.0 / r);
    let right = p.path(OriginPlane::XZ, |s| { s.add_arc([8.0 - r, 5.0], r, -half, half); });
    let left = p.path(OriginPlane::XZ, |s| { s.add_arc([r - 8.0, 5.0], r, PI - half, PI + half); });
    for rails in [vec![right.clone(), left.clone()], vec![left, right.clone()]] {
        let (_, id) = p.way(vec![a.clone(), b.clone()], LoftWay { rails, ..Default::default() }).unwrap();
        let m = p.scene().body(id).unwrap().mesh.clone();
        // half way up each rail stands 3 out; between them its pull goes from all to none as
        // 1 - 3s² + 2s³ does, so an eighth round, s = 1/4, 27/32 of one and 5/32 of the other are left
        let k = 5.0 / 2f64.sqrt();
        let x = k + 3.0 * 22.0 / 32.0;
        for (x, y) in [(x, k), (x, -k), (-x, k), (-x, -k), (0.0, 5.0), (0.0, -5.0), (8.0, 0.0), (-8.0, 0.0)] {
            assert!(off(&m, [x, y, 5.0]) < 0.03, "{x} {y}: {}", off(&m, [x, y, 5.0]));
        }
        // and midway between the rails they undo each other at every height
        for z in [1.0, 2.5, 4.0, 6.0, 7.5] {
            for y in [5.0, -5.0] {
                assert!(off(&m, [0.0, y, z]) < 0.03, "{y} {z}: {}", off(&m, [0.0, y, z]));
            }
        }
    }
    // one alone moves all of the profile with it: discs of the same size, further over
    let (v, _) = p.way(vec![a, b], LoftWay { rails: vec![right], ..Default::default() }).unwrap();
    assert!((v / (PI * 250.0) - 1.0).abs() < 1e-6, "{v}");
}

#[test]
fn a_loft_has_ends_a_centreline_and_goes_round() {
    // a disc moved 6 to the side on the way up: every cut is that disc, however it gets there
    let mut p = Part::new();
    let a = p.up(0.0, round(5.0));
    let mut moved = Sketch2d::default();
    moved.add_circle([6.0, 0.0], 5.0);
    let b = p.up(10.0, moved);
    let lean = |p: &mut Part, id| {
        // how far to the right the rim has gone, by how high it is there
        let at = p.places(id);
        at.iter().filter(|q| q[2] > 1.0 && q[2] < 1.5).map(|q| (q[0] - 5.0) / q[2]).fold(f64::NEG_INFINITY, f64::max)
    };
    let (v, free) = p.way(vec![a.clone(), b.clone()], LoftWay::default()).unwrap();
    assert!((v / (PI * 250.0) - 1.0).abs() < 1e-6, "{v}");
    let (v, held) = p.way(vec![a.clone(), b.clone()], LoftWay { ends: [Some("1".into()), Some("2 / 2".into())], ..Default::default() }).unwrap();
    assert!((v / (PI * 250.0) - 1.0).abs() < 1e-6, "{v}");
    let (x, y) = (lean(&mut p, free), lean(&mut p, held));
    assert!((x - 0.6).abs() < 0.03, "{x}");
    // by hand 0.137 at 1, from the cubic that starts and ends square and as steep as it is long
    assert!((0.12..0.2).contains(&y), "{y}");
    assert!(p.way(vec![a, b], LoftWay { ends: [Some("0".into()), None], ..Default::default() }).unwrap_err().contains("more than 0"));

    // carried round a quarter of a circle of radius 10: Pappus
    let mut p = Part::new();
    let a = p.up(0.0, round(2.0));
    let side = p.add(FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::YZ), offset: "10".into() });
    let f = p.scene().planes[&side];
    let c = f.to_local(glam::DVec3::new(10.0, 0.0, 10.0));
    let mut s = Sketch2d::default();
    s.add_circle([c.x, c.y], 2.0);
    let b = p.on(PlaneRef::Construction(side), s);
    let centre = p.path(OriginPlane::XZ, |s| { s.add_arc([10.0, 0.0], 10.0, PI / 2.0, PI); });
    let (v, _) = p.way(vec![a, b], LoftWay { centre: Some(centre), ..Default::default() }).unwrap();
    assert!((v / (PI * 4.0 * 5.0 * PI) - 1.0).abs() < 1e-3, "{v}");

    // eight discs about the z axis make a ring
    let mut p = Part::new();
    let mut all = vec![];
    for k in 0..8 {
        let axis = AxisRef::Origin(OriginAxis::Z);
        let plane = p.add(FeatureKind::ConstructionPlaneBy { def: PlaneDef::AtAngle { axis, reference: PlaneRef::Origin(OriginPlane::XZ), angle: format!("{} deg", 45 * k) } });
        let f = p.scene().planes[&plane];
        // a plane does not say which side of the axis is meant: the place does
        let a = (45.0 * k as f64).to_radians();
        let want = glam::DVec3::new(10.0 * a.cos(), 10.0 * a.sin(), 0.0);
        let c = f.to_local(want);
        assert!(f.to_world(c).distance(want) < 1e-9);
        let mut s = Sketch2d::default();
        s.add_circle([c.x, c.y], 2.0);
        all.push(p.on(PlaneRef::Construction(plane), s));
    }
    let (v, id) = p.way(all, LoftWay { closed: true, ..Default::default() }).unwrap();
    assert!((v / (2.0 * PI * PI * 10.0 * 4.0) - 1.0).abs() < 0.01, "{v}");
    let names = p.scene().body(id).unwrap().face_names.clone();
    assert!(names.iter().all(|n| !n.contains("start") && !n.contains("end")), "{names:?}");
}

/// The middle of the profile runs on the path, so that the body holds the profile's area times the way, whatever it is turned
/// by, and grown evenly to `scale` a third of (1 + scale + scale^2) of that. Most of these were refused, and one was made
/// with two of its faces missing.
#[test]
fn a_sweep_grows_along_a_line_and_an_arc() {
    for (twist, scale) in [(0.0, 1.8f64), (-69.7, 1.8), (-20.0, 1.8), (69.7, 1.8), (0.0, 0.5), (200.0, 1.7)] {
        let mut p = Part::new();
        let mut s = Sketch2d::default();
        s.add_polygon(&[[-3.3, -2.0], [3.3, -2.0], [3.3, 2.0], [-3.3, 2.0]]);
        let profile = p.up(0.0, s);
        let (line, r, turn) = (23.9, 16.15, 0.6);
        let path = p.path(OriginPlane::XZ, |s| { s.add_line_xy([0.0, 0.0], [0.0, line]); s.add_arc([r, line], r, PI - turn, PI); });
        let way = SweepWay { twist: format!("{twist} deg"), scale: scale.to_string(), ..Default::default() };
        let (v, body) = p.swept(profile, path, way).unwrap_or_else(|e| panic!("{twist} {scale}: {e}"));
        near(Ok(v), 26.4 * (line + r * turn) * (1.0 + scale + scale * scale) / 3.0, 1e-5, &format!("turned by {twist}, grown to {scale}"));
        assert_eq!(p.scene().body(body).unwrap().face_names.len(), 6);
    }
}

#[test]
fn a_sweep_turns_grows_and_stops() {
    let up = |p: &mut Part| p.path(OriginPlane::XZ, |s| { s.add_line_xy([0.0, 0.0], [0.0, 10.0]); });
    let mut p = Part::new();
    let sq = p.up(0.0, square(1.0, 0, false));
    let line = up(&mut p);
    // every cut is the square
    let (v, id) = p.swept(sq.clone(), line.clone(), SweepWay { twist: "45 deg".into(), ..Default::default() }).unwrap();
    assert!((v - 40.0).abs() < 1e-3, "{v}");
    let top: Vec<[f64; 3]> = p.places(id).into_iter().filter(|q| q[2] > 9.999).collect();
    assert!((widest(&top, 0).1 - 2f64.sqrt()).abs() < 1e-3, "{:?}", widest(&top, 0));
    let frustum = |a: f64, b: f64, h: f64| h / 3.0 * (a * a + a * b + b * b);
    let mut same = |way: SweepWay, want: f64, rel: f64| {
        let what = format!("{way:?}");
        near(p.swept(sq.clone(), line.clone(), way).map(|v| v.0), want, rel, &what);
    };
    same(SweepWay { scale: "0.5".into(), ..Default::default() }, frustum(2.0, 1.0, 10.0), 1e-9);
    same(SweepWay { scale: "0".into(), ..Default::default() }, 40.0 / 3.0, 1e-9);
    same(SweepWay { distance: "4".into(), ..Default::default() }, 16.0, 1e-9);
    same(SweepWay { distance: "4".into(), scale: "3".into(), ..Default::default() }, frustum(2.0, 6.0, 4.0), 1e-9);
    for (way, said) in [
        (SweepWay { distance: "10.5".into(), ..Default::default() }, "10.000 mm long"),
        (SweepWay { distance: "0".into(), ..Default::default() }, "more than 0"),
        (SweepWay { scale: "-1".into(), ..Default::default() }, "below 0"),
    ] {
        let mut p = Part::new();
        let sq = p.up(0.0, square(1.0, 0, false));
        let line = up(&mut p);
        let e = p.swept(sq, line, way).unwrap_err();
        assert!(e.contains(said), "{e}");
    }
    // a guide that goes from 5 to 10 beside it, drawn from the top down
    let mut p = Part::new();
    let sq = p.up(0.0, square(1.0, 0, false));
    let line = up(&mut p);
    let guide = p.path(OriginPlane::XZ, |s| { s.add_line_xy([11.0, 12.0], [5.0, 0.0]); });
    near(p.swept(sq.clone(), line.clone(), SweepWay { guide: Some(guide.clone()), grow: true, ..Default::default() }).map(|v| v.0), frustum(2.0, 4.0, 10.0), 1e-4, "growing");
    near(p.swept(sq.clone(), line.clone(), SweepWay { guide: Some(guide.clone()), grow: true, distance: "4".into(), ..Default::default() }).map(|v| v.0), frustum(2.0, 2.8, 4.0), 1e-4, "growing so far");
    near(p.swept(sq.clone(), line.clone(), SweepWay { guide: Some(guide.clone()), ..Default::default() }).map(|v| v.0), 40.0, 1e-4, "along a guide");
    let short = p.path(OriginPlane::XZ, |s| { s.add_line_xy([5.0, 0.0], [5.0, 9.0]); });
    assert!(p.swept(sq, line, SweepWay { guide: Some(short), grow: true, ..Default::default() }).unwrap_err().contains("all the way"));
    // kept level along a path that rises 10 on its way: each cut is the square, 10 high
    let mut p = Part::new();
    let sq = p.up(0.0, square(1.0, 0, false));
    let bent = p.path(OriginPlane::XZ, |s| { s.add_spline(&[[0.0, 0.0], [1.0, 4.0], [6.0, 7.0], [8.0, 10.0]], false); });
    near(p.swept(sq, bent, SweepWay { parallel: true, ..Default::default() }).map(|v| v.0), 40.0, 1e-4, "kept level");
}

#[test]
fn a_path_may_be_drawn_towards_the_profile() {
    // a quarter circle of radius 10 from the profile, or to it; alone, and with a line after it
    for (more, towards) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut p = Part::new();
        let disc = p.up(0.0, round(1.0));
        let path = p.path(OriginPlane::XZ, |s| {
            let (from, to) = (PI, PI / 2.0);
            // arcs are always kept counter-clockwise: it is the line that says where one begins
            s.add_arc([10.0, 0.0], 10.0, to, from);
            if more {
                if towards { s.add_line_xy([25.0, 10.0], [10.0, 10.0]); } else { s.add_line_xy([10.0, 10.0], [25.0, 10.0]); }
            }
        });
        near(p.swept(disc, path, SweepWay::default()).map(|v| v.0), PI * (5.0 * PI + if more { 15.0 } else { 0.0 }), 1e-4, &format!("{more} {towards}"));
    }
}

#[test]
fn a_coil_leans_outwards() {
    let mut p = Part::new();
    let mut s = Sketch2d::default();
    s.add_circle([10.0, 0.0], 1.0);
    let sk = p.on(PlaneRef::Origin(OriginPlane::XZ), s).sketch;
    let f = p.add(FeatureKind::Coil { sketch: sk, profiles: vec![], axis: AxisRef::Origin(OriginAxis::Z), pitch: "5".into(), turns: "2".into(), left_handed: false, taper: "30 deg".into(), op: BodyOp::NewBody, targets: vec![] });
    // the middle of the wire is 10 out at the start and two times 5 tan 30 further at the end
    let mean = 10.0 + 5.0 * 30f64.to_radians().tan();
    near(p.made(f), PI * 4.0 * PI * mean, 1e-3, "a cone of wire");
}

#[test]
fn ways_are_written_only_where_they_say_something() {
    let mut p = Part::new();
    let (a, b) = (p.up(0.0, round(5.0)), p.up(10.0, round(4.0)));
    p.loft(vec![a.clone(), b.clone()], false).unwrap();
    assert!(!p.doc.to_json().contains("\"way\""));
    let line = p.path(OriginPlane::XZ, |s| { s.add_line_xy([0.0, 0.0], [0.0, 10.0]); });
    p.swept(a, line.clone(), SweepWay { twist: "a * 2".into(), guide: Some(line), ..Default::default() }).unwrap_err();
    let back = Document::from_json(&p.doc.to_json()).unwrap();
    assert_eq!(back, p.doc);
    p.h.apply(&mut p.doc, &Command::SetParam { name: "b".into(), expr: "1".into(), comment: String::new() }).unwrap();
    let f = p.doc.features.last().unwrap();
    assert!(f.kind.expressions().contains(&"a * 2"));
}


/// Paths along the edges of a body, in the place of a sketch.
mod along_edges {
    use super::*;
    use construct_model::{EdgeRef, PatternKind, PlaneDef};
    use std::f64::consts::PI;

    /// A plate of 60 by 40 by 10 with its four upright edges rounded by 8.
    fn plate(p: &mut Part) -> BodyId {
        let f = p.add(FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "60".into(), y: "40".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
        let b = BodyId(f, 0);
        let edges = [("-x", "-y"), ("+y", "-x"), ("+x", "-y"), ("+x", "+y")].map(|(a, c)| edge(p, b, &format!("{f}:{a}"), &format!("{f}:{c}"))).to_vec();
        p.add(FeatureKind::Fillet { edges, radius: "8".into(), radius_end: String::new(), how: Default::default() });
        b
    }

    fn edge(p: &mut Part, b: BodyId, one: &str, other: &str) -> EdgeRef {
        let s = p.scene();
        let names = &s.body(b).unwrap().edge_names;
        let name = names.iter().find(|n| **n == format!("{one}&{other}") || **n == format!("{other}&{one}")).unwrap_or_else(|| panic!("{one} {other}: {names:?}")).clone();
        EdgeRef { body: b, name, hint: None }
    }

    /// All eight edges round the top.
    fn rim(p: &mut Part, b: BodyId) -> Vec<EdgeRef> {
        let s = p.scene();
        let body = s.body(b).unwrap();
        let at = |i: usize| body.mesh.edges[i].1.iter().all(|q| (q[2] - 10.0).abs() < 1e-4);
        (0..body.edge_names.len()).filter(|i| at(*i)).map(|i| EdgeRef { body: b, name: body.edge_names[i].clone(), hint: None }).collect()
    }

    fn pipe(p: &mut Part, edges: Vec<EdgeRef>) -> Result<f64, String> {
        let f = p.add(FeatureKind::Pipe { path: PathRef::along(edges), diameter: "2".into(), wall: String::new(), op: BodyOp::NewBody, targets: vec![] });
        p.made(f)
    }

    #[test]
    fn a_pipe_runs_along_straight_and_round_edges() {
        let mut p = Part::new();
        let b = plate(&mut p);
        let all = rim(&mut p, b);
        assert_eq!(all.len(), 8);
        let round = 2.0 * (44.0 + 24.0) + 2.0 * PI * 8.0;
        near(pipe(&mut p, all.clone()), PI * round, 1e-6, "all round");
        // in whatever order they were picked
        let mut other = all.clone();
        (other.reverse(), other.swap(1, 5));
        near(pipe(&mut p, other), PI * round, 1e-6, "picked in disorder");
        let front = |n: &str| all.iter().find(|e| e.name.contains(n) && !e.name.contains("blend")).unwrap().clone();
        near(pipe(&mut p, vec![front(":-y")]), PI * 44.0, 1e-9, "one straight edge");
        // two that do not meet, and three that are not in one plane
        assert!(pipe(&mut p, vec![front(":-y"), front(":+y")]).unwrap_err().contains("run on"));
        let s = p.scene();
        let body = s.body(b).unwrap();
        let up = (0..body.edge_names.len()).find(|i| { let l = &body.mesh.edges[*i].1; (l[0][2] - l[l.len() - 1][2]).abs() > 9.0 }).unwrap();
        let mut bent = all.clone();
        bent.push(EdgeRef { body: b, name: body.edge_names[up].clone(), hint: None });
        assert!(pipe(&mut p, bent).unwrap_err().contains("one plane"));
        // it is made from the plate, and says so
        let kind = FeatureKind::Pipe { path: PathRef::along(all), diameter: "2".into(), wall: String::new(), op: BodyOp::NewBody, targets: vec![] };
        assert_eq!(kind.depends_on().into_iter().collect::<Vec<_>>(), vec![b.0]);
        let text = serde_json::to_string(&kind).unwrap();
        assert_eq!(serde_json::from_str::<FeatureKind>(&text).unwrap(), kind);
        // a path from before has no such field, and none is written for a sketch
        let old: PathRef = serde_json::from_str(r#"{"sketch":3,"curves":[1]}"#).unwrap();
        assert!(old.edges.is_empty() && !serde_json::to_string(&old).unwrap().contains("edges"));
    }

    #[test]
    fn it_follows_the_body() {
        let mut p = Part::new();
        let b = plate(&mut p);
        let all = rim(&mut p, b);
        let f = p.add(FeatureKind::Pipe { path: PathRef::along(all), diameter: "2".into(), wall: String::new(), op: BodyOp::NewBody, targets: vec![] });
        let i = p.doc.index_of(b.0).unwrap();
        let FeatureKind::Primitive { kind: PrimitiveKind::Box { x, .. }, .. } = &mut p.doc.features[i].kind else { panic!() };
        *x = "80".into();
        near(p.made(f), PI * (2.0 * (64.0 + 24.0) + 2.0 * PI * 8.0), 1e-6, "a longer plate");
    }

    #[test]
    fn a_sweep_a_pattern_and_a_plane_take_edges_too() {
        let mut p = Part::new();
        let b = plate(&mut p);
        let front = edge(&mut p, b, &format!("{}:+z", b.0), &format!("{}:-y", b.0));
        // a square of 2 at the start of the front edge, square to it
        let plane = p.add(FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::YZ), offset: "8".into() });
        let mut s = Sketch2d::default();
        s.add_rectangle([-1.0, 9.0], [1.0, 11.0]);
        let profile = p.on(PlaneRef::Construction(plane), s);
        near(p.swept(profile, PathRef::along(vec![front.clone()]), SweepWay::default()).map(|v| v.0), 4.0 * 44.0, 1e-9, "a swept square");
        let along = PathRef::along(vec![front]);
        let mid = p.add(FeatureKind::ConstructionPlaneBy { def: PlaneDef::AlongPath { path: along.clone(), at: "0.5".into() } });
        let s = p.scene();
        let fr = s.planes.get(&mid).unwrap();
        assert!((fr.origin.x - 30.0).abs() < 1e-9 && fr.z().x.abs() > 1.0 - 1e-12, "{fr:?}");
        let ball = p.add(FeatureKind::Primitive { kind: PrimitiveKind::Sphere { radius: "1".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["8", "0", "10"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
        p.add(FeatureKind::Pattern { bodies: vec![BodyId(ball, 0)], kind: PatternKind::Path { path: along, count: "5".into(), distance: String::new(), orient: false, run: Default::default() }, join: false, skip: vec![] });
        let s = p.scene();
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let mut x: Vec<f64> = s.bodies.iter().filter_map(|b| { let v: Vec<f64> = b.mesh.positions.iter().map(|q| f64::from(q[0])).collect(); let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |m, v| (m.0.min(*v), m.1.max(*v))); (hi - lo < 2.1).then_some((lo + hi) / 2.0) }).filter(|x| *x > 0.0).collect();
        x.sort_by(f64::total_cmp);
        x.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        assert!(x.len() == 5 && x.iter().zip(0..).all(|(x, i)| (x - 8.0 - 11.0 * i as f64).abs() < 0.02), "{x:?}");
    }

    /// Two squares, whose corners are joined by the long edges of a block: rails that were never drawn.
    #[test]
    fn a_loft_takes_edges_as_rails() {
        let mut p = Part::new();
        let f = p.add(FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "30".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-5", "-5", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
        let b = BodyId(f, 0);
        let rails: Vec<PathRef> = [("-x", "-y"), ("+x", "-y"), ("+x", "+y"), ("-x", "+y")].map(|(x, y)| PathRef::along(vec![edge(&mut p, b, &format!("{f}:{x}"), &format!("{f}:{y}"))])).into();
        let (one, two) = (p.up(0.0, square(5.0, 0, false)), p.up(30.0, square(5.0, 0, false)));
        near(p.way(vec![one, two], LoftWay { rails, ..Default::default() }).map(|v| v.0), 3000.0, 1e-9, "along four edges");
    }
}
