//! Putting a sheet together: the standard views, sections with hatching, enlarged details, and
//! dimensions placed on them.

use crate::*;
use glam::{DQuat, DVec3};

/// A view cut by a plane seen edge-on as a line in another view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionDef {
    pub name: char,
    /// The view the line is drawn on: front, top, right, or a section or auxiliary view made
    /// before this one.
    pub of: ViewKind,
    /// Two points of the line, in that view's own coordinates (model mm).
    pub line: [[f64; 2]; 2],
    /// Look at the cut from the other side.
    #[serde(default)]
    pub flip: bool,
    /// A half section: the cut goes from the line's first point no further than its second.
    /// The rest is seen from outside.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub half: bool,
    /// An auxiliary view: looked at square to the line like a section, but whole, nothing cut.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncut: bool,
    /// An offset section: places further and further along the line where it steps across to
    /// the point given, and runs on from there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<[f64; 2]>,
    /// An aligned section: the line turns at its second point and runs on to here. What this
    /// second leg cuts is turned about the bend into the plane of the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<[f64; 2]>,
}

/// A round part of another view, drawn larger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetailDef {
    pub name: char,
    pub of: ViewKind,
    /// Centre and radius in that view's own coordinates (model mm).
    pub at: [f64; 2],
    pub radius: f64,
    /// How many times larger than that view.
    pub factor: f64,
}

/// A direction of the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Along {
    X,
    Y,
    Z,
}

impl Along {
    pub fn dir(self) -> DVec3 {
        match self {
            Along::X => DVec3::X,
            Along::Y => DVec3::Y,
            Along::Z => DVec3::Z,
        }
    }
}

/// A stretch of a long part left out of the sheet, in model mm. Every view that looks across it
/// is broken there, so views in line stay in line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Break {
    pub along: Along,
    pub from: f64,
    pub to: f64,
}

/// The gap drawn where a view is broken, in sheet mm.
pub const BREAK: f64 = 4.0;

/// The most breaks along one direction.
pub const BREAKS: usize = 4;

/// What is left out of a view across or up it, in its own coordinates, in order.
type Cuts = [Option<[f64; 2]>; BREAKS];

/// What a view shows, before it is placed on the sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewData {
    pub kind: ViewKind,
    pub curves: Vec<ViewCurve>,
    /// Where a section cuts each body: closed loops, holes among them.
    pub cut: Vec<Vec<Vec<DVec2>>>,
}

/// A view where it lies on the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub kind: ViewKind,
    /// The lower-left corner, in the view's coordinates and on the sheet.
    pub lo: DVec2,
    pub at: DVec2,
    /// Width and height on the sheet.
    pub size: DVec2,
    pub scale: f64,
    /// Where it is broken, across and up.
    cuts: [Cuts; 2],
}

impl Placed {
    /// A view of what lies between `lo` and `hi`, with the breaks of the sheet that help there.
    fn new(spec: &Spec, kind: ViewKind, lo: DVec2, hi: DVec2, scale: f64) -> Placed {
        let mut cuts = [Cuts::default(); 2];
        if !matches!(kind, ViewKind::Iso | ViewKind::Named(_) | ViewKind::Detail(_))
            && let Ok(ax) = axes(spec, kind)
        {
            for i in 0..2 {
                let Some(way) = ax.way(i) else { continue };
                let mut found: Vec<[f64; 2]> = spec
                    .breaks
                    .iter()
                    .filter_map(|b| {
                        let c = b.along.dir().dot(way);
                        let (p, q) = (b.from * c, b.to * c);
                        (c.abs() > 1.0 - 1e-9).then_some([p.min(q), p.max(q)])
                    })
                    // one past the part, or no longer than its own gap, leaves nothing out
                    .filter(|[p, q]| *p > lo[i] && *q < hi[i] && (q - p) * scale > BREAK)
                    .collect();
                found.sort_by(|a, b| a[0].total_cmp(&b[0]));
                for (slot, c) in cuts[i].iter_mut().zip(found) {
                    *slot = Some(c);
                }
            }
        }
        let mut v = Placed { kind, lo, at: DVec2::ZERO, size: DVec2::ZERO, scale, cuts };
        v.size = v.to_sheet(hi);
        v
    }
    fn cuts(&self, i: usize) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.cuts[i].iter().flatten().copied()
    }
    fn fold(&self, i: usize, x: f64) -> f64 {
        let gap = BREAK / self.scale;
        let mut gone = 0.0;
        for [a, b] in self.cuts(i) {
            if x <= a {
                break;
            }
            if x < b {
                return a - gone + (x - a) * gap / (b - a);
            }
            gone += b - a - gap;
        }
        x - gone
    }
    fn unfold(&self, i: usize, y: f64) -> f64 {
        let gap = BREAK / self.scale;
        let mut gone = 0.0;
        for [a, b] in self.cuts(i) {
            if y <= a - gone {
                break;
            }
            if y < a - gone + gap {
                return a + (y - a + gone) * (b - a) / gap;
            }
            gone += b - a - gap;
        }
        y + gone
    }
    pub fn to_sheet(&self, p: DVec2) -> DVec2 {
        self.at + (DVec2::new(self.fold(0, p.x), self.fold(1, p.y)) - self.lo) * self.scale
    }
    pub fn to_view(&self, s: DVec2) -> DVec2 {
        let p = self.lo + (s - self.at) / self.scale;
        DVec2::new(self.unfold(0, p.x), self.unfold(1, p.y))
    }
    /// Width and height of what it shows, with what its breaks leave out.
    pub fn true_size(&self) -> DVec2 {
        self.to_view(self.at + self.size) - self.lo
    }
    /// Whether a point lies in what a break leaves out.
    pub fn hides(&self, p: DVec2) -> bool {
        let e = 1e-9;
        (0..2).any(|i| self.cuts(i).any(|[a, b]| p[i] > a + e && p[i] < b - e))
    }
    /// Whether a break goes through the box two points span.
    fn broken(&self, p: DVec2, q: DVec2) -> bool {
        let (lo, hi) = (p.min(q), p.max(q));
        (0..2).any(|i| self.cuts(i).any(|[a, b]| a < hi[i] && b > lo[i]))
    }
    /// Whether a line keeps its direction on the sheet: a slanted one is put out of line by a
    /// break it crosses.
    fn keeps(&self, p: DVec2, q: DVec2) -> bool {
        (self.to_sheet(q) - self.to_sheet(p)).normalize_or_zero().perp_dot((q - p).normalize_or_zero()).abs() < 1e-6
    }
    /// The parts of a polyline that no break leaves out, in the view's coordinates.
    pub fn pieces(&self, pts: &[DVec2]) -> Vec<Vec<DVec2>> {
        if self.cuts.iter().flatten().all(Option::is_none) {
            return vec![pts.to_vec()];
        }
        let mut out: Vec<Vec<DVec2>> = Vec::new();
        let mut on = false;
        for w in pts.windows(2) {
            let d = w[1] - w[0];
            let mut ts = vec![0.0, 1.0];
            for i in (0..2).filter(|i| d[*i].abs() > 1e-12) {
                ts.extend(self.cuts(i).flatten().map(|x| (x - w[0][i]) / d[i]).filter(|t| *t > 1e-12 && *t < 1.0 - 1e-12));
            }
            ts.sort_by(f64::total_cmp);
            for t in ts.windows(2) {
                let (p, q) = (w[0] + d * t[0], w[0] + d * t[1]);
                if self.hides((p + q) / 2.0) {
                    on = false;
                    continue;
                }
                match out.last_mut() {
                    Some(l) if on => l.push(q),
                    _ => out.push(vec![p, q]),
                }
                on = true;
            }
        }
        out
    }
    pub fn centre(&self) -> DVec2 {
        self.at + self.size / 2.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DimDir {
    Horizontal,
    Vertical,
    /// Along the line between the two points.
    Aligned,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DimShape {
    /// `jog` puts a zigzag in the line, for a length not drawn to scale.
    Linear { a: DVec3, b: DVec3, dir: DimDir, jog: bool },
    /// How far `at` is from `origin`, across or up, written at the end of a line from `at`.
    Ordinate { origin: DVec3, at: DVec3, dir: DimDir },
    /// `jog` breaks the line of a radius sideways, for one whose centre is far off.
    Round { centre: DVec3, axis: DVec3, radius: f64, diameter: bool, jog: bool },
    /// The length along an arc between its ends, on the side that has `on`.
    Arc { centre: DVec3, axis: DVec3, radius: f64, ends: [DVec3; 2], on: DVec3 },
    /// A chamfer by how far it goes along `base` and its angle to it.
    Chamfer { edge: [DVec3; 2], base: [DVec3; 2] },
    Angle { a: [DVec3; 2], b: [DVec3; 2] },
}

/// A dimension placed on a view.
#[derive(Debug, Clone, PartialEq)]
pub struct Dim {
    /// The caller's number for it, handed back with where its text is.
    pub id: usize,
    pub view: ViewKind,
    pub shape: DimShape,
    /// Its text from the middle of what it measures, in sheet mm.
    pub offset: DVec2,
    pub prefix: String,
    pub suffix: String,
    pub tolerance: Option<Tolerance>,
    /// Written in place of the size, such as the thread in a hole; a tolerance is about the
    /// size, so with one the size is written after all.
    pub label: Option<String>,
}

/// How far a size may be off. Amounts are in mm, or degrees on an angle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Tolerance {
    /// As much either way: 30 ±0.1.
    Equal(f64),
    /// The upper and lower deviation one over the other after the size.
    Deviations { upper: f64, lower: f64 },
    /// The largest and smallest size one over the other, in place of the size.
    Limits { upper: f64, lower: f64 },
    /// A class such as H7, or a fit such as H7/g6; `figures` writes the deviations of a class
    /// after it.
    Fit { class: String, figures: bool },
}

/// What a dimension says: words before, two figures one over the other, and words after.
struct Words {
    /// The height of figures written one over the other.
    small: f64,
    before: String,
    stack: Option<(String, String)>,
    after: String,
}

impl Words {
    /// `value` in mm or degrees; `size` for one a fit makes sense on.
    fn of(spec: &Spec, d: &Dim, sym: &str, value: f64, angle: bool, size: bool) -> Result<Words, String> {
        let per = if angle { 1.0 } else { unit_mm(&spec.unit).ok_or_else(|| format!("unknown unit {}", spec.unit))? };
        let deg = if angle { "°" } else { "" };
        // a tolerance is finer than the size: to the micrometre in every unit
        let places = spec.decimals.max(if angle { 3 } else { 3 + per.log10().ceil().max(0.0) as u8 });
        let fine = |x: f64| pointed(spec, &trim_to(x / per, places));
        let same = |a: f64, b: f64| {
            let n = [a, b].map(|x| trim_to(x / per, places).split_once('.').map_or(0, |(_, f)| f.len())).into_iter().max().unwrap_or(0);
            [a, b].map(|x| pointed(spec, &format!("{:.n$}", x / per)))
        };
        let stacked = |upper: f64, lower: f64| {
            let t = same(upper, lower);
            let [u, l] = [(upper, &t[0]), (lower, &t[1])].map(|(x, t)| {
                let zero = t.chars().all(|c| matches!(c, '0' | '.' | ',' | '-'));
                if zero { "0".to_string() } else { format!("{}{t}{deg}", if x > 0.0 { "+" } else { "" }) }
            });
            (u, l)
        };
        let order = |upper: f64, lower: f64| if upper >= lower && upper.is_finite() && lower.is_finite() { Ok(()) } else { Err("its upper tolerance is below the lower one".to_string()) };
        let number = match &d.label {
            Some(l) if d.tolerance.is_none() => format!("{}{}", d.prefix, pointed(spec, l)),
            _ => format!("{}{sym}{}{deg}", d.prefix, pointed(spec, &trim_to(value / per, spec.decimals))),
        };
        let mut w = Words { small: spec.standard.height(2.5), before: number, stack: None, after: d.suffix.clone() };
        match &d.tolerance {
            None => {}
            Some(Tolerance::Equal(t)) => {
                if !(*t >= 0.0 && t.is_finite()) {
                    return Err("its tolerance is below zero".into());
                }
                w.before += &format!(" ±{}{deg}", fine(*t));
            }
            Some(Tolerance::Deviations { upper, lower }) => {
                order(*upper, *lower)?;
                w.stack = Some(stacked(*upper, *lower));
            }
            Some(Tolerance::Limits { upper, lower }) => {
                order(*upper, *lower)?;
                w.before = format!("{}{sym}", d.prefix);
                let [u, l] = same(value + upper, value + lower);
                w.stack = Some((format!("{u}{deg}"), format!("{l}{deg}")));
            }
            Some(Tolerance::Fit { class, figures }) => {
                if !size {
                    return Err("a fit is for a diameter or the width of something".into());
                }
                w.before += &format!(" {}", class.trim());
                if *figures {
                    let (lower, upper) = crate::fits::deviations(class, value)?;
                    w.stack = Some(stacked(upper, lower));
                }
            }
        }
        if w.stack.is_none() {
            w.before += &std::mem::take(&mut w.after);
        }
        Ok(w)
    }

    fn widths(&self) -> (f64, f64, f64) {
        let stack = self.stack.as_ref().map_or(0.0, |(a, b)| a.chars().count().max(b.chars().count()) as f64 * self.small * 0.6 + 1.0);
        (width(&self.before), stack, width(&self.after))
    }

    /// Half the room they take up, with a margin.
    fn half(&self) -> DVec2 {
        let (a, b, c) = self.widths();
        DVec2::new((a + b + c) / 2.0 + 1.0, if self.stack.is_some() { self.small * 1.15 } else { TEXT / 2.0 } + 0.8)
    }

    /// Written with their middle at `t`, their line along `u`.
    fn write(self, items: &mut Vec<Item>, t: DVec2, u: DVec2) {
        let (small, turn) = (self.small, u.to_angle());
        let base = TEXT * 0.36;
        let (a, b, c) = self.widths();
        let Some((upper, lower)) = self.stack else {
            items.push(Item::Text { at: t - u.perp() * base, height: TEXT, text: self.before, anchor: Anchor::Middle, turn });
            return;
        };
        let x = a - (a + b + c) / 2.0;
        let mut put = |along: f64, up: f64, height: f64, text: String, anchor| {
            if !text.is_empty() {
                items.push(Item::Text { at: t + u * along + u.perp() * up, height, text, anchor, turn });
            }
        };
        put(x, -base, TEXT, self.before, Anchor::End);
        put(x + 0.6, small * 0.2, small, upper, Anchor::Start);
        put(x + 0.6, -small * 0.95, small, lower, Anchor::Start);
        put(x + b, -base, TEXT, self.after, Anchor::Start);
    }
}

/// A size written by itself with its middle at `at`, as a dimension of a sheet with this `spec`
/// says it: `sign` before the figure, `value` in mm or degrees, a fit only for one with `fits`.
/// With it half the room it takes up.
#[allow(clippy::too_many_arguments)]
pub fn size_text(spec: &Spec, sign: &str, value: f64, angle: bool, fits: bool, prefix: &str, suffix: &str, tolerance: &Option<Tolerance>, at: DVec2) -> Result<(Vec<Item>, DVec2), String> {
    let shape = DimShape::Linear { a: DVec3::ZERO, b: DVec3::ZERO, dir: DimDir::Aligned, jog: false };
    let d = Dim { id: 0, view: ViewKind::Front, shape, offset: DVec2::ZERO, prefix: prefix.into(), suffix: suffix.into(), tolerance: tolerance.clone(), label: None };
    let w = Words::of(spec, &d, sign, value, angle, fits)?;
    let half = w.half();
    let mut items = vec![];
    w.write(&mut items, at, DVec2::X);
    conform(&mut items, spec.standard);
    Ok((items, half))
}

/// Where a dimension's text ended up, and the point its offset counts from.
#[derive(Debug, Clone, PartialEq)]
pub struct DimBox {
    pub id: usize,
    pub anchor: DVec2,
    pub centre: DVec2,
    pub half: DVec2,
}

/// Something on the sheet, by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Dim(usize),
    Mark(usize),
    Balloon(usize),
}

/// Round features about one axis, such as a hole with its countersink, or a stepped shaft.
#[derive(Debug, Clone, PartialEq)]
pub struct Round {
    /// The point of the axis nearest the origin, and its direction.
    pub on: DVec3,
    pub dir: DVec3,
    /// Each whole circle about it: how far along, and its radius.
    pub rims: Vec<(f64, f64)>,
}

/// A round hole, seen at the end it opens by. One that goes through is there once for each end.
#[derive(Debug, Clone, PartialEq)]
pub struct Hole {
    /// The middle of its opening.
    pub at: DVec3,
    /// Out of the opening.
    pub dir: DVec3,
    /// Of its narrowest part.
    pub radius: f64,
    /// How deep that goes from the opening, without a drill's point; none when it goes through.
    pub depth: Option<f64>,
    pub thread: Option<String>,
    /// The wider parts before it: radius and depth from the opening.
    pub wider: Vec<(f64, f64)>,
    /// A countersink at the opening: its widest radius and its whole angle in degrees.
    pub sink: Option<(f64, f64)>,
}

/// The heading of a hole table.
pub const HOLES: [&str; 4] = ["HOLE", "X", "Y", "SIZE"];

/// The rows of a hole table under their heading, and each hole's name with where it goes.
/// Holes of one size share a letter; X and Y are the view's own, from `origin`.
fn hole_rows(spec: &Spec, v: &Placed, curves: &[ViewCurve], origin: DVec3) -> Result<(Vec<Vec<String>>, Vec<(DVec2, String)>), String> {
    if matches!(v.kind, ViewKind::Iso | ViewKind::Named(_) | ViewKind::Detail(_)) || spec.cuts(v.kind) {
        return Err("a hole table belongs to a front, top, right or auxiliary view".into());
    }
    let ax = axes(spec, v.kind)?;
    let per = unit_mm(&spec.unit).unwrap_or(1.0);
    let num = |x: f64| Some(trim_to(x / per, spec.decimals)).filter(|t| t != "-0").unwrap_or("0".into());
    let sees = |h: &Hole| {
        let at = ax.see(h.at);
        let rim = |r: f64| curves.iter().filter(|c| !c.hidden).flat_map(|c| &c.points).filter(|p| (p.distance(at) - r).abs() < 1e-4 * r.max(1.0)).count() > 2;
        h.dir.dot(ax.eye) > 1.0 - 1e-9 && (rim(h.radius) || h.wider.iter().any(|w| rim(w.0)) || h.sink.is_some_and(|s| rim(s.0)))
    };
    // of two behind one another, the one in front
    let mut seen: Vec<&Hole> = spec.holes.iter().filter(|h| sees(h)).collect();
    seen.sort_by(|a, b| b.at.dot(ax.eye).total_cmp(&a.at.dot(ax.eye)));
    let mut front: Vec<(&Hole, DVec2)> = Vec::new();
    for h in seen {
        let at = ax.see(h.at);
        if !front.iter().any(|f| f.1.distance(at) < 1e-6) {
            front.push((h, at));
        }
    }
    if front.is_empty() {
        return Err("no round hole opens toward this view".into());
    }
    let size = |h: &Hole| {
        let mut t = h.thread.clone().unwrap_or(format!("Ø{}", num(h.radius * 2.0)));
        t += &h.depth.map_or(" THRU".into(), |d| format!(" × {} DEEP", num(d)));
        for (r, d) in &h.wider {
            t += &format!(", CBORE Ø{} × {} DEEP", num(r * 2.0), num(*d));
        }
        if let Some((r, a)) = h.sink {
            t += &format!(", CSK Ø{} × {}°", num(r * 2.0), trim_to(a, spec.decimals));
        }
        t
    };
    let mut all: Vec<(f64, String, DVec2, f64)> = front.iter().map(|(h, at)| (h.radius, size(h), *at, h.wider.iter().map(|w| w.0).chain(h.sink.map(|s| s.0)).fold(h.radius, f64::max))).collect();
    // by size, then as one reads: down the view, and across
    let near = |a: f64, b: f64| if (a - b).abs() < 1e-6 { std::cmp::Ordering::Equal } else { a.total_cmp(&b) };
    all.sort_by(|a, b| near(a.0, b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| near(b.2.y, a.2.y)).then_with(|| a.2.x.total_cmp(&b.2.x)));
    let o = ax.project(origin);
    let (mut rows, mut names) = (vec![HOLES.map(String::from).to_vec()], Vec::new());
    let (mut group, mut n) = (0, 0);
    for (i, (_, size, at, wide)) in all.iter().enumerate() {
        (group, n) = if i == 0 { (0, 1) } else if all[i - 1].1 == *size { (group, n + 1) } else { (group + 1, 1) };
        // A to Z, then AA, AB and on
        let (mut letters, mut g) = (String::new(), group + 1);
        while g > 0 {
            letters.insert(0, char::from(b'A' + ((g - 1) % 26) as u8));
            g = (g - 1) / 26;
        }
        let name = format!("{letters}{n}");
        rows.push([&name, &num(at.x - o.x), &num(at.y - o.y), size].map(|t| pointed(spec, t)).to_vec());
        if !v.hides(*at) {
            names.push((v.to_sheet(*at) + DVec2::splat(wide * v.scale * std::f64::consts::FRAC_1_SQRT_2 + 0.6), name));
        }
    }
    Ok((rows, names))
}

/// How far centre lines run past what they belong to, in sheet mm.
const PAST: f64 = 3.0;

fn near_radius(d: f64, r: f64) -> bool {
    (d - r).abs() < 1e-4 * r.max(1.0)
}

/// The largest circle on show of a round feature seen end on at `at`; 0 for none.
fn largest_seen(r: &Round, at: DVec2, shown: &[&ViewCurve]) -> f64 {
    let seen = |rad: f64| shown.iter().any(|c| c.points.iter().filter(|p| near_radius(p.distance(at), rad)).count() > 2);
    r.rims.iter().map(|x| x.1).filter(|rad| seen(*rad)).fold(0.0, f64::max)
}

/// Equal round features that stand evenly round one centre.
#[derive(Debug, Clone, PartialEq)]
struct Ring {
    centre: DVec2,
    radius: f64,
    holes: Vec<DVec2>,
}

/// The rings of holes in a view. Squares and hexagons turn up in every grid of holes too: a
/// ring is all there is of its size, or stands round something else that is round.
fn rings(rounds: &[Round], ax: &Axes, shown: &[&ViewCurve]) -> Vec<Ring> {
    let mut all: Vec<(DVec2, f64)> = Vec::new();
    for r in rounds.iter().filter(|r| ax.eye.dot(r.dir).abs() > 1.0 - 1e-9) {
        let at = ax.project(r.on);
        let big = largest_seen(r, at, shown);
        match all.iter_mut().find(|a| a.0.distance(at) < 1e-6) {
            Some(a) => a.1 = a.1.max(big),
            None if big > 0.0 => all.push((at, big)),
            None => {}
        }
    }
    let mut out: Vec<Ring> = Vec::new();
    let mut sizes: Vec<f64> = Vec::new();
    for (_, r) in &all {
        if !sizes.iter().any(|s| near_radius(*s, *r)) {
            sizes.push(*r);
        }
    }
    for size in sizes {
        let same: Vec<DVec2> = all.iter().filter(|a| near_radius(size, a.1)).map(|a| a.0).collect();
        let others: Vec<DVec2> = all.iter().filter(|a| !near_radius(size, a.1)).map(|a| a.0).collect();
        if same.len() < 3 {
            continue;
        }
        let middle = same.iter().sum::<DVec2>() / same.len() as f64;
        for centre in std::iter::once(middle).chain(others.iter().copied()) {
            let mut radii: Vec<f64> = same.iter().map(|p| p.distance(centre)).collect();
            radii.sort_by(f64::total_cmp);
            radii.dedup_by(|a, b| near_radius(*a, *b));
            for radius in radii.into_iter().filter(|r| *r > 1e-6) {
                let mut holes: Vec<DVec2> = same.iter().copied().filter(|p| near_radius(p.distance(centre), radius)).collect();
                let round = others.iter().any(|o| o.distance(centre) < 1e-6);
                if holes.len() < 3 || (holes.len() < same.len() && !round) {
                    continue;
                }
                holes.sort_by(|a, b| (*a - centre).to_angle().total_cmp(&(*b - centre).to_angle()));
                let step = std::f64::consts::TAU / holes.len() as f64;
                let turn = |i: usize| (holes[(i + 1) % holes.len()] - centre).to_angle() - (holes[i] - centre).to_angle();
                if (0..holes.len()).all(|i| (turn(i).rem_euclid(std::f64::consts::TAU) - step).abs() < 1e-4) {
                    out.push(Ring { centre, radius, holes });
                }
            }
        }
    }
    // a hole is in one ring, the smallest: flanges round a bore have holes that stand evenly
    // round that bore too
    out.sort_by(|a, b| a.radius.total_cmp(&b.radius));
    let mut kept: Vec<Ring> = Vec::new();
    for g in out {
        if !kept.iter().any(|k| k.holes.iter().any(|h| g.holes.contains(h))) {
            kept.push(g);
        }
    }
    kept
}

