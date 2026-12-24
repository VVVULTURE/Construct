//! Where the balloons of a drawing point: at a place of the part the view shows, not at its
//! middle, which may be in a hole or behind another part.

use crate::BomRow;
use construct_drawing::sheet::{self, Along};
use construct_drawing::{Spec, ViewKind};
use construct_geom::Quality;
use construct_model::BodyId;
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

/// The triangles of each visible solid.
pub(crate) type Meshes = Vec<(BodyId, Vec<[DVec3; 3]>)>;

/// The shown place of each row of the parts list, by view and what it cuts or leaves out.
pub(crate) type Places = BTreeMap<String, Vec<Option<DVec3>>>;

pub(crate) fn meshes(engine: &mut Engine, scene: &Scene) -> Result<Meshes, String> {
    let mut out = Vec::new();
    for b in scene.bodies.iter().filter(|b| b.visible) {
        let SceneBodyKind::Solid { h, .. } = b.kind else { continue };
        let m = engine.kernel().tessellate(h, Quality::default()).map_err(|e| e.to_string())?;
        let at = |i: &u32| glam::Vec3::from(m.positions[*i as usize]).as_dvec3();
        out.push((b.id, m.indices.chunks_exact(3).map(|t| [at(&t[0]), at(&t[1]), at(&t[2])]).collect()));
    }
    Ok(out)
}

/// Samples along the longer side of what is looked at.
const FINE: f64 = 320.0;

/// The nearest body at each of a grid of places, and how near the eye it is there.
struct Seen {
    lo: DVec2,
    step: f64,
    size: [usize; 2],
    cells: Vec<Option<(u32, f64)>>,
}

impl Seen {
    /// Looks at what lies in a window; `shown` tells whether a place is there to be seen.
    fn look(tris: &[(u32, [DVec3; 3])], lo: DVec2, hi: DVec2, shown: &dyn Fn(DVec3) -> bool) -> Seen {
        let step = ((hi - lo).max_element() / FINE).max(1e-9);
        let size = [0, 1].map(|i| (((hi - lo)[i] / step).ceil() as usize).max(1));
        let mut s = Seen { lo, step, size, cells: vec![None; size[0] * size[1]] };
        for (b, t) in tris {
            let p = t.map(|q| (q.truncate() - lo) / step);
            let area = (p[1] - p[0]).perp_dot(p[2] - p[0]);
            if area.abs() < 1e-12 {
                continue;
            }
            let (low, high) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            // the places whose middle may lie in it
            let range = |i: usize| ((low[i] - 0.5).ceil().max(0.0) as usize)..(((high[i] - 0.5).floor() + 1.0).clamp(0.0, size[i] as f64) as usize);
            for y in range(1) {
                for x in range(0) {
                    let q = DVec2::new(x as f64 + 0.5, y as f64 + 0.5);
                    let w = [0, 1, 2].map(|i| (p[(i + 1) % 3] - q).perp_dot(p[(i + 2) % 3] - q) / area);
                    if w.iter().any(|w| *w < -1e-9) {
                        continue;
                    }
                    let z = t[0].z * w[0] + t[1].z * w[1] + t[2].z * w[2];
                    let at = y * size[0] + x;
                    if s.cells[at].is_none_or(|c| z > c.1) && shown((lo + q * step).extend(z)) {
                        s.cells[at] = Some((*b, z));
                    }
                }
            }
        }
        s
    }

    /// How many places show a body.
    fn count(&self, b: u32) -> usize {
        self.cells.iter().flatten().filter(|c| c.0 == b).count()
    }

