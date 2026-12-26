//! The size boxes by clicks and typing, without a window. Every figure is worked out by hand from what is typed.

use super::logic::Run;
use super::*;
use crate::sketcher::typed::box_id;
use crate::sketcher::{SketchEdit, curve_points};
use construct_params::Evaluated;
use construct_sketch::snap::SnapOpts;
use construct_sketch::{Geom, Id, Kind, Sketch2d, SolveStatus};
use egui::{Event, Key, Modifiers};
use std::f64::consts::{PI, TAU};

const NONE: Modifiers = Modifiers::NONE;

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

fn angle_of(o: [f64; 2], p: [f64; 2]) -> f64 {
    (p[1] - o[1]).atan2(p[0] - o[0])
}

/// A new sketch on XY with a tool in hand, nothing snapping unless `snaps`.
fn begin(tool: Tool, snaps: bool) -> Run {
    let mut r = Run::new();
    r.textures = std::env::var_os("CONSTRUCT_PICTURES").map(|_| Default::default());
    r.a.ui_cfg.snap_objects = snaps;
    r.a.ui_cfg.snap_grid = snaps;
    r.a.ui_cfg.snap_angle = snaps;
    r.a.ui_cfg.snap_align = snaps;
    r.shown();
    r.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
    r.a.sketch.as_mut().unwrap().tool = tool;
    (0..3).for_each(|_| r.frame(vec![]));
    r
}

fn se(r: &Run) -> &SketchEdit {
    r.a.sketch.as_ref().unwrap()
}

fn go(r: &mut Run, p: [f64; 2]) {
    let q = r.a.cam.project(se(r).frame.to_world(DVec2::from(p)), r.a.viewport_size).unwrap();
    let at = r.a.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32);
    assert!(r.a.viewport_rect.contains(at), "{p:?} is not in the view");
    r.frame(vec![Event::PointerMoved(at)]);
}

fn click(r: &mut Run, p: [f64; 2]) {
    r.click_on(se(r).frame.to_world(DVec2::from(p)));
}

/// Letter by letter, as from a keyboard: the key goes with its letter.
fn write(r: &mut Run, text: &str) {
    for c in text.chars() {
        let mut e = vec![];
        if let Some(key) = Key::from_name(&c.to_uppercase().to_string()) {
            e.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: NONE });
        }
        e.push(Event::Text(c.to_string()));
        r.frame(e);
    }
}

fn near(a: [f64; 2], b: [f64; 2]) {
    assert!(dist2(a, b).sqrt() < 1e-6, "{a:?} is not {b:?}");
}

/// The dimensions as they are written, in their order.
fn dims(s: &Sketch2d) -> Vec<(&'static str, String)> {
    s.constraints.iter().filter_map(|c| Some((c.kind.label(), c.kind.value_text()?.to_string()))).collect()
}

fn count(s: &Sketch2d, f: impl Fn(&Kind) -> bool) -> usize {
    s.constraints.iter().filter(|c| f(&c.kind)).count()
}

fn curve(s: &Sketch2d, i: usize) -> (Id, Geom) {
    let c = s.curves.iter().filter(|c| !c.construction).nth(i).unwrap();
    (c.id, c.geom.clone())
}

fn ends(s: &Sketch2d, i: usize) -> [[f64; 2]; 2] {
    let (a, b) = curve(s, i).1.ends().unwrap();
    [s.pos(a).unwrap(), s.pos(b).unwrap()]
}

fn length(s: &Sketch2d, i: usize) -> f64 {
    let [a, b] = ends(s, i);
    dist2(a, b).sqrt()
}

/// The sketch holds together, says nothing twice, its construction lines are neither profile nor issue, and one undo takes
/// all that came since `was`; redo brings it back. Gives the freedom left.
fn sound(r: &mut Run, was: &Sketch2d) -> usize {
    r.frame(vec![]);
    let s = se(r).sketch.clone();
    let rep = se(r).report.clone().unwrap();
    assert!(rep.ok() && rep.redundant_equations == 0, "{rep:?} {:?}", se(r).message);
    s.validate().unwrap();
    let mut bare = s.clone();
    let guides: Vec<Id> = s.curves.iter().filter(|c| c.construction).map(|c| c.id).collect();
    bare.curves.retain(|c| !guides.contains(&c.id));
    let of = |s: &Sketch2d| {
        let (regions, issues) = s.regions();
        (regions.iter().map(|r| (r.key.clone(), r.outer.polygon())).collect::<Vec<_>>(), format!("{issues:?}"))
    };
    assert_eq!(of(&s), of(&bare));
    // and what can be picked: the same shapes under the same names, and no other issue
    let picks = |s: &Sketch2d| {
        let all = s.shapes();
        (all.picks().map(|r| (r.key.clone(), r.outer.polygon(), r.holes.iter().map(|h| h.polygon()).collect::<Vec<_>>())).collect::<Vec<_>>(), format!("{:?}", all.issues))
    };
    assert_eq!(picks(&s), picks(&bare));
    r.key(Key::Z, Modifiers::COMMAND);
    assert_eq!((&se(r).sketch.curves, &se(r).sketch.constraints, &se(r).sketch.points), (&was.curves, &was.constraints, &was.points));
    r.key(Key::Y, Modifiers::COMMAND);
    assert_eq!(se(r).sketch, s);
    rep.dof
}

/// Changes a dimension as the panel does, and says whether all still holds.
fn change(r: &mut Run, label: &str, to: &str) {
    let ev = r.a.scene.as_ref().unwrap().params.clone();
    let se = r.a.sketch.as_mut().unwrap();
    let c = se.sketch.constraints.iter_mut().find(|c| c.kind.label() == label).unwrap();
    *c.kind.value_text_mut().unwrap() = to.into();
    se.solve(&ev);
    let rep = se.report.as_ref().unwrap();
    assert!(rep.ok(), "{label} {to}: {rep:?}");
}

