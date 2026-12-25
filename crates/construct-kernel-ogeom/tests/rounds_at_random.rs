//! Rounds of many kinds on random bodies, against what a ball does: it touches the old faces and
//! goes through none, and leaves no crease and no sliver.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec2, DVec3};
use std::f64::consts::PI;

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
    fn size(&mut self, a: f64, b: f64) -> f64 {
        ((a + (b - a) * (self.next() >> 11) as f64 / (1u64 << 53) as f64) * 10.0).round() / 10.0
    }
}

fn poly(p: &[DVec2]) -> PRegion {
    PRegion { outer: (0..p.len()).map(|i| PSeg::Line { a: p[i], b: p[(i + 1) % p.len()], tag: i as u32 + 1 }).collect(), holes: vec![] }
}

fn at(x: f64, y: f64, z: f64) -> Frame3 {
    Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD }
}

/// A plate of some outline, perhaps with round uprights, a boss, a pocket, a slot or a hole.
fn body(k: &mut OgeomSession, d: &mut Dice) -> KResult<BodyH> {
    let v = DVec2::new;
    let outline = match d.of(5) {
        0 | 1 => vec![v(0.0, 0.0), v(40.0, 0.0), v(40.0, 30.0), v(0.0, 30.0)],
        2 => vec![v(0.0, 0.0), v(40.0, 0.0), v(40.0, 14.0), v(18.0, 14.0), v(18.0, 30.0), v(0.0, 30.0)],
        3 => vec![v(0.0, 0.0), v(40.0, 0.0), v(32.0, 30.0), v(8.0, 30.0)],
        _ => (0..5).map(|i| v(20.0, 15.0) + DVec2::from_angle(0.2 + i as f64 * PI / 2.5) * 19.0).collect(),
    };
    let mut b = k.extrude(&Frame3::WORLD, &[poly(&outline)], 0.0, 12.0)?.body;
    if d.of(2) == 0 {
        let up: Vec<EdgeH> = k.edges(b)?.into_iter().filter(|e| k.edge_info(*e).is_ok_and(|e| (e.start.z - e.end.z).abs() > 5.0)).collect();
        b = k.fillet(b, &up, d.size(1.5, 5.0))?.body;
    }
    for _ in 0..d.of(3) {
        let (x, y) = (d.size(8.0, 14.0), d.size(6.0, 10.0));
        let (tool, op) = match d.of(5) {
            0 => (k.primitive(&Primitive::Cylinder { r: d.size(2.0, 4.0), h: 8.0 }, &at(x, y, 12.0))?.body, BoolOp::Union),
            1 => (k.primitive(&Primitive::Box { dx: d.size(4.0, 8.0), dy: d.size(4.0, 8.0), dz: 7.0 }, &at(x - 4.0, y - 3.0, 12.0))?.body, BoolOp::Union),
            2 => (k.primitive(&Primitive::Box { dx: d.size(5.0, 9.0), dy: d.size(4.0, 7.0), dz: 7.0 }, &at(x - 4.0, y - 3.0, 7.0))?.body, BoolOp::Subtract),
            3 => (k.primitive(&Primitive::Cylinder { r: d.size(2.0, 4.0), h: 30.0 }, &at(x, y, -5.0))?.body, BoolOp::Subtract),
            _ => (k.primitive(&Primitive::Box { dx: 60.0, dy: d.size(3.0, 6.0), dz: 7.0 }, &at(-10.0, y - 2.0, 8.0))?.body, BoolOp::Subtract),
        };
        b = k.boolean(b, tool, op)?.body;
    }
    Ok(b)
}

/// Some edges that belong together: one, those round a face, or the uprights.
fn edges(k: &mut OgeomSession, d: &mut Dice, b: BodyH) -> Vec<EdgeH> {
    let all: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok()).collect();
    let first = match d.of(3) {
        0 => vec![all[d.of(all.len() as u64) as usize]],
        1 => {
            let f = k.faces(b).unwrap();
            k.face_edges(f[d.of(f.len() as u64) as usize]).unwrap_or_default()
        }
        _ => {
            let up = |e: &EdgeInfo| (e.start.z - e.end.z).abs() > 1.0;
            all.iter().copied().filter(|e| k.edge_info(*e).is_ok_and(|e| up(&e))).collect()
        }
    };
    chained(k, &all, first)
}

