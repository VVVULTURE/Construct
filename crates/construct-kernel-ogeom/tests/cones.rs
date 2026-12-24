//! Cones hollowed inward, against volumes by formula: a cone's wall moved in by `t` is the same cone
//! further in, its tip lower by t / sin(half its angle).

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec3};
use std::f64::consts::PI;

/// A cone's volume from the height `from` on up to `to` or its tip; `r` is its radius at 0 and `a`
/// half its angle.
fn part(r: f64, a: f64, from: f64, to: f64) -> f64 {
    let at = |z: f64| (r - z * a.tan()).max(0.0);
    let tip = |z: f64| at(z).powi(3) / a.tan() * PI / 3.0;
    tip(from) - tip(to)
}

fn is(k: &mut OgeomSession, name: &str, o: KResult<OpOut>, want: f64) {
    let b = o.unwrap_or_else(|e| panic!("{name}: {e}")).body;
    let mirrored = k.transform(b, &(DMat4::from_rotation_y(0.7) * DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0)))).unwrap().body;
    for b in [b, mirrored] {
        let m = k.mass(b).unwrap();
        assert!((m.volume - want).abs() < 1e-6 * want, "{name}: {} for {want}", m.volume);
        assert!(k.check(b).unwrap().is_empty(), "{name}: {:?}", k.check(b).unwrap());
        let t = k.tessellate(b, Quality { chord: 0.005, angle: 0.05 }).unwrap();
        let p = |i: u32| DVec3::from(t.positions[i as usize].map(f64::from));
        let mesh: f64 = t.indices.chunks_exact(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
        assert!((mesh - want).abs() < 0.004 * m.area, "{name}: {mesh} by its mesh for {want}");
    }
}

#[test]
fn a_cone_can_be_hollowed_to_its_tip() {
    let mut k = OgeomSession::new();
    let flat = |k: &OgeomSession, b: BodyH, z: f64| -> Vec<FaceH> { k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && (i.centroid.z - z).abs() < 1e-6)).collect() };
    for (r1, r2, h) in [(7.0, 0.0, 18.0), (5.0, 0.0, 6.0), (9.0, 0.0, 3.0), (7.0, 0.5, 18.0), (7.0, 1.5, 9.0), (7.0, 2.0, 18.0)] {
        for t in [0.3, 0.5, 1.0, 1.4] {
            let a: f64 = f64::atan((r1 - r2) / h);
            let whole = part(r1, a, 0.0, h);
            // the wall's radius at the height 0 when it has moved in
            let r = r1 - t / a.cos();
            for turned in [false, true] {
                // standing on its wide end, and on its narrow one
                let shape = if turned { Primitive::Cone { r1: r2, r2: r1, h } } else { Primitive::Cone { r1, r2, h } };
                let name = format!("{shape:?} by {t}");
                let b = k.primitive(&shape, &Frame3::WORLD).unwrap().body;
                let o = k.shell(b, &[], t);
                is(&mut k, &format!("{name} closed"), o, whole - part(r, a, t, h - t));
                let wide = flat(&k, b, if turned { h } else { 0.0 });
                let o = k.shell(b, &wide, t);
                is(&mut k, &format!("{name} open"), o, whole - part(r, a, 0.0, h - t));
                // open at the narrow end too, or closed there by the walls
                if r2 > 0.0 {
                    let both = [wide.clone(), flat(&k, b, if turned { 0.0 } else { h })].concat();
                    let o = k.shell(b, &both, t);
                    if r - h * a.tan() > 1e-6 {
                        is(&mut k, &format!("{name} open at both ends"), o, whole - part(r, a, 0.0, h));
                    } else {
                        assert!(o.unwrap_err().to_string().contains("close the opening"), "{name}");
                    }
                }
                let o = k.offset_body(b, -t, false);
                is(&mut k, &format!("{name} smaller"), o, part(r, a, t, h - t));
            }
        }
    }
    // on a block, whose hollow runs up into it
    for (r2, t) in [(0.0, 1.0), (0.0, 0.4), (0.5, 0.5), (0.5, 1.0)] {
        let (h, a) = (18.0, f64::atan((7.0 - r2) / 18.0));
        let block = k.primitive(&Primitive::Box { dx: 30.0, dy: 30.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
        let cone = k.primitive(&Primitive::Cone { r1: 7.0, r2, h }, &Frame3 { origin: DVec3::new(15.0, 15.0, 10.0), ..Frame3::WORLD }).unwrap().body;
        let b = k.boolean(block, cone, BoolOp::Union).unwrap().body;
        let whole = 9000.0 + part(7.0, a, 0.0, h);
        let up = part(7.0 - t / a.cos(), a, -t, h - t);
        let side = 30.0 - 2.0 * t;
        let o = k.shell(b, &[], t);
        is(&mut k, &format!("on a block, {r2} by {t} closed"), o, whole - side * side * (10.0 - 2.0 * t) - up);
        let under = flat(&k, b, 0.0);
        let o = k.shell(b, &under, t);
        is(&mut k, &format!("on a block, {r2} by {t} open"), o, whole - side * side * (10.0 - t) - up);
    }
}

/// Delete Face on the narrow end: the cone runs on to its tip, and a pit with it.
#[test]
fn a_cone_without_its_narrow_end_has_a_tip() {
    let mut k = OgeomSession::new();
    let end = |k: &OgeomSession, b: BodyH, area: f64| -> Vec<FaceH> { k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && (i.area - area).abs() < 1e-6)).collect() };
    for (r1, r2, h) in [(7.0, 0.5, 18.0), (0.5, 7.0, 18.0), (7.0, 3.0, 9.0), (2.0, 5.0, 4.0)] {
        let (big, small) = (f64::max(r1, r2), f64::min(r1, r2));
        let a: f64 = f64::atan((big - small) / h);
        let b = k.primitive(&Primitive::Cone { r1, r2, h }, &Frame3::WORLD).unwrap().body;
        let f = end(&k, b, PI * small * small);
        let o = k.remove_faces(b, &f);
        is(&mut k, &format!("{r1} {r2}"), o, part(big, a, 0.0, 1e3));
        // the same as a pit in a block, deep enough that its tip stays inside
        let block = k.primitive(&Primitive::Box { dx: 30.0, dy: 30.0, dz: 40.0 }, &Frame3 { origin: DVec3::new(-15.0, -15.0, 0.0), ..Frame3::WORLD }).unwrap().body;
        let at = if r1 > r2 { Frame3::WORLD } else { Frame3 { origin: DVec3::new(0.0, 0.0, 40.0 - h), ..Frame3::WORLD } };
        let c = k.primitive(&Primitive::Cone { r1, r2, h }, &at).unwrap().body;
        let b = k.boolean(block, c, BoolOp::Subtract).unwrap().body;
        let f = end(&k, b, PI * small * small);
        let o = k.remove_faces(b, &f);
        is(&mut k, &format!("a pit {r1} {r2}"), o, 36000.0 - part(big, a, 0.0, 1e3));
    }
}
