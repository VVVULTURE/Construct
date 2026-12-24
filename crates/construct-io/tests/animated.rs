//! Storyboards played on real designs, and written as videos.

use construct_io::animation::*;
use construct_model::animation::*;
use construct_model::command::{Command, History};
use construct_model::engine::Engine;
use construct_model::motion::{Key, MotionStudy, Track};
use construct_model::views::NamedView;
use construct_model::*;
use glam::DVec3;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn cube(doc: &mut Document, h: &mut History, at: [&str; 3]) -> BodyId {
    let [x, y, z] = ["10"; 3].map(String::from);
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    BodyId(h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
}

fn view(azimuth: f64) -> NamedView {
    NamedView { name: "v".into(), target: DVec3::new(20.0, 5.0, 5.0), azimuth, elevation: 25.0, distance: 160.0, orthographic: false, focal: 50.0, shows: None }
}

fn act(at: f64, long: f64, kind: ActionKind) -> Action {
    Action { at, long, even: true, kind }
}

/// Two cubes 30 mm apart; the second goes up and turns red, and the view goes round.
fn two() -> (Document, BodyId, BodyId, Storyboard) {
    let (mut doc, mut h) = (Document::new("two"), History::new());
    let a = cube(&mut doc, &mut h, ["0", "0", "0"]);
    let b = cube(&mut doc, &mut h, ["30", "0", "0"]);
    let up = ActionKind::Move { bodies: vec![b], by: DVec3::new(0.0, 0.0, 20.0), about: DVec3::new(35.0, 5.0, 5.0), axis: DVec3::Z, angle: 45.0 };
    let actions = vec![act(0.0, 0.0, ActionKind::View(view(-60.0))), act(0.0, 1.0, up), act(0.0, 1.0, ActionKind::Colour { bodies: vec![b], rgb: [1.0, 0.0, 0.0] }), act(0.5, 0.5, ActionKind::View(view(30.0))), act(0.5, 0.0, ActionKind::Show { bodies: vec![a], on: false })];
    (doc, a, b, Storyboard { name: "Up".into(), actions, rest: 0.0 })
}

fn spread(m: &construct_render::Mesh) -> (DVec3, DVec3) {
    m.positions.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| { let p = m.place.transform_point3(glam::Vec3::from(*p)).as_dvec3(); (lo.min(p), hi.max(p)) })
}

#[test]
fn what_is_seen_at_a_time() {
    let (doc, _, _, s) = two();
    let mut p = Player::new(engine(), &doc, &s).unwrap();
    let (m, c) = p.at(0.0).unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!(spread(&m[1]), (DVec3::new(30.0, 0.0, 0.0), DVec3::new(40.0, 10.0, 10.0)));
    let c = c.unwrap();
    assert!((c.eye.distance(c.target) - 160.0).abs() < 1e-3);
    // at the end: 20 up, turned by 45 degrees about its middle, red, and the other one gone
    let (m, _) = p.at(1.0).unwrap();
    assert_eq!(m.len(), 1);
    let (lo, hi) = spread(&m[0]);
    let half = 50f64.sqrt();
    assert!((lo - DVec3::new(35.0 - half, 5.0 - half, 20.0)).length() < 1e-4 && (hi - DVec3::new(35.0 + half, 5.0 + half, 30.0)).length() < 1e-4, "{lo} {hi}");
    assert_eq!(m[0].color, [1.0, 0.0, 0.0]);
    // half way the colour is half its own
    let own = p.at(0.0).unwrap().0[1].color.map(|c| c.powf(1.0 / 2.2));
    let half = p.at(0.5).unwrap().0[0].color.map(|c| c.powf(1.0 / 2.2));
    assert!((half[0] - (own[0] + 1.0) / 2.0).abs() < 1e-4 && (half[2] - own[2] / 2.0).abs() < 1e-4, "{own:?} {half:?}");
}

#[test]
fn a_motion_study_plays_in_a_storyboard() {
    let (mut doc, mut h) = (Document::new("slide"), History::new());
    let a = cube(&mut doc, &mut h, ["0", "0", "0"]);
    let b = cube(&mut doc, &mut h, ["30", "0", "0"]);
    let face = |b: BodyId, n: &str| JointOrigin::Face(FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None });
    let kind = FeatureKind::Joint { kind: JointKind::Slider, moving: b, on_moving: face(b, "-z"), target: face(a, "+z"), flip: false, angle: "0".into(), offset: "0".into(), slide: ["0", "0"].map(String::from), tilt: "0".into(), limits: Default::default(), link: None, as_built: false, along: None };
    let joint = h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let study = MotionStudy { name: "Lift".into(), steps: 10, seconds: 1.0, tracks: vec![Track { joint, motion: JointMotion::Offset, keys: vec![Key { step: 0, value: "0".into() }, Key { step: 10, value: "40 mm".into() }], smooth: false }] };
    h.apply(&mut doc, &Command::SetMotions { motions: vec![study] }).unwrap();
    let s = Storyboard { name: "S".into(), rest: 0.0, actions: vec![act(1.0, 2.0, ActionKind::Motion { study: "Lift".into() }), act(3.0, 1.0, ActionKind::Move { bodies: vec![b], by: DVec3::X * 100.0, about: DVec3::ZERO, axis: DVec3::Z, angle: 0.0 })] };
    let mut p = Player::new(engine(), &doc, &s).unwrap();
    let mut low = |t: f64| spread(&p.at(t).unwrap().0[1]).0;
    // on the first cube, 20 higher after half of it, and carried on from its end
    let way = [0.0, 2.0, 3.0, 4.0].map(&mut low);
    let from = way[0];
    let far = way.map(|p| { let d = p - from; (d.x.abs().max(d.y.abs()), d.z.abs()) });
    for (got, want) in far.iter().zip([(0.0, 0.0), (0.0, 20.0), (0.0, 40.0), (100.0, 40.0)]) {
        assert!((got.0 - want.0).abs() < 1e-3 && (got.1 - want.1).abs() < 1e-3, "{way:?}");
    }
    // a study that is gone is said, and not a still picture
    doc.motions.clear();
    assert_eq!(missing(&doc, &engine().recompute(&doc), &s).len(), 1);
    assert!(Player::new(engine(), &doc, &s).unwrap().at(2.0).unwrap_err().contains("Lift"));
}

