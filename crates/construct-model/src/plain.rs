//! What the geometry kernel says, as a sentence for whoever draws: without the numbers it gives
//! its parts, the names of its types and the pages of its own documentation.

/// How a message from the kernel begins.
const KERNEL: &str = "the kernel could not perform the operation: ";

/// The sorts of failure the kernel tells apart, which say nothing about the design.
const SORTS: [&str; 10] = ["construction failed: ", "not done: ", "domain error: ", "out of range: ", "dimension mismatch: ", "null object: ", "dangling reference: ", "numeric failure: ", "invariant violated: ", "not implemented: "];

/// What it says of corners, and what helps there.
const HELP: [(&str, &str); 7] = [
    ("a wall covers an opening all over", "a wall covers all of a face that is to be open, so the body would be closed there. Take a thinner wall, or open the face beside it as well"),
    ("the two parts of the round along the rim", "the round along this rim comes in two parts that do not meet. Take a slightly different radius, or round the parts of the rim one after the other"),
    ("the offset consumes the", "a round face is smaller than the distance, and nothing of it is left. Take a smaller distance or a thinner wall, or do this before the step that made the small round"),
    ("a corner's faces are too nearly parallel", "at one corner two faces run nearly along each other, and where it goes cannot be told. Do this before the step that made that corner, or leave out the face beside it"),
    ("a face beside the edges is used up exactly", "a wall beside the edge is exactly as high as the size, and nothing is left of it. Take a size a little smaller"),
    ("a step lower than the offset", "a step on the body is lower than the offset, and the round beside it has no room. Take sharp corners, or a smaller offset"),
    ("the moved faces no longer meet at a corner", "it pulls the faces apart at a corner they share. Take a smaller size or angle, or pick the faces around that corner too"),
];

/// A message as it is shown, if it has something of the kernel's own in it. `cannot` says what
/// was not possible.
pub(crate) fn plain(text: &str, cannot: &str) -> Option<String> {
    let (before, said) = text.split_once(KERNEL)?;
    let said = SORTS.iter().find_map(|s| said.strip_prefix(s)).unwrap_or(said);
    // what it says of its own documentation is always the last
    let said = said.split("; see docs/").next().unwrap_or(said);
    // (it says no more than that; what is left to do is to go without that edge)
    if said.starts_with("the blend engine builds no ") {
        return Some(format!("{before}{cannot}: at least one of them cannot be done, mostly where a curved face meets another at a slant. Try them one by one, and leave that one out"));
    }
    if let Some((_, help)) = HELP.iter().find(|h| said.starts_with(h.0)) {
        return Some(format!("{before}{cannot}: {help}"));
    }
    let said = match said.split_once(" check: [Problem {") {
        // a result it made and found bad: the first thing that is wrong with it
        Some((_, list)) => match list.split_once("what: \"").map(|w| w.1.split(['"', ':', '(']).next().unwrap_or_default()) {
            Some(w) => format!("what comes out is not sound ({})", w.split(" in its surface's chart").next().unwrap_or(w).trim_end_matches(" at ").trim()),
            None => "what comes out is not sound".into(),
        },
        None => rounded(&places(said)),
    };
    Some(format!("{before}{cannot}: {said}"))
}

/// `Point { x: 1.5, y: 2.0, z: 3.0 }` as (1.5, 2, 3).
fn places(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(" { x: ") {
        let Some(end) = rest[i..].find('}') else { break };
        let name = rest[..i].rfind(|c: char| !c.is_ascii_alphanumeric()).map_or(0, |k| k + 1);
        let numbers: Vec<&str> = rest[i + 3..i + end].split(',').filter_map(|n| n.split_once(": ").map(|n| n.1.trim())).collect();
        out += &format!("{}({})", &rest[..name], numbers.join(", "));
        rest = &rest[i + end + 1..];
    }
    out + rest
}

/// Numbers with more than three places after the point, with three.
fn rounded(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(|c: char| c.is_ascii_digit()) {
        let number = &rest[i..];
        let end = number.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(number.len());
        // (a point at the end belongs to the sentence, and what goes on as 1e-7 is left as it is)
        let number = number[..end].trim_end_matches('.');
        let goes_on = rest[i + number.len()..].starts_with(|c: char| c.is_ascii_alphabetic());
        out += &rest[..i];
        match number.parse::<f64>() {
            Ok(v) if !goes_on && number.contains('.') && (v == 0.0 || v >= 0.001) => {
                let v = format!("{v:.3}");
                out += v.trim_end_matches('0').trim_end_matches('.');
            }
            _ => out += number,
        }
        rest = &rest[i + number.len()..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_kernel_says_is_told_plainly() {
        for (text, told) in [
            (
                "the kernel could not perform the operation: construction failed: the blended solid fails its check: [Problem { severity: Broken, at: Shape { node: Key(134v0@217), location: Location { chain: [] }, orientation: Forward }, kind: Face, what: \"its boundary crosses itself in its surface's chart at (-0.028490, -7.999949, 20.000000), edge 1 of wire 0 across edge 0 of wire 1: it encloses no single region\" }]",
                "no: what comes out is not sound (its boundary crosses itself)",
            ),
            (
                "the kernel could not perform the operation: construction failed: a blend of radius 2 on the edge through Point { x: 7.756157471508345, y: -5.160683825753297, z: 20.0 } sets back 1.9999999999999998 across a face that does not reach so far",
                "no: a blend of radius 2 on the edge through (7.756, -5.161, 20) sets back 2 across a face that does not reach so far",
            ),
            ("body Box1: the kernel could not perform the operation: not done: 3 of 4 did not close; see docs/CAPABILITIES.md, \"Blends\"", "body Box1: no: 3 of 4 did not close"),
            (
                "the kernel could not perform the operation: construction failed: the blend engine builds no chamfer of this kind here: the edge's faces, its seat or the request lie outside what it chamfers; see docs/CAPABILITIES.md",
                "no: at least one of them cannot be done, mostly where a curved face meets another at a slant. Try them one by one, and leave that one out",
            ),
            (
                "the kernel could not perform the operation: construction failed: the offset consumes the cylinder's radius",
                "no: a round face is smaller than the distance, and nothing of it is left. Take a smaller distance or a thinner wall, or do this before the step that made the small round",
            ),
            (
                "the kernel could not perform the operation: construction failed: a corner's faces are too nearly parallel to re-solve",
                "no: at one corner two faces run nearly along each other, and where it goes cannot be told. Do this before the step that made that corner, or leave out the face beside it",
            ),
            (
                "the kernel could not perform the operation: construction failed: the moved faces no longer meet at a corner they shared; the edit pulls them apart there",
                "no: it pulls the faces apart at a corner they share. Take a smaller size or angle, or pick the faces around that corner too",
            ),
            ("the kernel could not perform the operation: off by 1.5e-7 at 0.0004, not 12.", "no: off by 1.5e-7 at 0.0004, not 12."),
            ("the kernel could not perform the operation: a { x: b", "no: a { x: b"),
        ] {
            assert_eq!(plain(text, "no").as_deref(), Some(told));
        }
        // what is our own stays as it is
        assert_eq!(plain("no edges selected", "no"), None);
    }
}