/// A circle of long and short dashes with gaps of about 1 mm on the sheet, in view coordinates.
fn chain_circle(c: DVec2, r: f64, scale: f64) -> Vec<Vec<DVec2>> {
    let n = (std::f64::consts::TAU * r * scale / 12.0).round().max(3.0);
    let period = std::f64::consts::TAU / n;
    let arc = |a: f64, b: f64| -> Vec<DVec2> { (0..=8).map(|i| c + DVec2::from_angle(a + (b - a) * f64::from(i) / 8.0) * r).collect() };
    (0..n as usize)
        .flat_map(|k| {
            let at = |x: f64| (k as f64 + x / 12.0) * period;
            [arc(at(-4.0), at(4.0)), arc(at(5.0), at(7.0))]
        })
        .collect()
}

/// The centre lines of a view, in its own coordinates: a cross where a round feature is seen
/// end on, a line along its axis where it is seen from the side. Only for those that a line
/// on show belongs to, so nothing is marked that the view hides or cuts away.
fn centre_lines(rounds: &[Round], ax: &Axes, shown: &[&ViewCurve], scale: f64, rings: &[Ring]) -> Vec<[DVec2; 2]> {
    let past = PAST / scale;
    let is = near_radius;
    let mut out: Vec<[DVec2; 2]> = Vec::new();
    let mut add = |mut a: DVec2, mut b: DVec2| {
        // lines that lie on one another become one
        let d = (b - a).normalize();
        while let Some(i) = out.iter().position(|[p, q]| {
            let (p, q) = (*p - a, *q - a);
            let on = p.perp_dot(d).abs() < 1e-6 && q.perp_dot(d).abs() < 1e-6;
            on && p.dot(d).min(q.dot(d)) <= (b - a).length() && p.dot(d).max(q.dot(d)) >= 0.0
        }) {
            let [p, q] = out.swap_remove(i);
            let ts = [0.0, (b - a).length(), (p - a).dot(d), (q - a).dot(d)];
            (a, b) = (a + d * ts.iter().copied().fold(f64::MAX, f64::min), a + d * ts.iter().copied().fold(f64::MIN, f64::max));
        }
        out.push([a, b]);
    };
    for r in rounds {
        let at = ax.project(r.on);
        let along = ax.eye.dot(r.dir).abs();
        if along > 1.0 - 1e-9 {
            let big = largest_seen(r, at, shown);
            if let Some(ring) = rings.iter().find(|g| g.holes.iter().any(|h| h.distance(at) < 1e-6)) {
                // the circle is one of its lines, the other points at the middle of the ring
                let d = (at - ring.centre).normalize();
                add(at - d * (big + past), at + d * (big + past));
            } else if big > 0.0 {
                for d in [DVec2::X, DVec2::Y] {
                    add(at - d * (big + past), at + d * (big + past));
                }
            }
        } else if along < 1e-9 {
            let d = ax.project(r.dir);
            let (lo, hi) = r.rims.iter().fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x.0), b.max(x.0)));
            // a wall that runs along it: a rim seen edge on lies in the outline of what it is in,
            // and is no sign that the rest shows
            let t = |p: &DVec2| (*p - at).dot(d);
            let on = |p: &DVec2| t(p) > lo - 1e-6 && t(p) < hi + 1e-6 && r.rims.iter().any(|x| is((*p - at).perp_dot(d).abs(), x.1));
            let wall = |w: &[DVec2]| (t(&w[0]) - t(&w[1])).abs() > 1e-6 && (on(&w[0]) || on(&w[1]));
            if hi - lo > 1e-6 && shown.iter().any(|c| c.points.windows(2).any(wall)) {
                add(at + d * (lo - past), at + d * (hi + past));
            }
        }
    }
    out
}

/// The centre lines of an aligned section: each half has its own, as far as the bend.
fn folded_centre_lines(rounds: &[Round], ax: &Axes, f: &Fold, shown: &[&ViewCurve], scale: f64) -> Vec<[DVec2; 2]> {
    let (bend, way) = (ax.project(f.at), ax.project(f.ways[0]));
    let mut out: Vec<[DVec2; 2]> = Vec::new();
    for half in 0..2 {
        let side = |p: DVec2| (p - bend).dot(way) * if half == 0 { -1.0 } else { 1.0 };
        let own: Vec<&ViewCurve> = shown.iter().copied().filter(|c| c.points.iter().all(|p| side(*p) > -1e-6)).collect();
        let turned: Vec<Round> = rounds
            .iter()
            .filter(|r| r.rims.iter().any(|x| f.inside(half, r.on + r.dir * x.0) > -1e-6))
            .map(|r| {
                let on = f.unfold(half, r.on);
                Round { on, dir: f.unfold(half, r.on + r.dir) - on, rims: r.rims.clone() }
            })
            .collect();
        for [a, b] in centre_lines(&turned, ax, &own, scale, &[]) {
            let (p, q) = (side(a), side(b));
            if p.max(q) < -1e-6 {
                continue;
            }
            let cut = |a: DVec2, b: DVec2, p: f64, q: f64| if p < -1e-6 { a + (b - a) * (p / (p - q)) } else { a };
            let (a, b) = (cut(a, b, p, q), cut(b, a, q, p));
            // one along the bend belongs to both
            if a.distance(b) > 1e-6 && !out.iter().any(|[c, d]| c.distance(a).max(d.distance(b)).min(c.distance(b).max(d.distance(a))) < 1e-6) {
                out.push([a, b]);
            }
        }
    }
    out
}

/// A line of long and short dashes, the same from its middle both ways, with a dash at each end.
fn chain(a: DVec2, b: DVec2) -> Vec<[DVec2; 2]> {
    let half = a.distance(b) / 2.0;
    if half < 4.0 {
        return vec![[a, b]];
    }
    let (m, d) = ((a + b) / 2.0, (b - a).normalize());
    let mut out = vec![[m - d, m + d]];
    let (mut t, mut long) = (1.0, true);
    while t < half {
        let s = t + 1.0;
        t = s + if long { 8.0 } else { 2.0 };
        // no gap or crumb at the very end
        if half - t < 2.0 {
            t = half;
        }
        out.extend([[m + d * s, m + d * t], [m - d * s, m - d * t]]);
        long = !long;
    }
    out
}

/// A symbol or note, with what it points at.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: usize,
    /// The view and the model point its leader ends on; none for a note standing on the sheet.
    pub at: Option<(ViewKind, DVec3)>,
    /// From that point to the symbol, or where on the sheet the note stands.
    pub offset: DVec2,
    pub kind: AnnotationKind,
}

/// A mark drawn with its leader's end at `tip` on the sheet, and the box round all but the
/// leader.
pub fn mark(standard: Standard, tip: Option<DVec2>, id: usize, offset: DVec2, kind: &AnnotationKind) -> Result<(Vec<Item>, DimBox), String> {
    // on whichever side of the leader keeps it clear of the frame
    mark_beside(standard, tip, id, offset, offset.x < 0.0, kind)
}

/// As `mark`, but `left` says to which side of the leader's other end it goes on.
pub fn mark_beside(standard: Standard, tip: Option<DVec2>, id: usize, offset: DVec2, left: bool, kind: &AnnotationKind) -> Result<(Vec<Item>, DimBox), String> {
    let mut items = Vec::new();
    match (tip, kind) {
        (Some(tip), _) => annotate(&mut items, standard, tip, tip + offset, left, kind),
        (None, AnnotationKind::Note { text }) => note_lines(&mut items, offset, text),
        (None, AnnotationKind::Table { rows }) => table_lines(&mut items, offset, rows),
        (None, AnnotationKind::Revision { rev }) => revision_mark(&mut items, offset, rev),
        (None, _) => return Err("this symbol needs an edge or a point to stand on".into()),
    }
    let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
    let mut grow = |p: DVec2| (lo, hi) = (lo.min(p), hi.max(p));
    for i in &items {
        match i {
            Item::Line { pts, .. } if !tip.is_some_and(|t| pts.iter().any(|p| p.distance(t) < 1e-9)) => pts.iter().for_each(|p| grow(*p)),
            Item::Text { at, height, text, anchor, .. } => {
                let w = text.chars().count().max(1) as f64 * height * 0.6;
                let x = at.x - match anchor { Anchor::Start => 0.0, Anchor::Middle => w / 2.0, Anchor::End => w };
                grow(DVec2::new(x, at.y));
                grow(DVec2::new(x + w, at.y + height));
            }
            _ => {}
        }
    }
    conform(&mut items, standard);
    if lo.x > hi.x {
        // an empty note is still somewhere
        (lo, hi) = (tip.unwrap_or(DVec2::ZERO) + offset, tip.unwrap_or(DVec2::ZERO) + offset + TEXT);
    }
    Ok((items, DimBox { id, anchor: tip.unwrap_or(DVec2::ZERO), centre: (lo + hi) / 2.0, half: (hi - lo) / 2.0 }))
}

const TEXT: f64 = 3.5;
const HATCH: f64 = 3.0;

/// (right, up, toward the eye) of a view, and for a section a point of its cutting plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axes {
    pub right: DVec3,
    pub up: DVec3,
    pub eye: DVec3,
    pub on: DVec3,
    /// Where the line of an aligned section turns.
    pub fold: Option<Fold>,
}

/// The bend of an aligned section. Its two halves are what lies along the first leg up to the
/// bend, and what lies along the second from there on; that one is seen turned about the bend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fold {
    /// A point of the line the second half is turned about.
    pub at: DVec3,
    /// The ways the line runs before the bend and after it.
    pub ways: [DVec3; 2],
    /// Toward the eye, before the bend and after it.
    pub eyes: [DVec3; 2],
    /// Takes the first way to the second.
    pub turn: DQuat,
}

impl Fold {
    /// How far inside a half a point of the model is, along its leg; less than 0 outside.
    pub fn inside(&self, half: usize, p: DVec3) -> f64 {
        (p - self.at).dot(self.ways[half]) * if half == 0 { -1.0 } else { 1.0 }
    }
    /// How far in front of its cutting plane.
    fn depth(&self, half: usize, p: DVec3) -> f64 {
        (p - self.at).dot(self.eyes[half])
    }
    /// The half that shows all of these points; where both do, the one whose cut is nearer.
    fn half(&self, pts: &[DVec3]) -> Option<usize> {
        let front = |h: usize| pts.iter().map(|p| self.depth(h, *p)).fold(f64::MIN, f64::max);
        let score = |h: usize| if front(h) > 1e-6 { f64::INFINITY } else { pts.iter().map(|p| self.depth(h, *p).abs()).sum() };
        [0, 1].into_iter().filter(|h| pts.iter().all(|p| self.inside(*h, *p) > -1e-6)).min_by(|a, b| score(*a).total_cmp(&score(*b)))
    }
    /// Where the view shows a point of a half, as a point of the model that is not turned.
    pub fn unfold(&self, half: usize, p: DVec3) -> DVec3 {
        if half == 0 { p } else { self.at + self.turn.inverse() * (p - self.at) }
    }
    /// The point of the model that is shown there.
    pub fn refold(&self, p: DVec3) -> DVec3 {
        if self.inside(0, p) >= 0.0 { p } else { self.at + self.turn * (p - self.at) }
    }
}

const ROUND_BEND: &str = "it does not lie on one side of the bend: measure each side by itself, or on another view";

impl Axes {
    /// Where a direction points in the view, or a point of a view without a bend is seen.
    pub fn project(&self, p: DVec3) -> DVec2 {
        DVec2::new(p.dot(self.right), p.dot(self.up))
    }
    /// A point of the model where the view shows it: turned about the bend of an aligned
    /// section when it lies past there.
    pub fn unfold(&self, p: DVec3) -> DVec3 {
        self.fold.map_or(p, |f| f.unfold(f.half(&[p]).unwrap_or(0), p))
    }
    /// The same for points that belong together, such as the ends of an edge; an error when a
    /// bend comes between them.
    pub fn unfold_all<const N: usize>(&self, pts: [DVec3; N]) -> Result<[DVec3; N], String> {
        let Some(f) = self.fold else { return Ok(pts) };
        let h = f.half(&pts).ok_or(ROUND_BEND)?;
        Ok(pts.map(|p| f.unfold(h, p)))
    }
    /// Where a point of the model is seen, in the view's coordinates.
    pub fn see(&self, p: DVec3) -> DVec2 {
        self.project(self.unfold(p))
    }
    /// The one direction of the model that runs across (0) or up (1) all of the view.
    pub fn way(&self, i: usize) -> Option<DVec3> {
        let way = [self.right, self.up][i];
        (self.fold.is_none_or(|f| f.ways[0].dot(way).abs() < 1e-9)).then_some(way)
    }
    /// A shape as the view shows it, turned about the bend where it lies past there.
    fn shape(&self, s: &DimShape) -> Result<DimShape, String> {
        let Some(f) = self.fold else { return Ok(s.clone()) };
        // square to the line a length is true from one half to the other too
        let pair = |a: DVec3, b: DVec3, dir: DimDir| match dir {
            DimDir::Horizontal if self.way(0).is_some() => Ok([self.unfold(a), self.unfold(b)]),
            DimDir::Vertical if self.way(1).is_some() => Ok([self.unfold(a), self.unfold(b)]),
            _ => self.unfold_all([a, b]),
        };
        let round = |c: DVec3, axis: DVec3| {
            let h = f.half(&[c]).ok_or(ROUND_BEND)?;
            Ok::<_, String>((f.unfold(h, c), f.unfold(h, c + axis) - f.unfold(h, c), h))
        };
        Ok(match *s {
            DimShape::Linear { a, b, dir, jog } => {
                let [a, b] = pair(a, b, dir)?;
                DimShape::Linear { a, b, dir, jog }
            }
            DimShape::Ordinate { origin, at, dir } => {
                let [origin, at] = pair(origin, at, dir)?;
                DimShape::Ordinate { origin, at, dir }
            }
            DimShape::Round { centre, axis, radius, diameter, jog } => {
                let (centre, axis, _) = round(centre, axis)?;
                DimShape::Round { centre, axis, radius, diameter, jog }
            }
            DimShape::Arc { centre, axis, radius, ends, on } => {
                let [a, b, on, centre, tip] = self.unfold_all([ends[0], ends[1], on, centre, centre + axis])?;
                DimShape::Arc { centre, axis: tip - centre, radius, ends: [a, b], on }
            }
            DimShape::Chamfer { edge, base } => {
                let [a, b, c, d] = self.unfold_all([edge[0], edge[1], base[0], base[1]])?;
                DimShape::Chamfer { edge: [a, b], base: [c, d] }
            }
            DimShape::Angle { a, b } => {
                let [p, q, r, s] = self.unfold_all([a[0], a[1], b[0], b[1]])?;
                DimShape::Angle { a: [p, q], b: [r, s] }
            }
        })
    }
}

fn base_axes(kind: ViewKind) -> Axes {
    let (eye, up) = kind.camera();
    let right = up.cross(eye).normalize();
    Axes { right, up: eye.cross(right), eye, on: DVec3::ZERO, fold: None }
}

impl SectionDef {
    /// How the view its line is drawn on is looked at.
    fn base(&self, spec: &Spec) -> Result<Axes, String> {
        match self.of {
            ViewKind::Front | ViewKind::Top | ViewKind::Right => Ok(base_axes(self.of)),
            // only on those before it, so that none hangs on itself
            ViewKind::Section(n) => {
                let end = spec.sections.iter().position(|s| s.name == self.name).unwrap_or(spec.sections.len());
                let of = spec.sections[..end].iter().find(|s| s.name == n).ok_or(format!("there is no section {n} made before it"))?;
                let ax = of.axes(spec)?;
                if ax.fold.is_some() {
                    return Err(format!("section {n} has a bend, so no plane is one line across it: use another view"));
                }
                Ok(ax)
            }
            _ => Err("a section line goes on the front, top or right view, or on another section".into()),
        }
    }

    /// Whether the line runs up its own view rather than across it: places along it are then
    /// heights, not distances to the right.
    pub fn upright(&self) -> bool {
        let d = DVec2::from(self.line[1]) - DVec2::from(self.line[0]);
        d.x.abs() < d.y.abs()
    }

    /// Where a half section stops, along its line, and whether what is cut away lies further
    /// on than there.
    pub fn split(&self, spec: &Spec) -> Result<Option<(f64, bool)>, String> {
        let (ax, p) = (self.axes(spec)?, self.base(spec)?);
        let along = if self.upright() { ax.up } else { ax.right };
        let x = |v: [f64; 2]| (p.right * v[0] + p.up * v[1]).dot(along);
        Ok((self.half && !self.uncut).then(|| (x(self.line[1]), x(self.line[0]) > x(self.line[1]))))
    }

    /// The stretches of its own view along the line, from left to right or, for an upright
    /// line, from the foot up, and how far in front of the line's first point each is cut; not
    /// cut at all past the end of a half section. An aligned one is a single stretch, as it
    /// is seen.
    pub fn bands(&self, spec: &Spec) -> Result<Vec<(f64, f64, Option<f64>)>, String> {
        let (ax, p) = (self.axes(spec)?, self.base(spec)?);
        let end = f64::INFINITY;
        if !self.steps.is_empty() && (self.half || self.uncut) {
            return Err("only a whole section can have steps".into());
        }
        if self.bend.is_some() && (self.half || self.uncut || !self.steps.is_empty()) {
            return Err("only a whole section without steps can have a bend".into());
        }
        if let Some((x, right)) = self.split(spec)? {
            return Ok(if right { vec![(-end, x, None), (x, end, Some(0.0))] } else { vec![(-end, x, Some(0.0)), (x, end, None)] });
        }
        let space = |v: [f64; 2]| p.right * v[0] + p.up * v[1];
        let along = if self.upright() { ax.up } else { ax.right };
        let x = |v| space(v).dot(along);
        let way = (x(self.line[1]) - x(self.line[0])).signum();
        // going along the line, then turned round if that is from right to left
        let (mut at, mut depth, mut out) = (-end, 0.0, Vec::new());
        for s in &self.steps {
            let to = x(*s) * way;
            if !s.iter().all(|v| v.is_finite()) || to <= at.max(x(self.line[0]) * way) + 1e-6 {
                return Err("each step must be further along the line than the one before".into());
            }
            out.push((at, to, Some(depth)));
            (at, depth) = (to, (space(*s) - ax.on).dot(ax.eye));
        }
        out.push((at, end, Some(depth)));
        if way < 0.0 {
            out = out.into_iter().rev().map(|(a, b, z)| (-b, -a, z)).collect();
        }
        Ok(out)
    }

    /// Is this point of the model cut away?
    pub fn takes(&self, spec: &Spec, p: DVec3) -> bool {
        let (Ok(ax), Ok(bands)) = (self.axes(spec), self.bands(spec)) else { return false };
        if let Some(f) = ax.fold {
            // what neither half shows is as good as gone
            return f.half(&[p]).is_none_or(|h| f.depth(h, p) > 1e-6);
        }
        let (x, z) = (p.dot(if self.upright() { ax.up } else { ax.right }), (p - ax.on).dot(ax.eye));
        !self.uncut && bands.iter().any(|b| x > b.0 + 1e-6 && x < b.1 - 1e-6 && b.2.is_some_and(|d| z > d + 1e-6))
    }

    /// How the section is looked at.
    pub fn axes(&self, spec: &Spec) -> Result<Axes, String> {
        let p = self.base(spec)?;
        let [a, b] = self.line.map(DVec2::from);
        let d = (b - a).try_normalize().ok_or("the section line has no length")?;
        let space = |v: DVec2| p.right * v.x + p.up * v.y;
        let on = space(a);
        let side = if self.flip { -1.0 } else { 1.0 };
        // a line across is looked at from above, one up the view from its right
        let mut ax = if !self.upright() {
            let d = d * d.x.signum();
            let (right, eye) = (space(d), space(d.perp()) * side);
            Axes { right, up: eye.cross(right), eye, on, fold: None }
        } else {
            let d = d * d.y.signum();
            let (up, eye) = (space(d), space(-d.perp()) * side);
            Axes { right: up.cross(eye), up, eye, on, fold: None }
        };
        if let Some(c) = self.bend.map(DVec2::from) {
            let e = (c - b).try_normalize().filter(|_| c.distance(b) > 1e-6).ok_or("the line ends where it bends")?;
            if d.dot(e) < -0.999 {
                return Err("the line turns back on itself at its bend".into());
            }
            let turn = DQuat::from_rotation_arc(space(d), space(e));
            ax.fold = Some(Fold { at: space(b), ways: [space(d), space(e)], eyes: [ax.eye, turn * ax.eye], turn });
        }
        Ok(ax)
    }
}

impl Spec {
    /// Does a view show the inside of the part, cut open?
    pub fn cuts(&self, kind: ViewKind) -> bool {
        matches!(kind, ViewKind::Section(n) if self.sections.iter().any(|s| s.name == n && !s.uncut))
    }

    /// Shows the part from anywhere, or is a detail of a view that does.
    pub fn is_pictorial(&self, kind: ViewKind) -> bool {
        kind.is_pictorial() || matches!(kind, ViewKind::Detail(n) if self.details.iter().any(|x| x.name == n && x.of.is_pictorial()))
    }

    /// Puts a view from a direction on the sheet, and says which it is.
    pub fn add_named(&mut self, title: &str, azimuth: f64, elevation: f64) -> Result<ViewKind, String> {
        let id = (1..=u8::MAX).find(|i| !self.named.iter().any(|n| n.id == *i)).ok_or("there are too many named views on the sheet")?;
        self.named.push(crate::NamedDef { id, title: title.trim().into(), azimuth, elevation });
        Ok(ViewKind::Named(id))
    }

    /// What a view is called.
    pub fn title_of(&self, kind: ViewKind) -> String {
        match kind {
            ViewKind::Named(n) => self.named.iter().find(|d| d.id == n).map_or_else(|| kind.label(), |d| d.title.to_uppercase()),
            ViewKind::Section(n) if !self.cuts(kind) => format!("VIEW {n}"),
            k => k.label(),
        }
    }
}

/// Looks at a section from its other side. What is drawn on it stays where it is on the part:
/// its details, and its sections, with theirs.
pub fn flip(spec: &mut Spec, name: char) -> Result<(), String> {
    let before = spec.clone();
    let Some(s) = spec.sections.iter_mut().find(|s| s.name == name) else { return Err(format!("there is no section {name}")) };
    s.flip = !s.flip;
    // the views that are turned, each before those on it
    let mut turned = vec![name];
    for i in 0..spec.sections.len() {
        let ViewKind::Section(of) = spec.sections[i].of else { continue };
        if !turned.contains(&of) {
            continue;
        }
        let (was, now) = (axes(&before, ViewKind::Section(of))?, axes(spec, ViewKind::Section(of))?);
        let same = |p: [f64; 2]| now.project(was.right * p[0] + was.up * p[1]).to_array();
        let own = spec.sections[i].name;
        let s = &mut spec.sections[i];
        s.line = s.line.map(same);
        s.steps.iter_mut().for_each(|p| *p = same(*p));
        s.bend = s.bend.map(same);
        if axes(spec, ViewKind::Section(own))?.eye.dot(axes(&before, ViewKind::Section(own))?.eye) < 0.0 {
            spec.sections[i].flip ^= true;
        }
        turned.push(own);
    }
    for i in 0..spec.details.len() {
        let of = spec.details[i].of;
        if matches!(of, ViewKind::Section(n) if turned.contains(&n)) {
            let (was, now) = (axes(&before, of)?, axes(spec, of)?);
            let [x, y] = spec.details[i].at;
            // the bend of an aligned section does not matter: both are where the view shows it
            spec.details[i].at = now.project(was.right * x + was.up * y).to_array();
        }
    }
    Ok(())
}

