//! Changes to a cage. Each leaves a sound one or says why it cannot.

use super::*;
use std::collections::BTreeSet;

type Done<T = ()> = Result<T, String>;

impl Cage {
    /// Takes out points no face uses and creases on no edge.
    pub(crate) fn tidy(&mut self) -> Vec<Option<u32>> {
        let mut to = vec![None; self.points.len()];
        self.faces.iter().flatten().for_each(|p| to[*p as usize] = Some(0));
        let mut n = 0;
        for t in to.iter_mut().flatten() {
            *t = n;
            n += 1;
        }
        let mut k = 0;
        self.points.retain(|_| { k += 1; to[k - 1].is_some() });
        self.faces.iter_mut().flatten().for_each(|p| *p = to[*p as usize].unwrap_or(0));
        let edges = self.links().edges;
        let mut seen = BTreeSet::new();
        self.creases = self.creases.iter().filter_map(|(e, s)| Some((edge(to[e[0] as usize]?, to[e[1] as usize]?), *s))).filter(|(e, s)| *s > 0.0 && edges.contains_key(e) && seen.insert(*e)).collect();
        to
    }

    /// Runs a change on a copy and keeps it only when it is sound.
    pub(crate) fn soundly<T>(&mut self, f: impl FnOnce(&mut Cage) -> Done<T>) -> Done<T> {
        let mut c = self.clone();
        let t = f(&mut c)?;
        c.check()?;
        *self = c;
        Ok(t)
    }

    fn has_faces(&self, faces: &BTreeSet<u32>) -> Done {
        if faces.is_empty() {
            return Err("pick faces of the form".into());
        }
        if faces.iter().any(|f| *f as usize >= self.faces.len()) {
            return Err("such a face is not there".into());
        }
        Ok(())
    }

    /// Carries faces away from the form and joins them to it by new ones round their rim: moved
    /// by `by`, or each point along the faces' own normal by `out`. The faces keep their numbers.
    pub fn extrude(&mut self, faces: &BTreeSet<u32>, by: DVec3, out: f64) -> Done {
        self.has_faces(faces)?;
        self.soundly(|c| {
            let l = c.links();
            let mut normal: BTreeMap<u32, DVec3> = BTreeMap::new();
            for f in faces {
                let n = face_normal(c, *f).normalize_or_zero();
                c.faces[*f as usize].iter().for_each(|p| *normal.entry(*p).or_default() += n);
            }
            let mut new: BTreeMap<u32, u32> = BTreeMap::new();
            for (p, n) in &normal {
                // so far that flat neighbours are `out` away
                let n = n.normalize_or_zero();
                let lean = l.round[*p as usize].iter().filter(|f| faces.contains(f)).map(|f| face_normal(c, *f).normalize_or_zero().dot(n)).fold(1.0f64, f64::min).max(0.2);
                new.insert(*p, c.points.len() as u32);
                c.points.push(c.points[*p as usize] + by + n * (out / lean));
            }
            let mut sides = vec![];
            for f in faces {
                let ring = &c.faces[*f as usize];
                for i in 0..ring.len() {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    if !l.edges[&edge(a, b)].iter().any(|g| g != f && faces.contains(g)) {
                        sides.push(vec![a, b, new[&b], new[&a]]);
                    }
                }
            }
            let inside: BTreeMap<Edge, bool> = c.creases.iter().map(|(e, _)| (*e, l.edges[e].iter().all(|f| faces.contains(f)))).collect();
            let more: Vec<_> = c.creases.iter().filter(|(e, _)| l.edges[e].iter().any(|f| faces.contains(f))).map(|(e, s)| (edge(new[&e[0]], new[&e[1]]), *s)).collect();
            c.creases.retain(|(e, _)| !inside[e]);
            c.creases.extend(more);
            for f in faces {
                c.faces[*f as usize].iter_mut().for_each(|p| *p = new[p]);
            }
            c.faces.extend(sides);
            c.tidy();
            Ok(())
        })
    }

