//! Changes along lines of edges, and what lies alike round an axis.

use super::*;
use std::collections::BTreeSet;

type Done<T = ()> = Result<T, String>;

/// Points one after the other along edges.
struct Way {
    points: Vec<u32>,
    round: bool,
}

impl Way {
    /// The points before and after the `i`th.
    fn beside(&self, i: usize) -> (Option<u32>, Option<u32>) {
        let n = self.points.len();
        let at = |k: usize| self.points[k % n];
        if self.round { (Some(at(i + n - 1)), Some(at(i + 1))) } else { ((i > 0).then(|| at(i - 1)), (i + 1 < n).then(|| at(i + 1))) }
    }

    fn edges(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let n = self.points.len();
        (0..if self.round { n } else { n - 1 }).map(move |i| (self.points[i], self.points[(i + 1) % n]))
    }
}

/// What lies to the left and to the right of a line at one of its points, each from the line on.
struct Sides {
    /// Points, without those of the line.
    points: [Vec<u32>; 2],
    faces: [Vec<u32>; 2],
}

fn sides(c: &Cage, l: &Links, p: u32, before: Option<u32>, after: Option<u32>) -> Sides {
    let faces = &l.round[p as usize];
    let all = neighbours(c, p, faces);
    let n = all.len();
    let open = n > faces.len();
    let at = |q: Option<u32>| q.and_then(|q| all.iter().position(|x| *x == q));
    // counter-clockwise from one place on to another, or to the rim
    let from = |i: usize, to: Option<usize>| -> (Vec<u32>, Vec<u32>) {
        let (mut points, mut between) = (vec![], vec![]);
        let mut k = i;
        loop {
            if open && k == n - 1 {
                break;
            }
            between.push(faces[k]);
            k = (k + 1) % n;
            if Some(k) == to || k == i {
                break;
            }
            points.push(all[k]);
        }
        (points, between)
    };
    let back = |i: usize| -> (Vec<u32>, Vec<u32>) {
        // from the rim to it, the other way about
        ((0..i).rev().map(|k| all[k]).collect(), (0..i).rev().map(|k| faces[k]).collect())
    };
    let turned = |(mut a, mut b): (Vec<u32>, Vec<u32>)| { a.reverse(); b.reverse(); (a, b) };
    let (left, right) = match (at(before), at(after)) {
        (Some(b), Some(a)) => (from(a, Some(b)), turned(from(b, Some(a)))),
        // an end inside the form has all of the rest on both of its sides
        (None, Some(a)) if open => (from(a, None), back(a)),
        (Some(b), None) if open => (back(b), from(b, None)),
        (None, Some(a)) => (from(a, None), turned(from(a, None))),
        (Some(b), None) => (turned(from(b, None)), from(b, None)),
        (None, None) => Default::default(),
    };
    Sides { points: [left.0, right.0], faces: [left.1, right.1] }
}

impl Cage {
    /// The lines that edges make end to end.
    fn ways(&self, edges: &BTreeSet<Edge>) -> Done<Vec<Way>> {
        if edges.is_empty() {
            return Err("pick edges of the form".into());
        }
        let l = self.links();
        let mut next: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for e in edges {
            if !l.edges.contains_key(e) {
                return Err("such an edge is not there".into());
            }
            next.entry(e[0]).or_default().push(e[1]);
            next.entry(e[1]).or_default().push(e[0]);
        }
        if next.values().any(|n| n.len() > 2) {
            return Err("more than two of the picked edges meet in a point: pick lines that do not cross".into());
        }
        let mut seen: BTreeSet<u32> = BTreeSet::new();
        let mut all = vec![];
        // those with ends first, so that what is left goes round
        let starts: Vec<u32> = next.iter().filter(|(_, n)| n.len() == 1).chain(next.iter().filter(|(_, n)| n.len() == 2)).map(|x| *x.0).collect();
        for p in starts {
            if seen.contains(&p) {
                continue;
            }
            let mut points = vec![p];
            seen.insert(p);
            while let Some(q) = next[points.last().expect("it has one")].iter().find(|q| !seen.contains(q)) {
                seen.insert(*q);
                points.push(*q);
            }
            let round = next[&p].len() == 2;
            all.push(Way { points, round });
        }
        Ok(all)
    }