/// Whether two edges meet without a corner.
fn run_on(k: &OgeomSession, a: EdgeH, b: EdgeH) -> bool {
    // where an edge ends, and which way it goes there
    let ends = |e: EdgeH| -> Vec<(DVec3, DVec3)> {
        let Ok(i) = k.edge_info(e) else { return vec![] };
        [i.start, i.end].map(|p| (p, match i.circle { Some((c, axis, _)) => axis.cross(p - c).normalize_or_zero(), None => (i.end - i.start).normalize_or_zero() })).to_vec()
    };
    let b = ends(b);
    ends(a).iter().any(|(p, u)| b.iter().any(|(q, v)| p.distance(*q) < 1e-6 && u.dot(*v).abs() > 1.0 - 1e-6))
}

/// With those that run on from them without a corner, as Tangent chain takes them.
fn chained(k: &OgeomSession, all: &[EdgeH], mut some: Vec<EdgeH>) -> Vec<EdgeH> {
    some.retain(|e| k.edge_info(*e).is_ok());
    let mut at = 0;
    while at < some.len() {
        for e in all {
            if !some.contains(e) && run_on(k, some[at], *e) {
                some.push(*e);
            }
        }
        at += 1;
    }
    some
}

struct Drawn(Vec<[DVec3; 3]>, Vec<u32>, BodyMesh);

fn drawn(k: &mut OgeomSession, b: BodyH) -> Drawn {
    let m = k.tessellate(b, Quality { chord: 0.004, angle: 0.06 }).unwrap();
    let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    Drawn(m.indices.chunks_exact(3).map(|t| [p(t[0]), p(t[1]), p(t[2])]).collect(), m.tri_face.clone(), m)
}

fn far(p: DVec3, t: &[DVec3; 3]) -> f64 {
    let [a, b, c] = *t;
    let n = (b - a).cross(c - a).normalize_or_zero();
    let on = p - n * (p - a).dot(n);
    if [(a, b), (b, c), (c, a)].iter().all(|(a, b)| (*b - *a).cross(on - *a).dot(n) >= 0.0) {
        return (p - a).dot(n).abs();
    }
    [(a, b), (b, c), (c, a)].iter().map(|(a, b)| { let d = *b - *a; (p - (*a + d * ((p - *a).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0))).length() }).fold(f64::MAX, f64::min)
}

