//! Assembly constraints: places one rigid body so that relations between its geometry and
//! fixed geometry hold, by Levenberg–Marquardt over the body's six degrees of freedom.

use glam::{DMat4, DQuat, DVec3};

/// Geometry a constraint relates: an oriented plane, or a line (axis).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Geo {
    Plane { p: DVec3, n: DVec3 },
    Axis { p: DVec3, d: DVec3 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rel {
    /// Planes face each other, `gap` apart (a plane and an axis: the axis lies in the plane, offset by `gap`).
    Mate(f64),
    /// Planes face the same way, `gap` apart along the fixed normal.
    Flush(f64),
    /// Axes coincide (either direction).
    Concentric,
    /// The angle between plane normals or axis directions.
    Angle(f64),
    /// Normals or axes parallel (either direction).
    Parallel,
}

pub struct Solved {
    pub transform: DMat4,
    /// Largest remaining residual (mm or radians-ish); small when every constraint holds.
    pub residual: f64,
    pub iterations: usize,
}

fn place(g: &Geo, q: DQuat, t: DVec3) -> Geo {
    match *g {
        Geo::Plane { p, n } => Geo::Plane { p: q * p + t, n: q * n },
        Geo::Axis { p, d } => Geo::Axis { p: q * p + t, d: q * d },
    }
}

fn dir(g: &Geo) -> DVec3 {
    match *g {
        Geo::Plane { n, .. } => n.normalize(),
        Geo::Axis { d, .. } => d.normalize(),
    }
}

fn residuals(cons: &[(Geo, Geo, Rel)], q: DQuat, t: DVec3, out: &mut Vec<f64>) -> Result<(), String> {
    out.clear();
    for (a, b, rel) in cons {
        let a = place(a, q, t);
        match (rel, &a, b) {
            (Rel::Mate(gap), Geo::Plane { p: pa, n: na }, Geo::Plane { p: pb, n: nb }) => {
                let (na, nb) = (na.normalize(), nb.normalize());
                out.extend((na + nb).to_array());
                out.push((*pa - *pb).dot(nb) - gap);
            }
            (Rel::Flush(gap), Geo::Plane { p: pa, n: na }, Geo::Plane { p: pb, n: nb }) => {
                let (na, nb) = (na.normalize(), nb.normalize());
                out.extend((na - nb).to_array());
                out.push((*pa - *pb).dot(nb) - gap);
            }
            // an axis lying in a plane (or offset from it)
            (Rel::Mate(gap) | Rel::Flush(gap), Geo::Axis { p: pa, d: da }, Geo::Plane { p: pb, n: nb })
            | (Rel::Mate(gap) | Rel::Flush(gap), Geo::Plane { p: pb, n: nb }, Geo::Axis { p: pa, d: da }) => {
                let nb = nb.normalize();
                out.push(da.normalize().dot(nb));
                out.push((*pa - *pb).dot(nb) - gap);
            }
            (Rel::Concentric, Geo::Axis { p: pa, d: da }, Geo::Axis { p: pb, d: db }) => {
                let (da, db) = (da.normalize(), db.normalize());
                out.extend(da.cross(db).to_array());
                let w = *pa - *pb;
                out.extend((w - db * w.dot(db)).to_array());
            }
            (Rel::Angle(ang), _, _) => {
                out.push(dir(&a).dot(dir(b)) - ang.cos());
            }
            (Rel::Parallel, _, _) => {
                out.extend(dir(&a).cross(dir(b)).to_array());
            }
            (r, _, _) => return Err(format!("{r:?} does not apply to that pair of geometry (concentric needs two axes; mate and flush need planes, or an axis and a plane)")),
        }
    }
    Ok(())
}

/// The rigid motion of the moving geometry (each pair's first) that best satisfies the
/// constraints, starting from where it is.
pub fn solve(cons: &[(Geo, Geo, Rel)]) -> Result<Solved, String> {
    if cons.is_empty() {
        return Err("add at least one constraint".into());
    }
    // start with the first direction already turned the right way, so a mate of two faces that
    // point the same way does not sit on the saddle where the gradient vanishes
    let (a0, b0, r0) = &cons[0];
    let want = match r0 {
        Rel::Mate(_) => Some(-dir(b0)),
        Rel::Flush(_) => Some(dir(b0)),
        Rel::Concentric | Rel::Parallel => Some(if dir(a0).dot(dir(b0)) >= 0.0 { dir(b0) } else { -dir(b0) }),
        Rel::Angle(_) => None,
    };
    let starts: Vec<DQuat> = match want {
        Some(w) => vec![DQuat::from_rotation_arc(dir(a0), w), DQuat::IDENTITY],
        None => vec![DQuat::IDENTITY],
    };
    let mut best: Option<Solved> = None;
    for q0 in starts {
        let s = lm(cons, q0)?;
        if best.as_ref().is_none_or(|b| s.residual < b.residual) {
            best = Some(s);
        }
        if best.as_ref().is_some_and(|b| b.residual < 1e-9) {
            break;
        }
    }
    Ok(best.unwrap())
}

fn lm(cons: &[(Geo, Geo, Rel)], q0: DQuat) -> Result<Solved, String> {
    // the turn is applied about the moving geometry's centre, which keeps rotation and
    // translation steps on comparable scales
    let mut c = DVec3::ZERO;
    for (a, _, _) in cons {
        c += match a {
            Geo::Plane { p, .. } | Geo::Axis { p, .. } => *p,
        };
    }
    c /= cons.len() as f64;
    let mut q = q0;
    let mut t = c - q * c;
    let mut r = Vec::new();
    residuals(cons, q, t, &mut r)?;
    let cost = |r: &[f64]| r.iter().map(|x| x * x).sum::<f64>();
    let mut f = cost(&r);
    let mut lambda = 1e-3;
    let mut it = 0;
    let mut rr = Vec::new();
    while it < 200 && f > 1e-24 {
        it += 1;
        // numerical Jacobian over (rotation vector about c, translation)
        let m = r.len();
        let h = 1e-7;
        let mut jac = vec![[0.0f64; 6]; m];
        for k in 0..6 {
            let (qk, tk) = step(q, t, c, k, h);
            residuals(cons, qk, tk, &mut rr)?;
            for i in 0..m {
                jac[i][k] = (rr[i] - r[i]) / h;
            }
        }
        let mut jtj = nalgebra::Matrix6::<f64>::zeros();
        let mut jtr = nalgebra::Vector6::<f64>::zeros();
        for i in 0..m {
            for a in 0..6 {
                jtr[a] += jac[i][a] * r[i];
                for b in 0..6 {
                    jtj[(a, b)] += jac[i][a] * jac[i][b];
                }
            }
        }
        let mut improved = false;
        for _ in 0..20 {
            let mut a = jtj;
            for d in 0..6 {
                a[(d, d)] += lambda * (jtj[(d, d)] + 1e-9);
            }
            let Some(dx) = a.lu().solve(&(-jtr)) else {
                lambda *= 10.0;
                continue;
            };
            let w = DVec3::new(dx[0], dx[1], dx[2]);
            let dq = DQuat::from_scaled_axis(w);
            let q2 = (dq * q).normalize();
            let t2 = dq * (t - c) + c + DVec3::new(dx[3], dx[4], dx[5]);
            residuals(cons, q2, t2, &mut rr)?;
            let f2 = cost(&rr);
            if f2 < f {
                q = q2;
                t = t2;
                std::mem::swap(&mut r, &mut rr);
                f = f2;
                lambda = (lambda * 0.3).max(1e-12);
                improved = true;
                break;
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    let residual = r.iter().fold(0.0f64, |a, x| a.max(x.abs()));
    Ok(Solved { transform: DMat4::from_rotation_translation(q, t), residual, iterations: it })
}

fn step(q: DQuat, t: DVec3, c: DVec3, k: usize, h: f64) -> (DQuat, DVec3) {
    if k < 3 {
        let mut w = DVec3::ZERO;
        w[k] = h;
        let dq = DQuat::from_scaled_axis(w);
        ((dq * q).normalize(), dq * (t - c) + c)
    } else {
        let mut d = DVec3::ZERO;
        d[k - 3] = h;
        (q, t + d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(m: DMat4, g: Geo) -> Geo {
        match g {
            Geo::Plane { p, n } => Geo::Plane { p: m.transform_point3(p), n: m.transform_vector3(n) },
            Geo::Axis { p, d } => Geo::Axis { p: m.transform_point3(p), d: m.transform_vector3(d) },
        }
    }

    #[test]
    fn mate_and_concentric_seat_a_pin_in_a_hole() {
        // a pin whose bottom face points down (-z) at z = 0 and whose axis runs along z through
        // (50, 0); a plate whose top face is at z = 10 with a hole along z through (0, 20)
        let pin_bottom = Geo::Plane { p: DVec3::new(50.0, 0.0, 0.0), n: DVec3::NEG_Z };
        let pin_axis = Geo::Axis { p: DVec3::new(50.0, 0.0, 0.0), d: DVec3::Z };
        let plate_top = Geo::Plane { p: DVec3::new(0.0, 0.0, 10.0), n: DVec3::Z };
        let hole = Geo::Axis { p: DVec3::new(0.0, 20.0, 0.0), d: DVec3::Z };
        let s = solve(&[(pin_bottom, plate_top, Rel::Mate(0.0)), (pin_axis, hole, Rel::Concentric)]).unwrap();
        assert!(s.residual < 1e-9, "{}", s.residual);
        let Geo::Plane { p, n } = apply(s.transform, pin_bottom) else { unreachable!() };
        assert!((p.z - 10.0).abs() < 1e-9 && (n - DVec3::NEG_Z).length() < 1e-9, "{p} {n}");
        let Geo::Axis { p, .. } = apply(s.transform, pin_axis) else { unreachable!() };
        assert!((p.x).abs() < 1e-9 && (p.y - 20.0).abs() < 1e-9, "{p}");
    }

    #[test]
    fn mate_turns_a_face_over_and_angle_and_flush_hold() {
        // the moving face points up like the fixed one: a mate must turn it over
        let a = Geo::Plane { p: DVec3::new(3.0, 4.0, 5.0), n: DVec3::Z };
        let b = Geo::Plane { p: DVec3::ZERO, n: DVec3::Z };
        let s = solve(&[(a, b, Rel::Mate(2.0))]).unwrap();
        assert!(s.residual < 1e-9);
        let Geo::Plane { p, n } = apply(s.transform, a) else { unreachable!() };
        assert!((n + DVec3::Z).length() < 1e-9 && (p.z - 2.0).abs() < 1e-9);
        // flush two side faces, mate the bottoms, and set 30 degrees between two others
        let side_a = Geo::Plane { p: DVec3::new(10.0, 0.0, 0.0), n: DVec3::X };
        let side_b = Geo::Plane { p: DVec3::new(-5.0, 0.0, 0.0), n: DVec3::X };
        let bot_a = Geo::Plane { p: DVec3::new(0.0, 0.0, 3.0), n: DVec3::NEG_Z };
        let top_b = Geo::Plane { p: DVec3::ZERO, n: DVec3::Z };
        let s = solve(&[(bot_a, top_b, Rel::Mate(0.0)), (side_a, side_b, Rel::Flush(1.0))]).unwrap();
        assert!(s.residual < 1e-9, "{}", s.residual);
        let Geo::Plane { p, .. } = apply(s.transform, side_a) else { unreachable!() };
        assert!((p.x - (-4.0)).abs() < 1e-9, "{p}");
        let front_a = Geo::Plane { p: DVec3::ZERO, n: DVec3::Y };
        let front_b = Geo::Plane { p: DVec3::ZERO, n: DVec3::Y };
        let s = solve(&[(bot_a, top_b, Rel::Mate(0.0)), (front_a, front_b, Rel::Angle(30f64.to_radians()))]).unwrap();
        assert!(s.residual < 1e-9);
        let Geo::Plane { n, .. } = apply(s.transform, front_a) else { unreachable!() };
        assert!((n.dot(DVec3::Y) - 30f64.to_radians().cos()).abs() < 1e-9);
    }

    #[test]
    fn conflicting_constraints_leave_a_residual() {
        let a = Geo::Plane { p: DVec3::ZERO, n: DVec3::Z };
        let b = Geo::Plane { p: DVec3::ZERO, n: DVec3::Z };
        // mate (normals opposed) and flush (normals equal) on the same pair cannot both hold
        let s = solve(&[(a, b, Rel::Mate(0.0)), (a, b, Rel::Flush(0.0))]).unwrap();
        assert!(s.residual > 0.5, "{}", s.residual);
        assert!(solve(&[(a, Geo::Axis { p: DVec3::ZERO, d: DVec3::X }, Rel::Concentric)]).is_err());
    }
}