#[test]
fn videos_are_whole_and_nothing_is_written_over() {
    let dir = std::env::temp_dir().join(format!("construct-film-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let image = |v: u8| construct_render::Image { width: 65, height: 48, rgba: [v, 40, 200, 255].repeat(65 * 48) };
    let write = |name: &str| {
        let mut f = Film::create(&dir.join(name), 65, 48, 10.0)?;
        for i in 0..12 {
            f.add(&image(i * 20))?;
        }
        f.finish(true)
    };
    write("frames").unwrap();
    assert_eq!(std::fs::read_dir(dir.join("frames")).unwrap().count(), 12);
    write("a.gif").unwrap();
    assert!(write("frames").unwrap_err().contains("already exists") && write("a.gif").unwrap_err().contains("already exists"));
    assert!(write("a.avi").unwrap_err().contains(".mp4, .webm, .gif"));
    if has_ffmpeg() {
        for name in ["a.mp4", "a.webm"] {
            write(name).unwrap();
            assert!(std::fs::metadata(dir.join(name)).unwrap().len() > 500);
            assert!(write(name).unwrap_err().contains("already exists"));
        }
        // given up: nothing is left of it
        let mut f = Film::create(&dir.join("b.mp4"), 64, 48, 10.0).unwrap();
        f.add(&construct_render::Image { width: 64, height: 48, rgba: vec![9; 64 * 48 * 4] }).unwrap();
        f.finish(false).unwrap();
        assert!(!dir.join("b.mp4").exists());
    } else {
        eprintln!("no ffmpeg: MP4 and WebM not tried");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Annotations go with the bodies they stand on, are gone with them, and a distance between two
/// is gone once one of them has moved; a view shows those it chose.
#[test]
fn annotations_go_along_in_a_video() {
    use construct_drawing::AnnotationKind;
    use construct_model::callout::{Callout, On, Says, SizeOf, Spot};
    let (mut doc, a, b, _) = two();
    let spot = |body: BodyId, side: &str| Spot { on: On::Face(FaceRef { body, name: format!("{}:{side}", body.0), hint: None }), at: DVec3::splat(0.5) };
    let note = |on, offset| Callout { id: 0, on: vec![on], says: Says::Symbol(AnnotationKind::Note { text: "DRY".into() }), offset };
    let gap = Callout { id: 0, on: vec![spot(a, "+x"), spot(b, "-x")], says: Says::Size { of: SizeOf::Distance, prefix: String::new(), suffix: String::new(), tolerance: None }, offset: DVec3::new(0.0, 0.0, -8.0) };
    History::new().apply(&mut doc, &Command::SetCallouts { callouts: vec![note(spot(b, "+z"), DVec3::new(0.0, 0.0, 8.0)), note(spot(a, "+z"), DVec3::new(0.0, 0.0, 8.0)), gap] }).unwrap();
    // from in front, in parallel: half the height is 100 * 12 / 50 = 24 mm, of 480 pixels 10 to a mm
    let from = |shows| NamedView { target: DVec3::new(20.0, 5.0, 20.0), azimuth: -90.0, elevation: 0.0, distance: 100.0, orthographic: true, shows, ..view(0.0) };
    let up = ActionKind::Move { bodies: vec![b], by: DVec3::new(0.0, 0.0, 20.0), about: DVec3::ZERO, axis: DVec3::Z, angle: 0.0 };
    let play = |shows: Option<Vec<u32>>, annotated: bool| {
        let actions = vec![act(0.0, 0.0, ActionKind::View(from(shows))), act(0.0, 1.0, up.clone()), act(0.9, 0.0, ActionKind::Show { bodies: vec![a], on: false })];
        let mut p = Player::new(engine(), &doc, &Storyboard { name: "s".into(), actions, rest: 0.0 }).unwrap();
        p.annotated = annotated;
        [0.0, 0.5, 1.0].map(|t| {
            let (sc, cam) = p.scene(t).unwrap();
            let mut img = construct_render::Image { width: 640, height: 480, rgba: [90, 90, 90, 255].repeat(640 * 480) };
            let n = p.annotate(&mut img, &sc, &cam.unwrap());
            // the lowest of what was written on the right, where the second cube is
            let low = (0..480).rev().find(|y| (420..640).any(|x| img.pixel(x, *y) != [90, 90, 90, 255]));
            (n, low)
        })
    };
    let [start, half, end] = play(None, true);
    assert_eq!((start.0, half.0, end.0), (3, 2, 1));
    let only = play(Some(vec![1]), true);
    assert_eq!(only.map(|x| x.0), [1, 1, 1]);
    // its arrow ends on top of the cube, 10 up and then 30: rows 240 + 100 and 200 less
    let low = only.map(|x| x.1.unwrap() as i32);
    assert!((low[0] - 340).abs() <= 3 && low[0] - low[1] == 100 && low[0] - low[2] == 200, "{low:?}");
    assert_eq!(play(None, false), [(0, None); 3]);
}
