//! Components: bodies that belong together, and components inside components.

use crate::{BodyId, Document, FeatureKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Named bodies that move together (joints and constraints move the whole component, with the
/// components inside it) and count as one part in the bill of materials. One without bodies
/// of its own is an assembly of the components inside it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    #[serde(default)]
    pub bodies: Vec<BodyId>,
    /// Part number for the bill of materials.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part_number: String,
    /// What else is told about it, as about a body; its word goes before its bodies'.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<crate::Property>,
    /// The component it is in; empty: the design itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parent: String,
    /// The feature that is its origin: a point, planes and axes that go where it goes. What is
    /// made while the component is active belongs to it by way of this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::FeatureId>,
    /// Held where it is: nothing moves it, neither a joint nor Move.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grounded: bool,
}

/// Every component has a name of its own, every body is in one at most, and none is inside
/// itself.
pub fn check(all: &[Component]) -> Result<(), String> {
    let mut bodies = BTreeSet::new();
    for (i, c) in all.iter().enumerate() {
        if c.name.trim().is_empty() {
            return Err("a component needs a name".into());
        }
        if all[..i].iter().any(|o| o.name == c.name) {
            return Err(format!("there are two components called {}", c.name));
        }
        crate::check_properties(&c.properties).map_err(|e| format!("{}: {e}", c.name))?;
        if !c.parent.is_empty() && !all.iter().any(|o| o.name == c.parent) {
            return Err(format!("{} is in a component called {}, which there is not", c.name, c.parent));
        }
        if c.origin.is_some() && all[..i].iter().any(|o| o.origin == c.origin) {
            return Err(format!("{} has the origin of another component", c.name));
        }
        if let Some(b) = c.bodies.iter().find(|b| !bodies.insert(**b)) {
            return Err(format!("body {b} is in two components"));
        }
    }
    match all.iter().find(|c| inside(all, &c.parent).contains(&c.name.as_str()) || c.parent == c.name) {
        Some(c) => Err(format!("{} cannot be inside itself", c.name)),
        None => Ok(()),
    }
}

/// The component called `name` and those it is in, from the inside out. Ends on a loop too,
/// as a damaged file may have.
fn inside<'a>(all: &'a [Component], name: &str) -> Vec<&'a str> {
    let mut v: Vec<&str> = Vec::new();
    let mut at = name;
    while let Some(c) = all.iter().find(|c| c.name == at && !v.contains(&c.name.as_str())) {
        v.push(&c.name);
        at = &c.parent;
    }
    v
}

/// The component called `name` and every one inside it, at any depth.
pub fn with_parts<'a>(all: &'a [Component], name: &str) -> Vec<&'a Component> {
    all.iter().filter(|c| inside(all, &c.name).contains(&name)).collect()
}

/// Takes a component away and leaves what was in it where the component was.
pub fn dissolve(all: &mut Vec<Component>, name: &str) -> Result<(), String> {
    let i = all.iter().position(|c| c.name == name).ok_or_else(|| format!("no component named {name}"))?;
    let gone = all.remove(i);
    let mut bodies = gone.bodies;
    for c in all.iter_mut() {
        if c.parent == gone.name {
            c.parent = gone.parent.clone();
        }
        if c.name == gone.parent {
            c.bodies.append(&mut bodies);
        }
    }
    Ok(())
}

/// Gives a component another name, also where others say they are in it.
pub fn rename(all: &mut [Component], from: &str, to: &str) {
    for c in all {
        if c.parent == from {
            c.parent = to.into();
        }
        if c.name == from {
            c.name = to.into();
        }
    }
}

/// Puts bodies in a component, or in none where `name` is empty, out of any they were in.
pub fn put(all: &mut [Component], bodies: &[BodyId], name: &str) {
    for c in all {
        c.bodies.retain(|b| !bodies.contains(b));
        if c.name == name {
            c.bodies.extend(bodies);
        }
    }
}

/// A body that came into a component after copies of that were placed: every copy has it too,
/// where it stands beside the rest of the original once the feature `after` is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Late {
    /// Its number among those of the feature that places the copies; never used again.
    pub slot: u32,
    pub body: BodyId,
    pub after: crate::FeatureId,
}

