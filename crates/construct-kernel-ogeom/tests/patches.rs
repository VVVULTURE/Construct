//! Forms as bodies of the kernel.

use construct_form::{Cage, SHARP, patches};
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::DVec3;
use std::collections::BTreeSet;
use std::time::Instant;

fn work(c: &Cage) -> (Patchwork, f64) {
    let p = patches(c).unwrap();
    let v = p.volume();
    (
        Patchwork {
            points: p.points,
            curves: p.curves.into_iter().map(|(e, c)| (e.map(|x| x as usize), c)).collect(),
            faces: p.faces.into_iter().map(|f| PatchFace { spans: [f.spans; 2], net: f.net, sides: f.sides }).collect(),
        },
        v,
    )
}

fn star() -> Cage {
    let mut c = Cage::block(DVec3::splat(20.0), [3; 3]);
    let mid = |c: &Cage, f: usize| c.faces[f].iter().map(|p| c.points[*p as usize]).sum::<DVec3>() / 4.0 - DVec3::Z * 10.0;
    for f in 0..c.faces.len() {
        let m = mid(&c, f).abs();
        if m.max_element() > 9.9 && m.length() < 10.1 {
            c.extrude(&BTreeSet::from([f as u32]), DVec3::ZERO, 15.0).unwrap();
        }
    }
    c
}

#[test]
fn forms_are_solids_to_work_on() {
    let mut rounded = Cage::block(DVec3::new(30.0, 20.0, 10.0), [2, 2, 1]);
    let foot: BTreeSet<_> = rounded.links().edges.into_keys().filter(|e| e.iter().all(|p| rounded.points[*p as usize].z == 0.0)).filter(|e| e.iter().all(|p| { let q = rounded.points[*p as usize]; q.x.abs() == 15.0 || q.y.abs() == 10.0 })).collect();
    rounded.set_crease(&foot, SHARP).unwrap();
    for (name, c) in [("ball", Cage::ball(10.0, 1)), ("ring", Cage::torus(20.0, 5.0, 8, 6)), ("bar", Cage::cylinder(8.0, 20.0, 8, 1, true)), ("soap", rounded), ("star", star())] {
        let (w, v) = work(&c);
        let mut k = OgeomSession::default();
        let t = Instant::now();
        let out = k.patchwork(&w).unwrap();
        let made = t.elapsed();
        assert!(!k.is_sheet(out.body), "{name}");
        assert_eq!(k.faces(out.body).unwrap().len(), w.faces.len());
        let t = Instant::now();
        let bad = k.check(out.body).unwrap();
        let checked = t.elapsed();
        assert!(bad.is_empty(), "{name}: {bad:?}");
        let t = Instant::now();
        let m = k.mass(out.body).unwrap().volume;
        let weighed = t.elapsed();
        // against the kernel's own way, on a copy it knows nothing of
        let copy = k.transform(out.body, &glam::DMat4::from_translation(DVec3::new(3.0, 4.0, 5.0))).unwrap().body;
        let (own, kernel) = (k.mass(out.body).unwrap(), k.mass(copy).unwrap());
        let size = own.bbox_max - own.bbox_min;
        assert!((kernel.volume / own.volume - 1.0).abs() < 1e-5 && (kernel.area / own.area - 1.0).abs() < 1e-5 && own.volume != kernel.volume, "{name}: {own:?} {kernel:?}");
        assert!((kernel.centroid - DVec3::new(3.0, 4.0, 5.0) - own.centroid).length() < 1e-4 * size.length());
        assert!((kernel.bbox_max - DVec3::new(3.0, 4.0, 5.0) - own.bbox_max).length() < 1e-4 * size.length() && (kernel.bbox_max - kernel.bbox_min - size).length() < 1e-4 * size.length(), "{name}: {own:?} {kernel:?}");
        for (a, b) in own.inertia.iter().flatten().zip(kernel.inertia.iter().flatten()) {
            assert!((a - b).abs() < 1e-4 * own.inertia[0][0], "{name}: {own:?} {kernel:?}");
        }
        let t = Instant::now();
        k.tessellate(out.body, Quality::default()).unwrap();
        println!("  weighed {weighed:.0?}, drawn {:.0?}", t.elapsed());
        assert!((m / v - 1.0).abs() < 1e-5, "{name}: {m} and {v}");
        // a hole of 2 right through, off the middle, along z
        let bar = k.primitive(&Primitive::Cylinder { r: 2.0, h: 200.0 }, &Frame3 { origin: DVec3::new(if name == "ring" { 20.0 } else { 1.0 }, 0.7, -100.0), ..Frame3::WORLD }).unwrap().body;
        let t = Instant::now();
        let both = k.boolean(out.body, bar, BoolOp::Intersect).unwrap().body;
        let cut = k.boolean(out.body, bar, BoolOp::Subtract).unwrap().body;
        let cuts = t.elapsed();
        let (a, b) = (k.mass(cut).unwrap().volume, k.mass(both).unwrap().volume);
        assert!(((a + b) / v - 1.0).abs() < 1e-5 && b > 10.0, "{name}: {a} + {b} is not {v}");
        assert!(k.check(cut).unwrap().is_empty(), "{name}: {:?}", k.check(cut));
        let t = Instant::now();
        let mesh = k.tessellate(cut, Quality::default()).unwrap();
        println!("{name}: {} patches, made {made:.0?}, checked {checked:.0?}, cut twice {cuts:.0?}, {} triangles {:.0?}", w.faces.len(), mesh.indices.len() / 3, t.elapsed());
        let step = k.export_step(&[(name.into(), out.body)]).unwrap();
        let back = k.import_step(&step).unwrap();
        assert!((k.mass(back[0].1).unwrap().volume / v - 1.0).abs() < 1e-5);
    }
}

