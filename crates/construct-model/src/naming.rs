//! Persistent naming.
//!
//! Every face of every body gets a name derived from *how it was made*, never from kernel
//! handles or exploration order:
//!
//! * primitive faces: `f3:+z`, `f3:side`, …
//! * sweep faces: `f5:s12` (side swept from sketch curve 12), `f5:start`, `f5:end`
//! * faces kept or split by a later operation keep their name; pieces of a split face get
//!   `#1`, `#2`, … in a deterministic order (by centroid)
//! * fillet/chamfer faces: `f9:blend[<edge name>]`; offset faces: `<parent>~f9`
//! * faces with no recorded origin: `f9:new#k`
//!
//! Every step of a pattern names the faces it makes afresh, so two can come to one name. Those
//! are kept as they are for what is named after them, but told apart by numbers nothing else has
//! wherever a name is shown or looked up.
//!
//! An edge is named by the sorted names of the faces it joins (`a&b`), with `#k` if several
//! edges join the same faces.
//!
//! A reference resolves by exact name first; then by base name (a face that has since been
//! split, or is in more or fewer pieces than when it was picked) choosing the piece under the
//! recorded hint, or the nearest to it; then purely by geometry near the hint,
//! which succeeds with a warning. Otherwise it is reported as lost — never silently rebound.

use crate::{EdgeRef, FaceRef, FeatureId, Hint};
use construct_geom::{EdgeH, FaceH, KResult, KernelSession, Lineage, Parent};
use glam::DVec3;
use std::collections::{BTreeMap, HashMap};

/// Names of one body's faces and edges.
#[derive(Debug, Clone, Default)]
pub struct Names {
    pub faces: HashMap<FaceH, String>,
    pub edges: HashMap<EdgeH, String>,
    /// Names of their own for those that share one in `faces` or `edges`.
    own_faces: HashMap<FaceH, String>,
    own_edges: HashMap<EdgeH, String>,
}

impl Names {
    /// The name that is this face's alone.
    pub fn face(&self, h: FaceH) -> Option<&String> {
        self.own_faces.get(&h).or_else(|| self.faces.get(&h))
    }

    pub fn edge(&self, h: EdgeH) -> Option<&String> {
        self.own_edges.get(&h).or_else(|| self.edges.get(&h))
    }

    pub fn each_face(&self) -> impl Iterator<Item = (FaceH, &String)> {
        self.faces.iter().map(|(h, n)| (*h, self.own_faces.get(h).unwrap_or(n)))
    }

    pub fn each_edge(&self) -> impl Iterator<Item = (EdgeH, &String)> {
        self.edges.iter().map(|(h, n)| (*h, self.own_edges.get(h).unwrap_or(n)))
    }

    fn tell_apart(&mut self, k: &dyn KernelSession) {
        self.own_faces = told_apart(&self.faces, |h| k.face_sample(h).map(|(p, _)| key(p)).unwrap_or((0, 0, 0)));
        self.own_edges = told_apart(&self.edges, |h| k.edge_info(h).map(|i| key(i.mid)).unwrap_or((0, 0, 0)));
    }
}

/// Names for those that share one, in the order of their places. None keeps the shared name: what
/// asks for that is from before, and means one of them.
fn told_apart<H: Copy + Eq + std::hash::Hash>(names: &HashMap<H, String>, place: impl Fn(H) -> (i64, i64, i64)) -> HashMap<H, String> {
    let mut by: BTreeMap<&String, Vec<H>> = BTreeMap::new();
    names.iter().for_each(|(h, n)| by.entry(n).or_default().push(*h));
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = HashMap::new();
    for (n, l) in by.iter().filter(|(_, l)| l.len() > 1) {
        let mut l: Vec<_> = l.iter().map(|h| (place(*h), *h)).collect();
        l.sort_by_key(|x| x.0);
        let mut k = 0;
        for (_, h) in l {
            let name = loop {
                k += 1;
                let name = format!("{}#{k}", strip_piece(n));
                if !by.contains_key(&name) && taken.insert(name.clone()) {
                    break name;
                }
            };
            out.insert(h, name);
        }
    }
    out
}

/// Context for naming a result: the names of every input entity.
pub struct NameCtx<'a> {
    pub feature: FeatureId,
    pub inputs: Vec<&'a Names>,
    /// For sweeps: profile segment tag -> name suffix.
    pub sweep: bool,
}