/// What is wrong with a body that was made from another by rounds of these radii.
fn faults(k: &mut OgeomSession, old: BodyH, was: &Drawn, out: &OpOut, balls: &[f64], full: Option<FaceH>) -> Vec<String> {
    let mut no = vec![];
    let b = out.body;
    let said = k.check(b).unwrap();
    if !said.is_empty() {
        no.push(format!("CHECK {}", said[0]));
    }
    let mass = k.mass(b).unwrap();
    let now = drawn(k, b);
    let mesh: f64 = now.0.iter().map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
    if (mesh - mass.volume).abs() > 0.004 * mass.area + 0.05 {
        no.push(format!("MESH volume {:.3}, by its mesh {mesh:.3}", mass.volume));
    }
    for f in k.faces(b).unwrap() {
        let i = k.face_info(f).unwrap();
        let long: f64 = k.face_edges(f).unwrap_or_default().iter().filter_map(|e| k.edge_info(*e).ok()).map(|e| e.length).sum();
        // (a round may run out a few thousandths beyond the end of a face, and its cap is as low)
        if i.area < 1e-5 * long || i.area < 1e-6 {
            no.push(format!("SLIVER {:?} of {:.2e} mm2, {long:.3} mm round, at {:.3}", i.kind, i.area, i.point));
        }
    }
    // (a flat one is the end of a round, not a round)
    let new: Vec<FaceH> = out.lineage.faces.iter().filter(|(_, p)| !p.is_empty() && p.iter().all(|p| matches!(p, Parent::Edge(_)))).map(|(f, _)| *f).filter(|f| k.face_info(*f).is_ok_and(|i| i.kind != SurfaceKind::Plane)).collect();
    // a face taken whole by a round may have run on into others without a corner: the round is no
    // part of those, and meets them as it comes
    let mut ran_on = vec![];
    for (e, fs) in k.edge_face_map(old).unwrap() {
        let [f, g] = fs[..] else { continue };
        let Some(on) = full.and_then(|x| if x == f { Some(g) } else if x == g { Some(f) } else { None }) else { continue };
        let Ok(i) = k.edge_info(e) else { continue };
        if let (Ok(n), Ok(m)) = (k.normals_at(f, &[i.mid]), k.normals_at(g, &[i.mid])) && n[0].dot(m[0]) > 0.99996 {
            ran_on.push(on);
        }
    }
    let is_of = |f: FaceH| out.lineage.faces.iter().any(|(h, p)| *h == f && p.iter().any(|p| matches!(p, Parent::Face(o) if ran_on.contains(o))));
    // no crease where a round meets something
    for (e, fs) in k.edge_face_map(b).unwrap() {
        let [f, g] = fs[..] else { continue };
        if !(new.contains(&f) || new.contains(&g)) || is_of(f) || is_of(g) {
            continue;
        }
        // the rounds of two edges that meet at a corner cross there, at an angle that goes down to
        // nothing where both touch the same face
        let of = |f: FaceH| -> Vec<EdgeH> { out.lineage.faces.iter().filter(|(h, _)| *h == f).flat_map(|(_, p)| p).filter_map(|p| if let Parent::Edge(e) = p { Some(*e) } else { None }).collect() };
        let (a, b) = (of(f), of(g));
        if new.contains(&f) && new.contains(&g) && !a.iter().any(|a| b.iter().any(|b| a == b || run_on(k, *a, *b))) {
            continue;
        }
        let Ok(i) = k.edge_info(e) else { continue };
        let (Ok(n), Ok(m)) = (k.normals_at(f, &[i.mid]), k.normals_at(g, &[i.mid])) else { continue };
        let turn = n[0].dot(m[0]).clamp(-1.0, 1.0).acos().to_degrees();
        // (a round may well end at a face it runs against)
        if turn > 0.5 && turn < 12.0 {
            no.push(format!("CREASE of {turn:.2} degrees at {:.3}, {:?} to {:?}", i.mid, k.face_info(f).unwrap().kind, k.face_info(g).unwrap().kind));
        }
    }
    // the ball at any place of a round touches the old body and does not go through its faces
    if !balls.is_empty() {
        for f in &new {
            let from: Vec<EdgeH> = out.lineage.faces.iter().filter(|(h, _)| h == f).flat_map(|(_, p)| p).filter_map(|p| if let Parent::Edge(e) = p { Some(*e) } else { None }).collect();
            let sides: Vec<u32> = from.iter().flat_map(|e| k.edge_faces(old, *e).unwrap_or_default()).filter_map(|f| was.2.faces.iter().position(|x| *x == f)).map(|i| i as u32).collect();
            let one = from.len() == 1 && sides.len() == 2;
            let Some(n) = now.2.faces.iter().position(|x| x == f) else { continue };
            let mine: Vec<&[DVec3; 3]> = now.0.iter().zip(&now.1).filter(|(_, i)| **i as usize == n).map(|(t, _)| t).collect();
            if !one || mine.is_empty() {
                continue;
            }
            let places: Vec<DVec3> = (0..6).map(|i| { let t = mine[i * (mine.len() - 1) / 5]; (t[0] + t[1] + t[2]) / 3.0 }).collect();
            let Ok(ns) = k.normals_at(*f, &places) else { continue };
            // (a round goes on beyond the end of its edge, where a flat side does not)
            let flat = [0, 1].map(|i| k.face_info(was.2.faces[sides[i] as usize]).ok().filter(|i| i.kind == SurfaceKind::Plane).map(|i| (i.point, i.normal)));
            let round = [0, 1].map(|i| k.face_info(was.2.faces[sides[i] as usize]).ok().filter(|i| i.kind == SurfaceKind::Cylinder).and_then(|i| i.axis));
            let mut worst = (0.0, DVec3::ZERO, 0.0);
            for (p, n) in places.iter().zip(ns) {
                let off = balls.iter().flat_map(|r| [-1.0, 1.0].map(|s| (*r, s))).map(|(r, s)| {
                    let c = *p + n * (s * r);
                    // as far from the one side as from the other (a side that has run out there
                    // is further on, and says nothing)
                    let near = [0, 1].map(|i| if let Some((o, n)) = flat[i] { (c - o).dot(n).abs() } else if let Some((o, n, r)) = round[i] { ((c - o).reject_from(n).length() - r).abs() } else { was.0.iter().zip(&was.1).filter(|(_, x)| **x == sides[i]).map(|(t, _)| far(c, t)).fold(f64::MAX, f64::min) });
                    let off = near.map(|n| (n - r).abs());
                    (off[0].max(off[1]), if off[0] > off[1] { near[0] } else { near[1] })
                }).fold((f64::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
                if off.0 > worst.0 {
                    worst = (off.0, *p, off.1);
                }
            }
            if worst.0 > 0.02 {
                no.push(format!("BALL at {:.3} on a {:?}: {:.3} from a side, off by {:.3}", worst.1, k.face_info(*f).unwrap().kind, worst.2, worst.0));
            }
        }
    }
    let m = DMat4::from_translation(DVec3::new(31.0, -17.0, 5.0)) * DMat4::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    for (how, m) in [("moved", m), ("mirrored", m * DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0)))] {
        match k.transform(b, &m) {
            Ok(c) => {
                let v = k.mass(c.body).unwrap().volume;
                if (v - mass.volume).abs() > 1e-5 * mass.volume || k.check(c.body).unwrap().len() != said.len() {
                    no.push(format!("COPY {how}: {v:.4} for {:.4}, check {:?}", mass.volume, k.check(c.body).unwrap().first()));
                }
            }
            Err(e) => no.push(format!("COPY cannot be {how}: {e}")),
        }
    }
    no
}