#[test]
fn a_line_takes_its_length_and_angle() {
    let mut r = begin(Tool::Line, false);
    click(&mut r, [3.0, 4.0]);
    r.frame(vec![]);
    let was = se(&r).sketch.clone();
    let a = [was.points[0].x, was.points[0].y];
    go(&mut r, [40.0, 30.0]);
    write(&mut r, "50");
    r.key(Key::Tab, NONE);
    write(&mut r, "30");
    r.key(Key::Enter, NONE);
    // 50 cos 30 and 50 sin 30
    let s = &se(&r).sketch;
    near(ends(s, 0)[1], [a[0] + 43.301270189, a[1] + 25.0]);
    assert_eq!(dims(s), [("Length", "50".to_string()), ("Angle", "30".to_string())]);
    assert_eq!((s.points.len(), s.curves.len(), s.constraints.len()), (3, 2, 4));
    // only its place is left
    assert_eq!(sound(&mut r, &was), 2);
    change(&mut r, "Length", "20");
    change(&mut r, "Angle", "60");
    let [p, q] = ends(&se(&r).sketch, 0);
    near([q[0] - p[0], q[1] - p[1]], [10.0, 17.320508076]);
}

#[test]
fn an_angle_goes_to_the_side_of_the_mouse_or_below() {
    for (text, mouse, up, written) in [("30", 30.0, 1.0, "30"), ("30", -30.0, -1.0, "30"), ("-30", 30.0, -1.0, "30"), ("-30", -30.0, -1.0, "30"), ("150", -30.0, -1.0, "150"), ("-0.5 rad", 30.0, -1.0, "0.5 rad")] {
        let mut r = begin(Tool::Line, false);
        click(&mut r, [0.0, 0.0]);
        let was = { r.frame(vec![]); se(&r).sketch.clone() };
        go(&mut r, [30.0, mouse]);
        write(&mut r, "20");
        r.key(Key::Tab, NONE);
        write(&mut r, text);
        r.key(Key::Enter, NONE);
        let [p, q] = ends(&se(&r).sketch, 0);
        let a: f64 = if text.contains("rad") { 0.5 } else { text.parse::<f64>().unwrap().abs().to_radians() };
        near([q[0] - p[0], q[1] - p[1]], [20.0 * a.cos(), up * 20.0 * a.sin()]);
        assert_eq!(dims(&se(&r).sketch)[1].1, written);
        assert_eq!(sound(&mut r, &was), 2);
    }
}

#[test]
fn level_and_upright_lines_are_held_as_the_mouse_does_it() {
    for (text, to) in [("0", [20.0, 0.0]), ("90", [0.0, 20.0]), ("180", [-20.0, 0.0]), ("-90", [0.0, -20.0])] {
        let mut r = begin(Tool::Line, false);
        click(&mut r, [0.0, 0.0]);
        let was = { r.frame(vec![]); se(&r).sketch.clone() };
        go(&mut r, [30.0, 22.0]);
        write(&mut r, "20");
        r.key(Key::Tab, NONE);
        write(&mut r, text);
        r.key(Key::Enter, NONE);
        let s = &se(&r).sketch;
        let [p, q] = ends(s, 0);
        near([q[0] - p[0], q[1] - p[1]], to);
        assert_eq!((s.curves.len(), dims(s).len(), count(s, |k| matches!(k, Kind::Horizontal(_) | Kind::Vertical(_)))), (1, 1, 1));
        assert_eq!(sound(&mut r, &was), 2);
    }
}

#[test]
fn what_is_not_typed_follows_the_mouse() {
    // the length alone: toward the mouse, 3 4 5
    let mut r = begin(Tool::Line, false);
    click(&mut r, [0.0, 0.0]);
    let a = se(&r).sketch.points[0].clone();
    write(&mut r, "25");
    go(&mut r, [a.x + 30.0, a.y + 40.0]);
    click(&mut r, [a.x + 30.0, a.y + 40.0]);
    let s = &se(&r).sketch;
    assert!((length(s, 0) - 25.0).abs() < 1e-9);
    let [p, q] = ends(s, 0);
    // a pixel is less than a quarter of a millimetre here
    assert!((q[0] - p[0] - 15.0).abs() < 0.3 && (q[1] - p[1] - 20.0).abs() < 0.3, "{p:?} {q:?}");
    assert_eq!(dims(s), [("Length", "25".to_string())]);
    // the chain goes on, with empty boxes
    assert!(se(&r).chain.is_some() && !se(&r).has_typed());
    // the width alone
    let mut r = begin(Tool::Rectangle, false);
    click(&mut r, [0.0, 0.0]);
    write(&mut r, "40");
    click(&mut r, [-20.0, 17.0]);
    let s = &se(&r).sketch;
    assert!((length(s, 0) - 40.0).abs() < 1e-9 && (length(s, 1) - 17.0).abs() < 0.3);
    assert_eq!(dims(s), [("Length", "40".to_string())]);
}