/// Where the numbers of late bodies begin, past those of any pattern.
const LATE: u32 = 10_000_000;

/// A late body in copy `k`.
pub(crate) fn late_id(placed: crate::FeatureId, slot: u32, k: u32) -> BodyId {
    BodyId(placed, LATE * (slot + 1) + k)
}

/// A name nothing has yet for another set of the component called `name`: "Pin" is followed by
/// "Pin:2", "Pin:3" and so on, and its mirror image is "Pin (mirrored)".
fn next_name(name: &str, mirrored: bool, taken: impl Fn(&String) -> bool) -> String {
    const IMAGE: &str = " (mirrored)";
    let root = match name.rsplit_once(':') {
        Some((r, n)) if !r.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => r,
        _ => name,
    };
    // the image of an image has the original's shape again
    let (root, first) = match (mirrored, root.strip_suffix(IMAGE)) {
        (false, _) => (root.to_string(), 2),
        (true, Some(r)) => (r.to_string(), 2),
        (true, None) => (format!("{root}{IMAGE}"), 1),
    };
    (first..).map(|i: u32| if i == 1 { root.clone() } else { format!("{root}:{i}") }).find(|n| !taken(n)).unwrap_or_default()
}

/// `name`, or that with the first number after it that no component has.
pub fn free_name(all: &[Component], name: &str) -> String {
    let taken = |n: &String| all.iter().any(|c| c.name == *n);
    if taken(&name.to_string()) { next_name(name, false, taken) } else { name.to_string() }
}

/// What a face of a copy is called; a mesh's faces keep their names.
fn copied_face(to: BodyId, n: &str) -> String {
    if n == "mesh" || n.strip_prefix('g').is_some_and(|g| g.parse::<u32>().is_ok()) { n.to_string() } else { copied(to) + n }
}

/// What the names of a placed copy's faces begin with; the rest is the original's name.
pub(crate) fn copied(body: BodyId) -> String {
    format!("{}.{}/", body.0, body.1)
}

/// Adds a second set of a component and those inside it, with the bodies `body` gives for
/// theirs. "Pin" is followed by "Pin:2", "Pin:3" and so on. A mirror image is another part:
/// it is called "Pin (mirrored)" and gets no part number, for it cannot have the same one.
pub fn again(all: &mut Vec<Component>, name: &str, mirrored: bool, body: impl Fn(BodyId) -> Option<BodyId>) {
    let parts: Vec<Component> = with_parts(all, name).into_iter().cloned().collect();
    let mut called: Vec<(String, String)> = Vec::new();
    for c in &parts {
        let new = next_name(&c.name, mirrored, |n| all.iter().any(|o| o.name == *n) || called.iter().any(|o| o.1 == *n));
        called.push((c.name.clone(), new));
    }
    let new = |n: &str| called.iter().find(|c| c.0 == n).map(|c| c.1.clone());
    for c in &parts {
        all.push(Component {
            name: new(&c.name).unwrap_or_default(),
            bodies: c.bodies.iter().filter_map(|b| body(*b)).collect(),
            part_number: if mirrored { String::new() } else { c.part_number.clone() },
            properties: c.properties.clone(),
            parent: new(&c.parent).filter(|_| c.name != name).unwrap_or_else(|| c.parent.clone()),
            // an origin is a feature, so a copy is given one of its own when it needs it
            origin: None,
            grounded: false,
        });
    }
}

/// The component that is to the copies in `pairs` (each with its original) what `of` is to the
/// originals; made, with those it is in, where the copies have none yet.
fn twin(all: &mut Vec<Component>, pairs: &[(BodyId, BodyId)], of: &str, placed: &[String], mirrored: bool) -> Option<String> {
    let home = |all: &[Component], b: &BodyId| all.iter().find(|c| c.bodies.contains(b)).map(|c| c.name.clone());
    if let Some(t) = pairs.iter().filter(|(_, o)| home(all, o).as_deref() == Some(of)).find_map(|(c, _)| home(all, c)) {
        return Some(t);
    }
    // one that only holds others is known by them
    for (c, o) in pairs {
        let Some((ins, outs)) = home(all, o).zip(home(all, c)) else { continue };
        let up = inside(all, &ins).iter().position(|n| *n == of);
        if let Some(t) = up.and_then(|i| inside(all, &outs).get(i).map(|n| n.to_string())).filter(|t| t != of) {
            return Some(t);
        }
    }
    if placed.iter().any(|p| p == of) {
        return None;
    }
    let c = all.iter().find(|c| c.name == of)?.clone();
    let parent = twin(all, pairs, &c.parent, placed, mirrored)?;
    let name = next_name(of, mirrored, |n| all.iter().any(|o| o.name == *n));
    all.push(Component { name: name.clone(), bodies: vec![], part_number: if mirrored { String::new() } else { c.part_number }, properties: c.properties, parent, origin: None, grounded: false });
    Some(name)
}

