//! Storyboards: where things are at a time, by hand.

use construct_model::animation::*;
use construct_model::command::{Command, History};
use construct_model::component::Component;
use construct_model::views::NamedView;
use construct_model::*;
use glam::DVec3;

const A: BodyId = BodyId(FeatureId(1), 0);
const B: BodyId = BodyId(FeatureId(2), 0);
const C: BodyId = BodyId(FeatureId(3), 0);

fn action(at: f64, long: f64, kind: ActionKind) -> Action {
    Action { at, long, even: true, kind }
}

fn go(bodies: Vec<BodyId>, by: [f64; 3]) -> ActionKind {
    ActionKind::Move { bodies, by: by.into(), about: DVec3::ZERO, axis: DVec3::Z, angle: 0.0 }
}

fn near(a: DVec3, b: [f64; 3]) {
    assert!((a - DVec3::from(b)).length() < 1e-9, "{a} is not {b:?}");
}

#[test]
fn moves_follow_each_other() {
    let mut s = Storyboard::new("S");
    s.actions = vec![
        action(1.0, 2.0, go(vec![A, B], [10.0, 0.0, 0.0])),
        // a quarter turn about a place that has gone along by then: (5, 0, 0) is at (15, 0, 0)
        action(3.0, 1.0, ActionKind::Move { bodies: vec![A], by: DVec3::ZERO, about: DVec3::new(5.0, 0.0, 0.0), axis: DVec3::Z, angle: 90.0 }),
        action(5.0, 2.0, ActionKind::Home { bodies: vec![A] }),
    ];
    s.check().unwrap();
    assert_eq!(s.long(), 8.0);
    let at = |t: f64, b: BodyId, p: [f64; 3]| s.at(t, &|_| DVec3::ZERO, None).places.get(&b).map_or(DVec3::from(p), |q| q.transform_point3(p.into()));
    near(at(0.5, A, [1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
    near(at(2.0, A, [1.0, 2.0, 3.0]), [6.0, 2.0, 3.0]);
    near(at(3.0, B, [1.0, 2.0, 3.0]), [11.0, 2.0, 3.0]);
    // (6, 0, 0) is 1 beside the pivot: turned it is 1 in front of it
    near(at(4.0, A, [6.0, 0.0, 0.0]), [15.0, 1.0, 0.0]);
    near(at(4.0, B, [6.0, 0.0, 0.0]), [16.0, 0.0, 0.0]);
    // half way home: the middle on the line to its place, half of the turn left
    let c = at(4.0, A, [0.0; 3]);
    near(c, [15.0, -5.0, 0.0]);
    let h = 0.5f64.sqrt();
    near(at(6.0, A, [2.0, 0.0, 0.0]), [7.5 + 2.0 * h, -2.5 + 2.0 * h, 0.0]);
    near(at(7.0, A, [2.0, 0.0, 0.0]), [2.0, 0.0, 0.0]);
    assert!(!s.at(7.0, &|_| DVec3::ZERO, None).places.contains_key(&A));
    // gently: slower at the ends, half way at half time
    s.actions[0].even = false;
    assert!((s.actions[0].done(1.2) - 0.028).abs() < 1e-12 && s.actions[0].done(2.0) == 0.5);
}

#[test]
fn shown_coloured_and_seen() {
    let view = |name: &str, azimuth: f64, distance: f64| NamedView { name: name.into(), target: DVec3::ZERO, azimuth, elevation: 30.0, distance, orthographic: false, focal: 50.0, shows: None };
    let mut s = Storyboard::new("S");
    s.actions = vec![
        action(1.0, 1.0, ActionKind::Show { bodies: vec![A], on: false }),
        action(3.0, 1.0, ActionKind::Show { bodies: vec![A], on: true }),
        action(0.0, 2.0, ActionKind::Colour { bodies: vec![B], rgb: [1.0, 0.0, 0.0] }),
        action(2.0, 2.0, ActionKind::Colour { bodies: vec![B], rgb: [0.0, 0.0, 1.0] }),
        // from 350 to 10 degrees is 20 on, not 340 back; the distance doubles
        action(1.0, 2.0, ActionKind::View(view("near", 10.0, 200.0))),
    ];
    let first = view("first", 350.0, 100.0);
    let at = |t: f64| s.at(t, &|_| DVec3::ZERO, Some(&first));
    assert_eq!([0.0, 1.5, 2.0, 2.9, 3.0].map(|t| at(t).shown.get(&A).copied()), [None, None, Some(false), Some(false), Some(true)]);
    assert_eq!(at(1.0).colours[&B], ([1.0, 0.0, 0.0], 0.5));
    let (c, much) = at(3.0).colours[&B];
    assert!((c[0] - 0.5).abs() < 1e-6 && (c[2] - 0.5).abs() < 1e-6 && much == 1.0);
    let v = at(2.0).view.unwrap();
    assert!((v.azimuth - 360.0).abs() < 1e-9 && (v.distance - 100.0 * 2f64.sqrt()).abs() < 1e-9);
    assert_eq!(at(0.5).view, None);
    assert_eq!(at(9.0).view.unwrap().distance, 200.0);
}

#[test]
fn an_assembly_comes_apart_from_its_middle() {
    let mut doc = Document::new("d");
    let inner = |name: &str, bodies: Vec<BodyId>, parent: &str| Component { name: name.into(), bodies, part_number: String::new(), properties: vec![], parent: parent.into(), origin: None, grounded: false };
    doc.components = vec![inner("Box", vec![A], ""), inner("Lid", vec![B], "Box")];
    assert_eq!(parts(&doc, &[A, B, C], false), [vec![A, B], vec![C]]);
    assert_eq!(parts(&doc, &[A, B, C], true), [vec![A], vec![B], vec![C]]);
    // middles at 0, 10 and 50 on x, all as heavy: 20 is the middle
    let at = |b: BodyId| (DVec3::X * if b == A { 0.0 } else if b == B { 10.0 } else { 50.0 }, 2.0);
    let all = explode(&parts(&doc, &[A, B, C], true), &at, DVec3::splat(1.5), 1.0, 3.0, true);
    let far: Vec<(f64, f64, f64)> = all.iter().map(|a| if let ActionKind::Move { by, .. } = &a.kind { (a.at, a.long, by.x) } else { panic!() }).collect();
    assert_eq!(far, [(1.0, 1.0, 45.0), (2.0, 1.0, -30.0), (3.0, 1.0, -15.0)]);
    assert!(explode(&[vec![A]], &at, DVec3::ONE, 0.0, 1.0, false).is_empty(), "one part stays in its place");
    assert!(explode(&parts(&doc, &[A, B, C], true), &at, DVec3::Z, 0.0, 1.0, false).is_empty(), "side by side, they are not above each other");
}

#[test]
fn storyboards_are_part_of_the_design() {
    let mut doc = Document::new("d");
    let mut h = History::new();
    let mut s = Storyboard::new(" Apart ");
    s.actions = vec![action(0.0, 1.0, go(vec![A], [1.0, 0.0, 0.0]))];
    h.apply(&mut doc, &Command::SetStoryboards { storyboards: vec![s.clone()] }).unwrap();
    assert_eq!(doc.storyboards[0].name, "Apart");
    assert_eq!(doc.format_needed(), 2);
    let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(back.storyboards, doc.storyboards);
    let mut no = |s: Vec<Storyboard>| h.apply(&mut doc, &Command::SetStoryboards { storyboards: s }).unwrap_err().to_string();
    assert!(no(vec![s.clone(), s.clone()]).contains("two storyboards"));
    let with = |k: ActionKind, at: f64| Storyboard { actions: vec![action(at, 1.0, k)], ..s.clone() };
    assert!(no(vec![with(go(vec![], [1.0; 3]), 0.0)]).contains("no bodies"));
    assert!(no(vec![with(go(vec![A], [f64::NAN; 3]), 0.0)]).contains("nowhere"));
    assert!(no(vec![with(go(vec![A], [1.0; 3]), -1.0)]).contains("time"));
    assert!(no(vec![with(go(vec![A], [1.0; 3]), 4000.0)]).contains("hour"));
    h.undo(&mut doc).unwrap();
    assert!(doc.storyboards.is_empty() && doc.format_needed() == 1);
}
