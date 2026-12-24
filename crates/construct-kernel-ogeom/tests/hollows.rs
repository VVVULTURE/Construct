//! Bodies with hollows of many shapes, against volumes that are not the kernel's: whether a point lies
//! in a shape is asked of its formula, along columns.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec2, DVec3};

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn of(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn from(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A shape as the kernel gets it and as a formula.
#[derive(Debug, Clone)]
enum Solid {
    One(Primitive, Frame3),
    Two(Box<Solid>, BoolOp, Box<Solid>),
}

impl Solid {
    fn has(&self, p: DVec3) -> bool {
        match self {
            Solid::Two(a, op, b) => match op {
                BoolOp::Union => a.has(p) || b.has(p),
                BoolOp::Subtract => a.has(p) && !b.has(p),
                BoolOp::Intersect => a.has(p) && b.has(p),
            },
            Solid::One(what, f) => {
                let d = p - f.origin;
                let (x, y, z) = (d.dot(f.x), d.dot(f.y), d.dot(f.z()));
                let r = x.hypot(y);
                match what {
                    Primitive::Box { dx, dy, dz } => (0.0..=*dx).contains(&x) && (0.0..=*dy).contains(&y) && (0.0..=*dz).contains(&z),
                    Primitive::Cylinder { r: big, h } => (0.0..=*h).contains(&z) && r <= *big,
                    Primitive::Cone { r1, r2, h } => (0.0..=*h).contains(&z) && r <= r1 + (r2 - r1) * z / h,
                    Primitive::Sphere { r: big } => d.length() <= *big,
                    Primitive::Torus { major, minor } => (r - major).hypot(z) <= *minor,
                }
            }
        }
    }

    fn make(&self, k: &mut OgeomSession) -> KResult<BodyH> {
        match self {
            Solid::One(p, f) => Ok(k.primitive(p, f)?.body),
            Solid::Two(a, op, b) => {
                let (a, b) = (a.make(k)?, b.make(k)?);
                Ok(k.boolean(a, b, *op)?.body)
            }
        }
    }
}

/// One of the five, any way round, its middle at `at` and within `size` of it.
fn one(d: &mut Dice, at: DVec3, size: f64) -> Solid {
    let u = |d: &mut Dice| d.from(0.3, 0.55) * size;
    let what = match d.of(5) {
        0 => Primitive::Box { dx: 2.0 * u(d), dy: 2.0 * u(d), dz: 2.0 * u(d) },
        1 => Primitive::Cylinder { r: u(d), h: 2.0 * u(d) },
        2 => { let r1 = u(d); Primitive::Cone { r1, r2: if d.of(3) == 0 { 0.0 } else { r1 * d.from(0.2, 0.8) }, h: 2.0 * u(d) } }
        3 => Primitive::Sphere { r: 1.5 * u(d) },
        _ => { let major = d.from(0.5, 0.65) * size; Primitive::Torus { major, minor: major * d.from(0.2, 0.5) } }
    };
    let z = match d.of(3) {
        0 => [DVec3::X, DVec3::Y, DVec3::Z][d.of(3) as usize],
        _ => { let (t, c) = (d.from(0.0, std::f64::consts::TAU), d.from(-1.0, 1.0)); let s = (1.0 - c * c).sqrt(); DVec3::new(s * t.cos(), s * t.sin(), c) }
    };
    let x = z.any_orthonormal_vector();
    let y = z.cross(x);
    let mid = match &what {
        Primitive::Box { dx, dy, dz } => (x * *dx + y * *dy + z * *dz) / 2.0,
        Primitive::Cylinder { h, .. } | Primitive::Cone { h, .. } => z * (h / 2.0),
        _ => DVec3::ZERO,
    };
    Solid::One(what, Frame3 { origin: at - mid, x, y })
}

fn some(d: &mut Dice, at: DVec3, size: f64) -> Solid {
    if d.of(3) == 0 {
        return one(d, at, size);
    }
    let off = |d: &mut Dice| DVec3::new(d.from(-1.0, 1.0), d.from(-1.0, 1.0), d.from(-1.0, 1.0)) * size * 0.2;
    let op = [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect][d.of(3) as usize];
    let (a, b) = (at + off(d), at + off(d));
    Solid::Two(Box::new(one(d, a, size * 0.65)), op, Box::new(one(d, b, size * 0.65)))
}

/// The volume within `size` of `at` where `has` holds, by columns `step` apart.
fn columns(has: &dyn Fn(DVec3) -> bool, at: DVec3, size: f64, step: f64) -> f64 {
    let n = (2.0 * size / step).ceil() as i64;
    let rise = 2.5 * step;
    let up = (2.0 * size / rise).ceil() as i64;
    let mut sum = 0.0;
    for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))) {
        let foot = at - DVec3::splat(size) + DVec3::new((i as f64 + 0.5) * step, (j as f64 + 0.5) * step, 0.0);
        let there = |z: f64| has(foot + DVec3::Z * z);
        let mut was = there(0.0);
        for m in 0..up {
            let (mut lo, mut hi) = (m as f64 * rise, (m + 1) as f64 * rise);
            let is = there(hi);
            if is != was {
                let from = lo;
                for _ in 0..12 {
                    let mid = (lo + hi) / 2.0;
                    if there(mid) == was { lo = mid } else { hi = mid }
                }
                let at = (lo + hi) / 2.0;
                sum += if was { at - from } else { (m + 1) as f64 * rise - at };
            } else if is {
                sum += rise;
            }
            was = is;
        }
    }
    sum * step * step
}

