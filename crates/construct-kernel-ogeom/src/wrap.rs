//! A profile laid round a cylinder: unrolled, the cylinder's skin is flat, and the profile lies on it in
//! its true size. What comes out is a thick piece of that skin, its walls square to the cylinder.

use super::*;
use ogeom::geom::{BSplineCurve, Curve3d as _};

/// How far a curve that is not a line or a circle on the cylinder may stand off it.
const OFF: f64 = 5e-8;

/// Where a point of the sketch comes to lie: `across` the cylinder's axis from the line under which the
/// sketch touches it, and `along` the axis.
struct Lay {
    centre: DVec3,
    axis: DVec3,
    /// From the axis to that line.
    front: DVec3,
    side: DVec3,
    r: f64,
    /// The sketch's origin and axes in (across, along).
    at: DVec2,
    x: DVec2,
    y: DVec2,
}

impl Lay {
    fn flat(&self, q: DVec2) -> DVec2 {
        self.at + self.x * q.x + self.y * q.y
    }
    fn on(&self, f: DVec2) -> DVec3 {
        let (sin, cos) = (f.x / self.r).sin_cos();
        self.centre + (self.front * cos + self.side * sin) * self.r + self.axis * f.y
    }
}

/// A part of a loop as a function from 0 to 1, in the sketch.
type Along = Box<dyn Fn(f64) -> KResult<DVec2>>;

fn along(s: &PSeg) -> KResult<(Along, usize)> {
    let bad = |e: ogeom::core::OgeomError| KernelError::Invalid(e.to_string());
    Ok(match s.clone() {
        PSeg::Line { a, b, .. } => (Box::new(move |t| Ok(a.lerp(b, t))), 1),
        PSeg::Arc { c, r, a0, a1, .. } => (Box::new(move |t| Ok(c + DVec2::from_angle(a0 + (a1 - a0) * t) * r)), 1),
        PSeg::Circle { c, r, .. } => (Box::new(move |t| Ok(c + DVec2::from_angle(std::f64::consts::TAU * t) * r)), 1),
        PSeg::Spline { degree, knots, ctrl, weights, .. } => {
            let (lo, hi) = (knots[degree], knots[knots.len() - 1 - degree]);
            let spans = knots.windows(2).filter(|w| w[1] > w[0]).count();
            let kv = ogeom::math::KnotVector::new(knots, degree).map_err(bad)?;
            let pts = ctrl.iter().zip(&weights).map(|(c, w)| ogeom::math::Weighted::new(p(c.extend(0.0)), *w, T)).collect::<Result<Vec<_>, _>>().map_err(bad)?;
            let curve = BSplineCurve::rational(kv, pts).map_err(bad)?;
            (Box::new(move |t| curve.point_at(lo + (hi - lo) * t, T).map(|q| g(q).truncate()).map_err(err)), spans)
        }
    })
}