#[test]
fn rectangles_take_width_and_height() {
    let mut r = begin(Tool::Rectangle, false);
    let was = se(&r).sketch.clone();
    click(&mut r, [5.0, 5.0]);
    let o = se(&r).clicks[0];
    go(&mut r, [-10.0, -12.0]);
    write(&mut r, "40");
    r.key(Key::Tab, NONE);
    write(&mut r, "25");
    r.key(Key::Enter, NONE);
    let s = &se(&r).sketch;
    near(ends(s, 0)[0], [o[0] - 40.0, o[1] - 25.0]);
    near(ends(s, 2)[0], o);
    assert_eq!(dims(s), [("Length", "40".to_string()), ("Length", "25".to_string())]);
    assert_eq!(sound(&mut r, &was), 2);
    change(&mut r, "Length", "60");
    assert!((length(&se(&r).sketch, 0) - 60.0).abs() < 1e-6 && (length(&se(&r).sketch, 1) - 25.0).abs() < 1e-6);

    let mut r = begin(Tool::CenterRect, false);
    click(&mut r, [5.0, 5.0]);
    let o = se(&r).clicks[0];
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "40");
    r.key(Key::Tab, NONE);
    write(&mut r, "25");
    r.key(Key::Enter, NONE);
    let s = &se(&r).sketch;
    near(ends(s, 0)[0], [o[0] - 20.0, o[1] - 12.5]);
    near(ends(s, 2)[0], [o[0] + 20.0, o[1] + 12.5]);
    assert_eq!(sound(&mut r, &was), 2);
}

#[test]
fn a_circle_takes_its_diameter() {
    let mut r = begin(Tool::Circle, false);
    let was = se(&r).sketch.clone();
    click(&mut r, [5.0, 5.0]);
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "31.5");
    r.key(Key::Enter, NONE);
    let s = &se(&r).sketch;
    assert!(matches!(curve(s, 0).1, Geom::Circle { r, .. } if (r - 15.75).abs() < 1e-9));
    assert_eq!(dims(s), [("Diameter", "31.5".to_string())]);
    assert_eq!(sound(&mut r, &was), 2);
    change(&mut r, "Diameter", "12");
    assert!(matches!(curve(&se(&r).sketch, 0).1, Geom::Circle { r, .. } if (r - 6.0).abs() < 1e-6));
}

#[test]
fn an_arc_takes_its_radius_and_how_far_it_goes() {
    for (text, written) in [("60", "60"), ("180", "180"), ("270", "360 deg - 270 deg"), ("270 deg", "360 deg - 270 deg"), ("135*2", "360 deg - (135*2) * 1 deg")] {
        let mut r = begin(Tool::Arc, false);
        let was = se(&r).sketch.clone();
        click(&mut r, [5.0, 5.0]);
        let o = se(&r).clicks[0];
        go(&mut r, [5.0, 25.0]);
        write(&mut r, "20");
        r.key(Key::Enter, NONE);
        let from = angle_of(o, se(&r).clicks[1]);
        go(&mut r, [-10.0, 0.0]);
        write(&mut r, text);
        r.key(Key::Enter, NONE);
        let s = &se(&r).sketch;
        let turn = if text == "135*2" { 270.0 } else { text.trim_end_matches(" deg").parse::<f64>().unwrap() }.to_radians();
        let [a, b] = ends(s, 0);
        near(a, [o[0] + 20.0 * from.cos(), o[1] + 20.0 * from.sin()]);
        near(b, [o[0] + 20.0 * (from + turn).cos(), o[1] + 20.0 * (from + turn).sin()]);
        assert_eq!(dims(s), [("Radius", "20".to_string()), ("Angle", written.to_string())]);
        assert_eq!(s.curves.len(), 3);
        // its place and the way it is turned
        assert_eq!(sound(&mut r, &was), 3);
        change(&mut r, "Radius", "10");
        change(&mut r, "Angle", if turn > PI { "360 deg - 200 deg" } else { "100" });
        let s = &se(&r).sketch;
        let Geom::Arc { c, .. } = curve(s, 0).1 else { panic!() };
        let ([a, b], c) = (ends(s, 0), s.pos(c).unwrap());
        let goes = (angle_of(c, b) - angle_of(c, a)).rem_euclid(TAU).to_degrees();
        assert!((goes - if turn > PI { 200.0 } else { 100.0 }).abs() < 1e-5, "{text}: {goes}");
    }
}

#[test]
fn an_arc_through_three_points_takes_how_far_apart_its_ends_are() {
    let mut r = begin(Tool::Arc3, false);
    let was = se(&r).sketch.clone();
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [30.0, 0.0]);
    write(&mut r, "36");
    r.key(Key::Enter, NONE);
    click(&mut r, [18.0, 12.0]);
    let s = &se(&r).sketch;
    assert!((length(s, 0) - 36.0).abs() < 1e-9);
    assert_eq!(dims(s), [("Distance", "36".to_string())]);
    assert_eq!(sound(&mut r, &was), 4);
}

#[test]
fn a_polygon_takes_its_radius_and_sides() {
    for inscribed in [true, false] {
        let mut r = begin(Tool::Polygon, false);
        r.a.sketch.as_mut().unwrap().polygon_inscribed = inscribed;
        let was = se(&r).sketch.clone();
        click(&mut r, [5.0, 5.0]);
        go(&mut r, [20.0, 12.0]);
        write(&mut r, "20");
        r.key(Key::Tab, NONE);
        write(&mut r, "8");
        r.key(Key::Enter, NONE);
        let s = &se(&r).sketch;
        // eight sides: 2 r sin(22.5), or 2 r tan(22.5) round the circle
        let side = if inscribed { 15.307337295 } else { 16.568542495 };
        assert_eq!(s.curves.iter().filter(|c| !c.construction).count(), 8);
        (0..8).for_each(|i| assert!((length(s, i) - side).abs() < 1e-6));
        assert_eq!(dims(s), [(if inscribed { "Radius" } else { "Distance to line" }, "20".to_string())]);
        assert_eq!(se(&r).polygon_sides, 8);
        assert_eq!(sound(&mut r, &was), 3);
        change(&mut r, if inscribed { "Radius" } else { "Distance to line" }, "10");
        (0..8).for_each(|i| assert!((length(&se(&r).sketch, i) - side / 2.0).abs() < 1e-6));
    }
}

