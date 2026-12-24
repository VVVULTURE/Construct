//! Cases where the tools, the solver or the profiles once gave a wrong answer.

use construct_sketch::solve::{SolveStatus, solve};
use construct_sketch::*;
use std::f64::consts::{PI, TAU};

type P = [f64; 2];

fn eval(t: &str, angle: bool) -> Result<f64, String> {
    let v: f64 = t.parse().map_err(|_| format!("{t}?"))?;
    Ok(if angle { v.to_radians() } else { v })
}

fn far(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn ends(s: &Sketch2d, c: Id) -> (P, P) {
    let (a, b) = s.curve(c).unwrap().geom.ends().unwrap();
    (s.pos(a).unwrap(), s.pos(b).unwrap())
}

fn hold(s: &mut Sketch2d, points: &[Id]) {
    points.iter().for_each(|p| s.point_mut(*p).unwrap().fixed = true);
}

fn size(s: &Sketch2d) -> P {
    let range = |v: Vec<f64>| v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min);
    [range(s.points.iter().map(|p| p.x).collect()), range(s.points.iter().map(|p| p.y).collect())]
}

#[test]
fn an_arc_cuts_at_its_start_too() {
    for k in 0..500 {
        let t = k as f64;
        for scale in [1.0, 1000.0] {
            let mut s = Sketch2d::default();
            let arc = s.add_arc([(t * 7.3 % 50.0) * scale, (t * 3.1 % 40.0) * scale], (1.0 + t * 0.37 % 20.0) * scale, t * 0.61, t * 0.61 + 2.0);
            let (p, _) = ends(&s, arc);
            let d = [(t * 1.7).cos() * 40.0 * scale, (t * 1.7).sin() * 40.0 * scale];
            let (l, ..) = s.add_line_xy([p[0] - d[0], p[1] - d[1]], [p[0] + d[0], p[1] + d[1]]);
            let pieces = s.break_at_crossings(l).unwrap();
            assert!(pieces.iter().any(|i| far(ends(&s, *i).0, p) < 1e-6), "{k} {scale}");
        }
    }
}

#[test]
fn a_line_that_touches_a_circle_is_one_cut() {
    for k in 0..500 {
        let t = k as f64 * 0.61;
        let (r, c) = (1.0 + k as f64 * 1.7, [k as f64 * 3.3, -5.0]);
        let mut s = Sketch2d::default();
        let (circle, _) = s.add_circle(c, r);
        let (p, d) = ([c[0] + r * t.cos(), c[1] + r * t.sin()], [-t.sin() * 2.0 * r, t.cos() * 2.0 * r]);
        s.add_line_xy([p[0] - d[0], p[1] - d[1]], [p[0] + d[0], p[1] + d[1]]);
        assert_eq!(s.break_at_crossings(circle).unwrap().len(), 1, "{k}");
    }
    // nor are two lines that end at one place of it, where its angles start
    for k in 0..500 {
        let (c, r) = ([k as f64 * 0.37, k as f64 * 0.71], 1.0 + k as f64 * 0.13);
        let mut s = Sketch2d::default();
        let (circle, _) = s.add_circle(c, r);
        for t in [0.3 + k as f64 * 0.001, -0.7 + k as f64 * 0.002] {
            s.add_line_xy([c[0] + r, c[1]], [c[0] + r + 9.0 * t.cos(), c[1] + 9.0 * t.sin()]);
        }
        assert_eq!(s.break_at_crossings(circle).unwrap().len(), 1, "{k}");
    }
}

#[test]
fn an_arc_is_trimmed_at_the_end_that_was_clicked() {
    let mut s = Sketch2d::default();
    let arc = s.add_arc([0.0, 0.0], 10.0, 0.0, PI);
    s.add_line_xy([0.0, 5.0], [0.0, 15.0]);
    // a hair below its right end
    s.trim(arc, [10.0, -0.05]).unwrap();
    let (a, b) = ends(&s, arc);
    assert!(far(a, [0.0, 10.0]) < 1e-9 && far(b, [-10.0, 0.0]) < 1e-9, "{a:?} {b:?}");
}