fn key(p: DVec3) -> (i64, i64, i64) {
    let q = |v: f64| (v * 1e5).round() as i64;
    (q(p.x), q(p.y), q(p.z))
}

/// Assigns names to the faces of an operation's result, then to its edges.
pub fn name_result(
    k: &dyn KernelSession,
    body: construct_geom::BodyH,
    lineage: &Lineage,
    ctx: &NameCtx,
) -> KResult<Names> {
    let fid = ctx.feature;
    let lookup_face = |h: FaceH| ctx.inputs.iter().find_map(|n| n.faces.get(&h).cloned());
    let lookup_edge = |h: EdgeH| ctx.inputs.iter().find_map(|n| n.edges.get(&h).cloned());
    let mut base: Vec<(FaceH, String)> = Vec::new();
    for (f, parents) in &lineage.faces {
        let mut cands: Vec<String> = parents
            .iter()
            .filter_map(|p| match p {
                Parent::Face(h) => lookup_face(*h),
                Parent::FromFace(h) => lookup_face(*h).map(|n| format!("{n}~{fid}")),
                Parent::Edge(h) => lookup_edge(*h).map(|n| format!("{fid}:blend[{n}]")),
                Parent::ProfileSeg(t) => Some(format!("{fid}:s{t}")),
                Parent::Cap(end) => Some(format!("{fid}:{}", if *end { "end" } else { "start" })),
                Parent::Role(r) => Some(format!("{fid}:{r}")),
            })
            .collect();
        cands.sort();
        // A face with several origins (merged faces) takes the smallest name: deterministic.
        let name = cands
            .into_iter()
            .next()
            .unwrap_or_else(|| format!("{fid}:new"));
        base.push((*f, name));
    }
    let mut groups: BTreeMap<String, Vec<(FaceH, (i64, i64, i64))>> = BTreeMap::new();
    for (f, n) in base {
        groups.entry(n).or_default().push((f, (0, 0, 0)));
    }
    let mut names = Names::default();
    for (n, mut fs) in groups {
        if fs.len() == 1 && !n.ends_with(":new") {
            names.faces.insert(fs[0].0, n);
        } else {
            for (f, c) in &mut fs {
                *c = k.face_sample(*f).map(|(p, _)| key(p)).unwrap_or((0, 0, 0));
            }
            fs.sort_by_key(|(_, c)| *c);
            for (i, (f, _)) in fs.into_iter().enumerate() {
                names.faces.insert(f, format!("{n}#{}", i + 1));
            }
        }
    }
    name_edges(k, body, &mut names)?;
    Ok(names)
}

/// Names edges from the faces they join.
pub fn name_edges(
    k: &dyn KernelSession,
    body: construct_geom::BodyH,
    names: &mut Names,
) -> KResult<()> {
    let mut groups: BTreeMap<String, Vec<(EdgeH, (i64, i64, i64))>> = BTreeMap::new();
    for (e, adj) in k.edge_face_map(body)? {
        let mut fs: Vec<String> = adj
            .iter()
            .map(|f| names.faces.get(f).cloned().unwrap_or_else(|| "?".into()))
            .collect();
        fs.sort();
        if fs.len() == 1 {
            fs.push(fs[0].clone());
        }
        let n = fs.join("&");
        groups.entry(n).or_default().push((e, (0, 0, 0)));
    }
    names.edges.clear();
    for (n, mut es) in groups {
        if es.len() == 1 {
            names.edges.insert(es[0].0, n);
        } else {
            // where each is, only of those that share a name
            for (e, c) in &mut es {
                *c = k.edge_info(*e).map(|i| key(i.mid)).unwrap_or((0, 0, 0));
            }
            es.sort_by_key(|(_, c)| *c);
            for (i, (e, _)) in es.into_iter().enumerate() {
                names.edges.insert(e, format!("{n}#{}", i + 1));
            }
        }
    }
    names.tell_apart(k);
    Ok(())
}

/// Re-prefixes every name (for patterned/mirrored copies).
pub fn prefixed(n: &Names, map: &HashMap<FaceH, FaceH>, prefix: &str) -> HashMap<FaceH, String> {
    let mut out = HashMap::new();
    for (src, dst) in map {
        if let Some(name) = n.faces.get(src) {
            out.insert(*dst, format!("{prefix}{name}"));
        }
    }
    out
}

/// How a reference was resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolution<T> {
    Exact(T),
    /// The named face was split; the piece nearest the hint was taken.
    Piece(T),
    /// The named one was a piece, and what it was a piece of is whole again.
    Whole(T),
    /// No name matched; geometry near the hint did.
    Geometric(T),
    Lost,
}