    /// A place well inside what is seen of a body, as near its middle as that allows.
    fn inside(&self, b: u32) -> Option<DVec3> {
        let [w, h] = self.size;
        let own = |i: usize| matches!(self.cells[i], Some((o, _)) if o == b);
        // steps to the nearest place that shows something else
        let mut far = vec![0u32; w * h];
        let mut most = 0;
        for i in 0..w * h {
            if own(i) {
                let left = if i % w > 0 { far[i - 1] } else { 0 };
                far[i] = 1 + left.min(if i >= w { far[i - w] } else { 0 });
            }
        }
        for i in (0..w * h).rev() {
            if own(i) {
                let right = if i % w + 1 < w { far[i + 1] } else { 0 };
                far[i] = far[i].min(1 + right.min(if i + w < w * h { far[i + w] } else { 0 }));
                most = most.max(far[i]);
            }
        }
        let place = |i: usize| DVec2::new((i % w) as f64, (i / w) as f64);
        let all: Vec<usize> = (0..w * h).filter(|i| own(*i)).collect();
        let mid = all.iter().fold(DVec2::ZERO, |s, i| s + place(*i)) / all.len().max(1) as f64;
        let best = all.into_iter().filter(|i| far[*i] * 2 >= most).min_by(|a, b| place(*a).distance_squared(mid).total_cmp(&place(*b).distance_squared(mid)))?;
        Some((self.lo + (place(best) + 0.5) * self.step).extend(self.cells[best]?.1))
    }
}

/// The part of a triangle where `inside` is not below 0.
fn part(t: &[DVec3; 3], inside: impl Fn(DVec3) -> f64) -> Vec<[DVec3; 3]> {
    let d = t.map(inside);
    let mut left: Vec<DVec3> = Vec::new();
    for i in 0..3 {
        let j = (i + 1) % 3;
        if d[i] >= 0.0 {
            left.push(t[i]);
        }
        if (d[i] >= 0.0) != (d[j] >= 0.0) {
            left.push(t[i] + (t[j] - t[i]) * (d[i] / (d[i] - d[j])));
        }
    }
    (2..left.len()).map(|i| [left[0], left[i - 1], left[i]]).collect()
}

/// For each row of the parts list, a place where a view shows one of its bodies.
pub(crate) fn places(meshes: &Meshes, spec: &Spec, view: ViewKind, offsets: &BTreeMap<BodyId, DVec3>, rows: &[&BomRow]) -> Result<Vec<Option<DVec3>>, String> {
    let ax = sheet::axes(spec, view)?;
    let detail = if let ViewKind::Detail(n) = view { spec.details.iter().find(|d| d.name == n) } else { None };
    let base = detail.map_or(view, |d| d.of);
    let cut = match base {
        ViewKind::Section(n) if spec.cuts(base) => Some(spec.sections.iter().find(|s| s.name == n).ok_or("its section is gone")?),
        _ => None,
    };
    // what the breaks leave out across and up the view
    let gone: Vec<(usize, f64, f64)> = if matches!(view, ViewKind::Iso | ViewKind::Named(_) | ViewKind::Detail(_)) {
        vec![]
    } else {
        let one = |b: &sheet::Break, i: usize| {
            let c = b.along.dir().dot(ax.way(i)?);
            (c.abs() > 1.0 - 1e-9).then(|| (i, (b.from * c).min(b.to * c), (b.from * c).max(b.to * c)))
        };
        spec.breaks.iter().flat_map(|b| [one(b, 0), one(b, 1)]).flatten().collect()
    };
    let along = usize::from(cut.is_some_and(|s| s.upright()));
    let cut = cut.map(|s| s.bands(spec)).transpose()?;
    let front = ax.on.dot(ax.eye);
    let shown = |p: DVec3| {
        let cut = cut.as_ref().is_some_and(|c| c.iter().any(|b| p[along] >= b.0 && p[along] <= b.1 && b.2.is_some_and(|d| p.z - front > d + 1e-6)));
        !cut && !gone.iter().any(|(i, a, b)| p[*i] > *a && p[*i] < *b) && detail.is_none_or(|d| p.truncate().distance(DVec2::from(d.at)) < d.radius)
    };
    // seen from the view: across, up and toward the eye
    let mut tris: Vec<(u32, [DVec3; 3])> = Vec::new();
    for (i, (id, m)) in meshes.iter().enumerate() {
        let off = if base == ViewKind::Iso { offsets.get(id).copied().unwrap_or_default() } else { DVec3::ZERO };
        let seen = |p: DVec3| ax.project(p).extend(p.dot(ax.eye));
        match ax.fold {
            None => tris.extend(m.iter().map(|t| (i as u32, t.map(|p| seen(p + off))))),
            // each half as far as the bend, the second turned
            Some(f) => {
                for half in 0..2 {
                    tris.extend(m.iter().flat_map(|t| part(t, |p| f.inside(half, p))).map(|t| (i as u32, t.map(|p| seen(f.unfold(half, p))))));
                }
            }
        }
    }
    let bounds = |of: Option<u32>| {
        tris.iter().filter(|t| of.is_none_or(|o| o == t.0)).flat_map(|t| t.1).fold(None, |b: Option<(DVec2, DVec2)>, p| {
            let p = p.truncate();
            Some(b.map_or((p, p), |(l, h)| (l.min(p), h.max(p))))
        })
    };
    let window = |of: Option<u32>| {
        let (l, h) = bounds(of)?;
        Some(detail.map_or((l, h), |d| (l.max(DVec2::from(d.at) - d.radius), h.min(DVec2::from(d.at) + d.radius)))).filter(|(l, h)| l.cmple(*h).all())
    };
    let Some((lo, hi)) = window(None) else { return Ok(vec![None; rows.len()]) };
    let whole = Seen::look(&tris, lo, hi, &shown);
    let one = |r: &&BomRow| {
        let of: Vec<u32> = r.bodies.iter().filter_map(|b| meshes.iter().position(|m| m.0 == *b)).map(|i| i as u32).collect();
        let counts: Vec<usize> = of.iter().map(|b| whole.count(*b)).collect();
        let most = counts.iter().copied().max().unwrap_or(0);
        let at = if most > 0 {
            // the first that is seen well, not the one that happens to show a little more
            whole.inside(of[counts.iter().position(|c| c * 2 >= most)?])
        } else {
            // too thin for the grid, or hidden: looked at closely
            of.iter().find_map(|b| {
                let (l, h) = window(Some(*b))?;
                Seen::look(&tris, l, h, &shown).inside(*b)
            })
        }?;
        let at = ax.right * at.x + ax.up * at.y + ax.eye * at.z;
        Some(ax.fold.map_or(at, |f| f.refold(at)))
    };
    Ok(rows.iter().map(one).collect())
}