#[test]
fn rounding_a_corner_keeps_the_size() {
    for chamfer in [false, true] {
        let mut s = Sketch2d::default();
        let l = s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        s.constrain(Kind::Length { l: l[0], value: "40".into() });
        s.constrain(Kind::Length { l: l[1], value: "20".into() });
        let dof = solve(&mut s, &eval).dof;
        // all four, so that both ends of a dimensioned side go
        let corners: Vec<Id> = l.iter().map(|l| s.curve(*l).unwrap().geom.ends().unwrap().0).collect();
        for c in corners {
            if chamfer { s.chamfer_corner(c, 5.0).unwrap() } else { s.fillet_corner(c, 5.0, "5").unwrap() };
            let rep = solve(&mut s, &eval);
            assert!(rep.ok() && rep.redundant_equations == 0, "{rep:?}");
            let wh = size(&s);
            assert!((wh[0] - 40.0).abs() < 1e-6 && (wh[1] - 20.0).abs() < 1e-6, "{chamfer} {wh:?}");
        }
        if !chamfer {
            assert_eq!(solve(&mut s, &eval).dof, dof);
        }
        // and the dimension still drives it
        let c = s.constraints.iter_mut().find(|c| c.kind.value_text() == Some("40")).unwrap();
        *c.kind.value_text_mut().unwrap() = "60".into();
        assert!(solve(&mut s, &eval).ok());
        assert!((size(&s)[0] - 60.0).abs() < 1e-6);
    }
}

#[test]
fn every_corner_of_a_centre_rectangle_can_be_rounded() {
    let mut s = Sketch2d::default();
    let l = s.add_center_rectangle([0.0, 0.0], [20.0, 10.0]);
    let corners: Vec<Id> = l.iter().map(|l| s.curve(*l).unwrap().geom.ends().unwrap().0).collect();
    for c in &corners {
        s.fillet_corner(*c, 2.0, "2").unwrap();
    }
    assert!(solve(&mut s, &eval).ok());
    let area = s.regions().0[0].area;
    assert!((area - (800.0 - (4.0 - PI) * 4.0)).abs() < 0.05, "{area}");
    let mut s = Sketch2d::default();
    let l = s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let c = s.curve(l[0]).unwrap().geom.ends().unwrap().1;
    for r in [0.0, -2.0, f64::NAN] {
        assert!(s.fillet_corner(c, r, "r").is_err(), "{r}");
    }
}

#[test]
fn dimensions_can_start_from_nothing() {
    // what is asked, from where the points are in line, on the line, in one place or parallel
    for value in [10.0, 0.0] {
        for k in 0..4 {
            let mut s = Sketch2d::default();
            let (l, a, b) = s.add_line_xy([0.0, 0.0], [20.0, 0.0]);
            let p = s.add_point(0.0, 0.0);
            hold(&mut s, &[a, b]);
            let v = value.to_string();
            let kind = match k {
                0 => Kind::HorizontalDistance { a, b: p, value: v },
                1 => Kind::VerticalDistance { a, b: p, value: v },
                2 => Kind::PointLineDistance { p, l, value: v },
                _ => Kind::Distance { a, b: p, value: v },
            };
            s.constrain(kind.clone());
            let rep = solve(&mut s, &eval);
            assert!((s.measure(&kind).unwrap() - value).abs() < 1e-7, "{k} {value} {rep:?}");
            // one freedom less, or both for two points in one place
            assert_eq!((rep.dof, rep.redundant_equations), (if k == 3 && value == 0.0 { 0 } else { 1 }, 0), "{k} {value}");
        }
    }
    for (start, want) in [(0.0, 30.0), (180.0, 30.0), (0.0, 0.0), (180.0, 180.0), (9.0, 0.0), (171.0, 180.0), (-9.0, 60.0), (-171.0, 170.0)] {
        let mut s = Sketch2d::default();
        let (l1, a, b) = s.add_line_xy([0.0, 0.0], [20.0, 0.0]);
        let t = f64::to_radians(start);
        let (l2, c, _) = s.add_line_xy([0.0, 5.0], [20.0 * t.cos(), 5.0 + 20.0 * t.sin()]);
        hold(&mut s, &[a, b, c]);
        let kind = Kind::Angle { l1, l2, value: want.to_string() };
        s.constrain(kind.clone());
        let rep = solve(&mut s, &eval);
        assert_eq!((&rep.status, rep.redundant_equations), (&SolveStatus::UnderConstrained(1), 0), "{start} {want}");
        assert!((s.measure(&kind).unwrap().to_degrees() - want).abs() < 1e-6, "{start} {want}");
    }
}

/// The curves of a sketch that solving moves, by how much at most.
fn moves(s: &mut Sketch2d) -> f64 {
    let before = s.clone();
    let rep = solve(s, &eval);
    assert!(rep.ok(), "{rep:?}");
    s.points.iter().zip(&before.points).map(|(a, b)| far([a.x, a.y], [b.x, b.y])).fold(0.0, f64::max)
}