/// The outermost components that have nothing in them but these bodies.
fn wholly(all: &[Component], bodies: &[BodyId]) -> Vec<String> {
    let whole = |name: &str| {
        let mut in_it = with_parts(all, name).into_iter().flat_map(|c| &c.bodies).peekable();
        in_it.peek().is_some() && in_it.all(|b| bodies.contains(b))
    };
    all.iter().filter(|c| whole(&c.name) && (c.parent.is_empty() || !whole(&c.parent))).map(|c| c.name.clone()).collect()
}

/// Takes out the bodies that are gone, and the components that held nothing else.
pub fn unplace(all: &mut Vec<Component>, lost: impl Fn(BodyId) -> bool) {
    let mut gone = BTreeSet::new();
    for c in all.iter_mut() {
        let had = c.bodies.len();
        c.bodies.retain(|b| !lost(*b));
        if c.bodies.is_empty() && had > 0 {
            gone.insert(c.name.clone());
        }
    }
    // one is gone once nothing is in it any more; then what held it may be empty too
    while let Some(i) = all.iter().position(|c| gone.contains(&c.name) && c.bodies.is_empty() && !all.iter().any(|o| o.parent == c.name)) {
        let c = all.remove(i);
        gone.insert(c.parent);
    }
}

/// The bodies a component pattern repeats, which copies it lays, counted from 0, and whether
/// they are mirror images.
type Laid = std::collections::BTreeMap<crate::FeatureId, (Vec<BodyId>, BTreeSet<u32>, bool)>;

/// The `i`th body of copy `k` of a pattern of `n` bodies. A longer pattern keeps the bodies
/// of a shorter one.
pub(crate) fn nth(pattern: crate::FeatureId, n: usize, k: u32, i: usize) -> BodyId {
    BodyId(pattern, k * n as u32 + i as u32)
}

impl Document {
    /// What every component pattern lays at present; nothing for one whose count is no number.
    pub(crate) fn laid_out(&self) -> Laid {
        let mut all = Laid::new();
        if !self.features.iter().any(|f| matches!(f.kind, FeatureKind::OccurrencePattern { .. })) {
            return all;
        }
        let ev = self.params.evaluate(self.units);
        for f in &self.features {
            if let FeatureKind::OccurrencePattern { bodies, kind, skip } = &f.kind {
                let n = kind.total(&ev).filter(|n| *n <= 10000).unwrap_or(1) as u32;
                all.insert(f.id, (bodies.clone(), (0..n.saturating_sub(1)).filter(|k| !skip.contains(&(k + 2))).collect(), matches!(kind, crate::PatternKind::Mirror { .. })));
            }
        }
        all
    }