#[test]
fn a_slot_takes_its_length_angle_and_width() {
    let mut r = begin(Tool::Slot, false);
    let was = se(&r).sketch.clone();
    click(&mut r, [-10.0, 0.0]);
    let o = se(&r).clicks[0];
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "40");
    r.key(Key::Tab, NONE);
    write(&mut r, "30");
    r.key(Key::Enter, NONE);
    go(&mut r, [0.0, 20.0]);
    write(&mut r, "12");
    r.key(Key::Enter, NONE);
    let s = &se(&r).sketch;
    let at = |i: usize| {
        let Geom::Arc { c, a, .. } = curve(s, i).1 else { panic!() };
        assert!((dist2(s.pos(c).unwrap(), s.pos(a).unwrap()).sqrt() - 6.0).abs() < 1e-6);
        s.pos(c).unwrap()
    };
    near(at(3), o);
    near(at(1), [o[0] + 34.641016151, o[1] + 20.0]);
    assert_eq!(dims(s), [("Distance", "40".to_string()), ("Angle", "30".to_string()), ("Distance to line", "12".to_string())]);
    let area: f64 = s.regions().0.iter().map(|r| r.area).sum();
    // 40 by 12 and a circle of 6
    assert!((area - 593.0973355).abs() < 0.3, "{area}");
    assert_eq!(sound(&mut r, &was), 2);
    change(&mut r, "Distance", "50");
    change(&mut r, "Angle", "45");
    change(&mut r, "Distance to line", "10");
    let area: f64 = se(&r).sketch.regions().0.iter().map(|r| r.area).sum();
    assert!((area - 578.5398163).abs() < 0.3, "{area}");
}

/// What each typed shape divides is the same as without its construction lines, also where they cross the rim of a plate and a
/// circle in it.
#[test]
fn construction_lines_of_typed_shapes_divide_nothing() {
    let tools: [(Tool, &[&[&str]]); 8] = [
        (Tool::Line, &[&["60", "25"]]),
        (Tool::Rectangle, &[&["50", "12"]]),
        (Tool::CenterRect, &[&["90", "8"]]),
        (Tool::Circle, &[&["70"]]),
        (Tool::Arc, &[&["35"], &["250"]]),
        (Tool::Arc3, &[&["22"], &[]]),
        (Tool::Polygon, &[&["33", "5"]]),
        (Tool::Slot, &[&["45", "20"], &["9"]]),
    ];
    for (tool, steps) in tools {
        let mut r = begin(tool, false);
        let e = r.a.sketch.as_mut().unwrap();
        e.sketch.add_rectangle([-30.0, -20.0], [30.0, 20.0]);
        e.sketch.add_circle([12.0, 0.0], 9.0);
        (0..2).for_each(|_| r.frame(vec![]));
        let was = se(&r).sketch.clone();
        let alone = was.shapes().picks().count();
        click(&mut r, [1.0, 2.0]);
        if tool == Tool::Line {
            r.frame(vec![]);
        }
        let was = if tool == Tool::Line { se(&r).sketch.clone() } else { was };
        for (i, texts) in steps.iter().enumerate() {
            go(&mut r, [[24.0, 11.0], [-14.0, 16.0]][i]);
            for (k, t) in texts.iter().enumerate() {
                if k > 0 {
                    r.key(Key::Tab, NONE);
                }
                write(&mut r, t);
            }
            if texts.is_empty() { click(&mut r, [6.0, 32.0]) } else { r.key(Key::Enter, NONE) }
        }
        sound(&mut r, &was);
        // they do cross: there is more to pick than before, but for a line that ends in the open
        assert!(tool == Tool::Line || se(&r).sketch.shapes().picks().count() > alone, "{tool:?}");
        assert!(se(&r).sketch.curves.len() > was.curves.len());
    }
}

#[test]
fn a_size_may_be_a_formula_in_any_unit() {
    let mut r = Run::new();
    r.a.apply(Command::SetParam { name: "w".into(), expr: "15".into(), comment: String::new() }).unwrap();
    r.shown();
    r.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
    r.shown();
    r.a.sketch.as_mut().unwrap().tool = Tool::Rectangle;
    (0..3).for_each(|_| r.frame(vec![]));
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    // letters are part of it, not other tools, X or F
    write(&mut r, "2*w");
    r.key(Key::Tab, NONE);
    write(&mut r, "1 in");
    assert_eq!(se(&r).tool, Tool::Rectangle);
    r.key(Key::Enter, NONE);
    let s = &se(&r).sketch;
    assert!((length(s, 0) - 30.0).abs() < 1e-9 && (length(s, 1) - 25.4).abs() < 1e-9);
    assert_eq!(dims(s), [("Length", "2*w".to_string()), ("Length", "1 in".to_string())]);
    // a name to begin with, once Tab has gone into the box
    click(&mut r, [40.0, 0.0]);
    go(&mut r, [50.0, 12.0]);
    r.key(Key::Tab, NONE);
    write(&mut r, "w");
    r.key(Key::Enter, NONE);
    assert!((length(&se(&r).sketch, 4) - 15.0).abs() < 1e-9);
    // it follows the parameter
    r.a.finish_sketch(true);
    r.a.apply(Command::SetParam { name: "w".into(), expr: "20".into(), comment: String::new() }).unwrap();
    r.shown();
    let s = r.a.scene.as_ref().unwrap().sketches.values().next().unwrap().sketch.clone();
    assert!((length(&s, 0) - 40.0).abs() < 1e-6 && (length(&s, 4) - 20.0).abs() < 1e-6);
}

