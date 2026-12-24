//! Components with an origin of their own, and those held in place, against places worked out by
//! hand.

use construct_model::command::{Applied, Command, CommandError, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use glam::DVec3;

struct Set {
    eng: Engine,
    doc: Document,
    h: History,
}

fn v(p: [f64; 3]) -> DVec3 {
    DVec3::from(p)
}

fn put(base: PlaneRef, at: [&str; 3], angle: &str) -> FeatureKind {
    FeatureKind::ComponentOrigin { base, translate: at.map(String::from), angle: angle.into() }
}

impl Set {
    fn new() -> Set {
        Set { eng: Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))), doc: Document::new("origins"), h: History::new() }
    }
    fn run(&mut self, c: Command) -> Result<Applied, CommandError> {
        self.h.apply(&mut self.doc, &c)
    }
    fn add(&mut self, kind: FeatureKind) -> FeatureId {
        self.run(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    }
    /// A component with an origin and nothing in it.
    fn component(&mut self, name: &str, parent: &str, kind: FeatureKind) -> FeatureId {
        let mut components = self.doc.components.clone();
        components.push(Component { name: name.into(), parent: parent.into(), ..Default::default() });
        self.run(Command::SetComponents { components }).unwrap();
        self.run(Command::GiveOrigin { component: name.into(), kind }).unwrap().feature.unwrap()
    }
    /// A block standing on the xy plane of an origin, its corner there, made in that component.
    fn block(&mut self, origin: FeatureId, size: [f64; 3]) -> BodyId {
        let plane = PlaneRef::Copy(origin, 1);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: size[0].to_string(), y: size[1].to_string(), z: size[2].to_string() }, plane, origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
        let f = self.add(kind);
        self.run(Command::SetHome { ids: vec![f], origin: Some(origin) }).unwrap();
        let made: Vec<BodyId> = self.good().bodies.iter().map(|b| b.id).collect();
        let components = self.doc.take_in(made).unwrap();
        self.h.amend(&mut self.doc, &Command::SetComponents { components }).unwrap();
        BodyId(f, 0)
    }
    fn good(&mut self) -> Scene {
        let s = self.eng.recompute(&self.doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        s
    }
    fn wrong(&mut self, f: FeatureId) -> String {
        self.eng.recompute(&self.doc).status[&f].errors.join("; ")
    }
    fn set(&mut self, name: &str, change: impl Fn(&mut Component)) {
        let mut components = self.doc.components.clone();
        components.iter_mut().filter(|c| c.name == name).for_each(change);
        self.run(Command::SetComponents { components }).unwrap();
    }
    fn moved(&mut self, bodies: Vec<BodyId>, by: [&str; 3], angle: &str) -> FeatureId {
        self.add(FeatureKind::Move { bodies, translate: by.map(String::from), axis: OriginAxis::Z, angle: angle.into() })
    }
}

fn span(s: &Scene, b: BodyId) -> (DVec3, DVec3) {
    match &s.body(b).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => (m.bbox_min, m.bbox_max),
        _ => panic!(),
    }
}

fn stands(s: &Scene, b: BodyId, lo: [f64; 3], hi: [f64; 3]) {
    let (a, z) = span(s, b);
    assert!((a - v(lo)).length() < 1e-4 && (z - v(hi)).length() < 1e-4, "{a} to {z}, not {lo:?} to {hi:?}");
}