    /// Cuts through the faces across an edge, on from face to face as long as they have four
    /// sides, `at` of the way along the edge (from its first point in `from`). Gives the points
    /// of the new line.
    pub fn insert_edge(&mut self, start: Edge, at: f64) -> Done<Vec<u32>> {
        if !(0.001..=0.999).contains(&at) {
            return Err("the new edge lies between the ends of the one it cuts".into());
        }
        self.soundly(|c| {
            let l = c.links();
            let beside = l.edges.get(&start).ok_or("pick an edge of the form")?;
            // each edge cut, by the point it is measured from
            let mut cut: BTreeMap<Edge, (u32, u32)> = BTreeMap::new();
            let mut split: BTreeSet<u32> = BTreeSet::new();
            let point = |c: &mut Cage, from: u32, to: u32| {
                c.points.push(c.points[from as usize].lerp(c.points[to as usize], at));
                c.points.len() as u32 - 1
            };
            let first = point(c, start[0], start[1]);
            cut.insert(start, (start[0], first));
            for f in beside {
                let (mut f, mut e, mut from) = (*f, start, start[0]);
                loop {
                    let ring = c.faces[f as usize].clone();
                    if ring.len() != 4 || !split.insert(f) {
                        break;
                    }
                    let i = ring.iter().position(|p| *p == from).unwrap_or(0);
                    let to = if e[0] == from { e[1] } else { e[0] };
                    // across: next to `from` on the side that is not `to`
                    let (a, b) = if ring[(i + 1) % 4] == to { (ring[(i + 3) % 4], ring[(i + 2) % 4]) } else { (ring[(i + 1) % 4], ring[(i + 2) % 4]) };
                    e = edge(a, b);
                    if let Some((was, _)) = cut.get(&e) {
                        if *was != a && (at - 0.5).abs() > 1e-9 {
                            return Err("the line comes back turned round: only the middle works here".into());
                        }
                        break;
                    }
                    let p = point(c, a, b);
                    cut.insert(e, (a, p));
                    from = a;
                    match l.edges[&e].iter().find(|g| **g != f) {
                        Some(g) => f = *g,
                        None => break,
                    }
                }
            }
            for k in 0..c.faces.len() {
                let ring = c.faces[k].clone();
                let n = ring.len();
                let mut with = Vec::with_capacity(n + 2);
                let mut on = vec![];
                for i in 0..n {
                    with.push(ring[i]);
                    if let Some((_, p)) = cut.get(&edge(ring[i], ring[(i + 1) % n])) {
                        on.push(with.len());
                        with.push(*p);
                    }
                }
                if split.contains(&(k as u32)) && on.len() == 2 {
                    c.faces.push(with[on[0]..=on[1]].to_vec());
                    c.faces[k] = with[on[1]..].iter().chain(&with[..=on[0]]).copied().collect();
                } else {
                    c.faces[k] = with;
                }
            }
            c.creases = c.creases.iter().flat_map(|(e, s)| match cut.get(e) {
                Some((_, p)) => vec![(edge(e[0], *p), *s), (edge(e[1], *p), *s)],
                None => vec![(*e, *s)],
            }).collect();
            Ok(cut.values().map(|x| x.1).collect())
        })
    }

    /// Cuts faces into four-sided ones round their middle. The faces beside them get the new
    /// points on their edges.
    pub fn subdivide(&mut self, faces: &BTreeSet<u32>) -> Done {
        self.has_faces(faces)?;
        self.soundly(|c| {
            let mut mid: BTreeMap<Edge, u32> = BTreeMap::new();
            for f in faces {
                let ring = c.faces[*f as usize].clone();
                for i in 0..ring.len() {
                    let e = edge(ring[i], ring[(i + 1) % ring.len()]);
                    mid.entry(e).or_insert_with(|| {
                        c.points.push((c.points[e[0] as usize] + c.points[e[1] as usize]) / 2.0);
                        c.points.len() as u32 - 1
                    });
                }
            }
            for k in 0..c.faces.len() {
                let ring = c.faces[k].clone();
                let n = ring.len();
                let m = |i: usize| mid.get(&edge(ring[i % n], ring[(i + 1) % n])).copied();
                if faces.contains(&(k as u32)) {
                    let middle = c.points.len() as u32;
                    c.points.push(ring.iter().map(|p| c.points[*p as usize]).sum::<DVec3>() / n as f64);
                    let mut parts = (0..n).map(|i| vec![ring[i], m(i).unwrap_or(0), middle, m(i + n - 1).unwrap_or(0)]);
                    c.faces[k] = parts.next().unwrap_or_default();
                    c.faces.extend(parts);
                } else {
                    c.faces[k] = (0..n).flat_map(|i| std::iter::once(ring[i]).chain(m(i))).collect();
                }
            }
            c.creases = c.creases.iter().flat_map(|(e, s)| match mid.get(e) {
                Some(p) => vec![(edge(e[0], *p), *s), (edge(e[1], *p), *s)],
                None => vec![(*e, *s)],
            }).collect();
            Ok(())
        })
    }

