//! The outcomes of a study side by side: a small picture of each, in what order they stand, two of
//! them compared, and all in a chart of weight against movement.

use super::sim::{BAD, DONE, NEED, mark};
use super::*;
use construct_mesh::TriMesh;
use construct_model::generative::{JoinOutcome, Verdict};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) enum Order {
    #[default]
    Tried,
    Lightest,
    Safest,
    Stiffest,
}

impl Order {
    pub const ALL: [(Order, &'static str); 4] = [(Order::Tried, "as tried"), (Order::Lightest, "lightest first"), (Order::Safest, "safest first"), (Order::Stiffest, "stiffest first")];
}

/// The outcomes of a study by their place in the list, in order. What has no such figure comes last.
pub(super) fn ordered(all: &[JoinOutcome], study: &str, by: Order, holding: bool) -> Vec<usize> {
    let mut v: Vec<usize> = (0..all.len()).filter(|i| all[*i].study == study && (!holding || all[*i].holds)).collect();
    let figure = |i: usize| {
        let o = &all[i];
        match by {
            Order::Tried => 0.0,
            Order::Lightest => if o.failed.is_empty() { o.mass } else { f64::INFINITY },
            Order::Safest => o.worst().map_or(f64::INFINITY, |w| -w.0),
            Order::Stiffest => o.worst().map_or(f64::INFINITY, |w| w.1),
        }
    };
    v.sort_by(|a, b| figure(*a).total_cmp(&figure(*b)));
    v
}

/// The colour that stands for how surely one holds.
pub(super) fn colour(o: &JoinOutcome) -> Color32 {
    match o.verdict() {
        Verdict::Holds => DONE,
        Verdict::No => BAD,
        _ => NEED,
    }
}

/// A picture of a shape from the front, right and above, without perspective, on a clear ground.
pub(super) fn picture(m: &TriMesh, size: [usize; 2]) -> egui::ColorImage {
    egui::ColorImage::new(size, drawn(m, size))
}

fn drawn(m: &TriMesh, [w, h]: [usize; 2]) -> Vec<Color32> {
    let mut img = vec![Color32::TRANSPARENT; w * h];
    // across, up and towards the eye
    let to = glam::Vec3::new(0.55, -0.70, 0.45).normalize();
    let across = glam::Vec3::Z.cross(to).normalize();
    let up = to.cross(across);
    let at: Vec<glam::Vec3> = m.positions.iter().map(|p| { let p = glam::Vec3::from(*p); glam::Vec3::new(p.dot(across), p.dot(up), p.dot(to)) }).collect();
    let (lo, hi) = at.iter().fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(a, b), p| (a.min(*p), b.max(*p)));
    if !lo.is_finite() {
        return img;
    }
    let size = (hi - lo).max(glam::Vec3::splat(1e-6));
    let scale = ((w as f32 - 6.0) / size.x).min((h as f32 - 6.0) / size.y);
    let mid = (lo + hi) / 2.0;
    let mut near = vec![f32::NEG_INFINITY; w * h];
    for t in m.indices.chunks_exact(3) {
        let q = [0, 1, 2].map(|k| { let p = at[t[k] as usize] - mid; glam::Vec3::new(w as f32 / 2.0 + p.x * scale, h as f32 / 2.0 - p.y * scale, p.z) });
        let area = (q[1].x - q[0].x) * (q[2].y - q[0].y) - (q[1].y - q[0].y) * (q[2].x - q[0].x);
        // (down the picture is down in y: what faces the eye runs the other way round)
        if area > -1e-9 {
            continue;
        }
        let p = [0, 1, 2].map(|k| glam::Vec3::from(m.positions[t[k] as usize]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        let light = 0.35 + 0.65 * n.dot(glam::Vec3::new(0.25, -0.45, 0.86)).max(0.0);
        let col = Color32::from_rgb((225.0 * light) as u8, (180.0 * light) as u8, (95.0 * light) as u8);
        let range = |v: [f32; 3], most: usize| (v.iter().copied().fold(f32::INFINITY, f32::min).floor().max(0.0) as usize, (v.iter().copied().fold(0.0, f32::max).ceil() as usize).min(most - 1));
        let ((x0, x1), (y0, y1)) = (range(q.map(|p| p.x), w), range(q.map(|p| p.y), h));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let side = |a: glam::Vec3, b: glam::Vec3| ((b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x)) / area;
                let (a, b, c) = (side(q[1], q[2]), side(q[2], q[0]), side(q[0], q[1]));
                if a < 0.0 || b < 0.0 || c < 0.0 {
                    continue;
                }
                let z = a * q[0].z + b * q[1].z + c * q[2].z;
                if z > near[y * w + x] {
                    (near[y * w + x], img[y * w + x]) = (z, col);
                }
            }
        }
    }
    img
}

/// Weight against movement of those that have both, each by its number. Gives the one that was clicked.
pub(super) fn chart(ui: &mut egui::Ui, all: &[JoinOutcome], of: &[usize], shown: Option<usize>) -> Option<usize> {
    let points: Vec<(usize, f64, f64)> = of.iter().filter_map(|i| all[*i].worst().map(|w| (*i, all[*i].mass, w.1))).collect();
    if points.len() < 2 {
        return None;
    }
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 150.0), egui::Sense::hover());
    let p = ui.painter().with_clip_rect(r);
    let area = egui::Rect::from_min_max(r.min + egui::vec2(8.0, 20.0), r.max - egui::vec2(8.0, 20.0));
    p.rect_filled(r, 6.0, Color32::from_rgb(30, 33, 40));
    let most = |v: fn(&(usize, f64, f64)) -> f64| points.iter().map(v).fold(0.0, f64::max).max(1e-12) * 1.12;
    let (mx, my) = (most(|p| p.1), most(|p| p.2));
    p.line_segment([area.left_top(), area.left_bottom()], egui::Stroke::new(1.0, Color32::GRAY));
    p.line_segment([area.left_bottom(), area.right_bottom()], egui::Stroke::new(1.0, Color32::GRAY));
    let font = egui::FontId::proportional(11.0);
    p.text(r.left_top() + egui::vec2(8.0, 4.0), egui::Align2::LEFT_TOP, format!("moves, up to {my:.4} mm"), font.clone(), Color32::LIGHT_GRAY);
    p.text(r.right_bottom() - egui::vec2(8.0, 4.0), egui::Align2::RIGHT_BOTTOM, format!("weight, up to {mx:.1} g"), font.clone(), Color32::LIGHT_GRAY);
    p.text(area.left_bottom() + egui::vec2(8.0, -4.0), egui::Align2::LEFT_BOTTOM, "light and stiff", font.clone(), Color32::DARK_GRAY);
    let mut hit = None;
    for (i, x, y) in points {
        let at = egui::pos2(area.left() + area.width() * (x / mx) as f32, area.bottom() - area.height() * (y / my) as f32);
        let b = ui.interact(egui::Rect::from_center_size(at, egui::vec2(16.0, 16.0)), ui.scope_id().with(("outcome-dot", i)), egui::Sense::click()).on_hover_text(format!("{:.2} g, moves {y:.4} mm; click to show it", x));
        mark(ui, &format!("try-dot-{i}"), &b);
        let on = shown == Some(i);
        p.circle(at, if on || b.hovered() { 7.0 } else { 5.0 }, colour(&all[i]), egui::Stroke::new(if on { 2.0 } else { 0.0 }, Color32::WHITE));
        p.text(at + egui::vec2(9.0, -2.0), egui::Align2::LEFT_BOTTOM, format!("{}", i + 1), font.clone(), Color32::WHITE);
        if b.clicked() {
            hit = Some(i);
        }
    }
    hit
}