    /// Gives copies that came since `was` components like their originals', with all that is
    /// told about those, and takes away the components of copies that went.
    pub(crate) fn follow_patterns(&mut self, was: &Laid) {
        let now = self.laid_out();
        if now == *was {
            return;
        }
        let none = BTreeSet::new();
        let same = |id: &crate::FeatureId| was.get(id).zip(now.get(id)).is_some_and(|(x, y)| x.0 == y.0 && x.2 == y.2);
        let lost: BTreeSet<BodyId> = was
            .iter()
            .flat_map(|(id, (bodies, ks, _))| {
                let kept = if same(id) { &now[id].1 } else { &none };
                let late = self.late.get(id).map_or(&[][..], |l| l);
                ks.difference(kept).flat_map(|k| (0..bodies.len()).map(|i| nth(*id, bodies.len(), *k, i)).chain(late.iter().map(|l| late_id(*id, l.slot, *k)))).collect::<Vec<_>>()
            })
            .collect();
        unplace(&mut self.components, |b| lost.contains(&b));
        for id in self.features.iter().map(|f| f.id).filter(|id| now.contains_key(id)).collect::<Vec<_>>() {
            let (bodies, ks, mirrored) = &now[&id];
            let had = if same(&id) { &was[&id].1 } else { &none };
            let fresh: Vec<u32> = ks.difference(had).copied().collect();
            if fresh.is_empty() {
                continue;
            }
            self.inherit(id);
            let late = self.late.get(&id).cloned().unwrap_or_default();
            let all: Vec<BodyId> = bodies.iter().copied().chain(late.iter().map(|l| l.body)).collect();
            let whole = wholly(&self.components, &all);
            for k in fresh {
                for c in &whole {
                    again(&mut self.components, c, *mirrored, |b| {
                        bodies.iter().position(|x| *x == b).map(|i| nth(id, bodies.len(), k, i)).or_else(|| late.iter().find(|l| l.body == b).map(|l| late_id(id, l.slot, k)))
                    });
                }
            }
        }
    }

    /// Whether any feature places components again.
    pub(crate) fn places_again(&self) -> bool {
        self.features.iter().any(|f| matches!(f.kind, FeatureKind::Occurrence { .. } | FeatureKind::OccurrencePattern { .. }))
    }