fn by_mesh(k: &mut OgeomSession, b: BodyH) -> f64 {
    let m = k.tessellate(b, Quality { chord: 0.01, angle: 0.1 }).unwrap();
    let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    m.indices.chunks_exact(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
}

const KINDS: [&str; 7] = ["one hollow", "two hollows", "an island in a hollow", "a hollow in an island in a hollow", "a loft", "shell inward", "shell outward"];

/// What is wrong, or whether there was something to look at.
fn case(seed: u64, step: f64) -> (usize, Result<bool, String>) {
    let mut d = Dice(seed);
    let kind = d.of(7) as usize;
    let mut k = OgeomSession::new();
    let half = 20.0;
    let sub = |a: Solid, b: Solid| Solid::Two(Box::new(a), BoolOp::Subtract, Box::new(b));
    let mut run = || -> Result<Option<(BodyH, f64, f64, f64)>, String> {
        let refused = |e: KernelError| format!("refused: {e}");
        let block = k.primitive(&Primitive::Box { dx: 2.0 * half, dy: 2.0 * half, dz: 2.0 * half }, &Frame3 { origin: DVec3::splat(-half), ..Frame3::WORLD }).map_err(refused)?.body;
        let full = 8.0 * half * half * half;
        let (tools, want): (Vec<BodyH>, f64) = match kind {
            0 => { let s = some(&mut d, DVec3::ZERO, 17.0); (vec![s.make(&mut k).map_err(refused)?], columns(&|p| s.has(p), DVec3::ZERO, 18.0, step)) }
            1 => {
                let off = DVec3::X * 10.0;
                let (a, b) = (some(&mut d, -off, 8.5), some(&mut d, off, 8.5));
                (vec![a.make(&mut k).map_err(refused)?, b.make(&mut k).map_err(refused)?], columns(&|p| a.has(p), -off, 9.5, step) + columns(&|p| b.has(p), off, 9.5, step))
            }
            2 | 3 => {
                let round = Solid::One(Primitive::Sphere { r: 17.0 }, Frame3::WORLD);
                let mut island = some(&mut d, DVec3::ZERO, 14.0);
                if kind == 3 {
                    // (a ball thick enough round it)
                    island = sub(Solid::One(Primitive::Sphere { r: 14.0 }, Frame3::WORLD), some(&mut d, DVec3::ZERO, 12.0));
                }
                let s = sub(round, island);
                (vec![s.make(&mut k).map_err(refused)?], columns(&|p| s.has(p), DVec3::ZERO, 18.0, step))
            }
            4 => {
                let mut ring = |r: f64, z: f64| {
                    let n = 3 + d.of(4) as usize;
                    let turn = d.from(0.0, 1.0);
                    let at = |i: usize| DVec2::from_angle(turn + i as f64 * std::f64::consts::TAU / n as f64) * r;
                    let o = DVec3::new(d.from(-3.0, 3.0), d.from(-3.0, 3.0), z);
                    let line = if d.of(2) == 0 { vec![PSeg::Circle { c: DVec2::ZERO, r, tag: 1 }] } else { (0..n).map(|i| PSeg::Line { a: at(i), b: at((i + 1) % n), tag: i as u32 + 1 }).collect() };
                    (Frame3 { origin: o, x: DVec3::X, y: DVec3::Y }, line)
                };
                let sections = [ring(9.0, -12.0), ring(5.0, 0.0), ring(11.0, 12.0)];
                let b = k.loft(&sections, &LoftHow::default()).map_err(refused)?.body;
                let v = by_mesh(&mut k, b);
                (vec![b], v)
            }
            _ => {
                let s = some(&mut d, DVec3::ZERO, 17.0);
                let b = s.make(&mut k).map_err(refused)?;
                let t = d.from(0.4, 1.5);
                let whole = columns(&|p| s.has(p), DVec3::ZERO, 18.0, step);
                if whole < 200.0 {
                    return Ok(None);
                }
                let out = k.shell(b, &[], if kind == 5 { t } else { -t }).map_err(refused)?.body;
                // a ball of the wall's size fits there or touches it; edges that go outward sharp are
                // round to this, so by a few hundredths only
                let ways: Vec<DVec3> = (0..90).map(|i| { let z = 1.0 - (2.0 * i as f64 + 1.0) / 90.0; let a = i as f64 * 2.399_963; let r = (1.0 - z * z).sqrt(); DVec3::new(r * a.cos(), r * a.sin(), z) * t }).collect();
                let other = if kind == 5 { columns(&|p| s.has(p) && ways.iter().all(|w| s.has(p + *w)), DVec3::ZERO, 18.0, 0.3) } else { columns(&|p| s.has(p) || ways.iter().any(|w| s.has(p + *w)), DVec3::ZERO, 20.0, 0.3) };
                let wall = (whole - other).abs();
                return Ok(Some((out, wall, 0.12 * wall + 0.02 * whole, whole.min(other))));
            }
        };
        if want < 1.0 {
            return Ok(None);
        }
        let mut b = block;
        for t in tools {
            b = k.boolean(b, t, BoolOp::Subtract).map_err(refused)?.body;
        }
        Ok(Some((b, full - want, 0.004 * want + 1.0, want)))
    };
    let (b, want, off, hollow) = match run() {
        Ok(Some(r)) => r,
        Ok(None) => return (kind, Ok(false)),
        Err(e) => return (kind, Err(e)),
    };
    let look = |k: &mut OgeomSession| -> Result<bool, String> {
        let is = k.mass(b).map_err(|e| format!("no volume: {e}"))?;
        let (is, near) = (is.volume, 0.01 * is.area + 0.5);
        if (is - want).abs() > off {
            return Err(format!("volume {is:.3}, not {want:.3} (hollow {hollow:.3}), by its mesh {:.3}", by_mesh(k, b)));
        }
        let mesh = by_mesh(k, b);
        if (mesh - is).abs() > near {
            return Err(format!("volume {is:.3}, by its mesh {mesh:.3}"));
        }
        let said = k.check(b).map_err(|e| e.to_string())?;
        if !said.is_empty() {
            return Err(format!("the check says {said:?}"));
        }
        let turned = DMat4::from_translation(DVec3::new(31.0, -17.0, 5.0)) * DMat4::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
        for (how, m) in [("moved", turned), ("mirrored", turned * DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0)))] {
            let c = k.transform(b, &m).map_err(|e| format!("cannot be {how}: {e}"))?.body;
            let v = k.mass(c).map_err(|e| format!("{how}, no volume: {e}"))?.volume;
            let mesh = by_mesh(k, c);
            if (v - is).abs() > 1e-5 * is.abs() || (mesh - is).abs() > near {
                return Err(format!("{how} the volume is {v:.4}, by its mesh {mesh:.3}, not {is:.4}"));
            }
            let said = k.check(c).map_err(|e| e.to_string())?;
            if !said.is_empty() {
                return Err(format!("{how} the check says {said:?}"));
            }
        }
        Ok(true)
    };
    (kind, look(&mut k))
}