/// The figures of two, row by row, and which is better where that can be said: 0, 1 or neither.
pub(super) fn compared(a: &JoinOutcome, b: &JoinOutcome) -> Vec<(&'static str, [String; 2], Option<usize>)> {
    let row = |name, f: &dyn Fn(&JoinOutcome) -> Option<f64>, digits: usize, unit: &str, less: bool| {
        let v = [f(a), f(b)];
        let better = match v {
            [Some(x), Some(y)] if x != y => Some(usize::from((x < y) != less)),
            _ => None,
        };
        (name, v.map(|v| v.map_or("–".into(), |v| format!("{v:.digits$}{unit}"))), better)
    };
    let shape = |o: &JoinOutcome| o.failed.is_empty();
    let (x, y) = (a.verdict(), b.verdict());
    vec![
        ("result", [a, b].map(|o| if shape(o) { o.result() } else { "no shape".into() }), if x == y || a.supports != b.supports { None } else { Some(usize::from(y > x)) }),
        ("asked for", [a, b].map(|o| o.asked()), None),
        row("weight", &|o| shape(o).then_some(o.mass), 2, " g", true),
        row("safety", &|o| o.worst().map(|w| w.0), 2, "", false),
        row("safety, finer", &|o| o.smooth.as_ref()?.finer, 2, "", false),
        row("moves", &|o| o.worst().map(|w| w.1), 4, " mm", true),
        row("thinnest", &|o| shape(o).then_some(o.thinnest), 2, " mm", false),
        row("hanging cells", &|o| shape(o).then_some(o.hanging as f64), 0, "", true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use construct_model::generative::CaseFigures;

    fn o(mass: f64, safety: f64, movement: f64, holds: bool) -> JoinOutcome {
        JoinOutcome { study: "A".into(), mass, holds, cases: vec![CaseFigures { stress: Some(1.0), safety: Some(safety), movement: Some(movement), ..Default::default() }], ..Default::default() }
    }

    #[test]
    fn outcomes_stand_in_the_order_asked_for() {
        let failed = JoinOutcome { study: "A".into(), failed: "no".into(), ..Default::default() };
        let other = JoinOutcome { study: "B".into(), ..o(0.1, 9.0, 0.0, true) };
        let all = [failed, o(5.0, 2.0, 0.3, true), o(3.0, 1.0, 0.2, false), other, o(4.0, 3.0, 0.1, true)];
        let by = |b| ordered(&all, "A", b, false);
        assert_eq!([by(Order::Tried), by(Order::Lightest), by(Order::Safest), by(Order::Stiffest)], [[0, 1, 2, 4], [2, 4, 1, 0], [4, 1, 2, 0], [4, 2, 1, 0]]);
        assert_eq!(ordered(&all, "A", Order::Lightest, true), [4, 1]);
    }

    #[test]
    fn two_are_compared_row_by_row() {
        let rows = compared(&o(5.0, 2.0, 0.1, true), &o(4.0, 2.0, 0.2, true));
        let better = |n: &str| rows.iter().find(|r| r.0 == n).unwrap().2;
        assert_eq!([better("weight"), better("safety"), better("moves"), better("result"), better("safety, finer")], [Some(1), None, Some(0), None, None]);
        assert_eq!(compared(&o(1.0, 1.0, 1.0, false), &o(1.0, 1.0, 1.0, true))[0].2, Some(1));
    }

    /// A cube of 10 seen along a slant fills the sum of its three sides that face the eye; what is
    /// behind something else is not seen.
    #[test]
    fn a_picture_shows_what_faces_the_eye() {
        let cube = |lo: f32, hi: f32| {
            let c: Vec<[f32; 3]> = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { lo } else { hi })).collect();
            TriMesh { positions: c, indices: vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5] }
        };
        let m = cube(0.0, 10.0);
        assert!(construct_mesh::analyse(&m, 45.0).volume > 999.0);
        let (w, h) = (200, 160);
        let img = drawn(&m, [w, h]);
        let filled = img.iter().filter(|p| p.a() > 0).count() as f32;
        let to = glam::Vec3::new(0.55, -0.70, 0.45).normalize();
        let across = glam::Vec3::Z.cross(to).normalize();
        let up = to.cross(across);
        let wide = |d: glam::Vec3| 10.0 * d.abs().element_sum();
        let scale = ((w as f32 - 6.0) / wide(across)).min((h as f32 - 6.0) / wide(up));
        let expected = 100.0 * to.abs().element_sum() * scale * scale;
        assert!((filled / expected - 1.0).abs() < 0.02, "{filled} {expected}");
        // three sides, three shades; one hidden inside changes nothing
        let shades: std::collections::BTreeSet<_> = img.iter().filter(|p| p.a() > 0).map(|p| p.to_array()).collect();
        assert_eq!(shades.len(), 3);
        let mut two = m.clone();
        let inner = cube(4.0, 6.0);
        two.indices.extend(inner.indices.iter().map(|i| i + 8));
        two.positions.extend(inner.positions);
        assert_eq!(drawn(&two, [w, h]), img);
        assert!(drawn(&TriMesh::default(), [4, 4]).iter().all(|p| p.a() == 0));
    }
}