/// What a view's places hang on besides the model.
pub(crate) fn key(spec: &Spec, view: ViewKind) -> String {
    let detail = if let ViewKind::Detail(n) = view { spec.details.iter().find(|d| d.name == n) } else { None };
    let base = detail.map_or(view, |d| d.of);
    let section = if let ViewKind::Section(n) = base { spec.sections.iter().find(|s| s.name == n) } else { None };
    let breaks: Vec<(Along, f64, f64)> = spec.breaks.iter().map(|b| (b.along, b.from, b.to)).collect();
    let named = if let ViewKind::Named(n) = base { spec.named.iter().find(|d| d.id == n) } else { None };
    format!("{view:?} {detail:?} {section:?} {named:?} {breaks:?} {}", if base == ViewKind::Iso { spec.explode } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(b: u32, lo: DVec2, hi: DVec2, z: f64) -> [(u32, [DVec3; 3]); 2] {
        let p = |x, y| DVec3::new(x, y, z);
        [(b, [p(lo.x, lo.y), p(hi.x, lo.y), p(hi.x, hi.y)]), (b, [p(lo.x, lo.y), p(hi.x, hi.y), p(lo.x, hi.y)])]
    }

    #[test]
    fn the_nearest_is_seen_and_pointed_at_well_inside() {
        let (o, full) = (DVec2::ZERO, DVec2::splat(10.0));
        let mut t: Vec<_> = square(0, o, full, 0.0).to_vec();
        // all but a strip 2 wide at the right is behind this one
        t.extend(square(1, o, DVec2::new(8.0, 10.0), 5.0));
        let s = Seen::look(&t, o, full, &|_| true);
        assert!((s.count(0) as f64 / s.cells.len() as f64 - 0.2).abs() < 0.01, "{}", s.count(0));
        let p = s.inside(0).unwrap();
        assert!((p.x - 9.0).abs() < 0.6 && (p.y - 5.0).abs() < 0.1 && p.z == 0.0, "{p}");
        // what is cut away shows what is behind it
        let s = Seen::look(&t, o, full, &|p| p.z < 3.0);
        assert_eq!((s.count(0), s.count(1)), (s.cells.len(), 0));
        assert!(s.inside(1).is_none());
    }
}