impl<T: Copy> Resolution<T> {
    pub fn get(&self) -> Option<T> {
        match self {
            Resolution::Exact(t) | Resolution::Piece(t) | Resolution::Whole(t) | Resolution::Geometric(t) => Some(*t),
            Resolution::Lost => None,
        }
    }
    pub fn warning(&self, what: &str) -> Option<String> {
        match self {
            Resolution::Exact(_) => None,
            Resolution::Piece(_) => Some(format!(
                "{what} was split by an earlier change; the piece nearest the original was used"
            )),
            Resolution::Whole(_) => {
                let sort = if what.starts_with("edge") { "an edge" } else { "a face" };
                Some(format!("{what} was a part of {sort} that is whole again; all of it was used"))
            }
            Resolution::Geometric(_) => Some(format!(
                "{what} could not be found by name and was matched by position; check it"
            )),
            Resolution::Lost => Some(format!("{what} no longer exists")),
        }
    }
}

fn strip_piece(n: &str) -> &str {
    match n.rfind('#') {
        Some(i) if n[i + 1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < n.len() => &n[..i],
        _ => n,
    }
}

/// A name without any number of a piece: an edge beside a piece has it in the middle of its name.
fn stem(n: &str) -> String {
    let mut out = String::with_capacity(n.len());
    let mut parts = n.split('#');
    out.push_str(parts.next().unwrap_or_default());
    for p in parts {
        let rest = p.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.len() == p.len() {
            out.push('#');
        }
        out.push_str(rest);
    }
    out
}

/// How many of these names are pieces of the same face or edge as `name`, itself among them.
pub fn pieces<'a>(names: impl IntoIterator<Item = &'a String>, name: &str) -> u32 {
    let of = stem(name);
    names.into_iter().filter(|n| stem(n) == of).count() as u32
}

/// Whether the number of a piece no longer says which it is: it was one of so many, and there
/// are more or fewer now.
fn renumbered<'a>(names: impl IntoIterator<Item = &'a String>, name: &str, hint: &Option<Hint>) -> bool {
    stem(name) != name && hint.is_some_and(|h| h.of != 0 && h.of != pieces(names, name))
}

/// A pick lies on the display mesh, so this far off a curved face or edge at most.
const OFF: f64 = 0.1;

fn related(candidate: &str, wanted: &str) -> bool {
    candidate == wanted
        || candidate
            .strip_prefix(wanted)
            .is_some_and(|r| r.starts_with('#'))
        || strip_piece(candidate) == strip_piece(wanted)
}

pub fn resolve_face(k: &dyn KernelSession, names: &Names, r: &FaceRef) -> Resolution<FaceH> {
    let again = renumbered(names.faces.values(), &r.name, &r.hint);
    if let Some((h, _)) = names.each_face().find(|(_, n)| **n == r.name)
        && !again
    {
        return Resolution::Exact(h);
    }
    let score = |h: FaceH, hint: &Hint| -> f64 {
        match k.face_sample(h) {
            Ok((p, n)) => (p - hint.point).length() + 100.0 * (1.0 - n.dot(hint.dir)).max(0.0),
            Err(_) => f64::INFINITY,
        }
    };
    let pieces: Vec<FaceH> = names
        .faces
        .iter()
        .filter(|(_, n)| related(n, &r.name) || (again && stem(n) == stem(&r.name)))
        .map(|(h, _)| *h)
        .collect();
    // from before names were told apart: one of those that share it
    let shared: Vec<FaceH> = names.faces.iter().filter(|(_, n)| **n == r.name && !again).map(|(h, _)| *h).collect();
    let several = !shared.is_empty();
    let pieces = if several { shared } else { pieces };
    if !pieces.is_empty() {
        let best = match &r.hint {
            Some(hint) => pieces
                .iter()
                .copied()
                .map(|h| (!k.covers(h, hint.point, OFF).unwrap_or(false), score(h, hint), h))
                .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then_with(|| names.face(a.2).cmp(&names.face(b.2))))
                .map(|b| b.2),
            None => pieces
                .iter()
                .copied()
                .min_by_key(|h| names.face(*h).cloned()),
        };
        if let Some(b) = best {
            let whole = r.name.contains('#') && pieces.len() == 1 && names.face(b).is_some_and(|n| !n.contains('#'));
            return if several { Resolution::Exact(b) } else if whole { Resolution::Whole(b) } else { Resolution::Piece(b) };
        }
    }
    if let Some(hint) = &r.hint {
        // Purely geometric: a face whose sample point is near and whose normal agrees.
        let mut best: Option<(f64, FaceH)> = None;
        for h in names.faces.keys() {
            if let Ok((p, n)) = k.face_sample(*h)
                && n.dot(hint.dir) > 0.999
            {
                let d = (p - hint.point).length();
                if best.is_none_or(|(bd, b)| d < bd || d == bd && names.face(*h) < names.face(b)) {
                    best = Some((d, *h));
                }
            }
        }
        if let Some((d, h)) = best
            && d < 1.0
        {
            return Resolution::Geometric(h);
        }
    }
    Resolution::Lost
}

