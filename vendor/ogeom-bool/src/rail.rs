//! Construct: a blend's band beside the surface it runs out into, known by its shape.
//!
//! A band fitted through a rolling ball's places touches the surfaces the ball rolled on along its borders, and stands off
//! them by its fit, now on one side and now on the other. Asked for their meeting the intersector finds a crossing at each
//! change of side, tens of them a few hundredths long, and follows each along the contact: seconds for each pair of faces,
//! and minutes for a round where two rods cross. [`note_meeting_along_edge`](crate::note_meeting_along_edge) says so for
//! the bands of one of the engine's routes only. Here the band is measured.
use super::*;

/// Places along a border, and rows from it across the band.
const ALONG: usize = 48;
const ACROSS: usize = 8;

/// How far a point stands off a surface with a closed form, with its side; `None` for other surfaces.
fn off(surface: &SurfaceGeometry, p: Point) -> Option<f64> {
    Some(match surface {
        SurfaceGeometry::Plane(s) => (p - s.plane().frame().origin()).dot(s.plane().frame().z().vector()),
        SurfaceGeometry::Cylinder(s) => {
            let (r, z) = (p - s.cylinder().frame().origin(), s.cylinder().frame().z().vector());
            (r - z * r.dot(z)).magnitude() - s.cylinder().radius()
        }
        SurfaceGeometry::Sphere(s) => p.distance(s.sphere().centre()) - s.sphere().radius(),
        _ => return None,
    })
}

/// Whether the face `band` of the solid `of` only touches the surface of `host`, along edges behind which its own solid
/// goes on upon that same surface. That solid's face there coincides with `host` then, and brings the edges to it.
pub(crate) fn runs_out_into(band: &GFace, of: &GSolid, host: &GFace, tol: Tolerances) -> bool {
    let SurfaceGeometry::BSpline(_) = &band.surface else { return false };
    if off(&host.surface, Point::new(0.0, 0.0, 0.0)).is_none() {
        return false;
    }
    let ((u0, u1), (v0, v1)) = band.surface.domain();
    let at = |border: usize, along: f64, across: f64| {
        let (u, v) = match border {
            0 => (across, along),
            1 => (1.0 - across, along),
            2 => (along, across),
            _ => (along, 1.0 - across),
        };
        let p = band.surface.point_at(u0 + (u1 - u0) * u, v0 + (v1 - v0) * v, tol).ok()?;
        off(&host.surface, p)
    };
    (0..4).any(|border| {
        // the edges along it, each shared with a face on the host's surface
        let on_border = |e: &BoundaryEdge| {
            [0.0, 0.5, 1.0].iter().all(|t| {
                e.pcurve.point_at(e.prange.0 + (e.prange.1 - e.prange.0) * t, tol).is_ok_and(|p| {
                    let (x, end, size) = match border {
                        0 => (p.x, u0, u1 - u0),
                        1 => (p.x, u1, u1 - u0),
                        2 => (p.y, v0, v1 - v0),
                        _ => (p.y, v1, v1 - v0),
                    };
                    (x - end).abs() <= size * 1e-9
                })
            })
        };
        let rail: Vec<&BoundaryEdge> = band.edges.iter().filter(|e| on_border(e)).collect();
        let slack = rail.iter().map(|e| e.tolerance).fold(tol.confusion(), f64::max);
        let goes_on = |e: &BoundaryEdge| {
            of.faces.iter().any(|f| {
                !core::ptr::eq(f, band) && f.edges.iter().any(|x| x.node == e.node) && same_surface(&f.surface, &host.surface, tol)
            })
        };
        if rail.is_empty() || !rail.iter().all(|e| goes_on(e)) {
            return false;
        }
        // on the surface all along the border, and from there off it to one side, as a ball leaves what it touches: four
        // times as far at twice the way
        let mut side = 0.0;
        (0..=ALONG).all(|k| {
            let along = k as f64 / ALONG as f64;
            let Some(rows) = (0..=ACROSS).map(|i| at(border, along, i as f64 / ACROSS as f64)).collect::<Option<Vec<f64>>>() else { return false };
            if side == 0.0 {
                side = rows[ACROSS].signum();
            }
            // (where the band is narrow the first rows are no farther off than it is fitted, and tell nothing)
            let told = |i: usize| rows[i] * side > 8.0 * slack;
            rows[0].abs() <= slack
                && told(ACROSS)
                && (1..=ACROSS).all(|i| if told(i) { rows[i] * side > rows[i - 1] * side } else { rows[i] * side > -slack })
                && (1..=ACROSS / 2).find(|i| told(*i)).is_none_or(|i| rows[i].abs() < 0.35 * rows[2 * i].abs())
        })
    })
}

/// Whether two closed forms are one surface in space.
fn same_surface(a: &SurfaceGeometry, b: &SurfaceGeometry, tol: Tolerances) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= tol.confusion() * 2.0;
    match (a, b) {
        (SurfaceGeometry::Plane(s), SurfaceGeometry::Plane(t)) => {
            let (f, g) = (s.plane().frame(), t.plane().frame());
            f.z().vector().cross(g.z().vector()).magnitude() <= tol.angular() && near((f.origin() - g.origin()).dot(g.z().vector()), 0.0)
        }
        (SurfaceGeometry::Cylinder(s), SurfaceGeometry::Cylinder(t)) => {
            let (f, g) = (s.cylinder().frame(), t.cylinder().frame());
            let z = g.z().vector();
            let r = f.origin() - g.origin();
            near(s.cylinder().radius(), t.cylinder().radius()) && f.z().vector().cross(z).magnitude() <= tol.angular() && near((r - z * r.dot(z)).magnitude(), 0.0)
        }
        (SurfaceGeometry::Sphere(s), SurfaceGeometry::Sphere(t)) => near(s.sphere().radius(), t.sphere().radius()) && near(s.sphere().centre().distance(t.sphere().centre()), 0.0),
        _ => false,
    }
}