impl OgeomSession {
    /// `region` of the sketch in `plane` laid on the cylinder that `face` is part of, from `inwards` under it to
    /// `outwards` over it (towards and away from the axis). The sketch lies along the axis, and `dir` leads from it
    /// to the face.
    pub(crate) fn wrapped(&mut self, face: FaceH, plane: &Frame3, region: &PRegion, way: DVec3, [inwards, outwards]: [f64; 2]) -> KResult<OpOut> {
        let info = self.face_info(face)?;
        let (SurfaceKind::Cylinder, Some((c, axis, r))) = (info.kind, info.axis) else {
            return Err(KernelError::Invalid("a profile can only be wrapped round a cylinder".into()));
        };
        if way.dot(axis).abs() > 1e-9 {
            return Err(KernelError::Invalid("the sketch has to lie along the axis of the round face to be wrapped round it".into()));
        }
        let out = info.point - c;
        let hollow = (out - axis * out.dot(axis)).dot(info.normal) < 0.0;
        // from outside the nearest line of a post is met first, from inside the farthest of a hole
        let front = if hollow { way } else { -way }.normalize();
        let side = axis.cross(front);
        let flat = |v: DVec3| DVec2::new(v.dot(side), v.dot(axis));
        let lay = Lay { centre: c, axis, front, side, r, at: flat(plane.origin - c), x: flat(plane.x), y: flat(plane.y) };
        // the seam runs along the back
        let fr = Frame::new(p(c), dir(axis)?, dir(-front)?, T).map_err(|e| KernelError::Invalid(e.to_string()))?;
        let (mut lo, mut hi, mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        let mut wires = Vec::new();
        let mut tagged = Vec::new();
        let mut charts = Vec::new();
        for (i, lp) in std::iter::once(&region.outer).chain(&region.holes).enumerate() {
            let parts = lp.iter().map(|s| along(s).map(|a| (a.0, a.1, s.tag(), matches!(s, PSeg::Line { .. })))).collect::<KResult<Vec<_>>>()?;
            // the loop's area on the skin: the outer one runs round to the left, a hole to the right
            let mut area = 0.0;
            for (f, _, _, _) in &parts {
                let mut was = lay.flat(f(0.0)?);
                for k in 1..=64 {
                    let now = lay.flat(f(f64::from(k) / 64.0)?);
                    area += was.perp_dot(now) / 2.0;
                    (lo, hi, low, high, was) = (lo.min(now.x), hi.max(now.x), low.min(now.y), high.max(now.y), now);
                }
            }
            let back = (area > 0.0) != (i == 0);
            let mut parts: Vec<_> = parts.iter().collect();
            if back {
                parts.reverse();
            }
            let at = |k: usize, t: f64| -> KResult<DVec2> { Ok(lay.flat((parts[k].0)(if back { 1.0 - t } else { t })?)) };
            let n = parts.len();
            let mut corners = Vec::new();
            for k in 0..n {
                corners.push(ogeom::algo::make_vertex(&mut self.model, p(lay.on(at(k, 0.0)?))).shape);
            }
            let mut edges = Vec::new();
            for k in 0..n {
                let (a, b) = (at(k, 0.0)?, at(k, 1.0)?);
                let (_, spans, tag, straight) = parts[k];
                // where the skin is unrolled the seam is at 0 and at a whole turn
                let chart = |q: DVec2| ogeom::math::Point2::new(std::f64::consts::PI + q.x / r, q.y);
                let upright = *straight && (a.x - b.x).abs() < 1e-9;
                let level = *straight && (a.y - b.y).abs() < 1e-9;
                let segment = || ogeom::geom::Line2d::segment(chart(a), chart(b), T).map(ogeom::geom::PlanarCurve::Line).map_err(err);
                let (curve, range, drawn) = if upright {
                    (Curve::Line(ogeom::geom::LineCurve::new(Axis::new(p(lay.on(a)), dir(axis * (b.y - a.y))?))), (0.0, (b.y - a.y).abs()), segment()?)
                } else if level {
                    let from = lay.on(a) - lay.centre - axis * a.y;
                    let up = if b.x > a.x { axis } else { -axis };
                    let f = Frame::new(p(lay.centre + axis * a.y), dir(up)?, dir(from)?, T).map_err(|e| KernelError::Invalid(e.to_string()))?;
                    let c = ogeom::math::Circle::new(f, r, T).map_err(|e| KernelError::Invalid(e.to_string()))?;
                    (Curve::Circle(ogeom::geom::CircleCurve::new(c)), (0.0, (b.x - a.x).abs() / r), segment()?)
                } else {
                    // passed through more and more points until it lies on the cylinder between them too
                    let mut m = 12 * spans;
                    loop {
                        let ts: Vec<f64> = (0..=m).map(|i| i as f64 / m as f64).collect();
                        let pts = ts.iter().map(|t| at(k, *t).map(|q| p(lay.on(q)))).collect::<KResult<Vec<_>>>()?;
                        let c = ogeom::geom::fit::interpolate_at(&pts, &ts, 5, T).map_err(err)?;
                        let mut off: f64 = 0.0;
                        for i in 0..2 * m {
                            let t = (i as f64 + 0.5) / (2 * m) as f64;
                            off = off.max(g(c.point_at(t, T).map_err(err)?).distance(lay.on(at(k, t)?)));
                        }
                        if off < OFF || m > 1500 {
                            if off >= 1e-5 {
                                return Err(KernelError::Failed("a curve of the profile cannot be laid on the round face closely enough".into()));
                            }
                            // the same in the unrolled skin, point for point
                            let flat = ts.iter().map(|t| at(k, *t).map(|q| chart(q)).map(|q| Point::new(q.x, q.y, 0.0))).collect::<KResult<Vec<_>>>()?;
                            let flat = ogeom::geom::fit::interpolate_at(&flat, &ts, 5, T).map_err(err)?;
                            let control = flat.control_points().iter().map(|w| ogeom::math::Point2::new(w.scaled.x / w.weight, w.scaled.y / w.weight)).collect();
                            let flat = ogeom::geom::BSpline2d::new(flat.knots().clone(), control, T).map_err(err)?;
                            break (Curve::BSpline(c), (0.0, 1.0), ogeom::geom::PlanarCurve::BSpline(flat));
                        }
                        m *= 2;
                    }
                };
                let e = ogeom::algo::make_edge_between(&mut self.model, curve, range, &corners[k], &corners[(k + 1) % n], T).map_err(err)?.shape;
                charts.push((e.clone(), drawn, range));
                tagged.push((e.clone(), *tag));
                edges.push(e);
            }
            wires.push(ogeom::algo::make_wire(&mut self.model, &edges, T).map_err(err)?.shape);
        }
        if hi - lo > std::f64::consts::TAU * r - 1e-3 || lo < -std::f64::consts::PI * r + 1e-6 || hi > std::f64::consts::PI * r - 1e-6 {
            return Err(KernelError::Invalid("the profile reaches round the back of the round face, where it would meet itself: make it smaller or move it".into()));
        }
        let surface = ogeom::geom::CylinderSurface::new(ogeom::math::Cylinder::new(fr, r, T).map_err(|e| KernelError::Invalid(e.to_string()))?, (low - 1.0, high + 1.0)).map_err(err)?;
        let on = self.model.geometry_mut().add_surface(surface.into());
        let sheet = ogeom::algo::make_face_on(&mut self.model, on, &wires, T).map_err(err)?.shape;
        for (e, drawn, range) in charts {
            ogeom::algo::attach_pcurve(&mut self.model, &e, drawn, on, e.location().clone(), range).map_err(err)?;
        }
        let built = ogeom::offset::make_thick_sheet_sided(&mut self.model, &sheet, ogeom::offset::Walls { behind: inwards, ahead: outwards }, T).map_err(err)?;
        self.sheet_out(built, &tagged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a post of 20, against the area of the profile: a skin from r - a to r + b over an
    /// area A of the flat has A ((r + b)^2 - (r - a)^2) / 2r. The wall round a whole circle is fitted, on
    /// average to some millionths of a millimetre.
    #[test]
    fn a_profile_keeps_its_size_round_a_cylinder() {
        let line = |a: [f64; 2], b: [f64; 2], tag| PSeg::Line { a: a.into(), b: b.into(), tag };
        let poly = |v: &[[f64; 2]], t: u32| (0..v.len()).map(|i| line(v[i], v[(i + 1) % v.len()], t + i as u32)).collect::<Vec<_>>();
        let rect = poly(&[[-25.0, 5.0], [25.0, 5.0], [25.0, 15.0], [-25.0, 15.0]], 1);
        let tri = poly(&[[-10.0, 5.0], [14.0, 8.0], [2.0, 25.0]], 1);
        let disc = vec![PSeg::Circle { c: DVec2::new(3.0, 15.0), r: 8.0, tag: 1 }];
        let slot = vec![
            line([-10.0, 10.0], [10.0, 10.0], 1),
            PSeg::Arc { c: DVec2::new(10.0, 15.0), r: 5.0, a0: -std::f64::consts::FRAC_PI_2, a1: std::f64::consts::FRAC_PI_2, tag: 2 },
            line([10.0, 20.0], [-10.0, 20.0], 3),
            PSeg::Arc { c: DVec2::new(-10.0, 15.0), r: 5.0, a0: std::f64::consts::FRAC_PI_2, a1: 3.0 * std::f64::consts::FRAC_PI_2, tag: 4 },
        ];
        let pi = std::f64::consts::PI;
        let all = [
            ("rect", PRegion { outer: rect.clone(), holes: vec![] }, 500.0),
            ("tri", PRegion { outer: tri.clone(), holes: vec![] }, 222.0),
            ("disc", PRegion { outer: disc.clone(), holes: vec![] }, 64.0 * pi),
            ("slot", PRegion { outer: slot.clone(), holes: vec![] }, 200.0 + 25.0 * pi),
            ("rect with a disc out", PRegion { outer: poly(&[[-20.0, 2.0], [20.0, 2.0], [20.0, 30.0], [-20.0, 30.0]], 5), holes: vec![disc] }, 1120.0 - 64.0 * pi),
        ];
        let mut wrong = vec![];
        for (what, region, area) in all {
            // the sketch as drawn, seen from behind, and turned by a quarter
            for (how, x, y) in [("drawn", DVec3::X, DVec3::Z), ("behind", -DVec3::X, DVec3::Z)] {
                for sizes in [[1.0_f64, 1.0_f64], [0.5, 2.0]] {
                    let mut k = OgeomSession::new();
                    let post = k.primitive(&Primitive::Cylinder { r: 20.0, h: 40.0 }, &Frame3::WORLD).unwrap().body;
                    let side = k.faces(post).unwrap().into_iter().find(|f| k.face_info(*f).unwrap().kind == SurfaceKind::Cylinder).unwrap();
                    let plane = Frame3 { origin: DVec3::new(0.0, -30.0, 0.0), x, y };
                    let want = area * ((20.0 + sizes[1]).powi(2) - (20.0_f64 - sizes[0]).powi(2)) / 40.0;
                    match k.wrapped(side, &plane, &region, DVec3::Y, sizes) {
                        Err(e) => wrong.push(format!("{what} {how} {sizes:?}: {e}")),
                        Ok(o) => {
                            let m = k.mass(o.body).unwrap();
                            let bad = k.check(o.body).unwrap();
                            let named = o.lineage.faces.iter().filter(|f| !f.1.is_empty()).count();
                            println!("{what} {how} {sizes:?}: {:.6} for {want:.6}, about {}, {} faces, {named} named, {bad:?}", m.volume, m.about, o.lineage.faces.len());
                            if (m.volume - want).abs() > 2e-3 || !bad.is_empty() || named + 2 != o.lineage.faces.len() {
                                wrong.push(format!("{what} {how} {sizes:?}: {} for {want}", m.volume));
                            }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