    /// Takes faces out and leaves the form open there.
    pub fn delete_faces(&mut self, faces: &BTreeSet<u32>) -> Done {
        self.has_faces(faces)?;
        self.soundly(|c| {
            let mut k = 0;
            c.faces.retain(|_| { k += 1; !faces.contains(&(k - 1)) });
            if c.faces.is_empty() {
                return Err("nothing of the form would be left".into());
            }
            c.tidy();
            Ok(())
        })
    }

    /// Takes edges out: the faces beside each become one. Points left on a straight run between
    /// two faces go too.
    pub fn delete_edges(&mut self, edges: &BTreeSet<Edge>) -> Done {
        if edges.is_empty() {
            return Err("pick edges of the form".into());
        }
        self.soundly(|c| {
            let ends: BTreeSet<u32> = edges.iter().flatten().copied().collect();
            let mut gone = BTreeSet::new();
            for e in edges {
                if gone.contains(e) {
                    continue;
                }
                let at: Vec<usize> = (0..c.faces.len()).filter(|k| { let f = &c.faces[*k]; (0..f.len()).any(|i| edge(f[i], f[(i + 1) % f.len()]) == *e) }).collect();
                let [a, b] = at[..] else { return Err("an edge at a rim, or one inside a face, cannot be taken out".into()) };
                // round a from the end of the run they share, then round b likewise
                let (fa, fb) = (c.faces[a].clone(), c.faces[b].clone());
                let shared = |f: &[u32], i: usize, g: &[u32]| { let e = edge(f[i % f.len()], f[(i + 1) % f.len()]); (0..g.len()).any(|j| edge(g[j], g[(j + 1) % g.len()]) == e) };
                let run = |f: &[u32], g: &[u32]| -> Done<Vec<u32>> {
                    let n = f.len();
                    let starts: Vec<usize> = (0..n).filter(|i| !shared(f, *i, g) && shared(f, i + n - 1, g)).collect();
                    let [s] = starts[..] else { return Err("the two faces meet in more than one place".into()) };
                    Ok((s..s + n).take_while(|i| !shared(f, *i, g)).map(|i| f[i % n]).collect())
                };
                for i in 0..fa.len() {
                    if shared(&fa, i, &fb) {
                        gone.insert(edge(fa[i], fa[(i + 1) % fa.len()]));
                    }
                }
                let mut one = run(&fa, &fb)?;
                one.extend(run(&fb, &fa)?);
                c.faces[a] = one;
                c.faces.remove(b);
            }
            // points where only two faces are left say nothing any more
            for p in ends {
                let with: Vec<usize> = (0..c.faces.len()).filter(|k| c.faces[*k].contains(&p)).collect();
                let l = with.iter().flat_map(|k| { let f = &c.faces[*k]; let i = f.iter().position(|x| *x == p).unwrap_or(0); [f[(i + 1) % f.len()], f[(i + f.len() - 1) % f.len()]] }).collect::<BTreeSet<_>>();
                if l.len() == 2 && with.iter().all(|k| c.faces[*k].len() > 3) {
                    with.iter().for_each(|k| c.faces[*k].retain(|x| *x != p));
                    let s = c.creases.iter().filter(|(e, _)| e.contains(&p)).map(|x| x.1).fold(f64::INFINITY, f64::min);
                    if c.creases.iter().filter(|(e, _)| e.contains(&p)).count() == 2 {
                        let l: Vec<u32> = l.into_iter().collect();
                        c.creases.push((edge(l[0], l[1]), s));
                    }
                }
            }
            c.tidy();
            Ok(())
        })
    }