/// How a view looks at the model.
pub fn axes(spec: &Spec, kind: ViewKind) -> Result<Axes, String> {
    match kind {
        ViewKind::Section(n) => spec.sections.iter().find(|s| s.name == n).ok_or(format!("there is no section {n}"))?.axes(spec),
        ViewKind::Detail(n) => match spec.details.iter().find(|d| d.name == n).ok_or(format!("there is no detail {n}"))?.of {
            ViewKind::Detail(_) => Err("a detail of a detail is not supported".into()),
            of => axes(spec, of),
        },
        ViewKind::Named(n) => {
            let d = spec.named.iter().find(|d| d.id == n).ok_or("a named view is gone from the sheet")?;
            let ((sa, ca), (se, ce)) = (d.azimuth.to_radians().sin_cos(), d.elevation.to_radians().sin_cos());
            // level, so that there is a way up from straight above too
            let (eye, right) = (DVec3::new(ce * ca, ce * sa, se), DVec3::new(-sa, ca, 0.0));
            Ok(Axes { right, up: eye.cross(right), eye, on: DVec3::ZERO, fold: None })
        }
        k => Ok(base_axes(k)),
    }
}

/// The parts of a polyline inside a circle.
fn clip(pts: &[DVec2], c: DVec2, r: f64) -> Vec<Vec<DVec2>> {
    let mut out: Vec<Vec<DVec2>> = Vec::new();
    for w in pts.windows(2) {
        let (p, d) = (w[0] - c, w[1] - w[0]);
        let (a, b, q) = (d.length_squared(), p.dot(d), p.length_squared() - r * r);
        let disc = b * b - a * q;
        if a < 1e-24 || disc <= 0.0 {
            continue;
        }
        let s = disc.sqrt();
        let (t0, t1) = (((-b - s) / a).max(0.0), ((-b + s) / a).min(1.0));
        if t1 <= t0 {
            continue;
        }
        let (u, v) = (w[0] + d * t0, w[0] + d * t1);
        match out.last_mut() {
            Some(l) if t0 == 0.0 && l.last().is_some_and(|e| e.distance(u) < 1e-12) => l.push(v),
            _ => out.push(vec![u, v]),
        }
    }
    out
}

/// Hatch lines filling loops (holes left out) at an angle, `gap` apart.
fn hatch(loops: &[Vec<DVec2>], angle: f64, gap: f64) -> Vec<[DVec2; 2]> {
    let u = DVec2::from_angle(angle);
    let n = u.perp();
    let edges: Vec<(DVec2, DVec2)> = loops.iter().flat_map(|l| (0..l.len()).map(move |i| (l[i], l[(i + 1) % l.len()]))).collect();
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for (p, _) in &edges {
        low = low.min(p.dot(n));
        high = high.max(p.dot(n));
    }
    let mut out = Vec::new();
    if !(high > low && gap > 0.0) {
        return out;
    }
    let mut i = (low / gap).floor() + 0.5;
    while i * gap < high {
        let h = i * gap;
        i += 1.0;
        let mut cross: Vec<f64> = edges
            .iter()
            .filter(|(p, q)| (p.dot(n) < h) != (q.dot(n) < h))
            .map(|(p, q)| p.dot(u) + (q.dot(u) - p.dot(u)) * ((h - p.dot(n)) / (q.dot(n) - p.dot(n))))
            .collect();
        cross.sort_by(f64::total_cmp);
        out.extend(cross.chunks_exact(2).filter(|c| c[1] - c[0] > 1e-9).map(|c| [u * c[0] + n * h, u * c[1] + n * h]));
    }
    out
}

fn line(pts: Vec<DVec2>, pen: Pen) -> Item {
    Item::Line { pts, pen }
}

/// The letter of a section or detail, or the name of a view.
fn label_at(standard: Standard, at: DVec2, text: String) -> Item {
    Item::Text { at, height: standard.letters(), text, anchor: Anchor::Middle, turn: 0.0 }
}

/// Words in the heights of a standard.
fn conform(items: &mut [Item], standard: Standard) {
    for i in items {
        if let Item::Text { height, .. } = i {
            *height = standard.height(*height);
        }
    }
}

/// The text of a view under it.
fn caption(spec: &Spec, kind: ViewKind, scale: f64, sheet: f64) -> String {
    match kind {
        ViewKind::Iso if spec.explode != 0.0 => "EXPLODED ISOMETRIC".into(),
        _ if scale != sheet => format!("{} ({})", spec.title_of(kind), pointed(spec, &scale_label(scale))),
        _ => spec.title_of(kind),
    }
}

type Rect = (DVec2, DVec2);

/// Room for the name under a view.
const CAPTION: f64 = 6.0;

/// The box round something drawn; words at about 0.6 of their height a letter.
fn boxed(i: &Item) -> Rect {
    match i {
        Item::Text { at, height, text, anchor, turn } => {
            let w = text.chars().count() as f64 * height * 0.6;
            let x = -match anchor { Anchor::Start => 0.0, Anchor::Middle => w / 2.0, Anchor::End => w };
            let u = DVec2::from_angle(*turn);
            let c = [(x, 0.0), (x + w, 0.0), (x, height * 0.72), (x + w, height * 0.72)].map(|(x, y)| *at + u * x + u.perp() * y);
            c.into_iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)))
        }
        Item::Line { pts, .. } | Item::Fill { pts } => pts.iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p))),
        Item::Image { lo, hi, .. } => (*lo, *hi),
    }
}

/// The lines of the sections drawn on a view, one by one.
fn cut_marks(spec: &Spec, v: &Placed) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for s in spec.sections.iter().filter(|s| s.of == v.kind) {
        cut_line(&mut items, spec, v, s)?;
    }
    Ok(items)
}

/// The overall size across a view, or up it, on a line `off` below or left of it.
fn overall(items: &mut Vec<Item>, spec: &Spec, v: &Placed, off: f64, across: bool) -> Result<(), String> {
    let per = unit_mm(&spec.unit).ok_or_else(|| format!("unknown unit {}", spec.unit))?;
    let (size, to) = if across { (v.true_size().x, DVec2::new(v.size.x, 0.0)) } else { (v.true_size().y, DVec2::new(0.0, v.size.y)) };
    crate::dimension(items, spec.standard, v.at, v.at + to, -off, pointed(spec, &trim_to(size / per, spec.decimals)), across);
    Ok(())
}

fn has_overall(spec: &Spec, kind: ViewKind) -> bool {
    spec.dimensions && matches!(kind, ViewKind::Front | ViewKind::Top | ViewKind::Right)
}

/// How far the lines of the overall sizes stand below and left of a view: 8 mm, or as much
/// more as keeps them clear of the lines of sections.
fn overall_at(spec: &Spec, v: &Placed) -> Result<DVec2, String> {
    let mut off = DVec2::splat(8.0);
    if !has_overall(spec, v.kind) {
        return Ok(off);
    }
    let marks: Vec<Rect> = cut_marks(spec, v)?.iter().map(boxed).collect();
    let under = v.at - marks.iter().fold(v.at, |m, b| m.min(b.0));
    for (i, across) in [(1, true), (0, false)] {
        let mut size = Vec::new();
        overall(&mut size, spec, v, off[i], across)?;
        // its line, arrowheads and figures, not the two lines out to them
        let hit = |s: &Item| { let s = boxed(s); marks.iter().any(|m| overlap(m, &(s.0 - 0.5, s.1 + 0.5))) };
        if size[2..].iter().any(hit) {
            // room for the figures over the line, where they stand there
            let figures = if across || spec.standard == Standard::Iso { 3.5 } else { 0.0 };
            off[i] = off[i].max(under[i] + 1.0 + figures);
        }
    }
    Ok(off)
}

/// How far the lines of the sections on a view reach past it, left and below, then right and
/// above, and how far under the view its name `text` stands to be clear of them and of the
/// overall sizes, where it would stand at `usual`.
fn reach(spec: &Spec, v: &Placed, text: &str, usual: f64) -> Result<(DVec2, DVec2, f64), String> {
    let sizes = overall_at(spec, v)?;
    let usual = usual.max(if sizes.y > 8.0 { sizes.y + 3.0 + spec.standard.letters() * 0.72 } else { 0.0 });
    let marks: Vec<Rect> = cut_marks(spec, v)?.iter().map(boxed).collect();
    let (lo, hi) = marks.iter().fold((v.at, v.at + v.size), |m, b| (m.0.min(b.0), m.1.max(b.1)));
    let (mut under, over) = (v.at - lo, hi - v.at - v.size);
    // on ISO sheets short sizes run on past the view
    let mut over = over;
    if spec.standard == Standard::Iso && has_overall(spec, v.kind) {
        let mut items = Vec::new();
        overall(&mut items, spec, v, sizes.y, true)?;
        overall(&mut items, spec, v, sizes.x, false)?;
        over = items.iter().map(boxed).fold(over, |o, b| o.max(b.1 - v.at - v.size));
    }
    // sizes further out take as much more room
    if sizes.x > 8.0 {
        under.x = under.x.max(15.0 + sizes.x - 4.0);
    }
    let name = boxed(&label_at(spec.standard, v.at + DVec2::new(v.size.x / 2.0, -usual), text.into()));
    let near = (name.0 - 1.0, name.1 + 1.0);
    let base = if marks.iter().any(|m| overlap(m, &near)) { usual.max(under.y + 1.0 + spec.standard.letters() * 0.72) } else { usual };
    Ok((under, over, base))
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.0.x < b.1.x && b.0.x < a.1.x && a.0.y < b.1.y && b.0.y < a.1.y
}

/// Every view placed on the sheet at scale `k`; `tight` refuses a scale that leaves no room.
fn place(views: &[ViewData], spec: &Spec, tables: &Tables, k: f64, tight: bool) -> Result<Option<Vec<Placed>>, String> {
    let size = spec.size();
    let room = if spec.dimensions { 15.0 } else { 0.0 };
    // higher names need more
    let more = spec.standard.letters() - TEXT;
    let (gap, under) = (GAP + more, CAPTION + more);
    // the names under the lowest views stay clear of the title block
    let free = tables.free(spec);
    let area_lo = free.0 + DVec2::new(5.0, 5.0 + under);
    let area = free.1 - 5.0 - area_lo;
    let edge = |kind: ViewKind| -> Option<(DVec2, DVec2)> {
        if let ViewKind::Detail(n) = kind {
            let d = spec.details.iter().find(|d| d.name == n)?;
            return Some((DVec2::from(d.at) - d.radius, DVec2::from(d.at) + d.radius));
        }
        bounds(&views.iter().find(|v| v.kind == kind)?.curves)
    };
    // its size at this scale, in model mm: what a break saves depends on the scale
    let ext = |kind| edge(kind).map(|(a, b)| Placed::new(spec, kind, a, b, k).size / k).unwrap_or(DVec2::ZERO);
    edge(ViewKind::Front).ok_or("the front view is empty: nothing to draw")?;
    let (ef, et, er, ei) = (ext(ViewKind::Front), ext(ViewKind::Top), ext(ViewKind::Right), ext(ViewKind::Iso));
    let dims = if spec.dimensions { 30.0 } else { 0.0 };
    let third = spec.projection == Projection::ThirdAngle;
    // what the lines of sections take beyond the usual: past the view, and lower for its name
    let usual = 3.5 + spec.standard.letters();
    let past = |p: &Placed| -> Result<(DVec2, DVec2, f64), String> {
        let room = if matches!(p.kind, ViewKind::Front | ViewKind::Top | ViewKind::Right) { room } else { 0.0 };
        let (lo, hi, base) = reach(spec, p, &caption(spec, p.kind, p.scale, k), room + usual)?;
        Ok((lo, hi, base.max(lo.y) - room - usual))
    };
    let of = |kind| edge(kind).map_or(Ok((DVec2::ZERO, DVec2::ZERO, 0.0)), |(a, b)| past(&Placed::new(spec, kind, a, b, k)));
    let (pf, pt, pr) = (of(ViewKind::Front)?, of(ViewKind::Top)?, of(ViewKind::Right)?);
    let (low, high) = if third || et.y == 0.0 { (pf.2.max(pr.2), if et.y == 0.0 { pf.1.y.max(pr.1.y) } else { pt.1.y }) } else { (pt.2, pf.1.y.max(pr.1.y)) };
    let (left, right) = ([pf, pt, pr].iter().map(|p| p.0.x).fold(0.0, f64::max), [pf, pt, pr].iter().map(|p| p.1.x).fold(0.0, f64::max));
    // left and below, then right and above; 5 mm to the frame are there anyway
    let extra = DVec2::new((left - room - 4.0).max(0.0), low.max(0.0));
    let beyond = DVec2::new(if ei.x == 0.0 || spec.portrait { (right - 4.0).max(0.0) } else { 0.0 }, (high - 4.0).max(0.0));
    // between the views, across and up
    let (upper, lower) = if third { (pt, pf) } else { (pf, pt) };
    let (first, second) = if third { (pf, pr) } else { (pr, pf) };
    let apart = DVec2::new(gap.max(first.1.x + room.max(second.0.x) + 1.0), gap.max(room + usual + upper.2 + lower.1.y + 1.0));
    // room around the isometric view for balloons
    let pad = if spec.balloons.iter().any(|b| b.view == ViewKind::Iso) { 20.0 } else { 0.0 };
    // across an upright sheet there is no room for three views: the isometric view goes in the
    // corner that the top and right views leave free
    let corner_iso = spec.portrait && ei.x > 0.0;
    let need = if corner_iso {
        let iso = ei * k + 2.0 * pad;
        DVec2::new(ef.x * k + (er.x * k).max(iso.x) + apart.x + dims, (et.y * k).max(iso.y) + ef.y * k + apart.y + dims)
    } else {
        DVec2::new((ef.x + er.x + ei.x) * k + apart.x + gap + dims, (ef.y + et.y).max(ei.y) * k + apart.y + dims)
    } + extra + beyond;
    if tight && (need.x > area.x || need.y > area.y) {
        return Ok(None);
    }
    let moved = |kind: ViewKind| spec.placed.iter().find(|p| p.0 == kind).map(|p| DVec2::from(p.1));
    let mut out: Vec<Placed> = Vec::new();
    let put = |out: &mut Vec<Placed>, kind: ViewKind, at: DVec2| {
        if let Some((lo, hi)) = edge(kind) {
            out.push(Placed { at, ..Placed::new(spec, kind, lo, hi, k) });
        }
    };
    let f = match moved(ViewKind::Front) {
        Some(c) => c - ef * k / 2.0,
        None if corner_iso && !third => area_lo + room + extra + DVec2::new((er.x * k).max(ei.x * k + 2.0 * pad), (et.y * k).max(ei.y * k + 2.0 * pad)) + apart,
        None => area_lo + room + extra + if third { DVec2::ZERO } else { DVec2::new(if er.x > 0.0 { er.x * k + apart.x } else { 0.0 }, if et.y > 0.0 { et.y * k + apart.y } else { 0.0 }) },
    };
    put(&mut out, ViewKind::Front, f);
    // the top and right views stay in line with the front view
    let top = moved(ViewKind::Top).map_or(if third { f.y + ef.y * k + apart.y } else { f.y - apart.y - et.y * k }, |c| c.y - et.y * k / 2.0);
    put(&mut out, ViewKind::Top, DVec2::new(f.x, top));
    let right = moved(ViewKind::Right).map_or(if third { f.x + ef.x * k + apart.x } else { f.x - apart.x - er.x * k }, |c| c.x - er.x * k / 2.0);
    put(&mut out, ViewKind::Right, DVec2::new(right, f.y));
    // the isometric view goes upper right, or under the right view where that is to the left
    put(&mut out, ViewKind::Iso, moved(ViewKind::Iso).map_or(if corner_iso && !third { area_lo + pad } else { area_lo + area - ei * k - pad }, |c| c - ei * k / 2.0));
    // sections and details: where the user put them, else the nearest free place to their view
    let around = |p: &Placed| -> Result<(DVec2, DVec2), String> {
        let own = if matches!(p.kind, ViewKind::Front | ViewKind::Top | ViewKind::Right) { room } else { 0.0 };
        let (lo, hi, name) = past(p)?;
        // a name may be wider than its view
        let wide = caption(spec, p.kind, p.scale, k).chars().count() as f64 * spec.standard.letters() * 0.6;
        let side = (wide - p.size.x) / 2.0 + 1.0;
        Ok((DVec2::new((own + 5.0).max(lo.x + 1.0).max(side), own + 9.0 + more + name), (hi + 1.0).max(DVec2::new(side.max(5.0), 5.0))))
    };
    let taken = |p: &Placed, (lo, hi): (DVec2, DVec2)| -> Rect { (p.at - lo, p.at + p.size + hi) };
    for v in views.iter().filter(|v| matches!(v.kind, ViewKind::Section(_) | ViewKind::Detail(_) | ViewKind::Named(_))) {
        let (of, factor) = match v.kind {
            ViewKind::Section(n) => (spec.sections.iter().find(|s| s.name == n).map(|s| s.of), 1.0),
            ViewKind::Detail(n) => spec.details.iter().find(|d| d.name == n).map_or((None, 1.0), |d| (Some(d.of), d.factor)),
            _ => (None, 1.0),
        };
        let Some((lo, hi)) = edge(v.kind) else { continue };
        let scale = k * factor;
        let mut p = Placed::new(spec, v.kind, lo, hi, scale);
        let e = p.size;
        if let Some(c) = moved(v.kind) {
            p.at = c - e / 2.0;
            out.push(p);
            continue;
        }
        let near = out.iter().find(|q| Some(q.kind) == of).map_or(size / 2.0, |q| q.centre());
        let mut busy = Vec::new();
        for q in &out {
            busy.push(taken(q, around(q)?));
        }
        busy.extend(tables.boxes(spec));
        let own = around(&p)?;
        let (low, high) = (own.0 + MARGIN + DVec2::new(1.0, 5.0), size - MARGIN - 1.0 - e - own.1);
        let mut best: Option<(f64, DVec2)> = None;
        // in line with the view it belongs to, or every 4 mm
        let steps = |low: f64, high: f64, mid: f64| {
            let mut v: Vec<f64> = (0..).map(|i| low + i as f64 * 4.0).take_while(|x| *x <= high).collect();
            v.extend(Some(mid).filter(|m| (low..=high).contains(m)));
            v
        };
        for y in steps(low.y, high.y, near.y - e.y / 2.0) {
            for x in steps(low.x, high.x, near.x - e.x / 2.0) {
                p.at = DVec2::new(x, y);
                let d = p.centre().distance_squared(near);
                if best.is_none_or(|b| d < b.0) && !busy.iter().any(|b| overlap(b, &taken(&p, own))) {
                    best = Some((d, p.at));
                }
            }
        }
        p.at = match best {
            Some((_, at)) => at,
            None if tight => return Ok(None),
            None => low,
        };
        out.push(p);
    }
    Ok(Some(out))
}

/// The length of a string of drawing text, near enough for leaving room around it.
fn width(s: &str) -> f64 {
    s.chars().count() as f64 * TEXT * 0.6
}

/// Balloons: a leader from the part out to a numbered circle. One that was not put anywhere
/// goes outward from its view, turned aside or further out where something is drawn already.
fn draw_balloons(items: &mut Vec<Item>, spec: &Spec, tables: &Tables, placed: &[Placed]) -> Result<Vec<DimBox>, String> {
    let rad = 4.0;
    let size = spec.size();
    let mut words: Vec<Rect> = items
        .iter()
        .filter_map(|i| if let Item::Text { at, height, text, anchor, turn } = i { Some((at, height, text, anchor, turn)) } else { None })
        .map(|(at, height, text, anchor, turn)| {
            let w = text.chars().count() as f64 * height * 0.6;
            let x = at.x - match anchor { Anchor::Start => 0.0, Anchor::Middle => w / 2.0, Anchor::End => w };
            // round the four corners, turned about the point it stands on
            let u = DVec2::from_angle(*turn);
            let at = [(x, 0.0), (x + w, 0.0), (x, *height), (x + w, *height)].map(|(x, y)| *at + u * (x - at.x) + u.perp() * y);
            at.into_iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)))
        })
        .collect();
    words.extend(tables.boxes(spec));
    let drawn: Vec<[DVec2; 2]> = items.iter().filter_map(|i| if let Item::Line { pts, .. } = i { Some(pts) } else { None }).flat_map(|p| p.windows(2).map(|w| [w[0], w[1]])).collect();
    // clear of the lines of the views too, where there is room for that
    let clear = |c: DVec2| {
        drawn.iter().all(|[p, q]| {
            let d = *q - *p;
            let t = ((c - *p).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
            (*p + d * t).distance_squared(c) > (rad + 0.8) * (rad + 0.8)
        })
    };
    let mut tips = Vec::new();
    for b in &spec.balloons {
        if let Some(v) = placed.iter().find(|v| v.kind == b.view) {
            tips.push((b, v, v.to_sheet(axes(spec, b.view)?.see(b.at))));
        }
    }
    let mut taken: Vec<DVec2> = tips.iter().filter_map(|(b, _, a)| b.offset.map(|o| *a + DVec2::from(o))).collect();
    let mut out = Vec::new();
    for (b, v, a) in tips {
        let way = (a - v.centre()).normalize_or(DVec2::new(1.0, 1.0).normalize());
        let free = |c: DVec2| {
            let r = rad + 1.0;
            taken.iter().all(|t| t.distance(c) > 2.0 * rad + 1.0)
                && words.iter().all(|(l, h)| c.clamp(*l, *h).distance(c) > r)
                && c.cmpgt(DVec2::splat(MARGIN + r)).all()
                && c.cmplt(size - MARGIN - r).all()
        };
        let off = b.offset.map(DVec2::from).unwrap_or_else(|| {
            let turns = (0..24).map(|i: i32| f64::from((i + 1) / 2 * if i % 2 == 0 { -1 } else { 1 }) * 15f64.to_radians());
            let all = || [14.0, 20.0, 28.0, 38.0, 50.0].into_iter().flat_map(|l| turns.clone().map(move |t| DVec2::from_angle(t).rotate(way) * l)).filter(|o| free(a + *o));
            all().find(|o| clear(a + *o)).or_else(|| all().next()).unwrap_or(way * 14.0)
        });
        let c = a + off;
        if b.offset.is_none() {
            taken.push(c);
        }
        out.push(DimBox { id: b.id, anchor: a, centre: c, half: DVec2::splat(rad) });
        if off.length() > rad {
            items.push(line(vec![a, c - off.normalize() * rad], Pen::Thin));
        }
        items.push(Item::Fill { pts: vec![a + DVec2::new(0.7, 0.0), a + DVec2::new(-0.35, 0.6), a + DVec2::new(-0.35, -0.6)] });
        items.push(line(circle(c, rad, 0.0, std::f64::consts::TAU, 24), Pen::Thin));
        items.push(Item::Text { at: c - DVec2::new(0.0, 1.2), height: TEXT, text: b.item.to_string(), anchor: Anchor::Middle, turn: 0.0 });
    }
    Ok(out)
}

/// Whether the direction lies in the plane of the view, so lengths and angles along it are true.
fn flat(a: &Axes, d: DVec3) -> bool {
    d.normalize_or_zero().dot(a.eye).abs() < 1e-6
}

const BROKEN: &str = "the view is broken across it: move the break, or use a detail or another view";

/// How long an arrowhead is with a little line after it, and the zigzag of a jogged length, in
/// sheet mm.
const ARROW: f64 = 4.0;
const ZIG: f64 = 6.0;

/// Half the size of the box round one of half size `half` turned to lie along `u`.
fn turned(half: DVec2, u: DVec2) -> DVec2 {
    let u = u.abs();
    DVec2::new(u.x * half.x + u.y * half.y, u.y * half.x + u.x * half.y)
}

/// From the middle of a box to its side, along the unit vector `d`.
fn box_edge(half: DVec2, d: DVec2) -> f64 {
    (half.x / d.x.abs().max(1e-9)).min(half.y / d.y.abs().max(1e-9))
}

/// A dimension line round `c` from the angle `start` on by `turn`, broken for the text at `t`
/// and carried on to it where it stands past an end.
#[allow(clippy::too_many_arguments)]
fn sweep(items: &mut Vec<Item>, standard: Standard, c: DVec2, start: f64, turn: f64, radius: f64, t: DVec2, half: DVec2) {
    let whole = std::f64::consts::TAU / turn.abs();
    let rel = (((t - c).to_angle() - start) * turn.signum()).rem_euclid(std::f64::consts::TAU) / turn.abs();
    let ts = if rel - 1.0 <= whole - rel { rel } else { rel - whole };
    let len = radius * turn.abs();
    // arrows go outside when they do not fit between
    let inside = len > 7.0;
    let (s0, s1) = if inside { (0.0, 1.0) } else { (-6.0 / len, 1.0 + 6.0 / len) };
    let (s0, s1) = (ts.min(s0), ts.max(s1));
    let on = |s: f64| c + DVec2::from_angle(start + turn * s) * radius;
    const N: usize = 128;
    let mut run: Vec<DVec2> = Vec::new();
    for i in 0..=N {
        let p = on(s0 + (s1 - s0) * i as f64 / N as f64);
        let hidden = (p - t).abs().cmplt(half).all();
        if !hidden {
            run.push(p);
        }
        if (hidden || i == N) && run.len() > 1 {
            items.push(line(std::mem::take(&mut run), Pen::Thin));
        } else if hidden {
            run.clear();
        }
    }
    let step = if inside { (3.0 / len).min(0.4) } else { -3.0 / len };
    arrowhead(items, standard, on(0.0), on(step));
    arrowhead(items, standard, on(1.0), on(1.0 - step));
}

