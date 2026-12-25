//! Holding tabs: short bridges that are left standing when a part is cut out all round, so that it stays where it is.
//! They go where the outline is straight, or nearly so, with enough on both sides to hold on to.

use super::*;

/// How many tabs each outline gets, how wide the narrowest place of each is, and how high (mm). A beam cuts all the way
/// through or not at all: there the height means nothing.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Tabs {
    pub count: u32,
    pub width: f64,
    pub height: f64,
}

/// A place where a cut is broken off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tab {
    /// On the way of the cutter's middle, half way over the tab.
    pub at: DVec2,
    /// Along the way, and away from the part.
    pub along: DVec2,
    pub out: DVec2,
    pub width: f64,
    /// Half the cut's width.
    pub r: f64,
    /// How far the middle of the cutter is from the wall.
    pub off: f64,
    /// What stands there ends at this height.
    pub top: f64,
}

/// How much of its width the outline may bend by along a tab (a choice, with no source).
const BENT: f64 = 0.1;

impl Tab {
    /// Half the length of the way that is left out: what stands is as wide as asked only a cutter's radius in from both ends.
    pub fn half(&self) -> f64 {
        self.width / 2.0 + self.r
    }
    /// Whether a place on the way of the cutter's middle belongs to it.
    pub(crate) fn over(&self, p: DVec2) -> bool {
        let d = p - self.at;
        d.dot(self.along).abs() < self.half() && d.dot(self.out).abs() < self.r + self.off
    }
    /// The pieces of a straight way: where each ends, as a share of it, and whether it goes over a tab.
    pub(crate) fn pieces(tabs: &[Tab], a: DVec2, b: DVec2, under: f64) -> Vec<(f64, Option<f64>)> {
        let mut ends = vec![1.0];
        for t in tabs.iter().filter(|t| t.top > under) {
            let (from, to) = ((a - t.at).dot(t.along), (b - t.at).dot(t.along));
            for side in [-t.half(), t.half()] {
                if (from < side) != (to < side) {
                    ends.push((side - from) / (to - from));
                }
            }
        }
        ends.sort_by(f64::total_cmp);
        ends.dedup();
        let mut last = 0.0;
        let mut out: Vec<(f64, Option<f64>)> = Vec::new();
        for e in ends {
            let middle = a.lerp(b, (last + e) / 2.0);
            let top = tabs.iter().filter(|t| t.top > under && t.over(middle)).map(|t| t.top).max_by(f64::total_cmp);
            match out.last_mut() {
                Some(l) if l.1 == top => l.0 = e,
                _ => out.push((e, top)),
            }
            last = e;
        }
        out
    }
}

/// Whether a place lies within a closed line.
pub(crate) fn within(line: &[DVec2], p: DVec2) -> bool {
    let next = line.iter().cycle().skip(1);
    line.iter().zip(next).filter(|(a, b)| (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y)).count() % 2 == 1
}