    /// Takes a point out: the faces round it become one.
    pub fn delete_points(&mut self, points: &BTreeSet<u32>) -> Done {
        if points.is_empty() {
            return Err("pick points of the form".into());
        }
        self.soundly(|c| {
            for p in points {
                let l = c.links();
                let round = l.round.get(*p as usize).cloned().ok_or("such a point is not there")?;
                let open = l.edges.iter().any(|(e, f)| e.contains(p) && f.len() == 1);
                let ring: Vec<u32> = round
                    .iter()
                    .flat_map(|f| {
                        let f = &c.faces[*f as usize];
                        let i = f.iter().position(|x| x == p).unwrap_or(0);
                        (1..f.len() - usize::from(!open)).map(move |k| f[(i + k) % f.len()]).collect::<Vec<_>>()
                    })
                    .collect();
                let mut one: Vec<u32> = vec![];
                ring.iter().for_each(|x| if one.last() != Some(x) { one.push(*x) });
                let mut kept: Vec<_> = (0..c.faces.len() as u32).filter(|k| !round.contains(k)).map(|k| std::mem::take(&mut c.faces[k as usize])).collect();
                if one.len() >= 3 {
                    kept.push(one);
                }
                c.faces = kept;
                // the points keep their numbers until all are gone
                c.creases.retain(|(e, _)| !e.contains(p));
                let edges: BTreeSet<Edge> = c.faces.iter().flat_map(|f| (0..f.len()).map(|i| edge(f[i], f[(i + 1) % f.len()]))).collect();
                c.creases.retain(|(e, _)| edges.contains(e));
            }
            c.tidy();
            Ok(())
        })
    }

    /// Joins two faces with the same number of sides by a tube in place of them, in `rows` rows.
    pub fn bridge(&mut self, a: u32, b: u32, rows: u32) -> Done {
        self.has_faces(&BTreeSet::from([a, b]))?;
        if a == b {
            return Err("pick two faces to join".into());
        }
        let (fa, fb) = (self.faces[a as usize].clone(), self.faces[b as usize].clone());
        if fa.len() != fb.len() {
            return Err(format!("the faces have {} and {} sides: a bridge needs the same number", fa.len(), fb.len()));
        }
        if fa.iter().any(|p| fb.contains(p)) {
            return Err("the two faces touch each other".into());
        }
        self.soundly(|c| {
            let (n, rows) = (fa.len(), rows.max(1));
            // the other face goes round the other way, from where the way over is shortest
            let back: Vec<u32> = fb.iter().rev().copied().collect();
            let (ma, mb) = ([&fa, &back].map(|f| f.iter().map(|p| c.points[*p as usize]).sum::<DVec3>() / n as f64)).into();
            let far = |s: usize| (0..n).map(|i| ((c.points[fa[i] as usize] - ma) - (c.points[back[(i + s) % n] as usize] - mb)).length_squared()).sum::<f64>();
            let s = (0..n).min_by(|x, y| far(*x).total_cmp(&far(*y))).unwrap_or(0);
            let mut ring = fa.clone();
            for k in 1..=rows {
                let next: Vec<u32> = (0..n)
                    .map(|i| {
                        let (p, q) = (c.points[fa[i] as usize], back[(i + s) % n]);
                        if k == rows {
                            return q;
                        }
                        c.points.push(p.lerp(c.points[q as usize], f64::from(k) / f64::from(rows)));
                        c.points.len() as u32 - 1
                    })
                    .collect();
                c.faces.extend((0..n).map(|i| vec![ring[i], ring[(i + 1) % n], next[(i + 1) % n], next[i]]));
                ring = next;
            }
            let mut k = 0;
            c.faces.retain(|_| { k += 1; k - 1 != a && k - 1 != b });
            c.tidy();
            Ok(())
        })
    }

    /// The rim an edge is part of, the way a face on it would go round.
    pub fn rim(&self, at: Edge) -> Option<Vec<u32>> {
        let l = self.links();
        if l.edges.get(&at)?.len() != 1 {
            return None;
        }
        let next: HashMap<u32, u32> = self.faces.iter().flat_map(|f| (0..f.len()).map(move |i| (f[i], f[(i + 1) % f.len()]))).filter(|(a, b)| l.edges[&edge(*a, *b)].len() == 1).map(|(a, b)| (b, a)).collect();
        let (mut all, mut p) = (vec![at[0]], next.get(&at[0]).copied()?);
        while p != at[0] {
            all.push(p);
            if all.len() > self.points.len() {
                return None;
            }
            p = next.get(&p).copied()?;
        }
        Some(all)
    }

    /// Closes the opening an edge is at with one face.
    pub fn fill(&mut self, at: Edge) -> Done {
        let rim = self.rim(at).ok_or("pick an edge at an opening of the form")?;
        self.soundly(|c| {
            c.faces.push(rim);
            Ok(())
        })
    }