#[test]
fn an_open_form_is_a_surface() {
    let (w, _) = work(&Cage::plane([10.0, 20.0], [2, 2]));
    let mut k = OgeomSession::default();
    let out = k.patchwork(&w).unwrap();
    assert!(k.is_sheet(out.body) && k.check(out.body).unwrap().is_empty());
}

/// What is asked of a form is quicker than of another body, and says the same: that it passes
/// through itself. A copy is looked at in full, and so is one given inside out.
#[test]
fn a_form_through_itself_is_told() {
    // a bar whose one end goes through its other
    let mut c = Cage::block(DVec3::new(60.0, 10.0, 10.0), [6, 1, 1]);
    let sound = work(&c).0;
    for p in &mut c.points {
        if p.x > 25.0 {
            p.x -= 50.0;
            p.y += 1.0;
            p.z += 2.0;
        }
    }
    let crossed = work(&c).0;
    let still = glam::DMat4::from_translation(DVec3::X);
    for (w, bad) in [(sound.clone(), false), (crossed, true)] {
        let mut k = OgeomSession::new();
        let one = k.patchwork(&w).unwrap().body;
        let two = k.transform(one, &still).unwrap().body;
        let said = [one, two].map(|b| k.check(b).unwrap());
        assert!(said.iter().all(|s| s.iter().any(|t| t.contains("passes through") || t.contains("itself")) == bad && s.is_empty() != bad), "{said:?}");
    }
    let mut out = sound.clone();
    let right = { let mut k = OgeomSession::new(); let b = k.patchwork(&sound).unwrap().body; k.mass(b).unwrap().volume };
    for f in &mut out.faces {
        let w = f.spans[1] + 3;
        f.net = (0..w * w).map(|i| f.net[(i % w) * w + i / w]).collect();
        let s = f.sides;
        f.sides = [s[3], s[2], s[1], s[0]].map(|(e, a)| (e, !a));
    }
    let mut k = OgeomSession::new();
    let b = k.patchwork(&out).unwrap().body;
    // the kernel turns it the right way round, and it weighs what it did
    assert!(k.check(b).unwrap().is_empty());
    assert!((k.mass(b).unwrap().volume - right).abs() < 1e-4 * right, "{} {right}", k.mass(b).unwrap().volume);
}