#[test]
fn what_held_for_a_piece_cut_away_goes_with_it() {
    for curvature in [true, false] {
        for cut_line in [true, false] {
            let mut s = Sketch2d::default();
            let (w, ids) = s.add_spline(&[[0.0, 0.0], [8.0, 6.0], [18.0, -4.0], [27.0, 5.0], [36.0, 0.0], [44.0, 3.0]], false);
            let q = s.add_point(-20.0, -10.0);
            let l = s.add_line(q, ids[0]);
            s.constrain(if curvature { Kind::Curvature(l, w) } else { Kind::Tangent(l, w) });
            assert!(solve(&mut s, &eval).ok());
            let x = if cut_line { -10.0 } else { 12.0 };
            s.add_line_xy([x, -30.0], [x, 30.0]);
            let joint = s.pos(ids[0]).unwrap();
            // broken, the joint is that of the other piece of the line
            let mut whole = s.clone();
            whole.break_at_crossings(if cut_line { l } else { w }).unwrap();
            assert!(whole.constraints.iter().any(|c| matches!(c.kind, Kind::Curvature(..) | Kind::Tangent(..))), "{curvature} {cut_line}");
            assert!(moves(&mut whole) < 1e-6);
            // trimmed there, it is gone
            s.trim(if cut_line { l } else { w }, joint).unwrap();
            assert!(moves(&mut s) < 1e-6, "{curvature} {cut_line}");
        }
    }
    // a point on the part of an ellipse that went
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    let p = s.add_point(-8.0, 0.0);
    hold(&mut s, &[p]);
    s.constrain(Kind::PointOnCurve(p, e));
    s.add_line_xy([0.0, -9.0], [0.0, 9.0]);
    s.trim(e, [-7.9, 0.4]).unwrap();
    assert!(moves(&mut s) < 1e-6);
}

#[test]
fn pieces_of_a_line_or_arc_stay_in_line() {
    let mut s = Sketch2d::default();
    let (l, ..) = s.add_line_xy([0.0, 0.0], [40.0, 0.0]);
    s.constrain(Kind::Horizontal(l));
    for x in [10.0, 20.0] {
        s.add_line_xy([x, -5.0], [x, 5.0]);
    }
    let dof = solve(&mut s, &eval).dof;
    let mut broken = s.clone();
    s.trim(l, [15.0, 0.0]).unwrap();
    let rep = solve(&mut s, &eval);
    // the two new ends are held where the line meets those that cut it
    assert_eq!((rep.dof, rep.redundant_equations), (dof, 0));
    // broken, each of them can slide along
    broken.break_at_crossings(l).unwrap();
    let rep = solve(&mut broken, &eval);
    assert_eq!((rep.dof, rep.redundant_equations), (dof + 2, 0));
    // a circle broken in four keeps one radius
    let mut s = Sketch2d::default();
    let (c, _) = s.add_circle([0.0, 0.0], 5.0);
    s.add_line_xy([-9.0, 1.0], [9.0, 1.0]);
    s.add_line_xy([1.0, -9.0], [1.0, 9.0]);
    let dof = solve(&mut s, &eval).dof;
    let arcs = s.break_at_crossings(c).unwrap();
    // all the way round, the last arc's own equation says nothing new
    let rep = solve(&mut s, &eval);
    assert_eq!((arcs.len(), rep.dof, rep.redundant_equations), (4, dof + 4, 1));
}

#[test]
fn an_offset_that_closes_a_neck_is_refused() {
    // two squares and a bridge 2 wide between them
    let mut s = Sketch2d::default();
    let ids = s.add_polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 9.0], [40.0, 9.0], [40.0, 0.0], [60.0, 0.0], [60.0, 20.0], [40.0, 20.0], [40.0, 11.0], [20.0, 11.0], [20.0, 20.0], [0.0, 20.0]]);
    assert!(s.clone().offset_curves(&ids, 1.5).is_err());
    assert_eq!(s.clone().offset_curves(&ids, 0.5).unwrap().len(), 12);
    assert_eq!(s.offset_curves(&ids, -1.5).unwrap().len(), 12);
}

#[test]
fn a_mirrored_circle_keeps_the_size_of_the_first() {
    let mut s = Sketch2d::default();
    let (axis, ..) = s.add_line_xy([0.0, -9.0], [0.0, 9.0]);
    let (c, _) = s.add_circle([10.0, 0.0], 3.0);
    let m = s.mirror_curves(&[c], axis).unwrap();
    s.constrain(Kind::Radius { c, value: "5".into() });
    assert!(solve(&mut s, &eval).ok());
    assert!(matches!(s.curve(m[0]).unwrap().geom, Geom::Circle { r, .. } if (r - 5.0).abs() < 1e-7));
}