#[test]
fn in_inches_a_plain_number_is_inches() {
    let mut r = Run::new();
    r.a.apply(Command::SetUnits { units: construct_params::LengthUnit::Inch }).unwrap();
    r.shown();
    r.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
    r.a.sketch.as_mut().unwrap().tool = Tool::Circle;
    r.shown();
    (0..3).for_each(|_| r.frame(vec![]));
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "2");
    r.key(Key::Enter, NONE);
    assert!(matches!(curve(&se(&r).sketch, 0).1, Geom::Circle { r, .. } if (r - 25.4).abs() < 1e-9));
    change(&mut r, "Diameter", "1");
    assert!(matches!(curve(&se(&r).sketch, 0).1, Geom::Circle { r, .. } if (r - 12.7).abs() < 1e-6));
}

#[test]
fn nothing_typed_is_lost_however_slow_the_frames_are() {
    let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: NONE };
    let text = |t: &str| Event::Text(t.into());
    let mut r = begin(Tool::Rectangle, false);
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    // all in one frame
    r.frame(vec![text("3"), text("0"), key(Key::Tab), text("1"), text("8"), key(Key::Tab), key(Key::End), text("5"), key(Key::Enter)]);
    (0..8).for_each(|_| r.frame(vec![]));
    assert_eq!(dims(&se(&r).sketch), [("Length", "305".to_string()), ("Length", "18".to_string())]);
    // a digit, then letters that are tools
    click(&mut r, [40.0, 0.0]);
    go(&mut r, [50.0, 12.0]);
    r.frame(vec![key(Key::Num1), text("1"), key(Key::C), text("c"), key(Key::M), text("m")]);
    r.frame(vec![]);
    assert_eq!((se(&r).tool, se(&r).typed.boxes[0].text.as_str()), (Tool::Rectangle, "1cm"));
    // the tools' letters again after the shape
    r.key(Key::Enter, NONE);
    write(&mut r, "l");
    assert_eq!(se(&r).tool, Tool::Line);
}

#[test]
fn tab_goes_round_the_boxes_and_nowhere_else() {
    let mut r = begin(Tool::Rectangle, false);
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    let on = |r: &Run| r.ctx.memory(|m| m.focused()).and_then(|f| (0..2).find(|i| f == box_id(*i)));
    assert_eq!(on(&r), None);
    for want in [0, 1, 0] {
        r.key(Key::Tab, NONE);
        assert_eq!(on(&r), Some(want));
    }
    r.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(on(&r), Some(1));
    assert_eq!(se(&r).clicks.len(), 1);
}

#[test]
fn a_box_is_never_under_the_mouse() {
    for (tool, clicks) in [(Tool::Line, 1), (Tool::Rectangle, 1), (Tool::CenterRect, 1), (Tool::Circle, 1), (Tool::Arc, 1), (Tool::Arc, 2), (Tool::Polygon, 1), (Tool::Slot, 1), (Tool::Slot, 2)] {
        let mut r = begin(tool, false);
        (0..clicks).for_each(|i| click(&mut r, [i as f64 * 12.0, 0.0]));
        let v = r.a.viewport_rect;
        for i in 0..=24 {
            for j in 0..=24 {
                let p = v.min + egui::vec2(1.0 + (v.width() - 2.0) * i as f32 / 24.0, 1.0 + (v.height() - 2.0) * j as f32 / 24.0);
                r.frame(vec![Event::PointerMoved(p)]);
                let all: Vec<egui::Rect> = (0..2).filter_map(|i| r.a.handle_rects.get(&format!("typed-{i}")).copied()).collect();
                assert!(!all.is_empty() && all.iter().all(|b| v.contains_rect(*b) && !b.contains(p)), "{tool:?} {p:?} {all:?}");
                assert!(all.len() < 2 || !all[0].intersects(all[1]), "{tool:?} {p:?} {all:?}");
            }
        }
    }
}

#[test]
fn a_shape_left_by_a_right_click_leaves_nothing_behind() {
    // begun on a point, left, and begun again in the open: the circle is where it was begun the second time
    let mut r = begin(Tool::Circle, true);
    r.a.sketch.as_mut().unwrap().sketch.add_point(20.0, 10.0);
    r.frame(vec![]);
    click(&mut r, [20.0, 10.0]);
    let at = r.a.viewport_rect.center();
    for pressed in [true, false] {
        r.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: NONE }]);
    }
    assert!(se(&r).clicks.is_empty());
    click(&mut r, [-20.0, -10.0]);
    click(&mut r, [-10.0, -10.0]);
    let s = &se(&r).sketch;
    let Geom::Circle { c, .. } = curve(s, 0).1 else { panic!() };
    near(s.pos(c).unwrap(), [-20.0, -10.0]);
}

#[test]
fn escape_lets_go_of_the_sizes_then_of_the_shape() {
    let mut r = begin(Tool::Rectangle, false);
    let was = se(&r).sketch.clone();
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "30");
    r.key(Key::Escape, NONE);
    assert!(!se(&r).has_typed() && se(&r).clicks.len() == 1);
    r.key(Key::Escape, NONE);
    assert!(se(&r).clicks.is_empty() && se(&r).tool == Tool::Rectangle);
    assert_eq!(se(&r).sketch, was);
    // what was typed for a shape that was left is not kept for the next
    click(&mut r, [0.0, 0.0]);
    write(&mut r, "30");
    r.key(Key::Z, Modifiers::COMMAND);
    r.key(Key::Escape, NONE);
    r.key(Key::Escape, NONE);
    click(&mut r, [0.0, 0.0]);
    click(&mut r, [20.0, 12.0]);
    assert!(dims(&se(&r).sketch).is_empty());
}