    /// Makes points one, in their middle. What shrinks to nothing goes.
    pub fn weld(&mut self, points: &BTreeSet<u32>) -> Done {
        if points.len() < 2 || points.iter().any(|p| *p as usize >= self.points.len()) {
            return Err("pick two points or more to make one".into());
        }
        let middle = points.iter().map(|p| self.points[*p as usize]).sum::<DVec3>() / points.len() as f64;
        let into: BTreeMap<u32, u32> = points.iter().map(|p| (*p, *points.first().unwrap_or(p))).collect();
        self.soundly(|c| {
            c.points[into[points.first().ok_or("")?] as usize] = middle;
            c.joined(&into);
            Ok(())
        })
    }

    pub(crate) fn joined(&mut self, into: &BTreeMap<u32, u32>) {
        for f in &mut self.faces {
            f.iter_mut().for_each(|p| *p = into.get(p).copied().unwrap_or(*p));
            f.dedup();
            while f.len() > 1 && f.first() == f.last() {
                f.pop();
            }
        }
        self.faces.retain(|f| f.len() >= 3);
        let one = |p: u32| into.get(&p).copied().unwrap_or(p);
        self.creases = self.creases.iter().map(|(e, s)| (edge(one(e[0]), one(e[1])), *s)).filter(|(e, _)| e[0] != e[1]).collect();
        self.tidy();
    }

    /// How sharp edges are from now on; 0 makes them smooth again.
    pub fn set_crease(&mut self, edges: &BTreeSet<Edge>, sharp: f64) -> Done {
        if edges.is_empty() {
            return Err("pick edges of the form".into());
        }
        if !(0.0..=4.0).contains(&sharp) && sharp != SHARP {
            return Err(format!("a crease is from 0, smooth, to 4, or {SHARP} to stay sharp"));
        }
        self.soundly(|c| {
            c.creases.retain(|(e, _)| !edges.contains(e));
            if sharp > 0.0 {
                c.creases.extend(edges.iter().map(|e| (*e, sharp)));
            }
            Ok(())
        })
    }

    /// Lays points on the plane through their middle that is nearest to them all, or on one
    /// given by a place and the way it faces.
    pub fn flatten(&mut self, points: &BTreeSet<u32>, on: Option<(DVec3, DVec3)>) -> Done {
        if points.iter().any(|p| *p as usize >= self.points.len()) || points.len() < if on.is_some() { 1 } else { 4 } {
            return Err("pick four points or more to lay on one plane".into());
        }
        let at: Vec<DVec3> = points.iter().map(|p| self.points[*p as usize]).collect();
        let (o, n) = on.unwrap_or_else(|| {
            let m = at.iter().sum::<DVec3>() / at.len() as f64;
            (m, thin_way(at.iter().map(|p| *p - m)))
        });
        let n = n.try_normalize().ok_or("the plane faces nowhere")?;
        self.soundly(|c| {
            for p in points {
                let q = &mut c.points[*p as usize];
                *q -= n * (*q - o).dot(n);
            }
            Ok(())
        })
    }

    /// An open form becomes a wall: a second skin `by` away, joined round the rims.
    pub fn thicken(&mut self, by: f64) -> Done {
        if by == 0.0 || !by.is_finite() {
            return Err("a wall needs a thickness".into());
        }
        self.soundly(|c| {
            let l = c.links();
            if l.edges.values().all(|f| f.len() == 2) {
                return Err("the form is closed: it is a solid already".into());
            }
            let n = c.points.len() as u32;
            let mut way = vec![DVec3::ZERO; c.points.len()];
            for f in 0..c.faces.len() as u32 {
                let m = face_normal(c, f).normalize_or_zero();
                c.faces[f as usize].iter().for_each(|p| way[*p as usize] += m);
            }
            let more: Vec<DVec3> = c.points.iter().zip(&way).map(|(p, w)| *p + w.normalize_or_zero() * by).collect();
            c.points.extend(more);
            let mut faces: Vec<Vec<u32>> = c.faces.iter().map(|f| f.iter().rev().map(|p| p + n).collect()).collect();
            for f in &c.faces {
                for i in 0..f.len() {
                    let (a, b) = (f[i], f[(i + 1) % f.len()]);
                    if l.edges[&edge(a, b)].len() == 1 {
                        faces.push(vec![b, a, a + n, b + n]);
                    }
                }
            }
            c.faces.extend(faces);
            if by > 0.0 {
                c.faces.iter_mut().for_each(|f| f.reverse());
            }
            let more: Vec<_> = c.creases.iter().map(|(e, s)| (edge(e[0] + n, e[1] + n), *s)).collect();
            c.creases.extend(more);
            Ok(())
        })
    }