/// One dimension, drawn on a placed view.
pub fn dimension(spec: &Spec, v: &Placed, d: &Dim) -> Result<(Vec<Item>, DimBox), String> {
    let ax = axes(spec, v.kind)?;
    // from here on nothing is turned any more
    let d = &Dim { shape: ax.shape(&d.shape)?, ..d.clone() };
    let at = |p: DVec3| v.to_sheet(ax.project(p));
    let mut items = Vec::new();
    let iso = spec.standard == Standard::Iso;
    let full = |sym: &str, value: f64, size: bool| Words::of(spec, d, sym, value, false, size);
    // the straight kind: between two sheet points along `u`
    let mut straight = |a: DVec2, b: DVec2, u: DVec2, jog: bool, text: Words| {
        let n = u.perp();
        let mid = (a + b) / 2.0;
        let level = mid.dot(n) + d.offset.dot(n);
        let (da, db) = (a + n * (level - a.dot(n)), b + n * (level - b.dot(n)));
        let t = (da + db) / 2.0 + u * d.offset.dot(u);
        for (p, q) in [(a, da), (b, db)] {
            let w = (q - p).normalize_or_zero();
            if p.distance(q) > 1.5 {
                items.push(line(vec![p + w * 1.5, q + w * 2.0], Pen::Thin));
            }
        }
        let half = text.half();
        // the line is broken where the text stands on it
        let gap = if iso { 0.0 } else { box_edge(half, u) };
        let (s0, s1) = if da.dot(u) <= db.dot(u) { (da.dot(u), db.dot(u)) } else { (db.dot(u), da.dot(u)) };
        let ts = t.dot(u);
        let o = u.perp() * level;
        // arrows go outside when they and the text do not fit between
        let inside = s1 - s0 > 7.0;
        let (l0, l1) = if inside { (s0, s1) } else { (s0 - 6.0, s1 + 6.0) };
        // ISO: past an end the line goes on under the text
        let under = if iso && !(s0..=s1).contains(&ts) { half.x } else { 0.0 };
        let (l0, l1) = (l0.min(ts - under), l1.max(ts + under));
        let runs = [(l0, ts - gap), (ts + gap, l1)];
        // the zigzag goes in the longer stretch between the arrows, where it fits
        let open = runs.map(|(p, q)| (p.max(s0) + ARROW, q.min(s1) - ARROW));
        let k = usize::from(open[1].1 - open[1].0 > open[0].1 - open[0].0);
        let jogged = jog && inside && open[k].1 - open[k].0 > ZIG;
        for (i, (p, q)) in runs.into_iter().enumerate() {
            if q > p {
                let mut pts = vec![o + u * p];
                if jogged && i == k {
                    let m = (open[k].0 + open[k].1) / 2.0;
                    pts.extend([(-0.5, 0.0), (-0.25, 0.4), (0.25, -0.4), (0.5, 0.0)].map(|(x, y)| o + (u * x + u.perp() * y) * ZIG + u * m));
                }
                pts.push(o + u * q);
                items.push(line(pts, Pen::Thin));
            }
        }
        for (tip, w) in [(s0, 1.0), (s1, -1.0)] {
            let w = if inside { w } else { -w };
            arrowhead(&mut items, spec.standard, o + u * tip, o + u * (tip + w));
        }
        // ISO: along the line and above it
        let (t, half, way) = if iso { (t + n * (half.y - 0.3), turned(half, u), u) } else { (t, half, DVec2::X) };
        text.write(&mut items, t, way);
        DimBox { id: d.id, anchor: mid, centre: t, half }
    };
    let b = match &d.shape {
        DimShape::Linear { a, b, dir, jog } => {
            if spec.is_pictorial(v.kind) {
                return Err("lengths are not true in an isometric or named view".into());
            }
            let (pa, pb) = (ax.project(*a), ax.project(*b));
            let u = match dir {
                DimDir::Horizontal => DVec2::X,
                DimDir::Vertical => DVec2::Y,
                DimDir::Aligned => (pb - pa).try_normalize().ok_or("the two points are one behind the other in this view")?,
            };
            let u = if u.x < -1e-9 || (u.x.abs() <= 1e-9 && u.y < 0.0) { -u } else { u };
            let value = (pb - pa).dot(u).abs();
            if value < 1e-9 {
                return Err("the two points are level in this direction".into());
            }
            straight(at(*a), at(*b), u, *jog, full("", value, true)?)
        }
        DimShape::Ordinate { origin, at: to, dir } => {
            if spec.is_pictorial(v.kind) {
                return Err("lengths are not true in an isometric or named view".into());
            }
            let (u, n) = match dir {
                DimDir::Horizontal => (DVec2::X, DVec2::Y),
                DimDir::Vertical => (DVec2::Y, DVec2::X),
                DimDir::Aligned => return Err("an ordinate is measured across or up".into()),
            };
            let text = full("", (ax.project(*to) - ax.project(*origin)).dot(u).abs(), false)?;
            let half = text.half();
            let p = at(*to);
            let t = p + d.offset;
            let side = if d.offset.dot(n) < 0.0 { -1.0 } else { 1.0 };
            // out from the point, across to the text where that stands to one side, and on
            let reach = d.offset.dot(n).abs() - half.dot(n);
            if reach > 1.5 {
                let mut pts = vec![p + n * side * 1.5];
                if d.offset.dot(u).abs() > 1e-6 {
                    let slant = d.offset.dot(u).abs().min(reach * 0.4);
                    pts.push(p + n * side * (reach - slant - 2.0).max(1.5));
                    pts.push(p + u * d.offset.dot(u) + n * side * (reach - 2.0).max(1.5));
                }
                pts.push(p + u * d.offset.dot(u) + n * side * reach);
                items.push(line(pts, Pen::Thin));
            }
            text.write(&mut items, t, DVec2::X);
            DimBox { id: d.id, anchor: p, centre: t, half }
        }
        DimShape::Round { centre, axis, radius, diameter, jog } => {
            let axis = axis.normalize_or_zero();
            let c = at(*centre);
            let r = radius * v.scale;
            let mid = ax.project(*centre);
            if axis.dot(ax.eye).abs() > 1.0 - 1e-9 && v.broken(mid - *radius, mid + *radius) {
                return Err(BROKEN.into());
            }
            let text = if *diameter { full("Ø", radius * 2.0, true) } else { full("R", *radius, false) }?;
            if axis.dot(ax.eye).abs() > 1.0 - 1e-9 {
                let dir = d.offset.normalize_or(DVec2::new(1.0, 1.0).normalize());
                let t = c + if d.offset == DVec2::ZERO { dir * (r + 12.0) } else { d.offset };
                let half = text.half();
                let rim = c + dir * r;
                let gap = box_edge(half, dir);
                let far = t.distance(c);
                // the line the arrow is on, `SIDE` to one side of the text
                const SIDE: f64 = 4.0;
                let side = t - dir.perp() * SIDE - c;
                let aim = side.normalize_or(dir);
                // where the two lines change over: half way between the text and the circle
                let near = (t - c).dot(aim) + box_edge(half, aim);
                if *jog && !diameter && far < r && side.dot(aim) > 0.0 && r - near > 8.0 {
                    let m = (near + r) / 2.0;
                    let (one, two) = (c, t - aim * (t - c).dot(aim));
                    let rim = one + aim * r;
                    items.push(line(vec![rim, one + aim * (m - 1.0), two + aim * (m + 1.0), two + aim * near], Pen::Thin));
                    arrowhead(&mut items, spec.standard, rim, one);
                } else if iso && far > r {
                    // from the circle to a line under the text
                    let foot = t - DVec2::new(0.0, half.y - 0.3);
                    let side = if t.x < c.x { -1.0 } else { 1.0 };
                    let near = foot - DVec2::new(side * half.x, 0.0);
                    let rim = c + (near - c).normalize_or(dir) * r;
                    items.push(line(vec![rim, near, foot + DVec2::new(side * half.x, 0.0)], Pen::Thin));
                    arrowhead(&mut items, spec.standard, rim, if near.distance(c) > r { near } else { c });
                } else if iso {
                    // from the centre out, with the text along it
                    let u = if dir.x < -1e-9 || (dir.x.abs() <= 1e-9 && dir.y < 0.0) { -dir } else { dir };
                    let fits = r > 4.0;
                    items.push(line(vec![c, if fits { rim } else { rim + dir * 6.0 }], Pen::Thin));
                    arrowhead(&mut items, spec.standard, rim, if fits { c } else { rim + dir });
                    let t = t + u.perp() * (half.y - 0.3);
                    text.write(&mut items, t, u);
                    return Ok((items, DimBox { id: d.id, anchor: c, centre: t, half: turned(half, u) }));
                } else if far > r {
                    // from the edge of the text to the circle
                    let from = t - dir * gap;
                    if from.distance(c) > r {
                        items.push(line(vec![from, rim], Pen::Thin));
                        arrowhead(&mut items, spec.standard, rim, from);
                    }
                } else {
                    // from the centre out, broken where the text stands on it
                    if far > gap {
                        items.push(line(vec![c, t - dir * gap], Pen::Thin));
                    }
                    if r - far - gap > 3.0 {
                        items.push(line(vec![t + dir * gap, rim], Pen::Thin));
                        arrowhead(&mut items, spec.standard, rim, c);
                    } else {
                        // no room for the arrow inside
                        items.push(line(vec![rim, rim + dir * 6.0], Pen::Thin));
                        arrowhead(&mut items, spec.standard, rim, rim + dir);
                    }
                }
                text.write(&mut items, t, DVec2::X);
                DimBox { id: d.id, anchor: c, centre: t, half }
            } else {
                // seen at an angle or from the side, its long axis is still its true size
                let w = ax.project(axis).normalize_or(DVec2::X).perp();
                let w = if w.x < -1e-9 || (w.x.abs() <= 1e-9 && w.y < 0.0) { -w } else { w };
                let rim = |s: f64| v.to_sheet(mid + w * radius * s);
                straight(if *diameter { rim(-1.0) } else { c }, rim(1.0), w, false, text)
            }
        }
        DimShape::Arc { centre, axis, radius, ends, on } => {
            if axis.normalize_or_zero().dot(ax.eye).abs() < 1.0 - 1e-9 {
                return Err("the arc is not seen true in this view".into());
            }
            const TURN: f64 = std::f64::consts::TAU;
            let mid = ax.project(*centre);
            if v.broken(mid - *radius, mid + *radius) {
                return Err(BROKEN.into());
            }
            let c = at(*centre);
            let angle = |p: &DVec3| (at(*p) - c).to_angle();
            let mut start = angle(&ends[0]);
            let mut turn = (angle(&ends[1]) - start).rem_euclid(TURN);
            if (angle(on) - start).rem_euclid(TURN) > turn {
                start = angle(&ends[1]);
                turn = TURN - turn;
            }
            let length = radius * turn;
            if length < 1e-9 {
                return Err("the arc has no length".into());
            }
            let text = full("", length, false)?;
            let mut half = text.half();
            let r = radius * v.scale;
            let off = if d.offset == DVec2::ZERO { DVec2::from_angle(start + turn / 2.0) * (r + 10.0) } else { d.offset };
            let level = off.length().max(4.0);
            let t = c + off.normalize() * level;
            // an arc over the number, which says the length is along the curve
            let (a, b, all) = text.widths();
            let before = width(&d.prefix);
            let (x0, x1) = if text.stack.is_some() && matches!(d.tolerance, Some(Tolerance::Limits { .. })) { (a, a + b) } else { (before, before + width(&trim_to(length / unit_mm(&spec.unit).unwrap_or(1.0), spec.decimals))) };
            let m = t + DVec2::new((x0 + x1 - a - b - all) / 2.0, half.y - 0.4);
            let w = ((x1 - x0) / 2.0).min(3.5);
            items.push(line((0..=12).map(|i| f64::from(i) / 6.0 - 1.0).map(|s| m + DVec2::new(s * w, (1.0 - s * s) * 1.1)).collect(), Pen::Thin));
            half.y += 1.2;
            for s in [start, start + turn] {
                let ray = DVec2::from_angle(s);
                let way = (level - r).signum();
                if (level - r).abs() > 1.5 {
                    items.push(line(vec![c + ray * (r + way * 1.5), c + ray * (level + way * 2.0)], Pen::Thin));
                }
            }
            sweep(&mut items, spec.standard, c, start, turn, level, t, half);
            text.write(&mut items, t, DVec2::X);
            DimBox { id: d.id, anchor: c, centre: t, half }
        }
        DimShape::Chamfer { edge, base } => {
            if !(flat(&ax, edge[1] - edge[0]) && flat(&ax, base[1] - base[0])) {
                return Err("the chamfer is not seen true in this view".into());
            }
            if !v.keeps(ax.project(edge[0]), ax.project(edge[1])) {
                return Err(BROKEN.into());
            }
            let e = edge[1] - edge[0];
            let way = (base[1] - base[0]).normalize_or_zero();
            let (along, up) = (e.dot(way).abs(), e.cross(way).length());
            if up < 1e-9 || along < 1e-9 {
                return Err("a chamfer is measured from an edge it slants away from".into());
            }
            // the angle comes after the size and its tolerance
            let angle = pointed(spec, &trim_to(up.atan2(along).to_degrees(), spec.decimals));
            let d = Dim { suffix: format!(" × {angle}°{}", d.suffix), ..d.clone() };
            let text = Words::of(spec, &d, "", along, false, false)?;
            let half = text.half();
            let tip = (at(edge[0]) + at(edge[1])) / 2.0;
            let t = tip + d.offset;
            // level from the side of the text, then down to the chamfer
            let side = if d.offset.x < 0.0 { 1.0 } else { -1.0 };
            let mut leader = vec![tip];
            if d.offset.x.abs() > half.x + 4.0 {
                let out = t + DVec2::new(side * half.x, 0.0);
                leader = vec![out, out + DVec2::new(side * 3.0, 0.0), tip];
            } else if let Some(way) = d.offset.try_normalize().filter(|w| d.offset.length() > box_edge(half, *w) + 3.0) {
                leader = vec![t - way * box_edge(half, way), tip];
            }
            if let [.., from, _] = leader[..] {
                items.push(line(leader, Pen::Thin));
                arrowhead(&mut items, spec.standard, tip, from);
            }
            text.write(&mut items, t, DVec2::X);
            DimBox { id: d.id, anchor: tip, centre: t, half }
        }
        DimShape::Angle { a, b } => {
            if !(flat(&ax, a[1] - a[0]) && flat(&ax, b[1] - b[0])) {
                return Err("the angle is not seen true in this view".into());
            }
            if [a, b].iter().any(|l| !v.keeps(ax.project(l[0]), ax.project(l[1]))) {
                return Err(BROKEN.into());
            }
            let (pa, pb) = (a.map(at), b.map(at));
            let (da, db) = ((pa[1] - pa[0]).normalize_or_zero(), (pb[1] - pb[0]).normalize_or_zero());
            let det = da.perp_dot(db);
            if det.abs() < 1e-9 {
                return Err("the two lines are parallel".into());
            }
            let corner = pa[0] + da * ((pb[0] - pa[0]).perp_dot(db) / det);
            // the sector the text is in
            let off = if d.offset == DVec2::ZERO { (da + db).normalize_or(da) * 15.0 } else { d.offset };
            let (sa, sb) = ((off.perp_dot(db) / det).signum(), (da.perp_dot(off) / det).signum());
            let (ra, rb) = (da * sa, db * sb);
            let turn = ra.perp_dot(rb).atan2(ra.dot(rb));
            let radius = off.length().max(4.0);
            let text = Words::of(spec, d, "", turn.abs().to_degrees(), true, false)?;
            let half = text.half();
            let t = corner + off.normalize() * radius;
            for (pts, ray) in [(pa, ra), (pb, rb)] {
                let reach = pts.iter().map(|p| (*p - corner).dot(ray)).fold(0.0, f64::max);
                if reach < radius {
                    items.push(line(vec![corner + ray * (reach + if reach > 0.0 { 1.5 } else { 0.0 }), corner + ray * (radius + 2.0)], Pen::Thin));
                }
            }
            sweep(&mut items, spec.standard, corner, ra.to_angle(), turn, radius, t, half);
            text.write(&mut items, t, DVec2::X);
            DimBox { id: d.id, anchor: corner, centre: t, half }
        }
    };
    Ok((items, b))
}

/// The thin line with a zigzag where a view is broken, right across it.
fn break_line(items: &mut Vec<Item>, v: &Placed, i: usize, at: f64) {
    let j = 1 - i;
    let (lo, hi) = (v.at[j] - 1.5, v.at[j] + v.size[j] + 1.5);
    let m = (lo + hi) / 2.0;
    let pts = [(0.0, lo), (0.0, m - 2.0), (-1.5, m - 0.8), (1.5, m + 0.8), (0.0, m + 2.0), (0.0, hi)];
    items.push(line(pts.map(|(off, along)| if i == 0 { DVec2::new(at + off, along) } else { DVec2::new(along, at + off) }).to_vec(), Pen::Thin));
}

/// The line a section is cut along, with arrows the way it is looked at.
fn cut_line(items: &mut Vec<Item>, spec: &Spec, v: &Placed, s: &SectionDef) -> Result<(), String> {
    let [a, b] = s.line.map(|p| v.to_sheet(DVec2::from(p)));
    let d = (b - a).normalize_or_zero();
    // across the whole view, as the cut is
    let corners = [v.at, v.at + DVec2::new(v.size.x, 0.0), v.at + v.size, v.at + DVec2::new(0.0, v.size.y)];
    let along = corners.map(|c| (c - a).dot(d));
    let (s0, mut s1) = (along.iter().copied().fold(f64::INFINITY, f64::min) - 5.0, along.iter().copied().fold(f64::NEG_INFINITY, f64::max) + 5.0);
    if s.half {
        s1 = a.distance(b);
    }
    let eye = {
        let (ax, base) = (s.axes(spec)?, s.base(spec)?);
        [ax.eye, ax.fold.map_or(ax.eye, |f| f.eyes[1])].map(|e| base.project(e))
    };
    let [eye, eye2] = eye;
    // its letter with the middle at a point
    let high = spec.standard.letters();
    let letter = |at: DVec2| label_at(spec.standard, at - DVec2::new(0.0, high * 0.36), s.name.to_string());
    if s.uncut {
        // only an arrow, the way it is looked at
        let m = (a + b) / 2.0;
        items.push(line(vec![m + eye * 14.0, m + eye * 3.0], Pen::Visible));
        arrowhead_sized(items, m + eye * 3.0, m + eye * 14.0, 3.5, spec.standard.arrow());
        items.push(letter(m + eye * (15.75 + high / 2.0)));
        return Ok(());
    }
    let (p, mut q) = (a + d * s0, a + d * s1);
    let mut d2 = d;
    let mut corners_of = Vec::new();
    let mut dashes = |from: DVec2, d: DVec2, mut x: f64, to: f64| {
        while x < to {
            items.push(line(vec![from + d * x, from + d * (x + 8.0).min(to)], Pen::Thin));
            if x + 11.0 < to {
                items.push(line(vec![from + d * (x + 9.5), from + d * (x + 11.0)], Pen::Thin));
            }
            x += 12.5;
        }
    };
    if s.half {
        // it turns where it stops and comes out towards the eye, round the quarter cut away
        dashes(a, d, s0 + 6.0, s1);
        let out = corners.iter().map(|c| (c - q).dot(eye)).fold(0.0, f64::max) + 3.5;
        dashes(q, eye, 0.0, out - 6.0);
        let end = q + eye * out;
        items.push(line(vec![end, end - eye * 6.0], Pen::Visible));
        // its letter beside it, clear of an overall size below
        items.push(letter(end + d * (2.25 + high / 2.0)));
    } else {
        // along, and across at each step, with its corners marked
        let mut path = vec![p];
        let mut from = a;
        for s in &s.steps {
            let to = v.to_sheet(DVec2::from(*s));
            path.extend([from + d * (to - from).dot(d), to]);
            from = to;
        }
        if let Some(c) = s.bend {
            // on from the bend, out of the view as well
            path.push(b);
            d2 = (v.to_sheet(DVec2::from(c)) - b).normalize_or(d);
            s1 = corners.map(|c| (c - b).dot(d2)).into_iter().fold(0.0, f64::max) + 5.0;
            q = b + d2 * s1;
        } else {
            q = from + d * (s1 - (from - a).dot(d));
        }
        path.push(q);
        let last = path.len() - 2;
        for (i, w) in path.windows(2).enumerate() {
            let (long, u) = (w[0].distance(w[1]), (w[1] - w[0]).normalize_or_zero());
            let tick = |end: bool| if end { 6.0 } else { (long / 3.0).min(3.0) };
            let (t0, t1) = (tick(i == 0), tick(i == last));
            dashes(w[0], u, t0, long - t1);
            if i > 0 {
                corners_of.push(line(vec![w[0], w[0] + u * t0], Pen::Visible));
            }
            if i < last {
                corners_of.push(line(vec![w[1], w[1] - u * t1], Pen::Visible));
            }
        }
    }
    items.append(&mut corners_of);
    for (end, inward, eye) in [(p, d, eye), (q, -d2, eye2)].into_iter().take(if s.half { 1 } else { 2 }) {
        items.push(line(vec![end, end + inward * 6.0], Pen::Visible));
        let tip = end - eye * 9.0;
        items.push(line(vec![end, tip], Pen::Thin));
        arrowhead_sized(items, tip, end, 3.5, spec.standard.arrow());
        items.push(letter(end + eye * (2.25 + high / 2.0)));
    }
    Ok(())
}