    /// What a feature places again: the bodies it was given, and the numbers of the copies,
    /// counted from 0.
    pub(crate) fn places<'a>(f: &'a crate::Feature, laid: &Laid) -> Option<(&'a [BodyId], Vec<u32>)> {
        match &f.kind {
            FeatureKind::Occurrence { bodies, .. } => Some((bodies, vec![0])),
            FeatureKind::OccurrencePattern { bodies, .. } => Some((bodies, laid.get(&f.id)?.1.iter().copied().collect())),
            _ => None,
        }
    }

    /// The copies a feature places, each with what it is a copy of.
    fn placed_by(&self, f: &crate::Feature, laid: &Laid) -> Vec<(BodyId, BodyId)> {
        let Some((bodies, ks)) = Self::places(f, laid) else { return vec![] };
        let late = self.late.get(&f.id).map_or(&[][..], |l| l);
        ks.iter()
            .flat_map(|k| bodies.iter().enumerate().map(|(i, b)| (nth(f.id, bodies.len(), *k, i), *b)).chain(late.iter().map(|l| (late_id(f.id, l.slot, *k), l.body))))
            .collect()
    }

    /// What a body is a copy of, where a feature placed it.
    fn source(&self, b: BodyId) -> Option<BodyId> {
        if b.1 >= LATE {
            return self.late.get(&b.0)?.iter().find(|l| l.slot == b.1 / LATE - 1).map(|l| l.body);
        }
        match self.feature(b.0).map(|f| &f.kind) {
            Some(FeatureKind::Occurrence { bodies, .. }) => bodies.get(b.1 as usize).copied(),
            Some(FeatureKind::OccurrencePattern { bodies, .. }) if !bodies.is_empty() => Some(bodies[b.1 as usize % bodies.len()]),
            _ => None,
        }
    }

    /// Gives the copies of a component the bodies it was given, and takes from them those it
    /// was given late and has no more. `was` are the components before, `order` the features.
    pub(crate) fn follow_components(&mut self, was: &[Component], order: &[crate::FeatureId]) {
        let here = |d: &Document, f: crate::FeatureId| d.feature(f).is_some();
        // what came after a feature that is gone comes after the one before it
        let ids: Vec<crate::FeatureId> = self.late.keys().copied().collect();
        for id in ids {
            if !here(self, id) {
                self.late.remove(&id);
                continue;
            }
            let mut list = self.late[&id].clone();
            for l in &mut list {
                if !here(self, l.after) {
                    let at = order.iter().position(|o| *o == l.after).unwrap_or(0);
                    l.after = order[..at].iter().rev().copied().find(|o| here(self, *o)).unwrap_or(id);
                }
            }
            self.late.insert(id, list);
        }
        let held = |all: &[Component], name: &str| -> BTreeSet<BodyId> { with_parts(all, name).into_iter().flat_map(|c| c.bodies.iter().copied()).collect() };
        // a body given to one copy can reach the copies of that, in features further on
        for _ in 0..100 {
            let mut grew = false;
            for id in self.features.iter().map(|f| f.id).collect::<Vec<_>>() {
                let laid = self.laid_out();
                let Some((bodies, ks)) = self.feature(id).and_then(|f| Self::places(f, &laid)).map(|(b, k)| (b.to_vec(), k)) else { continue };
                let late = self.late.get(&id).cloned().unwrap_or_default();
                let all: Vec<BodyId> = bodies.iter().copied().chain(late.iter().map(|l| l.body)).collect();
                // the components that were placed, and are still called so
                let mut groups = wholly(was, &all);
                groups.extend(bodies.iter().filter_map(|b| was.iter().find(|c| c.bodies.contains(b))).map(|c| c.name.clone()));
                groups.retain(|g| self.components.iter().any(|c| c.name == *g));
                let before: BTreeSet<BodyId> = groups.iter().flat_map(|g| held(was, g)).collect();
                let now: BTreeSet<BodyId> = groups.iter().flat_map(|g| held(&self.components, g)).collect();
                for l in &late {
                    if !here(self, self.maker(l.body.0)) || before.contains(&l.body) && !now.contains(&l.body) {
                        self.late.entry(id).or_default().retain(|o| o.slot != l.slot);
                        let gone: Vec<BodyId> = ks.iter().map(|k| late_id(id, l.slot, *k)).collect();
                        unplace(&mut self.components, |b| gone.contains(&b));
                        self.body_names.retain(|b, _| !gone.contains(b));
                        self.hidden_bodies.retain(|b| !gone.contains(b));
                    }
                }
                // one made of these copies themselves would go on for ever
                let own = |d: &Document, b: BodyId| std::iter::successors(Some(b), |b| d.source(*b)).take(d.features.len() + 1).any(|b| b.0 == id);
                let fresh: Vec<BodyId> = now.iter().copied().filter(|b| !before.contains(b) && !all.contains(b) && here(self, self.maker(b.0)) && !own(self, *b)).collect();
                if fresh.is_empty() {
                    continue;
                }
                let mirrored = laid.get(&id).is_some_and(|l| l.2);
                let after = self.active().last().map_or(id, |f| f.id);
                for b in fresh {
                    let slot = self.late.get(&id).and_then(|l| l.iter().map(|l| l.slot + 1).max()).unwrap_or(0);
                    let home = self.component_of(b).map(|c| c.name.clone()).unwrap_or_default();
                    for k in &ks {
                        let pairs: Vec<(BodyId, BodyId)> = bodies.iter().enumerate().map(|(i, b)| (nth(id, bodies.len(), *k, i), *b)).chain(self.late.get(&id).into_iter().flatten().map(|l| (late_id(id, l.slot, *k), l.body))).collect();
                        // where the copies are in no component, this one is in none either
                        if let Some(to) = twin(&mut self.components, &pairs, &home, &groups, mirrored)
                            && let Some(c) = self.components.iter_mut().find(|c| c.name == to)
                        {
                            c.bodies.push(late_id(id, slot, *k));
                        }
                    }
                    self.late.entry(id).or_default().push(Late { slot, body: b, after });
                }
                self.inherit(id);
                grew = true;
            }
            if !grew {
                break;
            }
        }
        self.late.retain(|_, l| !l.is_empty());
    }

    /// The body this one is a placed copy of, or itself.
    pub fn original(&self, body: BodyId) -> BodyId {
        let mut at = body;
        // each copy is of something earlier, so this ends; a damaged file may not
        for _ in 0..self.features.len() {
            match self.source(at) {
                Some(b) => at = b,
                None => break,
            }
        }
        at
    }

    /// A body with its original and every placed copy of that: they share what they are made
    /// of, how they look and what is told about them.
    pub fn alike(&self, body: BodyId) -> Vec<BodyId> {
        let of = self.original(body);
        let laid = self.laid_out();
        let copies = self.features.iter().flat_map(|f| self.placed_by(f, &laid)).map(|c| c.0);
        std::iter::once(of).chain(copies.filter(|b| self.original(*b) == of)).collect()
    }

    /// A face of a body and the same face of every body [`Document::alike`].
    pub fn alike_faces(&self, body: BodyId, face: &str) -> Vec<(BodyId, String)> {
        let of = self.original(body);
        let name = if of == body || copied_face(body, face) == face { Some(face) } else { face.strip_prefix(&copied(body)) };
        match name {
            Some(n) => self.alike(body).into_iter().map(|b| (b, if b == of { n.to_string() } else { copied_face(b, n) })).collect(),
            None => vec![(body, face.to_string())],
        }
    }

    /// Gives the copies a feature places the material, looks and properties of their originals.
    pub(crate) fn inherit(&mut self, id: crate::FeatureId) {
        let Some(made) = self.feature(id).map(|f| self.placed_by(f, &self.laid_out())) else { return };
        for (to, _) in made {
            let of = self.original(to);
            fn same<T: Clone>(m: &mut std::collections::BTreeMap<BodyId, T>, of: BodyId, to: BodyId) {
                match m.get(&of).cloned() {
                    Some(v) => drop(m.insert(to, v)),
                    None => drop(m.remove(&to)),
                }
            }
            same(&mut self.body_materials, of, to);
            same(&mut self.body_appearance, of, to);
            same(&mut self.body_finishes, of, to);
            same(&mut self.body_textures, of, to);
            same(&mut self.body_pictures, of, to);
            same(&mut self.body_properties, of, to);
            self.face_looks.remove(&to);
            if let Some(f) = self.face_looks.get(&of) {
                let f = f.iter().map(|(n, l)| (copied_face(to, n), l.clone())).collect();
                self.face_looks.insert(to, f);
            }
            if let Some(n) = self.body_names.get(&of).cloned() {
                self.body_names.entry(to).or_insert(n);
            }
        }
    }

    /// The component whose origin a feature is.
    pub fn origin_of(&self, id: crate::FeatureId) -> Option<&Component> {
        self.components.iter().find(|c| c.origin == Some(id))
    }

    /// The component a feature was made in: the one that was active then.
    pub fn home(&self, id: crate::FeatureId) -> Option<&Component> {
        self.feature(id).and_then(|f| f.home).and_then(|o| self.origin_of(o))
    }

    /// Whether a feature is part of a component's own timeline: its origin, what was made while
    /// it, or one inside it, was active, and what made bodies that are in it.
    pub fn is_part_of(&self, id: crate::FeatureId, component: &str) -> bool {
        with_parts(&self.components, component).iter().any(|c| c.origin == Some(id) || c.bodies.iter().any(|b| b.0 == id) || c.origin.is_some() && self.feature(id).is_some_and(|f| f.home == c.origin))
    }

    /// The components with the bodies in them that their own features made and that are in none
    /// yet; nothing where there are no such bodies.
    pub fn take_in(&self, made: impl IntoIterator<Item = BodyId>) -> Option<Vec<Component>> {
        let mut new: Vec<(BodyId, String)> = Vec::new();
        for b in made {
            if self.component_of(b).is_none()
                && let Some(c) = self.home(b.0)
            {
                new.push((b, c.name.clone()));
            }
        }
        if new.is_empty() {
            return None;
        }
        let mut all = self.components.clone();
        for (b, name) in new {
            all.iter_mut().filter(|c| c.name == name).for_each(|c| c.bodies.push(b));
        }
        Some(all)
    }

    /// The component that holds a body where it is, if one does: its own, or one that is in.
    pub fn held_by(&self, body: BodyId) -> Option<&Component> {
        let own = self.component_of(body)?;
        inside(&self.components, &own.name).into_iter().find_map(|n| self.components.iter().find(|c| c.name == n && c.grounded))
    }

    /// The component holding `body`, if any.
    pub fn component_of(&self, body: BodyId) -> Option<&Component> {
        self.components.iter().find(|c| c.bodies.contains(&body))
    }

    /// The bodies that move with `body`: those of its component and of the components inside
    /// it, or just itself.
    pub fn rigid_group(&self, body: BodyId) -> Vec<BodyId> {
        match self.component_of(body) {
            Some(c) => with_parts(&self.components, &c.name).into_iter().flat_map(|c| c.bodies.iter().copied()).collect(),
            None => vec![body],
        }
    }
}