/// Whether two edge names mean the same edge or pieces of it.
pub fn same_edge(a: &str, b: &str) -> bool {
    strip_piece(a).split('&').map(strip_piece).eq(strip_piece(b).split('&').map(strip_piece))
}

pub fn resolve_edge(k: &dyn KernelSession, names: &Names, r: &EdgeRef) -> Resolution<EdgeH> {
    let again = renumbered(names.edges.values(), &r.name, &r.hint);
    if let Some((h, _)) = names.each_edge().find(|(_, n)| **n == r.name)
        && !again
    {
        return Resolution::Exact(h);
    }
    let dist = |h: EdgeH, hint: &Hint| -> f64 {
        k.edge_info(h)
            .map(|i| (i.mid - hint.point).length())
            .unwrap_or(f64::INFINITY)
    };
    // An edge whose faces were renamed by a split: compare face-name sets piecewise.
    let want: Vec<&str> = r.name.split('&').map(strip_piece).collect();
    let pieces: Vec<EdgeH> = names
        .edges
        .iter()
        .filter(|(_, n)| {
            let have: Vec<&str> = strip_piece(n).split('&').map(strip_piece).collect();
            have == want
        })
        .map(|(h, _)| *h)
        .collect();
    // from before names were told apart: one of those that share it
    let shared: Vec<EdgeH> = names.edges.iter().filter(|(_, n)| **n == r.name && !again).map(|(h, _)| *h).collect();
    let several = !shared.is_empty();
    let pieces = if several { shared } else { pieces };
    if !pieces.is_empty() {
        let best = match &r.hint {
            Some(hint) => pieces
                .iter()
                .copied()
                .map(|h| (k.edge_distance(h, hint.point).unwrap_or(f64::INFINITY), dist(h, hint), h))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then_with(|| names.edge(a.2).cmp(&names.edge(b.2))))
                .map(|b| b.2),
            None => pieces
                .iter()
                .copied()
                .min_by_key(|h| names.edge(*h).cloned()),
        };
        if let Some(b) = best {
            let whole = r.name.contains('#') && pieces.len() == 1 && names.edge(b).is_some_and(|n| !n.contains('#'));
            return if several { Resolution::Exact(b) } else if whole { Resolution::Whole(b) } else { Resolution::Piece(b) };
        }
    }
    if let Some(hint) = &r.hint {
        let mut best: Option<(f64, EdgeH)> = None;
        for h in names.edges.keys() {
            let d = dist(*h, hint);
            if best.is_none_or(|(bd, b)| d < bd || d == bd && names.edge(*h) < names.edge(b)) {
                best = Some((d, *h));
            }
        }
        if let Some((d, h)) = best
            && d < 0.5
        {
            return Resolution::Geometric(h);
        }
    }
    Resolution::Lost
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn piece_suffixes() {
        assert_eq!(strip_piece("f1:+z#2"), "f1:+z");
        assert_eq!(strip_piece("f1:blend[a&b]"), "f1:blend[a&b]");
        assert!(related("f1:+z#1", "f1:+z"));
        assert!(related("f1:+z#1", "f1:+z#3"));
        assert!(!related("f1:+zz", "f1:+z"));
        assert_eq!(stem("f9:blend[f1:+z#2&f1:-y]#13"), "f9:blend[f1:+z&f1:-y]");
        assert_eq!(stem("a#b"), "a#b");
        let names = ["f1:+z#1&f1:-y", "f1:+z#2&f1:-y", "f1:+z#2&f1:+x"].map(String::from);
        assert_eq!((pieces(&names, &names[0]), pieces(&names, &names[2])), (2, 1));
    }
}