#[test]
fn a_bow_tie_is_told_and_a_double_circle_counts_once() {
    let mut s = Sketch2d::default();
    s.add_polygon(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]]);
    let (r, issues) = s.regions();
    assert!(matches!(issues[..], [SketchIssue::Crossing { .. }]), "{issues:?}");
    assert!(r.iter().all(|r| r.centroid[0].is_finite()));
    let mut s = Sketch2d::default();
    let (a, _) = s.add_circle([0.0, 0.0], 5.0);
    let (b, _) = s.add_circle([0.0, 0.0], 5.0);
    let (r, issues) = s.regions();
    assert_eq!((r.len(), &issues[..]), (1, &[SketchIssue::Double { a, b }][..]));
}

#[test]
fn a_hole_close_to_a_round_wall_is_a_hole() {
    // the corner of a square and a circle between two of the places a circle is looked at
    let t = TAU / 192.0;
    for gap in [0.5, 0.1, 0.04, 0.02, 0.001] {
        let mut s = Sketch2d::default();
        s.add_circle([0.0, 0.0], 100.0);
        let mut c = s.clone();
        let r = 100.0 - gap;
        s.add_polygon(&[0.0, 1.0, 2.0, 3.0].map(|k| [r * (t + k * PI / 2.0).cos(), r * (t + k * PI / 2.0).sin()]));
        c.add_circle([(r - 10.0) * t.cos(), (r - 10.0) * t.sin()], 10.0);
        for s in [s, c] {
            let (r, issues) = s.regions();
            assert_eq!((r.len(), r[0].holes.len(), issues.len()), (1, 1, 0), "{gap} {issues:?}");
        }
    }
    // and one that does reach through the wall is told
    let mut s = Sketch2d::default();
    s.add_circle([0.0, 0.0], 100.0);
    s.add_circle([90.02 * t.cos(), 90.02 * t.sin()], 10.0);
    assert!(matches!(s.regions().1[..], [SketchIssue::Crossing { .. }]));
}

/// A corner that is held in place still holds the shape after it was rounded.
#[test]
fn a_fixed_corner_that_is_rounded_still_holds() {
    let mut s = Sketch2d::default();
    let lines = s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let Some(Geom::Line { a: corner, .. }) = s.curve(lines[0]).map(|c| c.geom.clone()) else { panic!() };
    s.point_mut(corner).unwrap().fixed = true;
    s.constrain(Kind::Length { l: lines[0], value: "40".into() });
    s.constrain(Kind::Length { l: lines[1], value: "20".into() });
    assert_eq!(solve(&mut s, &eval).dof, 0);
    s.fillet_corner(corner, 5.0, "5").unwrap();
    let r = solve(&mut s, &eval);
    assert!(r.ok() && r.dof == 0, "{r:?}");
    assert_eq!(s.pos(corner), Some([0.0, 0.0]));
    // also with nothing measured to it: only the two sizes are free
    let mut s = Sketch2d::default();
    let lines = s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let Some(Geom::Line { a: corner, .. }) = s.curve(lines[0]).map(|c| c.geom.clone()) else { panic!() };
    s.point_mut(corner).unwrap().fixed = true;
    assert_eq!(solve(&mut s, &eval).dof, 2);
    s.chamfer_corner(corner, 5.0).unwrap();
    assert!(s.point(corner).is_some_and(|p| p.fixed));
}

/// Rounded places written with two to six digits, as files have them, are off by a hair from tangent;
/// that is no crossing.
#[test]
fn rounded_corners_from_a_file_do_not_cross() {
    for i in 0..2000 {
        let digits = 10f64.powi(2 + i % 5);
        let cut = |v: f64| (v * digits).round() / digits;
        let (turn, r) = (i as f64 * 0.0157, 1.0 + i as f64 * 0.05);
        let at = |x: f64, y: f64| [cut(x * turn.cos() - y * turn.sin()), cut(x * turn.sin() + y * turn.cos())];
        let (w, h) = (4.0 * r, 3.0 * r);
        let mut s = Sketch2d::default();
        // corners: centre, start and end of each arc
        let c = [[w - r, r], [w - r, h - r], [r, h - r], [r, r]];
        let e = [[w - r, 0.0], [w, r], [w, h - r], [w - r, h], [r, h], [0.0, h - r], [0.0, r], [r, 0.0]];
        let p: Vec<_> = e.iter().map(|q| { let q = at(q[0], q[1]); s.add_point(q[0], q[1]) }).collect();
        for k in 0..4 {
            let q = at(c[k][0], c[k][1]);
            let m = s.add_point(q[0], q[1]);
            let id = s.alloc();
            s.curves.push(SCurve { id, geom: Geom::Arc { c: m, a: p[2 * k], b: p[2 * k + 1] }, construction: false });
            s.add_line(p[2 * k + 1], p[(2 * k + 2) % 8]);
        }
        let (regions, issues) = s.regions();
        assert!(regions.len() == 1 && issues.is_empty(), "{i}: {issues:?}");
    }
}