    /// Moves lines of edges sideways along the form, by a part of the way to the next line: to the
    /// left of the way they run, or to the right where it is negative.
    pub fn slide(&mut self, edges: &BTreeSet<Edge>, by: f64) -> Done {
        if by.is_nan() || by.abs() >= 1.0 {
            return Err("an edge slides by less than the way to the next one".into());
        }
        let ways = self.ways(edges)?;
        self.soundly(|c| {
            let (l, was) = (c.links(), c.points.clone());
            for w in &ways {
                for (i, p) in w.points.iter().enumerate() {
                    let (before, after) = w.beside(i);
                    let side = &sides(c, &l, *p, before, after).points[usize::from(by < 0.0)];
                    // the nearest across the line, seen from what comes before and from what comes after
                    let to: Vec<u32> = match (side.first(), side.last()) {
                        (Some(a), Some(b)) if before.is_some() && after.is_some() && a != b => vec![*a, *b],
                        (Some(a), _) => vec![*a],
                        _ => {
                            let at_rim = l.round[*p as usize].len() < neighbours(c, *p, &l.round[*p as usize]).len();
                            if at_rim {
                                return Err("there is nothing on that side to slide along: the line is at a rim".into());
                            }
                            continue;
                        }
                    };
                    let m = to.iter().map(|q| was[*q as usize]).sum::<DVec3>() / to.len() as f64;
                    c.points[*p as usize] = was[*p as usize].lerp(m, by.abs());
                }
            }
            Ok(())
        })
    }

    /// Puts a row of faces in place of each line of edges, its sides `wide` of the way to the next
    /// lines. Creases of the line go to both sides. The new faces are the last ones.
    pub fn bevel(&mut self, edges: &BTreeSet<Edge>, wide: f64) -> Done {
        if !(0.001..=0.499).contains(&wide) {
            return Err("a bevel takes less than half of the way to the next edges".into());
        }
        let ways = self.ways(edges)?;
        self.soundly(|c| {
            let was = c.points.clone();
            for w in &ways {
                let l = c.links();
                if w.edges().any(|(a, b)| l.edges[&edge(a, b)].len() < 2) {
                    return Err("an edge at a rim has no two sides to bevel".into());
                }
                // the two that each point becomes; an end inside the form stays one
                let mut right: BTreeMap<u32, u32> = BTreeMap::new();
                let mut goes: BTreeMap<(u32, u32), u32> = BTreeMap::new();
                let mut far: BTreeSet<(u32, u32)> = BTreeSet::new();
                for (i, p) in w.points.iter().enumerate() {
                    let (before, after) = w.beside(i);
                    let open = neighbours(c, *p, &l.round[*p as usize]).len() > l.round[*p as usize].len();
                    if (before.is_none() || after.is_none()) && !open {
                        continue;
                    }
                    let s = sides(c, &l, *p, before, after);
                    let place = |k: usize| {
                        let on = if s.points[k].is_empty() { s.faces[k].iter().flat_map(|f| &c.faces[*f as usize]).copied().collect::<Vec<_>>() } else { s.points[k].clone() };
                        let place = |q: &u32| was.get(*q as usize).copied().unwrap_or(c.points[*q as usize]);
                        (!on.is_empty()).then(|| place(p).lerp(on.iter().map(place).sum::<DVec3>() / on.len() as f64, wide))
                    };
                    let (Some(a), Some(b)) = (place(0), place(1)) else { return Err("the line runs along a rim there: it has no two sides".into()) };
                    let new = c.points.len() as u32;
                    c.points[*p as usize] = a;
                    c.points.push(b);
                    right.insert(*p, new);
                    s.faces[1].iter().for_each(|f| { goes.insert((*f, *p), new); });
                    s.points[1].iter().for_each(|q| { far.insert((*p, *q)); });
                }
                if right.is_empty() {
                    return Err("one edge that ends inside the form cannot be beveled: pick on to a rim, right round, or two edges at least".into());
                }
                for ((f, p), new) in goes {
                    c.faces[f as usize].iter_mut().filter(|q| **q == p).for_each(|q| *q = new);
                }
                let to = |p: u32| right.get(&p).copied().unwrap_or(p);
                let line: BTreeSet<Edge> = w.edges().map(|(a, b)| edge(a, b)).collect();
                c.creases = c
                    .creases
                    .iter()
                    .flat_map(|(e, s)| {
                        if line.contains(e) {
                            return vec![(*e, *s), (edge(to(e[0]), to(e[1])), *s)];
                        }
                        let end = |p: u32, q: u32| if far.contains(&(p, q)) { to(p) } else { p };
                        vec![(edge(end(e[0], e[1]), end(e[1], e[0])), *s)]
                    })
                    .collect();
                for (a, b) in w.edges() {
                    let mut f = vec![a, to(a), to(b), b];
                    f.dedup();
                    c.faces.push(f);
                }
            }
            c.tidy();
            Ok(())
        })
    }