/// The whole sheet: frame, views, parts list, annotations and dimensions. A dimension or symbol
/// that cannot be drawn is left out and returned with why.
pub fn compose(views: &[ViewData], spec: &Spec) -> Result<(Page, Vec<(Part, String)>), String> {
    let size = spec.size();
    let ways = Tables::ways(spec);
    // a sheet with the parts list and nothing else
    if spec.list_alone && spec.parts.is_empty() {
        return Err("there is nothing in the parts list for this sheet".into());
    }
    let first = *ways.first().ok_or_else(|| format!("{} parts and {} revisions do not fit on this sheet: take a larger one", spec.parts.len(), spec.revisions.len()))?;
    // short tables stand as they always have; longer ones where the views come out largest
    let ways = if Tables::short(spec) { vec![first] } else { ways };
    let fits = |k: f64| -> Result<Option<(Tables, Vec<Placed>)>, String> {
        for t in &ways {
            if let Some(p) = place(views, spec, t, k, true)? {
                return Ok(Some((*t, p)));
            }
        }
        Ok(None)
    };
    let (k, (tables, placed)) = match spec.scale {
        _ if spec.list_alone => (1.0, (first, vec![])),
        Some(k) if k > 0.0 && k.is_finite() => (k, match fits(k)? {
            Some(f) => f,
            None => (first, place(views, spec, &first, k, false)?.unwrap_or_default()),
        }),
        Some(_) => return Err("the scale must be positive".into()),
        None => {
            let mut found = None;
            for k in SCALES {
                if let Some(f) = fits(k)? {
                    found = Some((k, f));
                    break;
                }
            }
            match found {
                Some(f) => f,
                None if ways.len() > 1 || !Tables::short(spec) => return Err(format!("{} parts and {} revisions leave no room for the views: take a larger sheet", spec.parts.len(), spec.revisions.len())),
                None => {
                    let k = SCALES[SCALES.len() - 1];
                    (k, (first, place(views, spec, &first, k, false)?.unwrap_or_default()))
                }
            }
        }
    };
    let mut items = frame(spec, k, &tables);
    let high = spec.standard.letters();
    let room = if spec.dimensions { 15.0 } else { 0.0 };
    let mut faults = Vec::new();
    for v in &placed {
        // a detail shows what its own view does, inside the circle
        let round = if let ViewKind::Detail(n) = v.kind { spec.details.iter().find(|d| d.name == n) } else { None };
        let Some(data) = views.iter().find(|x| x.kind == round.map_or(v.kind, |d| d.of)) else { continue };
        let base = round.map_or(v.kind, |d| d.of);
        let mut draw = |pts: &[DVec2], pen: Pen| {
            let runs = match round {
                Some(d) => clip(pts, DVec2::from(d.at), d.radius),
                None => v.pieces(pts),
            };
            items.extend(runs.into_iter().map(|r| line(r.into_iter().map(|p| v.to_sheet(p)).collect(), pen)));
        };
        // where a half section stops there is no edge, only a centre line
        let section = if let ViewKind::Section(n) = base { spec.sections.iter().find(|s| s.name == n) } else { None };
        let split = section.map(|s| s.split(spec)).transpose()?.flatten().map(|s| s.0);
        // along the line: across the view, or up it
        let along = usize::from(section.is_some_and(|s| s.upright()));
        let there = |p: &DVec2| split.is_some_and(|x| (p[along] - x).abs() < 1e-5);
        // nor where an offset section steps: there is not even a line
        let mut steps = section.filter(|s| !s.steps.is_empty()).map(|s| s.bands(spec)).transpose()?.unwrap_or_default();
        steps.pop();
        let stepped = |c: &ViewCurve| steps.iter().any(|b| c.points.iter().all(|p| (p[along] - b.1).abs() < 1e-5));
        for c in data.curves.iter().filter(|c| !c.points.iter().all(there) && !stepped(c)) {
            // hidden lines only where they help
            if c.hidden && (!spec.show_hidden || base.is_pictorial() || spec.cuts(base)) {
                continue;
            }
            draw(&c.points, if c.hidden { Pen::Hidden } else { Pen::Visible });
        }
        for (i, loops) in data.cut.iter().enumerate() {
            // neighbouring parts get different hatching
            let angle = [45.0f64, 135.0, 30.0, 120.0, 60.0, 150.0][i % 6].to_radians();
            for h in hatch(loops, angle, HATCH / v.scale) {
                draw(&h, Pen::Thin);
            }
        }
        let mut centres = Vec::new();
        if spec.centres && !base.is_pictorial() {
            let shown: Vec<&ViewCurve> = data.curves.iter().filter(|c| !c.hidden || (spec.show_hidden && !spec.cuts(base))).collect();
            let ax = axes(spec, base)?;
            // round a bend no ring of holes is one circle
            let around = if spec.bolt_circles && ax.fold.is_none() { rings(&spec.rounds, &ax, &shown) } else { vec![] };
            centres = match ax.fold {
                Some(f) => folded_centre_lines(&spec.rounds, &ax, &f, &shown, v.scale),
                None => centre_lines(&spec.rounds, &ax, &shown, v.scale, &around),
            };
            for g in &around {
                for dash in chain_circle(g.centre, g.radius, v.scale) {
                    draw(&dash, Pen::Centre);
                }
                // its middle, where nothing else marks it
                let marked = |[a, b]: &[DVec2; 2]| (*b - *a).normalize().perp_dot(g.centre - *a).abs() < 1e-6 && (g.centre - *a).dot(*b - *a) > 0.0 && (g.centre - *b).dot(*a - *b) > 0.0;
                if !centres.iter().any(marked) {
                    let l = PAST / v.scale;
                    centres.extend([DVec2::X, DVec2::Y].map(|d| [g.centre - d * l, g.centre + d * l]));
                }
            }
        }
        if let Some(x) = split {
            centres.retain(|l| !l.iter().all(there));
            let (lo, hi) = data.curves.iter().flat_map(|c| &c.points).fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p[1 - along]), m.1.max(p[1 - along])));
            centres.push([lo - PAST / v.scale, hi + PAST / v.scale].map(|y| if along == 0 { DVec2::new(x, y) } else { DVec2::new(y, x) }));
        }
        for [a, b] in centres {
            let runs = match round {
                Some(d) => clip(&[a, b], DVec2::from(d.at), d.radius),
                None => v.pieces(&[a, b]),
            };
            for r in runs.iter().filter(|r| r.len() > 1) {
                items.extend(chain(v.to_sheet(r[0]), v.to_sheet(r[r.len() - 1])).into_iter().map(|w| line(w.to_vec(), Pen::Centre)));
            }
        }
        for i in 0..2 {
            for [a, _] in v.cuts(i) {
                for past in [0.0, BREAK] {
                    break_line(&mut items, v, i, v.at[i] + (v.fold(i, a) - v.lo[i]) * v.scale + past);
                }
            }
        }
        if round.is_some() {
            items.push(line(circle(v.centre(), v.size.x / 2.0, 0.0, std::f64::consts::TAU, 72), Pen::Thin));
        }
        // under the overall sizes, or the balloons, where there are any
        let bare = match v.kind {
            ViewKind::Section(_) | ViewKind::Detail(_) => true,
            ViewKind::Iso | ViewKind::Named(_) => !spec.balloons.iter().any(|b| b.view == v.kind),
            _ => false,
        };
        let drop = if bare { 0.0 } else { room };
        let name = caption(spec, v.kind, v.scale, k);
        let low = reach(spec, v, &name, drop + 3.5 + high)?.2;
        items.push(label_at(spec.standard, v.at + DVec2::new(v.size.x / 2.0, -low), name));
        if has_overall(spec, v.kind) {
            let off = overall_at(spec, v)?;
            overall(&mut items, spec, v, off.y, true)?;
            overall(&mut items, spec, v, off.x, false)?;
        }
        items.extend(cut_marks(spec, v)?);
        for d in spec.details.iter().filter(|d| d.of == v.kind) {
            let (c, r) = (v.to_sheet(DVec2::from(d.at)), d.radius * v.scale);
            items.push(line(circle(c, r, 0.0, std::f64::consts::TAU, 72), Pen::Thin));
            let out = DVec2::new(1.0, 1.0).normalize();
            items.push(label_at(spec.standard, c + out * (r + 1.75 + high / 2.0) - DVec2::new(0.0, high * 0.36), d.name.to_string()));
        }
    }
    let balloons = draw_balloons(&mut items, spec, &tables, &placed)?;
    for a in &spec.annotations {
        let Some(v) = placed.iter().find(|v| v.kind == a.view) else {
            if matches!(a.view, ViewKind::Section(_) | ViewKind::Detail(_) | ViewKind::Named(_)) || spec.omit.contains(&a.view) {
                continue;
            }
            return Err(format!("the {} view is empty: nothing to annotate", a.view.label()));
        };
        let at = v.to_sheet(axes(spec, a.view)?.see(a.at));
        let off = if a.offset == [0.0, 0.0] { DVec2::new(12.0, 12.0) } else { DVec2::from(a.offset) };
        annotate(&mut items, spec.standard, at, at + off, off.x < 0.0, &a.kind);
    }
    let mut dims = Vec::new();
    for d in &spec.dims {
        let Some(v) = placed.iter().find(|v| v.kind == d.view) else {
            faults.push((Part::Dim(d.id), "its view is not on the sheet".into()));
            continue;
        };
        match dimension(spec, v, d) {
            Ok((i, b)) => {
                items.extend(i);
                dims.push(b);
            }
            Err(e) => faults.push((Part::Dim(d.id), e)),
        }
    }
    let mut marks = Vec::new();
    for m in &spec.marks {
        let tip = match m.at {
            None => None,
            Some((kind, p)) => match placed.iter().find(|v| v.kind == kind) {
                Some(v) => Some(v.to_sheet(axes(spec, kind)?.see(p))),
                None => {
                    faults.push((Part::Mark(m.id), "its view is not on the sheet".into()));
                    continue;
                }
            },
        };
        if m.kind == AnnotationKind::Holes
            && let (Some((kind, p)), Some(tip)) = (m.at, tip)
        {
            let v = placed.iter().find(|v| v.kind == kind).expect("found above");
            let curves = views.iter().find(|x| x.kind == kind).map_or(&[][..], |x| &x.curves);
            match hole_rows(spec, v, curves, p).and_then(|(rows, names)| Ok((mark(spec.standard, None, m.id, tip + m.offset, &AnnotationKind::Table { rows })?, names))) {
                Ok(((i, b), names)) => {
                    items.extend(i);
                    marks.push(DimBox { anchor: tip, ..b });
                    items.extend(names.into_iter().map(|(at, text)| Item::Text { at, height: 2.5, text, anchor: Anchor::Start, turn: 0.0 }));
                    // what is measured from
                    items.push(line(circle(tip, 1.2, 0.0, std::f64::consts::TAU, 16), Pen::Thin));
                    items.push(Item::Text { at: tip + DVec2::new(-1.6, -3.6), height: 2.5, text: if spec.comma { "0; 0" } else { "0,0" }.into(), anchor: Anchor::End, turn: 0.0 });
                }
                Err(e) => faults.push((Part::Mark(m.id), e)),
            }
            continue;
        }
        match mark(spec.standard, tip, m.id, m.offset, &m.kind) {
            Ok((i, b)) => {
                items.extend(i);
                marks.push(b);
            }
            Err(e) => faults.push((Part::Mark(m.id), e)),
        }
    }
    conform(&mut items, spec.standard);
    Ok((Page { size, scale: k, standard: spec.standard, items, views: placed, dims, marks, balloons }, faults))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cutting lines stay 1 mm inside the frame, and off the names of views and one another.
    #[test]
    fn views_leave_room_for_cutting_lines() {
        let cut = |name, of, line: [[f64; 2]; 2]| SectionDef { name, of, line, flip: false, half: false, uncut: false, steps: vec![], bend: None };
        let box_of = |w, d, h| -> Vec<ViewData> {
            [(ViewKind::Front, w, h), (ViewKind::Top, w, d), (ViewKind::Right, d, h), (ViewKind::Section('A'), w, h), (ViewKind::Section('B'), d, h)].map(|(kind, x, y)| ViewData { kind, curves: rect(x, y), cut: vec![] }).to_vec()
        };
        let mut wrong = Vec::new();
        for (w, d, h) in [(80.0, 80.0, 20.0), (60.0, 40.0, 20.0), (150.0, 30.0, 90.0)] {
            for of in [ViewKind::Top, ViewKind::Front] {
                let tall = if of == ViewKind::Top { d } else { h };
                for (sheet, portrait) in [(SheetSize::A4, false), (SheetSize::A4, true), (SheetSize::A3, false)] {
                    for projection in [Projection::ThirdAngle, Projection::FirstAngle] {
                        for (standard, dimensions) in [(Standard::Plain, false), (Standard::Plain, true), (Standard::Asme, false), (Standard::Asme, true)] {
                            let sections = vec![cut('A', of, [[0.0, tall / 2.0], [w, tall / 2.0]]), cut('B', of, [[w / 2.0, 0.0], [w / 2.0, tall]])];
                            let spec = Spec { sheet, portrait, projection, standard, dimensions, sections, ..Default::default() };
                            let (page, _) = compose(&box_of(w, d, h), &spec).unwrap();
                            let what = format!("{w} x {d} x {h} on {of:?}, {sheet:?} portrait {portrait}, {projection:?}, {standard:?}, sizes {dimensions}");
                            let mut marks = Vec::new();
                            let v = page.views.iter().find(|v| v.kind == of).unwrap();
                            for s in &spec.sections {
                                cut_line(&mut marks, &spec, v, s).unwrap();
                            }
                            let (lo, hi) = (DVec2::splat(MARGIN + 0.99), spec.size() - MARGIN - 0.99);
                            if marks.iter().map(boxed).any(|(a, b)| a.cmplt(lo).any() || b.cmpgt(hi).any()) {
                                wrong.push(format!("on the frame: {what}"));
                            }
                            let names: Vec<_> = page.items.iter().filter(|i| matches!(i, Item::Text { text, .. } if text.len() > 2 && page.views.iter().any(|v| spec.title_of(v.kind) == *text))).map(boxed).collect();
                            assert_eq!(names.len(), 5);
                            // the figures and lines of the overall sizes, but not the lines out to them
                            let sizes: Vec<Rect> = if dimensions {
                                let mut all = Vec::new();
                                let at = |i: &Item, k: usize| matches!(i, Item::Line { pts, pen: Pen::Thin } if pts.len() == 2 && (pts[0][k] - pts[1][k]).abs() < 1e-9 && ((pts[0][1 - k] - v.at[1 - k]).abs() < 1e-9 && (pts[1][1 - k] - v.at[1 - k] - v.size[1 - k]).abs() < 1e-9) && pts[0][k] < v.at[k] - 7.0);
                                for (k, value) in [(1, w), (0, tall)] {
                                    let l = page.items.iter().position(|i| at(i, k)).expect("an overall size");
                                    all.extend(page.items[l..l + 4].iter().map(boxed));
                                    assert!(matches!(&page.items[l + 3], Item::Text { text, .. } if *text == trim_to(value, 3)));
                                }
                                all
                            } else {
                                vec![]
                            };
                            if marks.iter().map(boxed).any(|m| sizes.iter().any(|n| overlap(&m, n))) {
                                wrong.push(format!("on an overall size: {what}"));
                            }
                            if sizes.iter().any(|s| names.iter().any(|n| overlap(s, n)) || s.0.cmplt(lo).any()) {
                                wrong.push(format!("an overall size on a name or the frame: {what}"));
                            }
                            if marks.iter().map(boxed).any(|m| names.iter().any(|n| overlap(&m, n))) {
                                wrong.push(format!("on a name: {what}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// ISO 129-1:2018 5.3 and ISO 129:1985 4.4.2 b).
    #[test]
    fn a_short_iso_size_has_its_value_past_its_end() {
        // "20.25" is 5 x 2.1 = 10.5 mm long
        let size = |standard, len: f64| {
            let mut i = Vec::new();
            crate::dimension(&mut i, standard, DVec2::new(100.0, 50.0), DVec2::new(100.0, 50.0 + len), -8.0, "20.25".into(), false);
            let [_, _, Item::Line { pts, .. }, Item::Fill { pts: low }, Item::Fill { pts: high }, Item::Text { at, .. }] = &i[..] else { panic!("{i:?}") };
            assert!(pts.iter().chain(low.iter().take(1)).all(|p| (p.x - 92.0).abs() < 1e-9));
            [pts[0].y, pts[1].y, low[0].y, low[1].y, high[0].y, high[1].y, at.y].map(|y| y - 50.0)
        };
        let near = |a: [f64; 7], b: [f64; 7]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9), "{a:?} {b:?}");
        // room for it: 12.5 is just enough
        near(size(Standard::Iso, 12.5), [0.0, 12.5, 0.0, 3.0, 12.5, 9.5, 6.25]);
        // the line runs on 1.5 and the value's length, the arrowheads stay between
        near(size(Standard::Iso, 8.0), [0.0, 20.0, 0.0, 3.0, 8.0, 5.0, 14.75]);
        // no room for the arrowheads either
        near(size(Standard::Iso, 5.0), [-6.0, 19.5, 0.0, -3.0, 5.0, 8.0, 14.25]);
        // the others stay as they were
        near(size(Standard::Plain, 5.0), [0.0, 5.0, 0.0, 3.0, 5.0, 2.0, 2.5]);
    }

    /// Names wider than their view stay off everything else, and on ISO sheets the value of a
    /// short overall size off its own lines and arrowheads.
    #[test]
    fn wide_names_and_short_sizes_have_room() {
        let cut = |name, line: [[f64; 2]; 2]| SectionDef { name, of: ViewKind::Top, line, flip: false, half: false, uncut: false, steps: vec![], bend: None };
        let mut wrong = Vec::new();
        for (w, d, h) in [(80.5, 80.0, 20.25), (60.25, 40.0, 5.125), (12.375, 60.0, 8.25), (150.0, 30.5, 90.0)] {
            let views: Vec<ViewData> = [(ViewKind::Front, w, h), (ViewKind::Top, w, d), (ViewKind::Right, d, h), (ViewKind::Section('A'), w, h), (ViewKind::Section('B'), h, d)].map(|(kind, x, y)| ViewData { kind, curves: rect(x, y), cut: vec![] }).to_vec();
            for (sheet, portrait) in [(SheetSize::A4, false), (SheetSize::A4, true), (SheetSize::A3, false)] {
                for projection in [Projection::ThirdAngle, Projection::FirstAngle] {
                    for standard in [Standard::Plain, Standard::Iso, Standard::Asme] {
                        let sections = vec![cut('A', [[0.0, d / 2.0], [w, d / 2.0]]), cut('B', [[w / 2.0, 0.0], [w / 2.0, d]])];
                        let spec = Spec { sheet, portrait, projection, standard, sections, dimensions: true, ..Default::default() };
                        let (page, _) = compose(&views, &spec).unwrap();
                        let what = format!("{w} x {d} x {h}, {sheet:?} portrait {portrait}, {projection:?}, {standard:?}, 1:{}", 1.0 / page.scale);
                        let frame = (DVec2::splat(MARGIN), spec.size() - MARGIN);
                        let names: Vec<(ViewKind, Rect)> = page.views.iter().map(|v| {
                            let own: Vec<_> = page.items.iter().filter(|i| matches!(i, Item::Text { text, .. } if *text == spec.title_of(v.kind))).map(boxed).collect();
                            assert_eq!(own.len(), 1, "{what}");
                            (v.kind, own[0])
                        }).collect();
                        let mut say = |bad: bool, t: &str| if bad { wrong.push(format!("{t}: {what}")) };
                        for (n, (kind, a)) in names.iter().enumerate() {
                            say(names[n + 1..].iter().any(|b| overlap(a, &b.1)), "a name on a name");
                            say(page.views.iter().any(|v| v.kind != *kind && overlap(a, &(v.at, v.at + v.size))), "a name on a view");
                            say(a.0.cmplt(frame.0).any() || a.1.cmpgt(frame.1).any(), "a name on the frame");
                        }
                        for v in page.views.iter().filter(|v| has_overall(&spec, v.kind)) {
                            let off = overall_at(&spec, v).unwrap();
                            for (off, across) in [(off.y, true), (off.x, false)] {
                                let mut size = Vec::new();
                                overall(&mut size, &spec, v, off, across).unwrap();
                                assert!(size.iter().all(|i| page.items.contains(i)), "{what}");
                                let value = boxed(size.last().unwrap());
                                say(size.iter().map(boxed).any(|s| names.iter().any(|n| overlap(&s, &n.1))), "a name on a size");
                                say(standard == Standard::Iso && size[..size.len() - 1].iter().map(boxed).any(|s| overlap(&s, &value)), "a value on its own lines");
                                say(page.views.iter().any(|v| overlap(&value, &(v.at, v.at + v.size))), "a value on a view");
                                say(value.0.cmplt(frame.0).any() || value.1.cmpgt(frame.1).any(), "a value on the frame");
                            }
                        }
                    }
                }
            }
        }
        let count = |t: &str| wrong.iter().filter(|w| w.starts_with(t)).count();
        let kinds = ["a name on a name", "a name on a view", "a name on the frame", "a name on a size", "a value on its own lines", "a value on a view", "a value on the frame"];
        assert!(wrong.is_empty(), "{:?}\n{}", kinds.map(|k| (k, count(k))), wrong.join("\n"));
    }

    /// A decimal comma stands in every number the sheet works out, and in nothing typed.
    #[test]
    fn a_decimal_comma_is_a_choice() {
        let lin = |id, tolerance| Dim { id, view: ViewKind::Front, shape: DimShape::Linear { a: DVec3::ZERO, b: DVec3::new(12.5, 0.0, 0.0), dir: DimDir::Horizontal, jog: false }, offset: DVec2::new(0.0, 30.0 + 10.0 * id as f64), prefix: "v1.2 ".into(), suffix: String::new(), tolerance, label: None };
        let mut thread = Dim { prefix: "4x ".into(), ..lin(3, None) };
        thread.label = Some("M3x0.5".into());
        let part = PartRow { item: 1, name: "Pin 2.5".into(), material: "S1.4".into(), qty: 1, mass_g: Some(7.25), about: false, properties: vec![] };
        let mut spec = Spec {
            scale: Some(0.4),
            dims: vec![lin(0, None), lin(1, Some(Tolerance::Deviations { upper: 0.25, lower: 0.0 })), lin(2, Some(Tolerance::Limits { upper: 0.1, lower: -0.1 })), thread],
            general: "±0.1".into(),
            parts: vec![part],
            details: vec![DetailDef { name: 'D', of: ViewKind::Front, at: [5.0, 5.0], radius: 3.0, factor: 1.0 }],
            ..Default::default()
        };
        let views: Vec<_> = block().into_iter().chain([ViewData { kind: ViewKind::Detail('D'), curves: vec![], cut: vec![] }]).collect();
        let mut all = |comma| -> Vec<String> {
            spec.comma = comma;
            compose(&views, &spec).unwrap().0.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect()
        };
        let (points, commas) = (all(false), all(true));
        for (a, b) in [("v1.2 12.5", "v1.2 12,5"), ("+0.25", "+0,25"), ("12.6", "12,6"), ("12.4", "12,4"), ("4x M3x0.5", "4x M3x0,5"), ("7.2", "7,2"), ("SCALE 1:2.5", "SCALE 1:2,5")] {
            assert!(points.iter().any(|t| t == a) && commas.iter().any(|t| t == b) && !commas.iter().any(|t| t == a), "{a} {b}: {points:?} {commas:?}");
        }
        assert!(["Pin 2.5", "S1.4", "TOLERANCES ±0.1", "0"].iter().all(|t| commas.iter().any(|x| x == t)), "{commas:?}");
        // off for every standard, and not written where it is off
        assert!([Standard::Plain, Standard::Iso, Standard::Asme].iter().all(|s| !Spec { standard: *s, ..Default::default() }.comma));
        assert!(!serde_json::to_string(&Spec::default()).unwrap().contains("comma"));
    }

    /// A revision's letter stands in a circle where it was put: on the sheet, or as far from
    /// an edge or corner as it was dragged, and without a leader.
    #[test]
    fn a_revision_is_marked_beside_what_changed() {
        let kind = |rev: &str| AnnotationKind::Revision { rev: rev.into() };
        for (tip, at) in [(None, DVec2::new(100.0, 50.0)), (Some(DVec2::new(90.0, 45.0)), DVec2::new(100.0, 50.0))] {
            let (items, b) = mark(Standard::Plain, tip, 3, at - tip.unwrap_or(DVec2::ZERO), &kind("B")).unwrap();
            let [Item::Line { pts, pen: Pen::Thin }, Item::Text { text, at: t, height, anchor: Anchor::Middle, .. }] = &items[..] else { panic!("{items:?}") };
            assert!(pts.iter().all(|p| (p.distance(at) - 3.5).abs() < 1e-9) && pts[0].distance(*pts.last().unwrap()) < 1e-9);
            assert!(text == "B" && t.distance(at - DVec2::new(0.0, 1.26)) < 1e-9 && *height == 3.5);
            assert!(b.id == 3 && b.centre.distance(at) < 0.1);
        }
        // four letters: 4 x 2.1 = 8.4 wide, so 4.2 and 1 mm more to the circle
        let (items, _) = mark(Standard::Plain, None, 0, DVec2::ZERO, &kind("AB12")).unwrap();
        assert!(matches!(&items[0], Item::Line { pts, .. } if (pts[0].length() - 5.2).abs() < 1e-9));
        // in every way out
        let spec = Spec { marks: vec![Mark { id: 0, at: None, offset: DVec2::new(100.0, 200.0), kind: kind("Q") }], ..Default::default() };
        let (page, faults) = compose(&block(), &spec).unwrap();
        assert!(faults.is_empty() && crate::to_svg(&page).contains(">Q<") && crate::to_dxf(&page).contains("\nQ\n"));
    }

    /// Chosen columns stand in their order, as wide together as the title block.
    #[test]
    fn a_parts_list_has_the_columns_chosen() {
        let own = |p: &[(&str, &str)]| p.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let part = PartRow { item: 7, name: "Pin".into(), material: "Steel".into(), qty: 3, mass_g: Some(2.5), about: false, properties: own(&[("Material", "1.4301"), ("Vendor", "ACME")]) };
        let mut spec = Spec { parts: vec![part], ..Default::default() };
        // the words of a row of the table, from the left
        let row = |spec: &Spec, n: usize| -> Vec<(String, f64)> {
            let page = compose(&block(), spec).unwrap().0;
            let y = MARGIN + title_h(spec) + ROW * n as f64 + 1.8;
            let mut all: Vec<(String, f64)> = page.items.iter().filter_map(|i| if let Item::Text { at, text, .. } = i { ((at.y - y).abs() < 1e-9 && at.x > 240.0).then(|| (text.clone(), at.x)) } else { None }).collect();
            all.sort_by(|a, b| a.1.total_cmp(&b.1));
            all
        };
        let words = |r: &[(String, f64)]| r.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
        assert_eq!(words(&row(&spec, 0)), ["ITEM", "NAME", "MATERIAL", "MATERIAL", "VENDOR", "QTY", "MASS g"]);
        // A3: the table begins at 420 - 10 - 170 = 240. The figures take 11 and 22, so 137 is
        // shared 1 : 1.5 : 1, 39.142857 a share
        spec.columns = vec![Column::Quantity, Column::Property("VENDOR".into()), Column::Name, Column::Mass, Column::Property("Colour".into())];
        let (head, body) = (row(&spec, 0), row(&spec, 1));
        assert_eq!(words(&head), ["QTY", "VENDOR", "NAME", "MASS g", "COLOUR"]);
        assert_eq!(words(&body), ["3", "ACME", "Pin", "2.5", ""]);
        let share = 137.0 / 3.5;
        for (x, at) in head.iter().zip([0.0, 11.0, 11.0 + share, 11.0 + 2.5 * share, 33.0 + 2.5 * share]) {
            assert!((x.1 - 241.5 - at).abs() < 1e-9, "{head:?}");
        }
        // figures alone fill the width as 11 : 22
        spec.columns = vec![Column::Item, Column::Mass];
        assert!((row(&spec, 0)[1].1 - 241.5 - 170.0 / 3.0).abs() < 1e-9);
        // saved, and nothing written where nothing was chosen
        let back: Spec = serde_json::from_str(&serde_json::to_string(&spec).unwrap()).unwrap();
        assert_eq!(back.columns, spec.columns);
        assert!(!serde_json::to_string(&Spec::default()).unwrap().contains("columns"));
        assert!(Column::Property("Vendor".into()).same(&Column::Property("vendor".into())) && !Column::Property("Material".into()).same(&Column::Material));
    }

    /// A list alone on its sheet: as many rows as fit by hand, its heading on top, the columns
    /// from the left, clear of the title block and the revisions.
    #[test]
    fn a_parts_list_stands_alone() {
        let part = |i: usize| PartRow { item: i as u32, name: format!("Part {i}"), material: "Steel".into(), qty: 1, mass_g: None, about: false, properties: vec![] };
        let rev = |i: usize| Revision { rev: format!("R{i}"), what: format!("Change {i}"), date: String::new(), by: String::new() };
        let sheet = |size, portrait, revs| Spec { sheet: size, portrait, revisions: (1..=revs).map(rev).collect(), list_alone: true, ..Default::default() };
        // above the title block, which ends at 42, and 10 under the edge there are 158 mm on an
        // A4 sheet: 26 rows, one of them the heading; upright and on A3 245 mm, 40 rows; A3 is
        // wide enough for two columns of 170; a revision and its heading take 12 mm
        for (size, portrait, revs, most) in [(SheetSize::A4, false, 0, 25), (SheetSize::A4, true, 0, 39), (SheetSize::A3, false, 0, 78), (SheetSize::A4, false, 1, 23), (SheetSize::A4, false, 40, 0)] {
            let mut spec = sheet(size, portrait, revs);
            assert_eq!((crate::rows_alone(&spec, 500), crate::rows_alone(&spec, 7)), (most, most.min(7)), "{size:?} {portrait} {revs}");
            for n in [1, most / 2, most].into_iter().filter(|n| (1..=most).contains(n)) {
                spec.parts = (1..=n).map(part).collect();
                let (page, faults) = compose(&[], &spec).unwrap();
                assert!(page.views.is_empty() && faults.is_empty());
                let at = |t: &str| {
                    let all: Vec<Rect> = page.items.iter().filter(|i| matches!(i, Item::Text { text, .. } if text == t)).map(boxed).collect();
                    assert!(all.len() == 1 || t == "ITEM", "{t} {} times", all.len());
                    all[0]
                };
                assert!(page.items.iter().map(boxed).all(|b| b.0.cmpge(DVec2::splat(MARGIN - 1e-6)).all() && b.1.cmple(spec.size() - MARGIN + 1e-6).all()));
                let (head, first) = (at("ITEM"), at("Part 1"));
                assert!(head.0.y > first.0.y && head.0.x < MARGIN + 3.0);
                let title = at("PARTS LIST");
                for i in 1..=n {
                    let b = at(&format!("Part {i}"));
                    assert!(b.0.y > 42.0 && b.0.y > title.1.y);
                    if revs > 0 { assert!(b.1.y < at("Change 1").0.y) }
                    if i > 1 && i <= n.div_ceil(if n > 39 { 2 } else { 1 }) {
                        assert!((at(&format!("Part {}", i - 1)).0.y - b.0.y - 6.0).abs() < 1e-9);
                    }
                }
            }
            spec.parts = (1..=most + 1).map(part).collect();
            assert!(compose(&[], &spec).is_err());
        }
        assert!(compose(&[], &sheet(SheetSize::A4, false, 0)).unwrap_err().contains("nothing in the parts list"));
    }

    /// Long lists go on in columns to the left, inside the frame and clear of the views, or
    /// the sheet is refused; none of the rows is lost.
    #[test]
    fn long_lists_go_on_in_columns() {
        let part = |i: usize| PartRow { item: i as u32, name: format!("Part {i}"), material: "Steel".into(), qty: 1, mass_g: None, about: false, properties: vec![] };
        let rev = |i: usize| Revision { rev: format!("R{i}"), what: format!("Change {i}"), date: String::new(), by: String::new() };
        let sheet = |size, portrait, parts, revs| Spec { sheet: size, portrait, parts: (1..=parts).map(part).collect(), revisions: (1..=revs).map(rev).collect(), ..Default::default() };
        let box_of = |t: &str, page: &Page| page.items.iter().filter(|i| matches!(i, Item::Text { text, .. } if text == t)).map(boxed).collect::<Vec<_>>();
        // A3, 40 parts: one column would be 42 + 41 × 6 = 288 mm high, 1 mm over the frame, so
        // two of 20 rows; the second begins 170 mm further left, on the same height
        let page = compose(&block(), &sheet(SheetSize::A3, false, 40, 0)).unwrap().0;
        let (one, next) = (box_of("Part 1", &page), box_of("Part 21", &page));
        assert!((one[0].0.x - next[0].0.x - 170.0).abs() < 1e-9 && (one[0].0.y - next[0].0.y).abs() < 1e-9);
        assert_eq!(box_of("ITEM", &page).len(), 2);
        // 39 parts: 282 mm, one column
        let page = compose(&block(), &sheet(SheetSize::A3, false, 39, 0));
        assert!(page.is_ok_and(|p| (1..=2).contains(&box_of("ITEM", &p.0).len())));
        let (mut drawn, mut refused) = (0, 0);
        for size in [SheetSize::A4, SheetSize::A3, SheetSize::A2, SheetSize::A1] {
            for portrait in [false, true] {
                for (parts, revs) in [(12, 0), (30, 0), (35, 4), (60, 0), (0, 50), (25, 25), (100, 10), (200, 0)] {
                    let spec = sheet(size, portrait, parts, revs);
                    let what = format!("{size:?} portrait {portrait}, {parts} parts, {revs} revisions");
                    let page = match compose(&block(), &spec) {
                        Ok(p) => p.0,
                        Err(e) => {
                            assert!(e.contains("take a larger"), "{what}: {e}");
                            refused += 1;
                            continue;
                        }
                    };
                    drawn += 1;
                    for i in (1..=parts).map(|i| format!("Part {i}")).chain((1..=revs).map(|i| format!("Change {i}"))) {
                        assert_eq!(box_of(&i, &page).len(), 1, "{what}: {i}");
                    }
                    for b in page.items.iter().map(boxed) {
                        assert!(b.0.cmpge(DVec2::splat(MARGIN - 1e-6)).all() && b.1.cmple(spec.size() - MARGIN + 1e-6).all(), "{what}: {b:?}");
                    }
                    // rows with their words, and the views with their names
                    let rows: Vec<Rect> = page.items.iter().filter(|i| matches!(i, Item::Text { text, .. } if ["Part ", "Change ", "Steel", "ITEM", "MASS", "DESC", "BY"].iter().any(|s| text.starts_with(s)))).map(boxed).collect();
                    for (n, v) in page.views.iter().enumerate() {
                        let own = (v.at, v.at + v.size);
                        assert!(!rows.iter().any(|r| overlap(r, &own)), "{what}: a view on a list");
                        assert!(!page.views[n + 1..].iter().any(|w| overlap(&own, &(w.at, w.at + w.size))), "{what}: views on each other");
                        assert!(box_of(&spec.title_of(v.kind), &page).iter().all(|t| !rows.iter().any(|r| overlap(r, t))), "{what}: a name on a list");
                    }
                    assert!(rows.iter().enumerate().all(|(n, a)| !rows[n + 1..].iter().any(|b| overlap(a, b))), "{what}: lists on each other");
                }
            }
        }
        println!("{drawn} drawn, {refused} refused");
        assert!(drawn > refused && refused > 0);
    }

    /// The sources are named at [`Standard`].
    #[test]
    fn iso_and_asme_differ_in_heights_arrows_widths_and_how_sizes_stand() {
        use std::f64::consts::FRAC_PI_2;
        let lin = |id, a: (f64, f64), b: (f64, f64), dir, offset, tolerance| Dim {
            id,
            view: ViewKind::Front,
            shape: DimShape::Linear { a: DVec3::new(a.0, 0.0, a.1), b: DVec3::new(b.0, 0.0, b.1), dir, jog: false },
            offset: DVec2::from(offset),
            prefix: String::new(),
            suffix: String::new(),
            tolerance,
            label: None,
        };
        let dims = vec![
            lin(0, (0.0, 0.0), (60.0, 0.0), DimDir::Horizontal, (0.0, 30.0), Some(Tolerance::Deviations { upper: 0.2, lower: -0.1 })),
            lin(1, (0.0, 0.0), (0.0, 20.0), DimDir::Vertical, (-20.0, 0.0), None),
            // down 20 for 60 across: reads down to the right
            lin(2, (0.0, 20.0), (60.0, 0.0), DimDir::Aligned, (0.0, 0.0), None),
        ];
        let sheet = |standard, dimensions| {
            let cut = SectionDef { name: 'A', of: ViewKind::Front, line: [[30.0, 0.0], [30.0, 20.0]], flip: false, half: false, uncut: false, steps: vec![], bend: None };
            let spec = Spec { standard, dimensions, scale: Some(1.0), dims: dims.clone(), sections: vec![cut], general: "±0.1".into(), ..Default::default() };
            let views: Vec<_> = block().into_iter().chain([ViewData { kind: ViewKind::Section('A'), curves: rect(40.0, 20.0), cut: vec![] }]).collect();
            let (page, faults) = compose(&views, &spec).unwrap();
            assert!(faults.is_empty(), "{faults:?}");
            page
        };
        type Words = Vec<(String, f64, DVec2, f64)>;
        let words = |p: &Page| -> Words { p.items.iter().filter_map(|i| if let Item::Text { at, height, text, turn, .. } = i { Some((text.clone(), *height, *at, *turn)) } else { None }).collect() };
        let one = |w: &Words, t: &str| w.iter().find(|x| x.0 == t).unwrap_or_else(|| panic!("no {t}")).clone();
        // length over width of every arrowhead
        let arrows = |p: &Page| -> Vec<f64> { p.items.iter().filter_map(|i| if let Item::Fill { pts } = i { Some(pts[0].distance((pts[1] + pts[2]) / 2.0) / pts[1].distance(pts[2])) } else { None }).collect() };
        let [plain, iso, asme] = [Standard::Plain, Standard::Iso, Standard::Asme].map(|s| sheet(s, false));

        for (w, h) in [(words(&iso), vec![2.5, 3.5, 5.0]), (words(&asme), vec![3.0, 3.5, 5.0, 6.0])] {
            assert!(h.iter().all(|h| w.iter().any(|x| x.1 == *h)) && w.iter().all(|x| h.contains(&x.1)), "{w:?}");
        }
        assert!(["SECTION A-A", "FRONT", "A"].iter().all(|t| one(&words(&asme), t).1 == 6.0 && one(&words(&iso), t).1 == 3.5));
        assert!(one(&words(&asme), "+0.2").1 == 3.0 && one(&words(&iso), "+0.2").1 == 2.5 && one(&words(&plain), "+0.2").1 == 2.5);
        assert!(one(&words(&plain), "SCALE 1:1").1 == 3.0);

        let (a, i) = (arrows(&asme), arrows(&iso));
        assert!(a.len() == 8 && a.iter().all(|r| (r - 3.0).abs() < 1e-9), "{a:?}");
        // between 15 and 90 degrees at the tip
        assert!(i.len() == 8 && i.iter().all(|r| (15.0..=90.0).contains(&(2.0 * (0.5 / r).atan().to_degrees()))), "{i:?}");
        for (s, thick, thin) in [(Standard::Plain, 0.5, 0.25), (Standard::Iso, 0.5, 0.25), (Standard::Asme, 0.6, 0.3)] {
            assert_eq!([Pen::Visible, Pen::Hidden, Pen::Thin, Pen::Centre].map(|p| p.width(s)), [thick, thin, thin, thin]);
        }
        let svg = [&iso, &asme].map(crate::to_svg);
        assert!(svg[0].contains("stroke-width=\"0.5\"") && svg[1].contains("stroke-width=\"0.6\"") && svg[1].contains("stroke-width=\"0.3\"") && !svg[1].contains("stroke-width=\"0.25\""));

        // ISO: along the line, read from the bottom or the right, the line whole below the text
        let w = words(&iso);
        let slope = -(20.0f64 / 60.0).atan();
        let long = "63.246"; // the root of 60² + 20²
        for (t, turn) in [("60", 0.0), ("20", FRAC_PI_2), (long, slope)] {
            assert!((one(&w, t).3 - turn).abs() < 1e-9, "{t}: {}", one(&w, t).3);
        }
        assert!([&plain, &asme].iter().all(|p| words(p).iter().all(|x| x.3 == 0.0)));
        let v = iso.views.iter().find(|v| v.kind == ViewKind::Front).unwrap();
        let lines = |p: &Page, a: DVec2, b: DVec2| p.items.iter().any(|i| matches!(i, Item::Line { pts, pen: Pen::Thin } if pts.windows(2).any(|w| (w[0].distance(a) < 1e-6 && w[1].distance(b) < 1e-6) || (w[0].distance(b) < 1e-6 && w[1].distance(a) < 1e-6))));
        let covers = |p: &Page, a: DVec2, b: DVec2| {
            // from end to end, however many pieces it is in
            let u = (b - a).normalize();
            let mut runs: Vec<(f64, f64)> = p.items.iter().filter_map(|i| if let Item::Line { pts, pen: Pen::Thin } = i { Some(pts) } else { None }).flat_map(|l| l.windows(2)).filter(|w| w.iter().all(|q| (*q - a).perp_dot(u).abs() < 1e-6)).map(|w| ((w[0] - a).dot(u), (w[1] - a).dot(u))).map(|(x, y)| (x.min(y), x.max(y))).collect();
            runs.sort_by(|x, y| x.0.total_cmp(&y.0));
            runs.iter().fold(0.0f64, |to, r| if r.0 <= to + 1e-6 { to.max(r.1) } else { to }) >= a.distance(b) - 1e-6
        };
        // 30 above the lower edge, 20 left of the left one, and from corner to corner
        let ends = [((0.0, 30.0), (60.0, 30.0)), ((-20.0, 0.0), (-20.0, 20.0)), ((0.0, 20.0), (60.0, 0.0))].map(|(a, b)| [v.at + DVec2::from(a), v.at + DVec2::from(b)]);
        for [a, b] in ends {
            assert!(covers(&iso, a, b) && !covers(&plain, a, b) && !covers(&asme, a, b));
        }
        for (t, [a, b]) in ["60", "20", long].iter().zip(ends) {
            let u = if *t == "20" { DVec2::Y } else { (b - a).normalize() };
            let up = (one(&w, t).2 - a).dot(u.perp());
            // the lowest figures are 1 mm clear of the line: the text alone, or its lower tolerance
            let want = if *t == "60" { 2.5 * 1.15 + 0.5 - 3.5 * 0.36 } else { 3.5 / 2.0 + 0.5 - 3.5 * 0.36 };
            assert!((up - want).abs() < 1e-9, "{t} stands {up} above its line");
        }
        // the box for the pointer turns with the text
        let b = iso.dims.iter().find(|b| b.id == 1).unwrap();
        assert!((b.half.x - (1.75 + 0.8)).abs() < 1e-9 && (b.half.y - (2.0 * 3.5 * 0.6 / 2.0 + 1.0)).abs() < 1e-9 && b.centre.x < v.at.x - 20.0, "{b:?}");
        // the overall height as well
        let (o, p) = (sheet(Standard::Iso, true), sheet(Standard::Asme, true));
        // of the front view, of the right view, and the one placed on it
        assert_eq!(words(&o).iter().filter(|x| x.0 == "20").map(|x| x.3).collect::<Vec<_>>(), [FRAC_PI_2; 3]);
        assert!(lines(&o, o.views[0].at - DVec2::new(8.0, 0.0), o.views[0].at + DVec2::new(-8.0, 20.0)) && arrows(&p).iter().all(|r| (r - 3.0).abs() < 1e-9));

        // turned text in the files: a quarter turn, about the point it stands on
        let at = one(&w, "20").2;
        assert!(svg[0].contains(&format!("transform=\"rotate(-90.000 {:.3} {:.3})\"", at.x, iso.size.y - at.y)));
        assert!(crate::to_dxf(&iso).contains(" 50\n90.0000\n") && !crate::to_dxf(&plain).contains(" 50\n"));
        let pdf = crate::pdf::to_pdf(&iso);
        crate::pdf::check(&pdf).unwrap();
        assert!(String::from_utf8_lossy(&pdf).contains(" 0.00000 1.00000 -1.00000 0.00000 "));

        // sheets from before there was a choice open as they were, and are written the same
        let old = serde_json::to_string(&Spec::default()).unwrap();
        assert!(!old.contains("standard") && serde_json::from_str::<Spec>(&old).unwrap().standard == Standard::Plain);
        let new = Spec { standard: Standard::Asme, ..Default::default() };
        assert_eq!(serde_json::from_str::<Spec>(&serde_json::to_string(&new).unwrap()).unwrap(), new);
    }

    /// A diameter by ISO: its line points at the centre and goes on level under the text.
    #[test]
    fn iso_diameters_stand_on_their_line() {
        let round = |offset| Dim { id: 0, view: ViewKind::Front, shape: DimShape::Round { centre: DVec3::new(30.0, 0.0, 10.0), axis: DVec3::Y, radius: 8.0, diameter: true, jog: false }, offset: DVec2::from(offset), prefix: String::new(), suffix: String::new(), tolerance: None, label: None };
        for (offset, outside) in [((20.0, 15.0), true), ((-20.0, 15.0), true), ((-3.0, -4.0), false)] {
            let spec = Spec { standard: Standard::Iso, dimensions: false, scale: Some(1.0), dims: vec![round(offset)], ..Default::default() };
            let (page, faults) = compose(&block(), &spec).unwrap();
            assert!(faults.is_empty());
            let c = page.views.iter().find(|v| v.kind == ViewKind::Front).unwrap().to_sheet(DVec2::new(30.0, 10.0));
            let (at, turn) = page.items.iter().find_map(|i| if let Item::Text { at, text, turn, .. } = i { (text == "Ø16").then_some((*at, *turn)) } else { None }).unwrap();
            let Some(Item::Fill { pts }) = page.items.iter().find(|i| matches!(i, Item::Fill { .. })) else { panic!() };
            let (tip, back) = (pts[0], (pts[1] + pts[2]) / 2.0);
            // on the circle, square to it
            assert!((tip.distance(c) - 8.0).abs() < 1e-9 && (tip - c).perp_dot(back - tip).abs() < 1e-9);
            if outside {
                assert_eq!(turn, 0.0);
                // the level line lies under the whole text, about 1 mm below
                assert!(page.items.iter().any(|i| matches!(i, Item::Line { pts, .. } if pts.len() == 3 && (pts[1].y - pts[2].y).abs() < 1e-9
                    && (0.9..=2.0).contains(&(at.y - pts[1].y)) && pts[1].x.min(pts[2].x) < at.x - 3.0 && pts[1].x.max(pts[2].x) > at.x + 3.0)));
            } else {
                // 3 across for 4 up, read from the bottom
                assert!((turn - (4.0f64 / 3.0).atan()).abs() < 1e-9, "{turn}");
            }
        }
    }

    fn curve(p: &[(f64, f64)]) -> ViewCurve {
        ViewCurve { points: p.iter().map(|p| DVec2::new(p.0, p.1)).collect(), hidden: false }
    }
    fn rect(w: f64, h: f64) -> Vec<ViewCurve> {
        vec![curve(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)])]
    }
    /// A 60 × 40 × 20 block (x, y, z) in the standard views.
    fn block() -> Vec<ViewData> {
        let v = |kind, curves| ViewData { kind, curves, cut: vec![] };
        vec![v(ViewKind::Front, rect(60.0, 20.0)), v(ViewKind::Top, rect(60.0, 40.0)), v(ViewKind::Right, rect(40.0, 20.0))]
    }
    fn texts(p: &Page) -> Vec<&str> {
        p.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect()
    }

    #[test]
    fn upright_sheets_keep_their_views_apart() {
        let iso = |w, h| ViewData { kind: ViewKind::Iso, curves: rect(w, h), cut: vec![] };
        for sheet in [SheetSize::A4, SheetSize::A3, SheetSize::Letter, SheetSize::Tabloid] {
            for projection in [Projection::ThirdAngle, Projection::FirstAngle] {
                for (dimensions, general) in [(true, ""), (false, "±0.1")] {
                    let spec = Spec { sheet, portrait: true, projection, dimensions, general: general.into(), ..Default::default() };
                    let views: Vec<_> = block().into_iter().chain([iso(70.0, 60.0)]).collect();
                    let (page, faults) = compose(&views, &spec).unwrap();
                    assert!(faults.is_empty());
                    assert_eq!(page.size, DVec2::new(sheet.mm().y, sheet.mm().x));
                    let boxes: Vec<Rect> = page.views.iter().map(|p| (p.at, p.at + p.size)).collect();
                    let title: Rect = (DVec2::new(page.size.x - MARGIN - TITLE_W, MARGIN), DVec2::new(page.size.x - MARGIN, MARGIN + title_h(&spec)));
                    assert_eq!(boxes.len(), views.len());
                    let names: Vec<DVec2> = page.items.iter().filter_map(|i| if let Item::Text { at, text, .. } = i { ["FRONT", "TOP", "RIGHT", "ISOMETRIC"].contains(&text.as_str()).then_some(*at) } else { None }).collect();
                    assert_eq!(names.len(), views.len());
                    for at in names {
                        assert!(at.y > title.1.y + 1.0, "{sheet:?} {projection:?} {at}");
                    }
                    for (i, a) in boxes.iter().enumerate() {
                        assert!(a.0.min_element() > MARGIN && (page.size - a.1).min_element() > MARGIN, "{sheet:?} {projection:?} {:?}", page.views[i]);
                        assert!(!overlap(a, &title), "{sheet:?} {projection:?} {:?}", page.views[i]);
                        for (j, b) in boxes.iter().enumerate().skip(i + 1) {
                            assert!(!overlap(a, b), "{sheet:?} {projection:?} {:?} {:?}", page.views[i], page.views[j]);
                        }
                    }
                }
            }
        }
        // an upright sheet is worth turning for a tall part
        let tall = |portrait| {
            let views = vec![ViewData { kind: ViewKind::Front, curves: rect(40.0, 150.0), cut: vec![] }];
            compose(&views, &Spec { sheet: SheetSize::A4, portrait, ..Default::default() }).unwrap().0.scale
        };
        assert!(tall(true) > tall(false), "{} {}", tall(true), tall(false));
    }

    #[test]
    fn rings_of_holes_are_found_and_grids_are_not() {
        let top = base_axes(ViewKind::Top);
        let hole = |x: f64, y: f64, r: f64| (Round { on: DVec3::new(x, y, 0.0), dir: DVec3::Z, rims: vec![(0.0, r), (10.0, r)] }, ViewCurve { points: circle(DVec2::new(x, y), r, 0.0, std::f64::consts::TAU, 24), hidden: false });
        let find = |v: &[(Round, ViewCurve)]| {
            let rounds: Vec<Round> = v.iter().map(|h| h.0.clone()).collect();
            rings(&rounds, &top, &v.iter().map(|h| &h.1).collect::<Vec<_>>())
        };
        let round = |n: usize, r: f64, size: f64| -> Vec<(Round, ViewCurve)> { (0..n).map(|i| 0.3 + i as f64 * std::f64::consts::TAU / n as f64).map(|a| hole(50.0 + r * a.cos(), 40.0 + r * a.sin(), size)).collect() };
        for n in [3, 4, 5, 6, 12] {
            let g = find(&round(n, 20.0, 3.0));
            assert!(g.len() == 1 && g[0].holes.len() == n && (g[0].radius - 20.0).abs() < 1e-9 && g[0].centre.distance(DVec2::new(50.0, 40.0)) < 1e-9, "{n}: {g:?}");
        }
        // two rings of one size round a bore, and one of another
        let mut two = round(6, 20.0, 3.0);
        assert!(find(&[two.clone(), round(6, 30.0, 3.0)].concat()).is_empty(), "nothing says these are rings");
        two.extend(round(4, 30.0, 3.0));
        two.extend(round(5, 38.0, 2.0));
        two.push(hole(50.0, 40.0, 9.0));
        let mut r: Vec<(usize, f64)> = find(&two).iter().map(|g| (g.holes.len(), g.radius.round())).collect();
        r.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert_eq!(r, [(6, 20.0), (4, 30.0), (5, 38.0)]);
        // four flanges round a bore: each has its own ring, and none goes from one to the next
        let mut plate = vec![hole(0.0, 0.0, 10.0)];
        for (x, y) in [(100.0, 0.0), (0.0, 100.0), (-100.0, 0.0), (0.0, -100.0)] {
            plate.push(hole(x, y, 10.0));
            plate.extend([(20.0, 0.0), (0.0, 20.0), (-20.0, 0.0), (0.0, -20.0)].map(|(i, j)| hole(x + i, y + j, 3.0)));
        }
        let g = find(&plate);
        assert!(g.len() == 4 && g.iter().all(|g| g.holes.len() == 4 && (g.radius - 20.0).abs() < 1e-9), "{g:?}");
        // one gone, one of another size, a grid, a row, a rectangle
        assert!(find(&round(6, 20.0, 3.0)[1..]).is_empty());
        let mut odd = round(6, 20.0, 3.0);
        odd[2] = hole(50.0 + 20.0 * (0.3 + 2.0 * std::f64::consts::TAU / 6.0f64).cos(), 40.0 + 20.0 * (0.3 + 2.0 * std::f64::consts::TAU / 6.0f64).sin(), 4.0);
        assert!(find(&odd).is_empty());
        let grid = |nx: i32, ny: i32, dx: f64| -> Vec<(Round, ViewCurve)> { (0..nx).flat_map(|i| (0..ny).map(move |j| (i, j))).map(|(i, j)| hole(f64::from(i) * dx, f64::from(j) * 20.0, 3.0)).collect() };
        assert!(find(&grid(3, 3, 20.0)).is_empty() && find(&grid(4, 1, 20.0)).is_empty() && find(&grid(2, 2, 30.0)).is_empty());
        // each hole of a ring has one line, to the middle, in place of a cross
        let six = round(6, 20.0, 3.0);
        let (rounds, shown): (Vec<Round>, Vec<&ViewCurve>) = (six.iter().map(|h| h.0.clone()).collect(), six.iter().map(|h| &h.1).collect());
        let l = centre_lines(&rounds, &top, &shown, 1.0, &find(&six));
        let c = DVec2::new(50.0, 40.0);
        assert!(l.len() == 6 && l.iter().all(|[a, b]| (a.distance(c) - 14.0).abs().min((a.distance(c) - 26.0).abs()) < 1e-9 && (*b - *a).perp_dot(c - *a).abs() < 1e-9), "{l:?}");
        // the dashes lie on the circle, and there is a gap between each and the next
        let d = chain_circle(c, 20.0, 1.0);
        assert!(d.iter().flatten().all(|p| (p.distance(c) - 20.0).abs() < 1e-9));
        assert!((0..d.len()).all(|i| (d[i].last().unwrap().distance(d[(i + 1) % d.len()][0]) - 1.0).abs() < 0.1));
    }

    #[test]
    fn centre_lines_mark_what_is_on_show() {
        // a Ø10 hole down through (30, 20) with a Ø16 counterbore from z 15 to 20
        let hole = Round { on: DVec3::new(30.0, 20.0, 0.0), dir: DVec3::Z, rims: vec![(0.0, 5.0), (15.0, 5.0), (15.0, 8.0), (20.0, 8.0)] };
        let rim = |r: f64| ViewCurve { points: circle(DVec2::new(30.0, 20.0), r, 0.0, std::f64::consts::TAU, 24), hidden: false };
        let (bore, sink) = (rim(5.0), rim(8.0));
        let sorted = |mut v: Vec<[DVec2; 2]>| {
            v.iter_mut().for_each(|w| w.sort_by(|a, b| (a.x, a.y).partial_cmp(&(b.x, b.y)).unwrap()));
            v.sort_by(|a, b| (a[0].x, a[0].y).partial_cmp(&(b[0].x, b[0].y)).unwrap());
            v
        };
        let same = |v: Vec<[DVec2; 2]>, w: &[[f64; 4]]| {
            let v = sorted(v);
            assert!(v.len() == w.len() && v.iter().zip(w).all(|(a, b)| a[0].distance(DVec2::new(b[0], b[1])) < 1e-9 && a[1].distance(DVec2::new(b[2], b[3])) < 1e-9), "{v:?} {w:?}");
        };
        let top = base_axes(ViewKind::Top);
        let one = std::slice::from_ref(&hole);
        // at half size 3 mm on the sheet is 6 in the view; the largest circle on show counts
        same(centre_lines(one, &top, &[&bore, &sink], 0.5, &[]), &[[16.0, 20.0, 44.0, 20.0], [30.0, 6.0, 30.0, 34.0]]);
        same(centre_lines(one, &top, &[&bore], 1.0, &[]), &[[22.0, 20.0, 38.0, 20.0], [30.0, 12.0, 30.0, 28.0]]);
        same(centre_lines(one, &top, &[&curve(&[(0.0, 0.0), (60.0, 0.0)])], 1.0, &[]), &[]);
        // from the front: the length of the axis when either wall is on show
        let front = base_axes(ViewKind::Front);
        let wall = curve(&[(25.0, 0.0), (25.0, 15.0)]);
        same(centre_lines(one, &front, &[&wall], 1.0, &[]), &[[30.0, -3.0, 30.0, 23.0]]);
        same(centre_lines(one, &front, &[&curve(&[(0.0, 0.0), (0.0, 20.0)])], 1.0, &[]), &[]);
        // its rim seen edge on is not enough
        same(centre_lines(one, &front, &[&curve(&[(22.0, 20.0), (30.0, 20.0), (38.0, 20.0)])], 1.0, &[]), &[]);
        // another hole right behind it adds no second line, and askew there is none
        let behind = Round { on: DVec3::new(30.0, 35.0, 0.0), rims: vec![(0.0, 5.0), (20.0, 5.0)], ..hole.clone() };
        same(centre_lines(&[hole.clone(), behind], &front, &[&wall], 1.0, &[]), &[[30.0, -3.0, 30.0, 23.0]]);
        same(centre_lines(one, &base_axes(ViewKind::Iso), &[&bore, &wall], 1.0, &[]), &[]);
        // dashes cover the line from end to end, with gaps of 1 and nothing left over
        for l in [3.0, 8.0, 11.0, 19.9, 20.0, 47.3, 300.0] {
            let mut c = chain(DVec2::ZERO, DVec2::new(l, 0.0));
            c.iter_mut().for_each(|w| w.sort_by(|a, b| a.x.total_cmp(&b.x)));
            c.sort_by(|a, b| a[0].x.total_cmp(&b[0].x));
            assert!(c[0][0].x.abs() < 1e-9 && (c[c.len() - 1][1].x - l).abs() < 1e-9, "{l} {c:?}");
            assert!(c.iter().all(|w| w[1].x - w[0].x > 0.99) && c.windows(2).all(|w| (w[1][0].x - w[0][1].x - 1.0).abs() < 1e-9), "{l} {c:?}");
        }
    }

    #[test]
    fn a_section_is_looked_at_square_to_its_line() {
        let s = |of, line, flip| SectionDef { name: 'A', of, line, flip, half: false, uncut: false, steps: vec![], bend: None }.axes(&Spec::default()).unwrap();
        // across the front view: the same axes as the top view, from below when flipped
        let a = s(ViewKind::Front, [[0.0, 10.0], [60.0, 10.0]], false);
        assert_eq!((a.right, a.up, a.eye), (DVec3::X, DVec3::Y, DVec3::Z));
        assert_eq!(a.on.z, 10.0);
        let a = s(ViewKind::Front, [[60.0, 10.0], [0.0, 10.0]], true);
        assert_eq!((a.right, a.up, a.eye), (DVec3::X, -DVec3::Y, -DVec3::Z));
        // up the front view: as the right view; up the top view: from +x with y to the right of it
        let a = s(ViewKind::Front, [[30.0, 20.0], [30.0, 0.0]], false);
        assert_eq!((a.right, a.up, a.eye), (DVec3::Y, DVec3::Z, DVec3::X));
        for of in [ViewKind::Front, ViewKind::Top, ViewKind::Right] {
            for flip in [false, true] {
                for end in [[5.0, 1.0], [1.0, 5.0], [-4.0, 3.0], [2.0, -7.0]] {
                    let a = s(of, [[0.0, 0.0], end], flip);
                    assert!((a.right.cross(a.up) - a.eye).length() < 1e-12, "right handed");
                }
            }
        }
        assert!(SectionDef { name: 'A', of: ViewKind::Iso, line: [[0.0; 2], [1.0; 2]], flip: false, half: false, uncut: false, steps: vec![], bend: None }.axes(&Spec::default()).is_err());
        // a half section is cut on the side its line starts, whichever way it is looked at
        let h = |line, flip| SectionDef { name: 'A', of: ViewKind::Top, line, flip, half: true, uncut: false, steps: vec![], bend: None }.split(&Spec::default()).unwrap();
        for flip in [false, true] {
            assert_eq!(h([[0.0, 20.0], [30.0, 20.0]], flip), Some((30.0, false)));
            assert_eq!(h([[60.0, 20.0], [30.0, 20.0]], flip), Some((30.0, true)));
        }
    }

    #[test]
    fn notes_symbols_and_revisions_find_their_place() {
        let note = |t: &str| AnnotationKind::Note { text: t.into() };
        let frame = AnnotationKind::FeatureControl { characteristic: Characteristic::Flatness, tolerance: "0.1".into(), diameter: false, condition: None, datums: vec!["A".into()] };
        let corner = DVec3::new(60.0, 0.0, 20.0);
        let m = |id, at, offset: [f64; 2], kind| Mark { id, at, offset: DVec2::from(offset), kind };
        let spec = Spec {
            marks: vec![
                m(0, Some((ViewKind::Front, corner)), [15.0, 10.0], note("TWO\nLINES")),
                m(1, Some((ViewKind::Front, corner)), [-15.0, 10.0], note("LEFT")),
                m(2, Some((ViewKind::Front, corner)), [-15.0, 30.0], frame.clone()),
                m(3, None, [200.0, 100.0], note("LOOSE")),
                m(4, None, [200.0, 100.0], frame),
                m(5, Some((ViewKind::Section('Z'), corner)), [1.0, 1.0], note("LOST")),
            ],
            ..Default::default()
        };
        let (page, faults) = compose(&block(), &spec).unwrap();
        assert_eq!(faults.iter().map(|f| f.0).collect::<Vec<_>>(), vec![Part::Mark(4), Part::Mark(5)]);
        let b = |i| page.marks.iter().find(|b| b.id == i).unwrap();
        let tip = page.views[0].at + page.views[0].size;
        assert!(b(0).anchor.distance(tip) < 1e-9 && b(0).centre.x > tip.x + 15.0 && (b(0).centre - b(0).half).distance(tip + DVec2::new(15.0, 10.0)) < 1e-9);
        // to the left of the leader the words and the frame stay left of it
        for i in [1, 2] {
            assert!(b(i).centre.x + b(i).half.x <= tip.x - 15.0 + 1e-9, "{:?}", b(i));
        }
        let t = |s: &str| page.items.iter().find_map(|i| if let Item::Text { at, text, .. } = i { (text == s).then_some(*at) } else { None });
        assert!(t("TWO").unwrap().y > t("LINES").unwrap().y && t("LOOSE").unwrap() == DVec2::new(200.0, 100.0) && t("LOST").is_none());
        // the owner, the number and the general tolerance each get a row; the block grows up
        let own = Spec { company: "ACME".into(), number: "P-100".into(), general: "±0.1".into(), ..Default::default() };
        let (page, _) = compose(&block(), &own).unwrap();
        let (plain, _) = compose(&block(), &Spec::default()).unwrap();
        assert!((page.views[0].at.y - plain.views[0].at.y - 2.0 * TITLE_ROW).abs() < 1e-9);
        for t in ["ACME", "NO. P-100", "TOLERANCES ±0.1"] {
            let y = page.items.iter().find_map(|i| if let Item::Text { at, text, .. } = i { (text == t).then_some(at.y) } else { None }).unwrap_or_else(|| panic!("{t}"));
            assert!(y > MARGIN + 3.0 * TITLE_ROW && y < MARGIN + title_h(&own));
        }
        // rows of the user's own, two side by side, and a logo two rows high over them
        let png = crate::logo::tests::picture(80, 40, png::ColorType::Rgb, |x, _| vec![x as u8, 0, 99]);
        let logo = crate::Logo::from_png(&png).unwrap();
        let fields = [("MATERIAL", "STEEL"), ("FINISH", ""), ("CHECKED", "KL")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
        let full = Spec { fields, logo: Some(logo.clone()), ..own.clone() };
        assert!((title_h(&full) - 8.0 * TITLE_ROW).abs() < 1e-9);
        let (page, _) = compose(&block(), &full).unwrap();
        let block_of: Rect = (DVec2::new(page.size.x - MARGIN - TITLE_W, MARGIN), DVec2::new(page.size.x - MARGIN, MARGIN + title_h(&full)));
        let at = |t: &str| page.items.iter().find_map(|i| if let Item::Text { at, text, .. } = i { (text == t).then_some(*at) } else { None }).unwrap_or_else(|| panic!("{t}"));
        assert!(at("MATERIAL STEEL").y == at("FINISH").y && at("CHECKED KL").y < at("FINISH").y && at("ACME").y > at("FINISH").y + TITLE_ROW);
        let (lo, hi) = page.items.iter().find_map(|i| if let Item::Image { lo, hi, .. } = i { Some((*lo, *hi)) } else { None }).unwrap();
        assert!(((hi.x - lo.x) / (hi.y - lo.y) - 2.0).abs() < 1e-9 && lo.x > block_of.0.x && hi.y < block_of.1.y && lo.y > at("FINISH").y && hi.x < at("ACME").x);
        assert!(page.views.iter().all(|v| v.at.y > block_of.1.y));
        // in a PDF as it is, in an SVG as data, left out of a DXF
        let pdf = crate::pdf::to_pdf(&page);
        crate::pdf::check(&pdf).unwrap();
        let rows = logo.rows();
        assert!(!rows.is_empty() && pdf.windows(rows.len()).any(|w| w == rows));
        assert!(crate::to_svg(&page).contains(&format!("data:image/png;base64,{}", logo.base64())) && !crate::to_dxf(&page).contains("base64"));
        // the revision table fills the top right corner and the views keep clear of it
        let iso = ViewData { kind: ViewKind::Iso, curves: rect(70.0, 60.0), cut: vec![] };
        let views: Vec<_> = block().into_iter().chain([iso]).collect();
        let rev = |r: &str, w: &str| Revision { rev: r.into(), what: w.into(), date: "2026-12-18".into(), by: "VJ".into() };
        let spec = Spec { revisions: vec![rev("A", "FIRST ISSUE"), rev("B", &"LONG ".repeat(20))], ..Default::default() };
        let (page, _) = compose(&views, &spec).unwrap();
        let low = page.size - MARGIN - DVec2::new(REV_W, 3.0 * ROW);
        for v in &page.views {
            let hi = v.at + v.size;
            assert!(hi.x <= low.x || hi.y <= low.y, "{v:?} under the table");
        }
        let all = texts(&page);
        assert!(all.contains(&"FIRST ISSUE") && all.contains(&"2026-12-18") && all.iter().any(|t| t.starts_with("LONG") && t.ends_with('…')));
    }

    #[test]
    fn hatching_fills_the_cut_but_not_its_hole() {
        let sq = |a: f64, b: f64| vec![DVec2::new(a, a), DVec2::new(b, a), DVec2::new(b, b), DVec2::new(a, b)];
        let lines = hatch(&[sq(0.0, 20.0), sq(5.0, 15.0)], 45f64.to_radians(), 0.1);
        // lines 0.1 apart measure the area: 400 - 100
        let area: f64 = lines.iter().map(|l| l[0].distance(l[1]) * 0.1).sum();
        assert!((area - 300.0).abs() < 1.0, "{area}");
        assert!(lines.iter().all(|l| {
            let m = (l[0] + l[1]) / 2.0;
            !(m.x > 5.0 && m.x < 15.0 && m.y > 5.0 && m.y < 15.0)
        }));
    }

    #[test]
    fn clipping_to_a_circle_keeps_what_is_inside() {
        let c = clip(&[DVec2::new(-10.0, 0.0), DVec2::new(10.0, 0.0), DVec2::new(10.0, 3.0), DVec2::new(-10.0, 3.0)], DVec2::ZERO, 5.0);
        assert_eq!(c.len(), 2);
        assert!((c[0][0].distance(c[0][1]) - 10.0).abs() < 1e-9 && (c[1][0].distance(c[1][1]) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn extra_views_get_their_own_place() {
        let mut views = block();
        views.push(ViewData { kind: ViewKind::Section('A'), curves: rect(40.0, 20.0), cut: vec![vec![vec![DVec2::ZERO, DVec2::new(40.0, 0.0), DVec2::new(40.0, 20.0), DVec2::new(0.0, 20.0)]]] });
        views.push(ViewData { kind: ViewKind::Detail('B'), curves: vec![], cut: vec![] });
        let mut spec = Spec {
            sections: vec![SectionDef { name: 'A', of: ViewKind::Front, line: [[30.0, 0.0], [30.0, 20.0]], flip: false, half: false, uncut: false, steps: vec![], bend: None }],
            details: vec![DetailDef { name: 'B', of: ViewKind::Front, at: [60.0, 20.0], radius: 8.0, factor: 2.0 }],
            ..Default::default()
        };
        let (page, faults) = compose(&views, &spec).unwrap();
        assert!(faults.is_empty() && page.views.len() == 5);
        for (i, a) in page.views.iter().enumerate() {
            assert!(a.at.cmpgt(DVec2::splat(MARGIN)).all() && (a.at + a.size).cmplt(page.size - MARGIN).all(), "{a:?}");
            for b in &page.views[i + 1..] {
                assert!(!overlap(&(a.at, a.at + a.size), &(b.at, b.at + b.size)), "{a:?} {b:?}");
            }
        }
        let t = texts(&page);
        assert!(t.contains(&"SECTION A-A") && t.iter().filter(|x| **x == "A").count() == 2);
        assert!(t.iter().any(|x| x.starts_with("DETAIL B (")), "{t:?}");
        let b = page.views.iter().find(|v| v.kind == ViewKind::Detail('B')).unwrap();
        assert_eq!(b.scale, page.scale * 2.0);
        // put somewhere by hand, a view goes exactly there; the top view keeps in line
        spec.placed = vec![(ViewKind::Section('A'), [300.0, 100.0]), (ViewKind::Top, [10.0, 200.0])];
        let (page, _) = compose(&views, &spec).unwrap();
        let of = |k| page.views.iter().find(|v| v.kind == k).unwrap();
        assert!(of(ViewKind::Section('A')).centre().distance(DVec2::new(300.0, 100.0)) < 1e-9);
        assert!((of(ViewKind::Top).centre().y - 200.0).abs() < 1e-9 && of(ViewKind::Top).at.x == of(ViewKind::Front).at.x);
    }

    #[test]
    fn dimensions_say_what_they_measure() {
        let views = block();
        let dim = |id, view, shape| Dim { id, view, shape, offset: DVec2::new(0.0, 12.0), prefix: String::new(), suffix: String::new(), tolerance: None, label: None };
        let (o, far) = (DVec3::ZERO, DVec3::new(30.0, 5.0, 40.0));
        let mut spec = Spec { dimensions: false, ..Default::default() };
        let linear = |dir| DimShape::Linear { a: o, b: far, dir, jog: false };
        let round = |axis, diameter| DimShape::Round { centre: o, axis, radius: 6.25, diameter, jog: false };
        spec.dims = vec![
            dim(0, ViewKind::Front, linear(DimDir::Horizontal)),
            dim(1, ViewKind::Front, linear(DimDir::Vertical)),
            dim(2, ViewKind::Front, linear(DimDir::Aligned)),
            dim(3, ViewKind::Front, round(DVec3::Y, true)),
            dim(4, ViewKind::Front, round(DVec3::X, false)),
            dim(5, ViewKind::Front, DimShape::Angle { a: [o, DVec3::X], b: [o, DVec3::new(1.0, 0.0, 1.0)] }),
            dim(6, ViewKind::Front, DimShape::Angle { a: [o, DVec3::X], b: [o, DVec3::new(1.0, 1.0, 0.0)] }),
            dim(7, ViewKind::Section('Z'), linear(DimDir::Aligned)),
        ];
        spec.dims[0].prefix = "2x ".into();
        spec.dims[1].suffix = " ±0.1".into();
        let (page, faults) = compose(&views, &spec).unwrap();
        let t = texts(&page);
        for want in ["2x 30", "40 ±0.1", "50", "Ø12.5", "R6.25"] {
            assert!(t.contains(&want), "{want}: {t:?}");
        }
        // straight above the corner is past the 45° line, so the angle is the one beyond it
        assert!(t.contains(&"135°"), "{t:?}");
        assert_eq!(faults.iter().map(|f| f.0).collect::<Vec<_>>(), vec![Part::Dim(6), Part::Dim(7)]);
        assert_eq!(page.dims.len(), 6);
        // in inches with two places
        spec.unit = "in".into();
        spec.decimals = 2;
        let (page, _) = compose(&views, &spec).unwrap();
        assert!(texts(&page).contains(&"1.97") && texts(&page).iter().any(|t| t.contains("UNITS in")));
    }

    /// The zigzag stands in the open part of the line, clear of arrows and text, and says the
    /// true size; without room the line is plain.
    #[test]
    fn jogged_lengths() {
        let views = block();
        let make = |x: f64, z: f64, offset: DVec2, jog| {
            let shape = DimShape::Linear { a: DVec3::ZERO, b: DVec3::new(x, 0.0, z), dir: DimDir::Aligned, jog };
            let d = Dim { id: 0, view: ViewKind::Front, shape, offset, prefix: String::new(), suffix: String::new(), tolerance: None, label: None };
            let spec = Spec { dimensions: false, scale: Some(1.0), dims: vec![d], ..Default::default() };
            let (page, faults) = compose(&views, &spec).unwrap();
            assert!(faults.is_empty(), "{faults:?}");
            page
        };
        let bent = |p: &Page| p.items.iter().filter_map(|i| match i { Item::Line { pts, pen: Pen::Thin, .. } if pts.len() == 6 => Some(pts.clone()), _ => None }).collect::<Vec<_>>();
        for (x, z, offset) in [(60.0, 0.0, [0.0, 12.0]), (60.0, 0.0, [15.0, -12.0]), (60.0, 0.0, [50.0, 12.0]), (0.0, 60.0, [12.0, 0.0]), (48.0, 36.0, [-6.0, 8.0])] {
            let (page, plain) = (make(x, z, offset.into(), true), make(x, z, offset.into(), false));
            assert!(bent(&plain).is_empty() && texts(&page).contains(&"60") && texts(&plain) == texts(&page));
            let z6 = bent(&page);
            assert_eq!(z6.len(), 1, "{offset:?}");
            let (p, b) = (&z6[0], &page.dims[0]);
            let (u, tip) = ((p[5] - p[0]).normalize(), page.views.iter().find(|v| v.kind == ViewKind::Front).unwrap().to_sheet(DVec2::ZERO));
            // both ends of the line stay level, the middle goes to either side
            assert!((p[1] - p[0]).perp_dot(u).abs() < 1e-9 && (p[4] - p[0]).perp_dot(u).abs() < 1e-9);
            assert!((p[2] - p[0]).perp_dot(u) * (p[3] - p[0]).perp_dot(u) < -1.0);
            for q in &p[1..5] {
                let s = (*q - tip).dot(u);
                assert!(s > 3.5 && s < 56.5, "{offset:?} {s}");
                assert!((*q - b.centre).abs().cmpgt(b.half).any(), "{offset:?} {q}");
            }
        }
        // too short for one beside the text
        assert!(bent(&make(16.0, 0.0, DVec2::new(0.0, 12.0), true)).is_empty());
        assert!(bent(&make(5.0, 0.0, DVec2::new(0.0, 12.0), true)).is_empty());
    }

    /// A table hangs from where it stands, its words inside their cells.
    #[test]
    fn tables_fit_their_words() {
        let rows: Vec<Vec<String>> = [["HOLE", "SIZE"], ["A", "M6 THROUGH, BOTH SIDES"], ["B", ""]].iter().map(|r| r.map(String::from).to_vec()).collect();
        let spec = Spec { marks: vec![Mark { id: 0, at: None, offset: DVec2::new(100.0, 200.0), kind: AnnotationKind::Table { rows } }], ..Default::default() };
        let (page, faults) = compose(&block(), &spec).unwrap();
        assert!(faults.is_empty(), "{faults:?}");
        // 10 wide at least (4 letters are 7.2 and 3 of margin, so 10.2); 22 letters are 39.6 + 3
        let b = &page.marks[0];
        assert!((b.centre - b.half).distance(DVec2::new(100.0, 182.0)) < 1e-9 && (b.centre + b.half).distance(DVec2::new(152.8, 200.0)) < 1e-9, "{b:?}");
        let t = |s: &str| page.items.iter().find_map(|i| if let Item::Text { at, text, height, .. } = i { (text == s).then_some((at.x, at.x + s.chars().count() as f64 * height * 0.6, at.y)) } else { None }).unwrap();
        for (s, lo, hi, low) in [("HOLE", 100.0, 110.2, 194.0), ("SIZE", 110.2, 152.8, 194.0), ("A", 100.0, 110.2, 188.0), ("M6 THROUGH, BOTH SIDES", 110.2, 152.8, 188.0), ("B", 100.0, 110.2, 182.0)] {
            let (a, b, y) = t(s);
            assert!(a > lo && b < hi && y > low && y + 3.0 < low + 6.0, "{s}");
        }
    }

    /// Balloons go on the view they are for, and keep clear of each other and of words.
    #[test]
    fn balloons_stand_apart_on_their_views() {
        let views = block();
        let at = DVec3::new(10.0, 0.0, 5.0);
        let b = |id, view| Balloon { id, item: id as u32 + 1, view, at, offset: None };
        let balloons: Vec<_> = (0..9).map(|i| b(i, ViewKind::Front)).chain([b(9, ViewKind::Top), b(10, ViewKind::Iso), b(11, ViewKind::Section('Z'))]).collect();
        let page = compose(&views, &Spec { balloons, ..Default::default() }).unwrap().0;
        let ids: Vec<_> = page.balloons.iter().map(|b| b.id).collect();
        assert_eq!(ids, (0..10).collect::<Vec<_>>(), "none for views that are not on the sheet");
        for b in &page.balloons {
            let kind = if b.id == 9 { ViewKind::Top } else { ViewKind::Front };
            let v = page.views.iter().find(|v| v.kind == kind).unwrap();
            assert!(b.anchor.distance(v.to_sheet(kind.project(at))) < 1e-9);
            assert!(page.balloons.iter().all(|o| o.id == b.id || o.centre.distance(b.centre) > 9.0 - 1e-9));
            for i in &page.items {
                if let Item::Text { at, height, text, .. } = i
                    && at.distance(b.centre - DVec2::new(0.0, 1.2)) > 1e-9
                    && at.distance(b.centre) < 4.0 + height / 2.0
                {
                    panic!("{text} under balloon {}", b.id);
                }
            }
        }
    }

    /// A balloon stands where it was put, its leader on the part; properties are columns.
    #[test]
    fn balloons_move_and_parts_have_columns() {
        let iso = ViewData { kind: ViewKind::Iso, curves: rect(70.0, 60.0), cut: vec![] };
        let views: Vec<_> = block().into_iter().chain([iso]).collect();
        let at = DVec3::new(10.0, 0.0, 5.0);
        let own = |p: &[(&str, &str)]| p.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let part = |item, properties| PartRow { item, name: format!("PART {item}"), material: "Steel".into(), qty: 1, mass_g: None, about: false, properties };
        let mut spec = Spec {
            parts: vec![part(1, own(&[("Vendor", "ACME")])), part(2, own(&[("vendor", "BOLTCO"), ("Finish", "Black")]))],
            balloons: vec![Balloon { id: 0, item: 1, view: ViewKind::Iso, at, offset: None }, Balloon { id: 1, item: 2, view: ViewKind::Iso, at, offset: Some([-30.0, 12.0]) }],
            ..Default::default()
        };
        let page = compose(&views, &spec).unwrap().0;
        let v = page.views.iter().find(|v| v.kind == ViewKind::Iso).unwrap();
        let tip = v.to_sheet(ViewKind::Iso.project(at));
        assert_eq!(page.balloons.iter().map(|b| b.id).collect::<Vec<_>>(), [0, 1]);
        assert!((page.balloons[0].centre.distance(tip) - 14.0).abs() < 1e-9);
        let c = tip + DVec2::new(-30.0, 12.0);
        assert!(page.balloons[1].centre.distance(c) < 1e-9);
        let leader = |i: &&Item| matches!(i, Item::Line { pts, .. } if pts.len() == 2 && pts[0].distance(tip) < 1e-9 && (pts[1].distance(c) - 4.0).abs() < 1e-9);
        assert_eq!(page.items.iter().filter(leader).count(), 1);
        // one column for a property however it was typed, each word in its column
        let x = |p: &Page, t: &str| p.items.iter().filter_map(|i| if let Item::Text { at, text, .. } = i { (text == t).then_some(at.x) } else { None }).collect::<Vec<_>>();
        let (v, f) = (x(&page, "VENDOR"), x(&page, "FINISH"));
        assert_eq!((v.len(), f.len()), (1, 1), "{:?}", texts(&page));
        assert_eq!((x(&page, "ACME"), x(&page, "BOLTCO"), x(&page, "Black")), (v.clone(), v, f));
        // no more columns than fit, none narrower than its cell, all inside the table
        let many: Vec<(String, String)> = (0..7).map(|i| (format!("P{i}"), "a very long entry".into())).collect();
        spec.parts = vec![part(1, many)];
        let page = compose(&views, &spec).unwrap().0;
        assert_eq!((0..7).map(|i| x(&page, &format!("P{i}")).len()).collect::<Vec<_>>(), [1, 1, 1, 1, 0, 0, 0]);
        let mut cells: Vec<(f64, f64)> = page.items.iter().filter_map(|i| if let Item::Text { at, text, height, .. } = i { (at.y > MARGIN + title_h(&spec) + ROW && at.y < MARGIN + title_h(&spec) + 2.0 * ROW && at.x > page.size.x - MARGIN - TITLE_W).then(|| (at.x, at.x + text.chars().count() as f64 * height * 0.6)) } else { None }).collect();
        cells.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(cells.len() >= 8 && cells.windows(2).all(|w| w[0].1 <= w[1].0 + 1e-9) && cells.last().unwrap().1 <= page.size.x - MARGIN, "{cells:?}");
    }

    /// A long part broken in the middle: drawn larger, in line, nothing in the gaps, and every
    /// size the true one.
    #[test]
    fn a_broken_view_is_shorter_and_says_its_true_size() {
        // 300 × 30 × 20, with a slanted line right across the break in the front view
        let v = |kind, curves| ViewData { kind, curves, cut: vec![] };
        let mut front = rect(300.0, 20.0);
        front.push(curve(&[(40.0, 0.0), (260.0, 20.0)]));
        let views = vec![v(ViewKind::Front, front), v(ViewKind::Top, rect(300.0, 30.0)), v(ViewKind::Right, rect(30.0, 20.0))];
        let whole = Spec::default();
        let cut = |from, to| Break { along: Along::X, from, to };
        let mut spec = Spec { breaks: vec![cut(160.0, 250.0), cut(50.0, 150.0)], ..Default::default() };
        let (before, page) = (compose(&views, &whole).unwrap().0, compose(&views, &spec).unwrap().0);
        assert!(page.scale > before.scale, "{} {}", page.scale, before.scale);
        let of = |k| *page.views.iter().find(|v| v.kind == k).unwrap();
        let (f, t, r) = (of(ViewKind::Front), of(ViewKind::Top), of(ViewKind::Right));
        let k = page.scale;
        // 110 mm left of it, and two gaps
        assert!((f.size.x - 110.0 * k - 2.0 * BREAK).abs() < 1e-9 && (f.size.y - 20.0 * k).abs() < 1e-9, "{f:?}");
        assert_eq!((t.size.x, r.size), (f.size.x, DVec2::new(30.0, 20.0) * k));
        assert!(f.true_size().distance(DVec2::new(300.0, 20.0)) < 1e-9);
        for x in [0.0, 30.0, 50.0, 90.0, 150.0, 155.0, 160.0, 249.0, 250.0, 300.0] {
            let p = DVec2::new(x, 7.0);
            assert!(f.to_view(f.to_sheet(p)).distance(p) < 1e-9 && (f.to_sheet(p).x - t.to_sheet(p).x).abs() < 1e-9, "{x}");
            assert_eq!(f.hides(p), x == 90.0 || x == 249.0, "{x}");
        }
        // what stays keeps its size, and only the break lines reach into the gaps
        assert!((f.to_sheet(DVec2::new(160.0, 0.0)) - f.to_sheet(DVec2::new(150.0, 0.0))).distance(DVec2::X * 10.0 * k) < 1e-9);
        for i in page.items.iter() {
            if let Item::Line { pts, pen: Pen::Visible } = i {
                for w in pts.windows(2).filter(|w| w.iter().all(|p| p.cmpge(f.at - 1e-9).all() && p.cmple(f.at + f.size + 1e-9).all())) {
                    for s in 1..100 {
                        let p = w[0].lerp(w[1], f64::from(s) / 100.0);
                        assert!(!f.hides(f.to_view(p)), "{w:?}");
                    }
                }
            }
        }
        let count = |p: &Page, want: &str| texts(p).iter().filter(|t| **t == want).count();
        assert_eq!((count(&page, "300"), count(&page, "30"), count(&page, "20")), (2, 2, 2), "{:?}", texts(&page));
        let zig = page.items.iter().filter(|i| matches!(i, Item::Line { pts, .. } if pts.len() == 6)).count();
        assert_eq!(zig, 8);
        // sizes across it are true; a slanted line or a circle it goes through is refused
        let dim = |id, shape| Dim { id, view: ViewKind::Front, shape, offset: DVec2::new(0.0, 15.0), prefix: "D ".into(), suffix: String::new(), tolerance: None, label: None };
        let p = |x: f64, z: f64| DVec3::new(x, 0.0, z);
        let round = |x: f64, axis| DimShape::Round { centre: p(x, 10.0), axis, radius: 8.0, diameter: true, jog: false };
        let angle = |a: [DVec3; 2]| DimShape::Angle { a, b: [p(0.0, 0.0), p(0.0, 20.0)] };
        spec.dims = vec![
            dim(0, DimShape::Linear { a: p(10.0, 0.0), b: p(290.0, 0.0), dir: DimDir::Horizontal, jog: false }),
            dim(1, angle([p(0.0, 0.0), p(300.0, 0.0)])),
            dim(2, angle([p(40.0, 0.0), p(260.0, 20.0)])),
            dim(3, round(20.0, DVec3::Y)),
            dim(4, round(55.0, DVec3::Y)),
            dim(5, round(55.0, DVec3::Z)),
            dim(6, DimShape::Chamfer { edge: [p(40.0, 0.0), p(60.0, 20.0)], base: [p(0.0, 0.0), p(300.0, 0.0)] }),
        ];
        let (page, faults) = compose(&views, &spec).unwrap();
        assert_eq!(faults.iter().map(|f| f.0).collect::<Vec<_>>(), [Part::Dim(2), Part::Dim(4), Part::Dim(6)], "{faults:?}");
        assert_eq!((count(&page, "D 280"), count(&page, "D 90°"), count(&page, "D Ø16")), (1, 1, 2), "{:?}", texts(&page));
        // one that reaches past the part, or is too short to help, changes nothing
        spec = Spec { breaks: vec![cut(250.0, 400.0), cut(100.0, 101.0)], ..Default::default() };
        assert_eq!(compose(&views, &spec).unwrap().0, before);
    }

    /// Arc lengths, chamfers and jogged radii say the right size, point at what they measure,
    /// and no line runs through their text.
    #[test]
    fn arcs_chamfers_and_jogged_radii() {
        use std::f64::consts::FRAC_1_SQRT_2 as H;
        let p = |x: f64, z: f64| DVec3::new(x, 0.0, z);
        let spec = Spec { dimensions: false, ..Default::default() };
        let v = Placed { scale: 1.0, ..*compose(&block(), &spec).unwrap().0.views.iter().find(|v| v.kind == ViewKind::Front).unwrap() };
        let c = v.to_sheet(DVec2::ZERO);
        let dim = |shape, offset| Dim { id: 0, view: ViewKind::Front, shape, offset, prefix: String::new(), suffix: String::new(), tolerance: None, label: None };
        let say = |d: &Dim| {
            let (items, b) = dimension(&spec, &v, d)?;
            for l in items.iter().filter_map(|i| if let Item::Line { pts, .. } = i { Some(pts) } else { None }) {
                for w in l.windows(2) {
                    for i in 0..=200 {
                        let q = (w[0].lerp(w[1], f64::from(i) / 200.0) - b.centre).abs();
                        // the arc over an arc length's number is part of the text
                        assert!(!q.cmplt(b.half - DVec2::new(0.05, 2.0)).all(), "{d:?}: {l:?} crosses {b:?}");
                    }
                }
            }
            let tips: Vec<DVec2> = items.iter().filter_map(|i| if let Item::Fill { pts } = i { Some(pts[0] - c) } else { None }).collect();
            let text = items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect::<Vec<_>>().join("|");
            Ok::<_, String>((text, tips))
        };
        // a quarter of a circle of 10 and the other three quarters, at a level of 20
        let arc = |on| DimShape::Arc { centre: DVec3::ZERO, axis: DVec3::Y, radius: 10.0, ends: [p(10.0, 0.0), p(0.0, 10.0)], on };
        for (on, off, want) in [(p(10.0 * H, 10.0 * H), DVec2::splat(20.0 * H), "15.708"), (p(-10.0, 0.0), DVec2::new(-20.0, 0.0), "47.124"), (p(10.0 * H, 10.0 * H), DVec2::new(20.0, -5.0), "15.708")] {
            let (t, tips) = say(&dim(arc(on), off)).unwrap();
            assert_eq!(t, want);
            for e in [DVec2::X, DVec2::Y] {
                assert!(tips.iter().any(|q| q.distance(e * off.length()) < 1e-9), "{tips:?}");
            }
            assert_eq!(tips.len(), 2);
        }
        let side = DimShape::Arc { centre: DVec3::ZERO, axis: DVec3::X, radius: 10.0, ends: [p(0.0, 10.0), p(0.0, -10.0)], on: DVec3::new(0.0, 10.0, 0.0) };
        assert!(say(&dim(side, DVec2::ONE * 15.0)).unwrap_err().contains("not seen true"));
        // 3 along and 3 up; 2 along and 5 up, from either edge; with a tolerance on the size
        let cut = |e: DVec3, base: DVec3| DimShape::Chamfer { edge: [p(10.0, 0.0), p(10.0, 0.0) + e], base: [DVec3::ZERO, base] };
        for (shape, want) in [(cut(p(3.0, 3.0), DVec3::X), "3 × 45°"), (cut(p(2.0, 5.0), DVec3::X), "2 × 68.199°"), (cut(p(-2.0, 5.0), DVec3::Z), "5 × 21.801°")] {
            for off in [DVec2::new(25.0, 15.0), DVec2::new(-25.0, 15.0), DVec2::new(1.0, 20.0)] {
                let (t, tips) = say(&dim(shape.clone(), off)).unwrap();
                assert_eq!(t, want);
                let DimShape::Chamfer { edge, .. } = &shape else { panic!() };
                let mid = (edge[0] + edge[1]) / 2.0;
                assert!(tips.len() == 1 && tips[0].distance(DVec2::new(mid.x, mid.z)) < 1e-9, "{tips:?}");
            }
        }
        let typ = Dim { prefix: "4x ".into(), suffix: " TYP".into(), tolerance: Some(Tolerance::Equal(0.1)), ..dim(cut(p(3.0, 3.0), DVec3::X), DVec2::new(25.0, 15.0)) };
        assert_eq!(say(&typ).unwrap().0, "4x 3 ±0.1 × 45° TYP");
        for (e, base) in [(DVec3::X, DVec3::X), (DVec3::Z, DVec3::X)] {
            assert!(say(&dim(cut(e, base), DVec2::splat(20.0))).unwrap_err().contains("slants"));
        }
        assert!(say(&dim(cut(p(3.0, 3.0), DVec3::Y), DVec2::splat(20.0))).unwrap_err().contains("not seen true"));
        // a radius of 200 with and without the jog, and the text near the circle or outside it
        for jog in [true, false] {
            for level in [60.0, 150.0, 195.0, 230.0] {
                let round = DimShape::Round { centre: DVec3::ZERO, axis: DVec3::Y, radius: 200.0, diameter: false, jog };
                let (t, tips) = say(&dim(round, DVec2::splat(H) * level)).unwrap();
                assert!(t == "R200" && tips.len() == 1 && (tips[0].length() - 200.0).abs() < 1e-9, "{jog} {level} {tips:?}");
                // the jogged line meets the circle a little to one side, the plain one straight on
                let off = tips[0].perp_dot(DVec2::splat(H)).abs();
                assert_eq!(off > 1.0, jog && level < 190.0, "{level} {off}");
            }
        }
    }

    #[test]
    fn tolerances_are_written_after_the_size() {
        let dim = |tolerance| Dim {
            id: 0, view: ViewKind::Front, offset: DVec2::new(0.0, 12.0), prefix: "2x ".into(), suffix: " THRU".into(), tolerance: Some(tolerance), label: None,
            shape: DimShape::Round { centre: DVec3::ZERO, axis: DVec3::Y, radius: 5.0, diameter: true, jog: false },
        };
        let say = |t: Tolerance, unit: &str| {
            let spec = Spec { dimensions: false, unit: unit.into(), dims: vec![dim(t)], ..Default::default() };
            let (page, faults) = compose(&block(), &spec).unwrap();
            let Some(b) = page.dims.first() else { return Err(faults[0].1.clone()) };
            // what is written around it, left to right and down
            let mut t: Vec<(DVec2, String)> = page.items.iter().filter_map(|i| if let Item::Text { at, text, .. } = i { Some((*at, text.clone())) } else { None }).filter(|(at, _)| (*at - b.centre).abs().cmple(b.half).all()).collect();
            t.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(b.0.y.total_cmp(&a.0.y)));
            Ok(t.into_iter().map(|t| t.1).collect::<Vec<_>>().join("|"))
        };
        let dev = |upper, lower| Tolerance::Deviations { upper, lower };
        let fit = |c: &str, figures| Tolerance::Fit { class: c.into(), figures };
        for (t, unit, want) in [
            (Tolerance::Equal(0.1), "mm", "2x Ø10 ±0.1 THRU"),
            (Tolerance::Equal(0.127), "in", "2x Ø0.394 ±0.005 THRU"),
            (dev(0.2, -0.05), "mm", "2x Ø10|+0.20|-0.05| THRU"),
            (dev(0.0, -0.0254), "in", "2x Ø0.394|0|-0.001| THRU"),
            (Tolerance::Limits { upper: 0.2, lower: -0.1 }, "mm", "2x Ø|10.2|9.9| THRU"),
            (Tolerance::Limits { upper: 0.015, lower: 0.0 }, "mm", "2x Ø|10.015|10.000| THRU"),
            (fit("H7", false), "mm", "2x Ø10 H7 THRU"),
            (fit("H7/g6", false), "mm", "2x Ø10 H7/g6 THRU"),
            (fit("H7", true), "mm", "2x Ø10 H7|+0.015|0| THRU"),
            (fit("g6", true), "mm", "2x Ø10 g6|-0.005|-0.014| THRU"),
        ] {
            assert_eq!(say(t, unit).as_deref(), Ok(want));
        }
        for t in [dev(-0.1, 0.1), Tolerance::Equal(-0.1), fit("H7/g6", true), fit("Z9", true)] {
            assert!(say(t.clone(), "mm").is_err(), "{t:?}");
        }
        // an angle in degrees, and a fit that means nothing on one
        let angle = |t| {
            let d = Dim { shape: DimShape::Angle { a: [DVec3::ZERO, DVec3::X], b: [DVec3::ZERO, DVec3::new(1.0, 0.0, 1.0)] }, prefix: String::new(), suffix: String::new(), ..dim(t) };
            let spec = Spec { dimensions: false, dims: vec![d], unit: "in".into(), ..Default::default() };
            let (page, faults) = compose(&block(), &spec).unwrap();
            let t = texts(&page).into_iter().map(String::from).collect::<Vec<_>>();
            (t, faults.len())
        };
        assert!(angle(Tolerance::Equal(0.5)).0.contains(&"135° ±0.5°".to_string()));
        let (t, _) = angle(dev(1.0, -0.5));
        assert!(t.contains(&"+1.0°".to_string()) && t.contains(&"-0.5°".to_string()), "{t:?}");
        assert_eq!(angle(fit("H7", false)).1, 1);
    }

    #[test]
    fn ordinates_are_written_at_the_end_of_a_line_from_the_point() {
        let views = block();
        let mut spec = Spec { dimensions: false, ..Default::default() };
        let ord = |id, x: f64, z: f64, dir, offset: (f64, f64)| Dim {
            id, view: ViewKind::Front, offset: offset.into(), prefix: String::new(), suffix: String::new(), tolerance: None, label: None,
            shape: DimShape::Ordinate { origin: DVec3::ZERO, at: DVec3::new(x, 5.0, z), dir },
        };
        let (across, up) = (DimDir::Horizontal, DimDir::Vertical);
        spec.dims = vec![ord(0, 0.0, 0.0, across, (0.0, -14.0)), ord(1, 12.5, 7.0, across, (4.0, -20.0)), ord(2, 30.0, 40.0, up, (-15.0, 0.0)), ord(3, 1.0, 1.0, DimDir::Aligned, (0.0, 9.0))];
        let (page, faults) = compose(&views, &spec).unwrap();
        let t = texts(&page);
        assert!(["0", "12.5", "40"].iter().all(|w| t.contains(w)), "{t:?}");
        assert_eq!(faults.iter().map(|f| f.0).collect::<Vec<_>>(), vec![Part::Dim(3)]);
        let v = page.views[0];
        for (i, at) in [(0, (0.0, 0.0)), (1, (12.5, 7.0)), (2, (30.0, 40.0))] {
            let b = &page.dims[i];
            let p = v.to_sheet(at.into());
            assert!((b.anchor - p).length() < 1e-9 && (b.centre - p - spec.dims[i].offset).length() < 1e-9);
            // one line, from beside the point to the edge of the text
            let l: Vec<&Vec<DVec2>> = page.items.iter().filter_map(|q| if let Item::Line { pts, pen: Pen::Thin } = q { Some(pts) } else { None }).filter(|l| (l[0] - p).length() < 1.6).collect();
            assert!(l.len() == 1 && l[0].len() == if i == 1 { 4 } else { 2 }, "{l:?}");
            let off = (*l[0].last().unwrap() - b.centre).abs();
            assert!((off.y - b.half.y).abs() < 1e-9 || (off.x - b.half.x).abs() < 1e-9, "{off}");
        }
    }

    #[test]
    fn a_dimensions_text_goes_where_it_is_put() {
        let views = block();
        let mut spec = Spec { dimensions: false, ..Default::default() };
        spec.dims = vec![Dim { id: 9, view: ViewKind::Front, shape: DimShape::Linear { a: DVec3::ZERO, b: DVec3::new(60.0, 0.0, 0.0), dir: DimDir::Horizontal, jog: false }, offset: DVec2::new(7.0, -11.0), prefix: String::new(), suffix: String::new(), tolerance: None, label: None }];
        let (page, _) = compose(&views, &spec).unwrap();
        let b = &page.dims[0];
        assert!(b.id == 9 && (b.centre - b.anchor - DVec2::new(7.0, -11.0)).length() < 1e-9);
        let v = page.views[0];
        assert!((b.anchor - v.to_sheet(DVec2::new(30.0, 0.0))).length() < 1e-9);
        assert!((v.to_view(v.to_sheet(DVec2::new(3.0, 4.0))) - DVec2::new(3.0, 4.0)).length() < 1e-9);
    }
}