    /// Adds the form's image in a plane, one with it where it has points on the plane.
    pub fn mirror(&mut self, o: DVec3, n: DVec3, near: f64) -> Done {
        let n = n.try_normalize().ok_or("the plane faces nowhere")?;
        self.soundly(|c| {
            let k = c.points.len() as u32;
            let on: Vec<bool> = c.points.iter().map(|p| (*p - o).dot(n).abs() <= near).collect();
            // faces that lie in the plane would be inside
            c.faces.retain(|f| !f.iter().all(|p| on[*p as usize]));
            let to = |p: u32| if on[p as usize] { p } else { p + k };
            for i in 0..k as usize {
                let p = c.points[i];
                let d = n * (p - o).dot(n);
                if on[i] {
                    c.points[i] = p - d;
                }
                c.points.push(p - d * 2.0);
            }
            let more: Vec<Vec<u32>> = c.faces.iter().map(|f| f.iter().rev().map(|p| to(*p)).collect()).collect();
            c.faces.extend(more);
            let more: Vec<_> = c.creases.iter().map(|(e, s)| (edge(to(e[0]), to(e[1])), *s)).collect();
            c.creases.extend(more);
            c.tidy();
            Ok(())
        })
    }

    /// Evens points out between their neighbours, `by` of the way.
    pub fn smooth(&mut self, points: &BTreeSet<u32>, by: f64) -> Done {
        let l = self.links();
        self.soundly(|c| {
            let was = c.points.clone();
            for p in points {
                let round = l.round.get(*p as usize).ok_or("such a point is not there")?;
                let mut beside = neighbours(c, *p, round);
                // a rim only along itself
                if beside.len() > round.len() {
                    beside = vec![beside[0], beside[beside.len() - 1]];
                }
                let m = beside.iter().map(|q| was[*q as usize]).sum::<DVec3>() / beside.len() as f64;
                c.points[*p as usize] = was[*p as usize].lerp(m, by);
            }
            Ok(())
        })
    }

    /// The edges on from this one, straight across every point where four meet.
    pub fn line_through(&self, at: Edge) -> Vec<Edge> {
        let l = self.links();
        if !l.edges.contains_key(&at) {
            return vec![];
        }
        let mut all = vec![at];
        for (mut a, mut b) in [(at[0], at[1]), (at[1], at[0])] {
            loop {
                let round = &l.round[b as usize];
                let beside = neighbours(self, b, round);
                let i = beside.iter().position(|q| *q == a);
                let next = match (i, beside.len(), round.len()) {
                    (Some(i), 4, 4) => beside[(i + 2) % 4],
                    // along a rim
                    (Some(i), n, f) if n > f && (i == 0 || i == n - 1) => beside[n - 1 - i],
                    _ => break,
                };
                let e = edge(b, next);
                if all.contains(&e) {
                    break;
                }
                all.push(e);
                (a, b) = (b, next);
            }
        }
        all
    }
}

/// The way in which these reach least far.
fn thin_way(at: impl Iterator<Item = DVec3>) -> DVec3 {
    let mut m = [[0.0f64; 3]; 3];
    for p in at {
        let p = p.to_array();
        (0..3).for_each(|i| (0..3).for_each(|j| m[i][j] += p[i] * p[j]));
    }
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    // Jacobi's turns until nothing is left off the diagonal
    for _ in 0..60 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if m[p][q].abs() <= 1e-300 {
                continue;
            }
            let t = (m[q][q] - m[p][p]) / (2.0 * m[p][q]);
            let t = t.signum() / (t.abs() + (t * t + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            for k in 0..3 {
                (m[k][p], m[k][q]) = (c * m[k][p] - s * m[k][q], s * m[k][p] + c * m[k][q]);
            }
            for k in 0..3 {
                (m[p][k], m[q][k]) = (c * m[p][k] - s * m[q][k], s * m[p][k] + c * m[q][k]);
                (v[k][p], v[k][q]) = (c * v[k][p] - s * v[k][q], s * v[k][p] + c * v[k][q]);
            }
        }
    }
    let k = (0..3).min_by(|a, b| m[*a][*a].total_cmp(&m[*b][*b])).unwrap_or(2);
    DVec3::new(v[0][k], v[1][k], v[2][k])
}