    /// Puts a point on each of the edges, `at` of the way along from the first of its two points
    /// (alike on opposite sides of a face: from where the first of them has it), and joins those two that come to
    /// lie on one face. Unlike [`Cage::insert_edge`] it goes no further. Gives the points.
    pub fn insert_points(&mut self, edges: &[(u32, u32)], at: f64) -> Done<BTreeSet<u32>> {
        if !(0.001..=0.999).contains(&at) {
            return Err("the new point lies between the ends of the edge".into());
        }
        if edges.is_empty() {
            return Err("pick edges of the form".into());
        }
        self.soundly(|c| {
            let l = c.links();
            // from which end each is measured: alike on opposite sides of a face
            let mut from: BTreeMap<Edge, u32> = BTreeMap::new();
            let picked: BTreeSet<Edge> = edges.iter().map(|(a, b)| edge(*a, *b)).collect();
            for (a, b) in edges {
                let e = edge(*a, *b);
                if !l.edges.contains_key(&e) {
                    return Err("such an edge is not there".into());
                }
                if from.contains_key(&e) {
                    continue;
                }
                from.insert(e, *a);
                let mut next = vec![e];
                while let Some(e) = next.pop() {
                    for f in l.edges[&e].iter().map(|f| &c.faces[*f as usize]).filter(|f| f.len() == 4) {
                        let i = f.iter().position(|p| *p == from[&e]).unwrap_or(0);
                        let other = if e[0] == from[&e] { e[1] } else { e[0] };
                        let (a, b) = if f[(i + 1) % 4] == other { (f[(i + 3) % 4], f[(i + 2) % 4]) } else { (f[(i + 1) % 4], f[(i + 2) % 4]) };
                        let o = edge(a, b);
                        if picked.contains(&o) && !from.contains_key(&o) {
                            from.insert(o, a);
                            next.push(o);
                        }
                    }
                }
            }
            let mut new: BTreeMap<Edge, u32> = BTreeMap::new();
            for (e, a) in &from {
                let b = if e[0] == *a { e[1] } else { e[0] };
                new.insert(*e, c.points.len() as u32);
                c.points.push(c.points[*a as usize].lerp(c.points[b as usize], at));
            }
            for f in &mut c.faces {
                let n = f.len();
                *f = (0..n).flat_map(|i| [Some(f[i]), new.get(&edge(f[i], f[(i + 1) % n])).copied()]).flatten().collect();
            }
            c.creases = c.creases.iter().flat_map(|(e, s)| match new.get(e) {
                Some(p) => vec![(edge(e[0], *p), *s), (edge(*p, e[1]), *s)],
                None => vec![(*e, *s)],
            }).collect();
            let made: BTreeSet<u32> = new.into_values().collect();
            c.cut_between(&made);
            Ok(made)
        })
    }