#[test]
fn a_size_that_cannot_be_makes_no_shape() {
    for text in ["0", "-5", "3 deg", "2*nothing", "(4", "2,5"] {
        let mut r = begin(Tool::Circle, false);
        click(&mut r, [0.0, 0.0]);
        go(&mut r, [20.0, 12.0]);
        write(&mut r, text);
        let ev = r.a.scene.as_ref().unwrap().params.clone();
        let (cam, size) = (r.a.cam, r.a.viewport_size);
        let e = r.a.sketch.as_mut().unwrap();
        assert!(!e.click(&cam, size, e.typed.mouse.unwrap(), false, &ev));
        let said = e.message.take().unwrap();
        assert!(said.contains("Diameter") && (text != "2,5" || said.contains("a point, not a comma")), "{said}");
        r.key(Key::Enter, NONE);
        assert!(se(&r).sketch.curves.is_empty() && se(&r).clicks.len() == 1, "{text}");
        assert_eq!(se(&r).typed.boxes[0].text, text);
    }
}

#[test]
fn a_size_the_sketch_has_already_is_not_added_without_a_word() {
    // two points held in place 30 apart, and a line of 30 from one to the other
    let mut r = begin(Tool::Line, true);
    let e = r.a.sketch.as_mut().unwrap();
    for x in [0.0, 30.0] {
        let p = e.sketch.add_point(x, 10.0);
        e.sketch.point_mut(p).unwrap().fixed = true;
    }
    r.frame(vec![]);
    click(&mut r, [0.0, 10.0]);
    go(&mut r, [30.0, 10.0]);
    write(&mut r, "30");
    let ev = r.a.scene.as_ref().unwrap().params.clone();
    let (cam, size) = (r.a.cam, r.a.viewport_size);
    let e = r.a.sketch.as_mut().unwrap();
    assert!(e.click(&cam, size, e.typed.mouse.unwrap(), false, &ev));
    assert!(e.message.as_ref().unwrap().starts_with("Length was not kept"), "{:?}", e.message);
    assert!(dims(&e.sketch).is_empty() && e.report.as_ref().unwrap().ok());
    assert!((length(&e.sketch, 0) - 30.0).abs() < 1e-9);
}

#[test]
fn a_typed_shape_stays_tied_to_what_it_began_on() {
    // a circle about the origin: its middle is held there, and the size is a dimension
    let mut r = begin(Tool::Circle, true);
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "10");
    r.key(Key::Enter, NONE);
    r.frame(vec![]);
    assert_eq!(se(&r).report.as_ref().unwrap().status, SolveStatus::FullyConstrained);
    // a line toward its rim that is shorter ends in the open
    r.a.sketch.as_mut().unwrap().tool = Tool::Line;
    click(&mut r, [40.0, 0.0]);
    go(&mut r, [5.0, 0.0]);
    write(&mut r, "20");
    r.key(Key::Enter, NONE);
    let s = &se(&r).sketch;
    near(ends(s, 1)[1], [20.0, 0.0]);
    assert_eq!(count(s, |k| matches!(k, Kind::PointOnCurve(..) | Kind::Coincident(..))), 0);
    assert_eq!(count(s, |k| matches!(k, Kind::Horizontal(_))), 1);
}

/// With its length alone typed a line is held as the mouse alone holds it: level, upright, at a snapped angle and in the open.
#[test]
fn a_typed_length_keeps_what_the_mouse_gives() {
    for (to, held) in [([30.0, 0.0], 1), ([-30.0, 0.0], 1), ([0.0, 30.0], 1), ([0.0, -30.0], 1), ([25.0, 25.0], 0), ([-26.0, 15.0], 0), ([27.0, 11.0], 0)] {
        let draw = |text: &str| {
            let mut r = begin(Tool::Line, true);
            // on nothing: from the origin the axes would do it too
            click(&mut r, [5.0, 3.0]);
            go(&mut r, [5.0 + to[0], 3.0 + to[1]]);
            write(&mut r, text);
            if text.is_empty() { click(&mut r, [5.0 + to[0], 3.0 + to[1]]) } else { r.key(Key::Enter, NONE) }
            se(&r).sketch.clone()
        };
        let (mouse, typed) = (draw(""), draw("40"));
        let kinds = |s: &Sketch2d| s.constraints.iter().map(|c| c.kind.clone()).filter(|k| !k.is_dimension()).collect::<Vec<_>>();
        assert_eq!(kinds(&mouse), kinds(&typed), "{to:?}");
        assert_eq!(kinds(&typed).len(), held, "{to:?}");
        assert!((length(&typed, 0) - 40.0).abs() < 1e-9);
        // and it goes the same way
        let way = |s: &Sketch2d| { let [p, q] = ends(s, 0); angle_of(p, q) };
        assert!((way(&mouse) - way(&typed)).sin().abs() < 1e-9 && (way(&mouse) - way(&typed)).cos() > 0.0, "{to:?}");
    }
}