fn case(seed: u64) -> (&'static str, String, Vec<String>) {
    let mut d = Dice(seed);
    let mut k = OgeomSession::new();
    let Ok(b) = body(&mut k, &mut d) else { return ("no body", String::new(), vec![]) };
    let was = drawn(&mut k, b);
    let refused = |e: KernelError| e.to_string();
    if d.of(4) == 0 {
        let f = k.faces(b).unwrap();
        let f = f[d.of(f.len() as u64) as usize];
        let other = d.of(3) == 0;
        let told = format!("full round of {:.2?}, other {other}", k.face_info(f).unwrap().point);
        return match k.full_rounds(b, &[f], other) {
            Err(e) => ("full round refused", told, vec![refused(e)]),
            Ok(o) => {
                let mut no = faults(&mut k, b, &was, &o, &[], Some(f));
                no.extend(walls(&mut k, &mut d, o.body));
                ("full round", told, no)
            }
        };
    }
    let mut sets: Vec<RoundSet> = vec![];
    for _ in 0..1 + d.of(3) {
        let mut e = edges(&mut k, &mut d, b);
        e.retain(|e| !sets.iter().any(|s| s.edges.contains(e)));
        if e.is_empty() {
            continue;
        }
        let how = match d.of(4) {
            0 | 1 => EdgeRound::Ball(d.size(0.4, 2.5)),
            2 => EdgeRound::Chord(d.size(0.5, 3.0)),
            _ => EdgeRound::Sides { near: d.size(0.4, 2.5), far: d.size(0.4, 2.5), rho: (d.of(2) == 0).then(|| [0.3, 0.5, 0.7][d.of(3) as usize]) },
        };
        sets.push(RoundSet { edges: e, how, flip: d.of(2) == 0 });
    }
    let rolling = d.of(2) == 0 && sets.len() == 1 && matches!(sets[0].how, EdgeRound::Ball(_));
    let told = format!("{:?} rolling {rolling}", sets.iter().map(|s| (s.edges.len(), s.how, s.flip)).collect::<Vec<_>>());
    match k.round_edges(b, &sets, rolling) {
        Err(e) => ("rounds refused", told, vec![refused(e)]),
        Ok(o) => {
            let balls: Vec<f64> = sets.iter().filter_map(|s| if let EdgeRound::Ball(r) = s.how { Some(r) } else { None }).collect();
            let mut no = faults(&mut k, b, &was, &o, if balls.len() == sets.len() { &balls } else { &[] }, None);
            // sets with no corner in common come out the same one after the other
            let ends = |k: &OgeomSession, s: &RoundSet| s.edges.iter().flat_map(|e| { let i = k.edge_info(*e).unwrap(); [i.start, i.end] }).collect::<Vec<_>>();
            let e: Vec<_> = sets.iter().map(|s| ends(&k, s)).collect();
            if sets.len() == 2 && e[0].iter().all(|p| e[1].iter().all(|q| p.distance(*q) > 8.0)) {
                let mids: Vec<DVec3> = sets[1].edges.iter().map(|e| k.edge_info(*e).unwrap().mid).collect();
                if let Ok(first) = k.round_edges(b, &sets[..1], false) {
                    let same: Vec<EdgeH> = k.edges(first.body).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| mids.iter().any(|m| m.distance(i.mid) < 1e-6))).collect();
                    if same.len() == mids.len() && !matches!(sets[1].how, EdgeRound::Sides { .. })
                        && let Ok(second) = k.round_edges(first.body, &[RoundSet { edges: same, ..sets[1].clone() }], false) {
                            let (a, b) = (k.mass(o.body).unwrap().volume, k.mass(second.body).unwrap().volume);
                            if (a - b).abs() > 1e-6 * a {
                                no.push(format!("STEPS at once {a:.6}, one after the other {b:.6}"));
                            }
                    }
                }
            }
            no.extend(walls(&mut k, &mut d, o.body));
            ("rounds", told, no)
        }
    }
}

