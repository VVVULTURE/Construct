//! What faces, edges, planes and axes are called on screen. The names the model keeps say how a
//! face was made ("f3:+z", "f9:blend[f3:+x&f3:+z]"); people are told of the feature it is of.

use super::*;

thread_local! {
    /// What each feature is called, for the labels (set each frame a dialog is open).
    static FEATURES: std::cell::RefCell<std::collections::HashMap<u32, String>> = Default::default();
}

pub(super) fn set_features(doc: &Document) {
    FEATURES.with(|f| *f.borrow_mut() = doc.features.iter().map(|f| (f.id.0, f.name.clone())).collect());
}

/// The feature called "f12", or that itself where it is not known.
pub(super) fn feature(id: &str) -> String {
    let n = id.strip_prefix('f').unwrap_or(id).parse::<u32>().ok();
    n.and_then(|n| FEATURES.with(|f| f.borrow().get(&n).cloned())).unwrap_or_else(|| id.to_string())
}

/// Where the bracket that `at` opens closes again.
fn closing(s: &str, at: usize) -> Option<usize> {
    let mut depth = 0;
    s[at..].char_indices().find_map(|(i, c)| {
        depth += match c {
            '[' => 1,
            ']' => -1,
            _ => 0,
        };
        (c == ']' && depth == 0).then_some(at + i)
    })
}

/// The role of a face and the feature that made it.
fn parts(name: &str) -> (String, String) {
    // a placed copy, or a body of an inserted design: "12.0/f3:+z", "f7:3000/f3:+z"
    if let Some((_, rest)) = name.split_once('/').filter(|(head, _)| !head.contains(['[', '~'])) {
        return parts(rest);
    }
    let Some((id, role)) = name.split_once(':') else {
        return match name.strip_prefix('g').and_then(|n| n.parse::<u32>().ok()) {
            Some(n) => (format!("face group {n}"), String::new()),
            None => (name.to_string(), String::new()),
        };
    };
    // offset or shelled since: "f3:+z~f9"
    if let Some((was, by)) = name.rsplit_once('~').filter(|(w, _)| w.matches('[').count() == w.matches(']').count()) {
        let (role, of) = parts(was);
        let by = feature(by.split('#').next().unwrap_or(by));
        return (role, format!("{of} ({by})"));
    }
    // pieces of a face that was divided
    let (role, piece) = match role.rsplit_once('#') {
        Some((r, n)) if n.parse::<u32>().is_ok() && r.matches('[').count() == r.matches(']').count() => (r, format!(" {n}")),
        _ => (role, String::new()),
    };
    let what = match role {
        "+x" | "-x" | "+y" | "-y" | "+z" | "-z" => format!("{} side", role.to_uppercase().replace('-', "\u{2212}")),
        "new" => "face".into(),
        r if r.starts_with("blend[") => "rounding".into(),
        r if r.strip_prefix('s').is_some_and(|n| n.parse::<u32>().is_ok()) => "side".into(),
        r => r.replace('_', " "),
    };
    (format!("{what}{piece}"), feature(id))
}

/// "top of Boss1", "+Z side of Box1", "rounding of Fillet2".
pub(super) fn face(name: &str) -> String {
    if name == "mesh" {
        return "mesh".into();
    }
    match parts(name) {
        (what, of) if of.is_empty() => what,
        (what, of) => format!("{what} of {of}"),
    }
}

/// The two faces an edge is between: "+X side and +Z side of Box1".
pub(super) fn edge(name: &str) -> String {
    // the names of faces may hold those of edges, in brackets
    let mut at = None;
    let mut i = 0;
    while let Some(c) = name[i..].chars().next() {
        match c {
            '[' => i = closing(name, i).unwrap_or(name.len() - 1),
            '&' => {
                at = Some(i);
                break;
            }
            _ => {}
        }
        i += name[i..].chars().next().map_or(1, char::len_utf8);
    }
    let Some(at) = at else { return face(name) };
    let (a, b) = (&name[..at], &name[at + 1..]);
    // of several edges between the same faces each has a number, which is not the face's
    let ((wa, fa), (wb, fb)) = (parts(a), parts(b));
    if a == b {
        return format!("seam of the {}", face(a));
    }
    if fa == fb { format!("{wa} and {wb} of {fa}") } else { format!("{} and {}", face(a), face(b)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_said_plainly() {
        FEATURES.with(|f| *f.borrow_mut() = [(3, "Box1"), (5, "Extrude2"), (9, "Fillet1"), (12, "Shell1")].map(|(n, t)| (n, t.to_string())).into());
        for (name, said) in [
            ("f3:+z", "+Z side of Box1"),
            ("f3:-x", "\u{2212}X side of Box1"),
            ("f3:+z#2", "+Z side 2 of Box1"),
            ("f5:s12", "side of Extrude2"),
            ("f5:end", "end of Extrude2"),
            ("f3:+z~f12", "+Z side of Box1 (Shell1)"),
            ("f9:blend[f3:+x&f3:+z]", "rounding of Fillet1"),
            ("f9:blend[f3:+x&f3:+z#1]#2", "rounding 2 of Fillet1"),
            ("f9:blend[f3:+x~f12&f3:+z]", "rounding of Fillet1"),
            ("f77:new#4", "face 4 of f77"),
            ("20.1/f3:side", "side of Box1"),
            ("f7:3000/f3:top", "top of Box1"),
            ("g3", "face group 3"),
            ("mesh", "mesh"),
            ("", ""),
        ] {
            assert_eq!(face(name), said, "{name}");
        }
        for (name, said) in [
            ("f3:+x&f3:+z", "+X side and +Z side of Box1"),
            ("f3:+x&f5:s1", "+X side of Box1 and side of Extrude2"),
            ("f5:s1&f5:s1", "seam of the side of Extrude2"),
            ("f9:blend[f3:+x&f3:+z]&f3:+y", "rounding of Fillet1 and +Y side of Box1"),
            ("", ""),
            // of a damaged file
            ("f9:blend[f3:+x&f3", "rounding of Fillet1"),
            ("&", "seam of the "),
            ("f3:é[&", "é[& of Box1"),
        ] {
            assert_eq!(edge(name), said, "{name}");
        }
    }
}