/// The corner of a rectangle on a point, its width or its height typed: the other goes on following the point.
#[test]
fn a_rectangle_with_one_size_typed_stays_tied_the_other_way() {
    for (tool, whole) in [(Tool::Rectangle, 1.0), (Tool::CenterRect, 2.0)] {
        for wide in [true, false] {
            let mut r = begin(tool, true);
            let e = r.a.sketch.as_mut().unwrap();
            let p = e.sketch.add_point(24.0, 17.0);
            r.frame(vec![]);
            let was = se(&r).sketch.clone();
            click(&mut r, [-5.0, -3.0]);
            // where the grid has it
            let o = se(&r).clicks[0];
            println!("begun at {o:?}");
            go(&mut r, [24.0, 17.0]);
            if !wide {
                r.key(Key::Tab, NONE);
                r.key(Key::Tab, NONE);
            }
            write(&mut r, "40");
            r.key(Key::Enter, NONE);
            let s = &se(&r).sketch;
            let free = if wide { 1 } else { 0 };
            assert!((length(s, 1 - free) - 40.0).abs() < 1e-9);
            assert!((length(s, free) - whole * if wide { 17.0 - o[1] } else { 24.0 - o[0] }).abs() < 1e-9, "{tool:?} {wide}");
            assert_eq!(count(s, |k| matches!(k, Kind::HorizontalPoints(..))), free);
            assert_eq!(count(s, |k| matches!(k, Kind::VerticalPoints(..))), 1 - free);
            assert_eq!(count(s, |k| matches!(k, Kind::Coincident(..))), 0);
            // the place is free, and one of the point's two ways
            assert_eq!(sound(&mut r, &was), 4);
            // the point is put elsewhere and held: the rectangle's far side goes along
            let ev = r.a.scene.as_ref().unwrap().params.clone();
            let e = r.a.sketch.as_mut().unwrap();
            let q = e.sketch.point_mut(p).unwrap();
            (q.x, q.y, q.fixed) = (30.0, 25.0, true);
            e.solve(&ev);
            assert!(e.report.as_ref().unwrap().ok());
            let far = e.sketch.pos(match curve(&e.sketch, 2).1 { Geom::Line { a, .. } => a, _ => panic!() }).unwrap();
            assert!((far[free] - [30.0, 25.0][free]).abs() < 1e-6, "{far:?}");
        }
    }
    // both typed: nothing of the point is left, and nothing is tied
    let mut r = begin(Tool::Rectangle, true);
    r.a.sketch.as_mut().unwrap().sketch.add_point(24.0, 17.0);
    r.frame(vec![]);
    click(&mut r, [-5.0, -3.0]);
    go(&mut r, [24.0, 17.0]);
    write(&mut r, "40");
    r.key(Key::Tab, NONE);
    write(&mut r, "10");
    r.key(Key::Enter, NONE);
    assert_eq!(count(&se(&r).sketch, |k| matches!(k, Kind::HorizontalPoints(..) | Kind::VerticalPoints(..) | Kind::Coincident(..))), 0);
}

/// The grey size is in the unit a bare number is taken in: typed as it stands, it makes the same shape.
#[test]
fn the_boxes_speak_the_unit_of_the_design() {
    use construct_params::LengthUnit::*;
    for (units, want) in [(Millimetre, "50.8 mm"), (Centimetre, "5.08 cm"), (Metre, "0.0508 m"), (Inch, "2 in"), (Foot, "0.166667 ft")] {
        let mut r = Run::new();
        r.a.apply(Command::SetUnits { units }).unwrap();
        r.shown();
        r.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
        r.a.sketch.as_mut().unwrap().tool = Tool::Circle;
        r.shown();
        (0..3).for_each(|_| r.frame(vec![]));
        click(&mut r, [0.0, 0.0]);
        // a point to snap to, an inch out
        r.a.sketch.as_mut().unwrap().sketch.add_point(25.4, 0.0);
        go(&mut r, [25.4, 0.0]);
        r.frame(vec![]);
        assert_eq!(se(&r).typed.shown, [want], "{units:?}");
        let bare = want.split(' ').next().unwrap();
        write(&mut r, bare);
        r.key(Key::Enter, NONE);
        assert!(matches!(curve(&se(&r).sketch, 0).1, Geom::Circle { r, .. } if (r - 25.4).abs() < 1e-3), "{units:?}");
    }
}

#[test]
fn a_click_beside_a_dimension_opens_it_only_between_shapes() {
    let mut r = begin(Tool::Circle, false);
    click(&mut r, [0.0, 0.0]);
    go(&mut r, [20.0, 12.0]);
    write(&mut r, "20");
    r.key(Key::Enter, NONE);
    r.frame(vec![]);
    let place = |r: &Run| {
        let e = se(r);
        e.dim_layout(&e.sketch.constraints[0], &r.a.cam, r.a.viewport_size, r.a.viewport_rect.min).unwrap().label
    };
    let at = place(&r);
    // in the middle of a shape it is the next point
    click(&mut r, [-40.0, -20.0]);
    r.click_at(at);
    assert!(se(&r).dim_edit.is_none());
    assert_eq!(se(&r).sketch.curves.len(), 2);
    let at = place(&r);
    r.click_at(at);
    assert!(se(&r).dim_edit.is_some() && se(&r).clicks.is_empty());
}

/// The sketches the tools make by clicks alone, as text.
fn by_mouse() -> String {
    let mut cam = Camera::default();
    cam.ortho = true;
    cam.look_along(DVec3::Z);
    let size = DVec2::new(1000.0, 800.0);
    let ev = Evaluated::default();
    let mut out = String::new();
    for (tool, name, _) in Tool::ALL {
        for snaps in [false, true] {
            for inscribed in [true, false] {
                let mut s = Sketch2d::default();
                s.add_line_xy([-30.0, -20.0], [30.0, -20.0]);
                s.add_circle([25.0, 20.0], 6.0);
                let mut e = SketchEdit::new(FeatureId(1), s, construct_geom::Frame3::WORLD, true, true);
                e.tool = tool;
                e.polygon_inscribed = inscribed;
                e.opts = SnapOpts { objects: snaps, grid: snaps, angle: snaps, align: snaps, ..Default::default() };
                for p in [[0.0, 0.0], [20.0, 10.0], [8.0, 21.0], [-18.0, 9.0], [-30.0, -20.0], [25.0, 20.0], [4.0, 4.0], [31.0, 20.0], [0.0, -20.0], [-7.0, 30.0], [-7.0, 12.0], [13.0, 12.0]] {
                    let q = cam.project(DVec3::new(p[0], p[1], 0.0), size).unwrap();
                    e.click(&cam, size, q, false, &ev);
                    e.settle();
                }
                e.finish_spline(&ev, false);
                out += &format!("{name} {snaps} {inscribed}: {}\n", serde_json::to_string(&e.sketch).unwrap());
            }
        }
    }
    out
}