/// Shell and Offset Body of what was rounded, with walls below and above the radii.
fn walls(k: &mut OgeomSession, d: &mut Dice, b: BodyH) -> Vec<String> {
    let t = d.size(0.3, 3.0) * if d.of(4) == 0 { -1.0 } else { 1.0 };
    let v = k.mass(b).unwrap().volume;
    let flat: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane)).collect();
    let open = if d.of(2) == 0 || flat.is_empty() { vec![] } else { vec![flat[d.of(flat.len() as u64) as usize]] };
    let mut no = vec![];
    let mut look = |k: &mut OgeomSession, what: &str, o: KResult<OpOut>| {
        let Ok(o) = o else { return };
        let said = k.check(o.body).unwrap();
        let m = k.mass(o.body).unwrap();
        let mesh: f64 = drawn(k, o.body).0.iter().map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
        // (walls that run into each other are told by the check, and the app refuses them)
        if said.is_empty() && ((mesh - m.volume).abs() > 0.004 * m.area + 0.05 || !(m.volume > 0.0) || what.starts_with("SHELL") && t > 0.0 && m.volume > v) {
            no.push(format!("{what} by {t}: volume {:.3} of {v:.3}, by its mesh {mesh:.3}, check {:?}", m.volume, said.first()));
        }
    };
    let o = k.shell(b, &open, t);
    look(k, if open.is_empty() { "SHELL closed" } else { "SHELL open" }, o);
    let o = k.offset_body(b, -t, d.of(2) == 0);
    look(k, "OFFSET", o);
    no
}

#[test]
fn rounds_do_what_a_ball_does() {
    let number = |n: &str| std::env::var(n).ok().and_then(|t| t.parse::<u64>().ok());
    let (first, many) = (number("CONSTRUCT_SEED").unwrap_or(1), number("CONSTRUCT_MANY").unwrap_or(24));
    let next = std::sync::atomic::AtomicU64::new(first);
    let all = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if seed >= first + many {
                    break;
                }
                let t = std::time::Instant::now();
                let r = std::panic::catch_unwind(|| case(seed)).unwrap_or(("panic", String::new(), vec!["PANIC".into()]));
                println!("ROUND {seed} {:.1}s {}: {}", t.elapsed().as_secs_f64(), r.0, r.1);
                for n in &r.2 {
                    println!("ROUND {seed}   {n}");
                }
                all.lock().unwrap().push((seed, r));
            });
        }
    });
    let all = all.into_inner().unwrap();
    let wrong: Vec<String> = all.iter().filter(|a| !a.1.0.ends_with("refused") && !a.1.2.is_empty()).map(|a| format!("{} {}: {:?}", a.0, a.1.1, a.1.2)).collect();
    println!("ROUNDS {} made, {} refused, {} wrong", all.iter().filter(|a| matches!(a.1.0, "rounds" | "full round")).count(), all.iter().filter(|a| a.1.0.ends_with("refused")).count(), wrong.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