/// How far it is from a place to the nearest pieces of an outline that way, the nearest first.
fn ahead(outline: &[(DVec2, DVec2)], from: DVec2, way: DVec2) -> Vec<f64> {
    let mut out: Vec<f64> = outline
        .iter()
        .filter_map(|(a, b)| {
            let (sa, sb) = (way.perp_dot(*a - from), way.perp_dot(*b - from));
            ((sa <= 0.0) != (sb <= 0.0)).then(|| (*a + (*b - *a) * (sa / (sa - sb)) - from).dot(way))
        })
        .filter(|d| *d > 0.0)
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

/// Places for tabs along `path`, the closed way of a cut whose middle goes `off` from the wall and which is `2 r` wide.
/// `outline` is the part's, and `stock` says where there is something to hold on to. None for a way round a hole. There
/// may be fewer than asked for.
pub(crate) fn places(path: &[DVec2], outline: &[(DVec2, DVec2)], off: f64, r: f64, ask: &Tabs, top: f64, stock: &dyn Fn(DVec2) -> bool) -> Option<Vec<Tab>> {
    let n = path.len();
    let mut far = vec![0.0];
    for k in 0..n {
        far.push(far[k] + (path[(k + 1) % n] - path[k]).length());
    }
    let long = far[n];
    let wall = Outline::new(outline, off + 1.0);
    // round a hole the wall is outside
    let (k, near) = (0..n).find_map(|k| wall.nearest(path[k]).map(|q| (k, q)))?;
    if !within(path, near + (near - path[k]) * 0.01) || ask.count == 0 {
        return None;
    }
    let on = |s: f64| {
        let s = s.rem_euclid(long);
        let k = far.partition_point(|f| *f <= s).clamp(1, n) - 1;
        path[k].lerp(path[(k + 1) % n], ((s - far[k]) / (far[k + 1] - far[k]).max(1e-12)).min(1.0))
    };
    let span = ask.width + 2.0 * r;
    let step = (long / 2000.0).max(0.25);
    let fits = |s: f64| -> Option<(Tab, f64)> {
        // a millimetre more at both ends, to be off the corners
        let whole = span + 2.0;
        let (a, b) = (on(s - whole / 2.0), on(s + whole / 2.0));
        let along = (b - a).try_normalize()?;
        let m = ((whole / 0.25).ceil() as usize).clamp(8, 200);
        let bent = (0..=m).map(|k| along.perp_dot(on(s + whole * (k as f64 / m as f64 - 0.5)) - a).abs()).fold(0.0, f64::max);
        if bent > BENT * ask.width || (b - a).length() < 0.98 * whole {
            return None;
        }
        let at = on(s);
        let out = [along.perp(), -along.perp()].into_iter().find(|o| within(path, at - *o * (bent + 0.05)) && !within(path, at + *o * (bent + 0.05)))?;
        // on both sides there has to be as much to hold on to as the tab is wide
        let good = [-0.5, 0.0, 0.5].iter().all(|k| {
            let p = at + along * ask.width * *k;
            let inward = ahead(outline, p, -out);
            let next = ahead(outline, p, out);
            let edge = p + out * (r + ask.width);
            inward.first().is_some_and(|w| *w < off + bent + 0.1) && inward.get(1).is_none_or(|t| t - inward[0] >= ask.width) && next.first().is_none_or(|d| *d >= r + ask.width) && stock(edge)
        });
        good.then_some((Tab { at, along, out, width: ask.width, r, off, top }, bent))
    };
    let all: Vec<(f64, Tab, f64)> = (0..(long / step) as usize).filter_map(|k| fits(k as f64 * step).map(|t| (k as f64 * step, t.0, t.1))).collect();
    let round = |a: f64, b: f64| { let d = (a - b).abs(); d.min(long - d) };
    // as evenly as can be: from each place on, the nearest to where the others ought to be
    let spread = |from: &[&(f64, Tab, f64)]| -> (Vec<Tab>, f64) {
        let mut best: (Vec<Tab>, f64) = (vec![], f64::INFINITY);
        for first in from {
            let mut took: Vec<&(f64, Tab, f64)> = vec![];
            let mut worst = 0.0f64;
            for k in 0..ask.count {
                let want = (first.0 + long * k as f64 / ask.count as f64).rem_euclid(long);
                let i = from.partition_point(|c| c.0 < want);
                let near = [from[i % from.len()], from[(i + from.len() - 1) % from.len()]].into_iter().min_by(|a, b| round(a.0, want).total_cmp(&round(b.0, want))).expect("two");
                if took.iter().all(|t| round(t.0, near.0) >= span + ask.width) {
                    worst = worst.max(round(near.0, want));
                    took.push(near);
                }
            }
            if took.len() > best.0.len() || took.len() == best.0.len() && worst < best.1 - 1e-9 {
                best = (took.iter().map(|t| t.1).collect(), worst);
            }
        }
        best
    };
    let straight: Vec<&(f64, Tab, f64)> = all.iter().filter(|c| c.2 < 0.03).collect();
    let (tabs, off) = spread(&straight);
    if tabs.len() == ask.count as usize && off <= long / (2.0 * ask.count as f64) {
        return Some(tabs);
    }
    let bent = spread(&all.iter().collect::<Vec<_>>());
    Some(if bent.0.len() > tabs.len() || bent.0.len() == tabs.len() && bent.1 < off / 2.0 { bent.0 } else { tabs })
}