/// Without typing, every tool makes what it made before there were boxes (commit eb47820), to the last constraint.
#[test]
fn the_mouse_alone_makes_what_it_made_before() {
    let now = by_mouse();
    if let Ok(to) = std::env::var("CONSTRUCT_WRITE") {
        std::fs::write(to, &now).unwrap();
    }
    let was = include_str!("typed_before.txt").replace("\r\n", "\n");
    assert_eq!(now.lines().count(), was.lines().count());
    for (a, b) in now.lines().zip(was.lines()) {
        let (name, a) = a.split_once(": ").unwrap();
        let (a, b): (Sketch2d, Sketch2d) = (serde_json::from_str(a).unwrap(), serde_json::from_str(b.split_once(": ").unwrap().1).unwrap());
        assert_eq!((a.constraints, a.next_id), (b.constraints, b.next_id), "{name}");
        assert_eq!(a.points.len(), b.points.len(), "{name}");
        // the last digits of sines are not the same on every system
        assert!(a.points.iter().zip(&b.points).all(|(p, q)| p.id == q.id && p.fixed == q.fixed && (p.x - q.x).hypot(p.y - q.y) < 1e-6), "{name}");
        assert_eq!(a.curves.iter().map(|c| (c.id, c.construction, curve_points(&c.geom))).collect::<Vec<_>>(), b.curves.iter().map(|c| (c.id, c.construction, curve_points(&c.geom))).collect::<Vec<_>>(), "{name}");
    }
}

/// A picture of every tool half drawn, and of what it made, into the folder CONSTRUCT_PICTURES, to be looked at.
#[test]
#[ignore]
fn pictures_of_the_boxes() {
    let _one = super::frames::alone();
    if _one.is_none() {
        return;
    }
    let to = PathBuf::from(std::env::var("CONSTRUCT_PICTURES").expect("a folder"));
    let screen = super::frames::Screen::new(super::frames::card().expect("a graphics card"));
    let save = |r: &mut Run, name: &str| {
        r.frame(vec![]);
        let px = screen.window(r);
        r.textures = Some(Default::default());
        let f = std::fs::File::create(to.join(format!("{name}.png"))).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), super::frames::SIZE[0], super::frames::SIZE[1]);
        e.set_color(png::ColorType::Rgb);
        e.write_header().unwrap().write_image_data(px.as_flattened()).unwrap();
    };
    // the sizes typed at each step, with where the mouse is then
    type Steps = &'static [([f64; 2], &'static [&'static str])];
    let all: [(Tool, &str, Steps); 9] = [
        (Tool::Circle, "wrong", &[([20.0, 10.0], &["2,5"])]),
        (Tool::Line, "line", &[([30.0, 20.0], &["45", "35"])]),
        (Tool::Rectangle, "rectangle", &[([30.0, 20.0], &["45", ""])]),
        (Tool::CenterRect, "centre-rectangle", &[([25.0, 15.0], &["45", "2*12"])]),
        (Tool::Circle, "circle", &[([20.0, 10.0], &["40"])]),
        (Tool::Arc, "arc", &[([25.0, 0.0], &["25"]), ([-10.0, 15.0], &["250"])]),
        (Tool::Arc3, "arc-3", &[([35.0, 5.0], &["40"]), ([20.0, 18.0], &[])]),
        (Tool::Polygon, "polygon", &[([20.0, 8.0], &["22", "7"])]),
        (Tool::Slot, "slot", &[([30.0, 12.0], &["35", "25"]), ([5.0, 14.0], &["16"])]),
    ];
    for (tool, name, steps) in all {
        let mut r = begin(tool, true);
        click(&mut r, [0.0, 0.0]);
        for (i, (mouse, texts)) in steps.iter().enumerate() {
            go(&mut r, *mouse);
            if i == 0 {
                save(&mut r, &format!("{name}-mouse"));
            }
            for (k, t) in texts.iter().enumerate() {
                if k > 0 {
                    r.key(Key::Tab, NONE);
                }
                write(&mut r, t);
            }
            save(&mut r, &format!("{name}-typed-{i}"));
            if texts.is_empty() { click(&mut r, *mouse) } else { r.key(Key::Enter, NONE) }
        }
        save(&mut r, &format!("{name}-made"));
    }
    // a design in inches, and a rectangle whose other side is tied to a point
    let mut r = begin(Tool::Rectangle, true);
    r.a.apply(Command::SetUnits { units: construct_params::LengthUnit::Inch }).unwrap();
    r.a.sketch.as_mut().unwrap().sketch.add_point(24.0, 17.0);
    r.frame(vec![]);
    click(&mut r, [-5.0, -3.0]);
    go(&mut r, [24.0, 17.0]);
    save(&mut r, "inch-mouse");
    write(&mut r, "1.5");
    save(&mut r, "inch-typed");
    r.key(Key::Enter, NONE);
    save(&mut r, "inch-made");
}