/// An origin's place, and its x, y and z.
fn frame(s: &Scene, o: FeatureId, at: [f64; 3], axes: [[f64; 3]; 3]) {
    let p = |n| s.plane_copies[&(o, n)];
    for (n, want) in axes.iter().enumerate() {
        let (from, d) = s.axis_copies[&(o, n as u32 + 1)];
        assert!((from - v(at)).length() < 1e-9 && (d - v(*want)).length() < 1e-9, "axis {n}: {from} {d}");
    }
    let [x, y, z] = axes.map(v);
    for (n, a, b) in [(1, x, y), (2, x, z), (3, y, z)] {
        assert!((p(n).origin - v(at)).length() < 1e-9 && (p(n).x - a).length() < 1e-9 && (p(n).y - b).length() < 1e-9, "plane {n}: {:?}", p(n));
    }
    assert!((s.points[&o] - v(at)).length() < 1e-9);
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const BACK: [f64; 3] = [-1.0, 0.0, 0.0];

#[test]
fn an_origin_goes_where_its_component_goes() {
    let mut t = Set::new();
    let o = t.component("Arm", "", put(PlaneRef::Origin(OriginPlane::XY), ["10", "20", "5"], "90 deg"));
    let arm = t.block(o, [30.0, 4.0, 2.0]);
    let s = t.good();
    // x of the component is y of the design
    frame(&s, o, [10.0, 20.0, 5.0], [Y, BACK, Z]);
    stands(&s, arm, [6.0, 20.0, 5.0], [10.0, 50.0, 7.0]);
    assert_eq!(t.doc.component_of(arm).unwrap().name, "Arm");
    assert!(t.doc.is_part_of(o, "Arm") && t.doc.is_part_of(arm.0, "Arm"));
    // moved, then drawn on: the drawing is where the component is by then
    let m = t.moved(vec![arm], ["100", "0", "0"], "0");
    let s = t.good();
    frame(&s, o, [110.0, 20.0, 5.0], [Y, BACK, Z]);
    assert!(!t.doc.is_part_of(m, "Arm"));
    let mut sk = Sketch2d::default();
    sk.add_rectangle([0.0, 0.0], [3.0, 2.0]);
    let sk = t.add(FeatureKind::Sketch { plane: PlaneRef::Copy(o, 3), sketch: sk, projected: vec![] });
    let s = t.good();
    // on its yz plane: to -x and up from its origin
    let f = &s.sketches[&sk].frame;
    assert!((f.origin - v([110.0, 20.0, 5.0])).length() < 1e-9 && (f.x - v(BACK)).length() < 1e-9 && (f.y - v(Z)).length() < 1e-9);
    // turned about the design's z: (110, 20) comes to (-20, 110)
    t.moved(vec![arm], ["0", "0", "1"], "90 deg");
    frame(&t.good(), o, [-20.0, 110.0, 6.0], [BACK, [0.0, -1.0, 0.0], Z]);
    // moved in part it stays
    let two = t.block(o, [1.0, 1.0, 1.0]);
    let was = t.good().plane_copies[&(o, 1)].origin;
    let part = t.moved(vec![two], ["0", "0", "9"], "0");
    assert!((t.good().plane_copies[&(o, 1)].origin - was).length() < 1e-9);
    t.run(Command::EditFeature { id: part, kind: FeatureKind::Move { bodies: vec![two, arm], translate: ["0", "0", "9"].map(String::from), axis: OriginAxis::Z, angle: "0".into() } }).unwrap();
    assert!((t.good().plane_copies[&(o, 1)].origin - was - v([0.0, 0.0, 9.0])).length() < 1e-9);
    // edited, what stands on it follows
    t.run(Command::EditFeature { id: o, kind: put(PlaneRef::Origin(OriginPlane::XZ), ["1", "2", "3"], "0") }).unwrap();
    let mut first = t.doc.clone();
    first.rollback = Some(2);
    // xz: y of it is up, and away from it is to -y
    let s = t.eng.recompute(&first);
    frame(&s, o, [1.0, -3.0, 2.0], [X, Z, [0.0, -1.0, 0.0]]);
    stands(&s, arm, [1.0, -5.0, 2.0], [31.0, -3.0, 6.0]);
    let file = t.doc.to_json();
    assert_eq!(Document::from_json(&file).unwrap(), t.doc);
}

#[test]
fn components_are_joined_at_their_origins() {
    let mut t = Set::new();
    let base = t.component("Base", "", put(PlaneRef::Origin(OriginPlane::XY), ["40", "0", "10"], "90 deg"));
    let plate = t.block(base, [20.0, 20.0, 5.0]);
    let arm = t.component("Arm", "", put(PlaneRef::Origin(OriginPlane::YZ), ["0", "0", "0"], "0"));
    let bar = t.block(arm, [10.0, 2.0, 1.0]);
    let tip = t.component("Tip", "Arm", put(PlaneRef::Copy(arm, 1), ["10", "0", "0"], "0"));
    let cap = t.block(tip, [3.0, 3.0, 3.0]);
    stands(&t.good(), cap, [0.0, 10.0, 0.0], [3.0, 13.0, 3.0]);
    let joint = |moving, on: FeatureId, to: FeatureId, offset: &str| FeatureKind::Joint {
        moving,
        on_moving: JointOrigin::Origin(on),
        target: JointOrigin::Origin(to),
        kind: JointKind::Rigid,
        angle: String::new(),
        offset: offset.into(),
        slide: Default::default(),
        tilt: String::new(),
        flip: false,
        limits: Default::default(),
        link: None,
        as_built: false,
        along: None,
    };
    let j = t.add(joint(bar, arm, base, "7"));
    let s = t.good();
    // the arm stands as the base does, 7 above it, and its tip has gone along
    frame(&s, arm, [40.0, 0.0, 17.0], [Y, BACK, Z]);
    frame(&s, tip, [40.0, 10.0, 17.0], [Y, BACK, Z]);
    frame(&s, base, [40.0, 0.0, 10.0], [Y, BACK, Z]);
    stands(&s, bar, [38.0, 0.0, 17.0], [40.0, 10.0, 18.0]);
    stands(&s, cap, [37.0, 10.0, 17.0], [40.0, 13.0, 20.0]);
    // by the origin of what is in it, the whole arm comes: its own origin is 10 back from the tip's
    t.run(Command::EditFeature { id: j, kind: joint(bar, tip, base, "0") }).unwrap();
    let s = t.good();
    frame(&s, tip, [40.0, 0.0, 10.0], [Y, BACK, Z]);
    frame(&s, arm, [40.0, -10.0, 10.0], [Y, BACK, Z]);
    // origins that are not the moving part's, or are
    t.run(Command::EditFeature { id: j, kind: joint(bar, base, arm, "0") }).unwrap();
    assert!(t.wrong(j).contains("not of the component that moves"));
    t.run(Command::EditFeature { id: j, kind: joint(bar, arm, tip, "0") }).unwrap();
    assert!(t.wrong(j).contains("its own origin"));
    // grounded, it stays; the other may come to it
    t.run(Command::EditFeature { id: j, kind: joint(bar, arm, base, "0") }).unwrap();
    t.set("Arm", |c| c.grounded = true);
    assert!(t.wrong(j).contains("Arm is grounded"));
    let j2 = t.run(Command::EditFeature { id: j, kind: joint(cap, tip, base, "0") }).unwrap().feature.unwrap();
    assert!(t.wrong(j2).contains("Arm is grounded"), "what is in it is held too");
    t.run(Command::EditFeature { id: j, kind: joint(plate, base, arm, "0") }).unwrap();
    let s = t.good();
    frame(&s, base, [0.0; 3], [Y, Z, X]);
    stands(&s, bar, [0.0; 3], [1.0, 10.0, 2.0]);
    let m = t.moved(vec![bar], ["1", "0", "0"], "0");
    assert!(t.wrong(m).contains("Arm is grounded"));
    t.set("Arm", |c| c.grounded = false);
    t.good();
}

#[test]
fn what_is_made_in_a_component_is_part_of_it() {
    let mut t = Set::new();
    let o = t.component("Case", "", put(PlaneRef::Origin(OriginPlane::XY), ["0", "0", "0"], "0"));
    let a = t.block(o, [10.0, 10.0, 10.0]);
    let b = t.block(o, [5.0, 5.0, 30.0]);
    assert_eq!(t.doc.components[0].bodies, [a, b]);
    // another body changes nothing for the features before a component is moved
    let far = t.add(FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "1".into(), y: "1".into(), z: "1".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["50", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] });
    t.good();
    t.set("Case", |c| c.bodies.push(BodyId(far, 0)));
    assert_eq!(t.good().stats.computed, 0);
    // taken out it stays out, and undone it is back
    t.set("Case", |c| c.bodies.retain(|x| *x != b));
    assert!(t.doc.home(b.0).is_none() && t.doc.home(a.0).is_some());
    assert_eq!(t.doc.take_in([a, b, BodyId(far, 0)]), None);
    t.h.undo(&mut t.doc);
    assert!(t.doc.home(b.0).is_some());
    // what cannot be
    let again = Command::GiveOrigin { component: "Case".into(), kind: put(PlaneRef::Origin(OriginPlane::XY), ["0", "0", "0"], "0") };
    assert!(t.run(again).is_err());
    assert!(t.run(Command::GiveOrigin { component: "None".into(), kind: put(PlaneRef::Origin(OriginPlane::XY), ["0", "0", "0"], "0") }).is_err());
    assert!(t.run(Command::SetHome { ids: vec![a.0], origin: Some(a.0) }).is_err());
    let mut components = t.doc.components.clone();
    components[0].origin = Some(a.0);
    assert!(t.run(Command::SetComponents { components: components.clone() }).is_err());
    components[0].origin = Some(o);
    components.push(Component { name: "Other".into(), origin: Some(o), ..Default::default() });
    assert!(t.run(Command::SetComponents { components }).is_err());
    // the origin away, with what stands on it: the component has none
    assert!(t.run(Command::DeleteFeatures { ids: vec![o], cascade: false }).is_err());
    t.run(Command::DeleteFeatures { ids: vec![o], cascade: true }).unwrap();
    assert!(t.doc.components.iter().all(|c| c.origin.is_none()) && t.doc.features.iter().all(|f| f.home.is_none()));
    assert_eq!(t.doc.features.len(), 1);
}