    /// Cuts each face between two of these points that lie on it and are not next to each other.
    pub fn connect(&mut self, points: &BTreeSet<u32>) -> Done {
        self.soundly(|c| if c.cut_between(points) == 0 { Err("pick two points of a face that are not next to each other".into()) } else { Ok(()) })
    }

    fn cut_between(&mut self, points: &BTreeSet<u32>) -> usize {
        let mut cut = 0;
        for k in 0..self.faces.len() {
            let f = self.faces[k].clone();
            let on: Vec<usize> = (0..f.len()).filter(|i| points.contains(&f[*i])).collect();
            if let [i, j] = on[..] && j - i > 1 && j - i < f.len() - 1 {
                self.faces.push(f[i..=j].to_vec());
                self.faces[k] = f[j..].iter().chain(&f[..=i]).copied().collect();
                cut += 1;
            }
        }
        cut
    }

    /// Moves the cage so that the surface goes through where its points are now.
    pub fn interpolate(&mut self) -> Done {
        let places = self.points.clone();
        self.soundly(|c| {
            c.through(&places);
            let size = places.iter().map(|p| p.abs().max_element()).fold(1e-12, f64::max);
            let off = c.surface_points().iter().zip(&places).map(|(a, b)| a.distance(*b)).fold(0.0, f64::max);
            if off.is_nan() || off > size * 1e-7 { Err("no cage was found whose surface goes through these points".into()) } else { Ok(()) }
        })
    }

    /// Puts the form round an axis `n` times, one with itself where points meet.
    pub fn repeat_round(&mut self, o: DVec3, axis: DVec3, n: u32, near: f64) -> Done {
        let axis = axis.try_normalize().ok_or("the axis points nowhere")?;
        if !(2..=360).contains(&n) {
            return Err("a form goes round from 2 to 360 times".into());
        }
        self.soundly(|c| {
            let one = c.clone();
            let k = one.points.len() as u32;
            for i in 1..n {
                let q = glam::DQuat::from_axis_angle(axis, std::f64::consts::TAU * f64::from(i) / f64::from(n));
                c.points.extend(one.points.iter().map(|p| o + q * (*p - o)));
                c.faces.extend(one.faces.iter().map(|f| f.iter().map(|p| p + i * k).collect::<Vec<_>>()));
                c.creases.extend(one.creases.iter().map(|(e, s)| (edge(e[0] + i * k, e[1] + i * k), *s)));
            }
            // one point for all that are in one place
            let cell = |p: DVec3| (p / near).to_array().map(|v| v.floor() as i64);
            let mut there: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
            let mut to: Vec<u32> = Vec::with_capacity(c.points.len());
            for (i, p) in c.points.iter().enumerate() {
                let q = cell(*p);
                let same = (0..27).find_map(|d| there.get(&[q[0] + d % 3 - 1, q[1] + d / 3 % 3 - 1, q[2] + d / 9 - 1])?.iter().find(|j| c.points[**j as usize].distance(*p) <= near).copied());
                to.push(same.unwrap_or_else(|| { there.entry(q).or_default().push(i as u32); i as u32 }));
            }
            c.faces.iter_mut().flatten().for_each(|p| *p = to[*p as usize]);
            c.creases.iter_mut().for_each(|(e, _)| *e = edge(to[e[0] as usize], to[e[1] as usize]));
            c.creases.retain(|(e, _)| e[0] != e[1]);
            c.faces.iter_mut().for_each(|f| { f.dedup(); if f.len() > 1 && f.first() == f.last() { f.pop(); } });
            c.faces.retain(|f| f.len() > 2);
            c.tidy();
            Ok(())
        })
    }
}