#[test]
fn hollows_are_taken_off() {
    let number = |n: &str| std::env::var(n).ok().and_then(|t| t.parse::<u64>().ok());
    let (first, many) = (number("CONSTRUCT_SEED").unwrap_or(1), number("CONSTRUCT_MANY").unwrap_or(48));
    let next = std::sync::atomic::AtomicU64::new(first);
    let all = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if seed >= first + many {
                    break;
                }
                // (what differs is looked at again with finer columns)
                let mut r = case(seed, 0.12);
                if r.1.as_ref().is_err_and(|e| e.starts_with("volume")) {
                    r = case(seed, 0.03);
                }
                all.lock().unwrap().push((seed, r.0, r.1));
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|a| a.0);
    let refused = |r: &Result<bool, String>| r.as_ref().is_err_and(|e| e.starts_with("refused"));
    for (i, kind) in KINDS.iter().enumerate() {
        let of: Vec<_> = all.iter().filter(|a| a.1 == i).collect();
        println!("{kind}: {} looked at, {} refused, {} wrong, {} empty", of.iter().filter(|a| a.2 == Ok(true)).count(), of.iter().filter(|a| refused(&a.2)).count(), of.iter().filter(|a| a.2.is_err() && !refused(&a.2)).count(), of.iter().filter(|a| a.2 == Ok(false)).count());
    }
    let wrong: Vec<String> = all.iter().filter(|a| a.2.is_err() && !refused(&a.2)).map(|a| format!("{} {}: {}", a.0, KINDS[a.1], a.2.as_ref().unwrap_err())).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(all.iter().filter(|a| a.2 == Ok(true)).count() as u64 * 2 > many);
}
