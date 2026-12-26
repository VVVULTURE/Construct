//! Exact sizes of picked geometry, and what lies between two picks.

use crate::engine::Engine;
use crate::{BodyId, EdgeRef, FaceRef, naming};
use construct_geom::{CurveKind, EdgeH, EdgeInfo, FaceH, FaceInfo, KResult, MassProps, SurfaceKind};
use glam::DVec3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Pick {
    /// The end of an edge nearest to a point.
    Corner(EdgeRef, DVec3),
    Edge(EdgeRef),
    Face(FaceRef),
    Body(BodyId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Size {
    Corner(DVec3),
    Edge(EdgeInfo),
    Face(FaceInfo),
    /// None for a body without mass properties.
    Body(Option<MassProps>),
}

impl Size {
    /// The direction a line runs or a flat face looks; whether it is a face's.
    fn dir(&self) -> Option<(DVec3, bool)> {
        match self {
            Size::Edge(e) if e.kind == CurveKind::Line => (e.end - e.start).try_normalize().map(|d| (d, false)),
            Size::Face(f) if f.kind == SurfaceKind::Plane => f.normal.try_normalize().map(|d| (d, true)),
            _ => None,
        }
    }
    fn centre(&self) -> Option<DVec3> {
        match self {
            Size::Corner(p) => Some(*p),
            Size::Edge(e) => e.circle.map(|c| c.0),
            Size::Face(f) if f.kind == SurfaceKind::Sphere => f.axis.map(|a| a.0),
            _ => None,
        }
    }
    /// A round face's axis: a point and its direction.
    fn axis(&self) -> Option<(DVec3, DVec3)> {
        match self {
            Size::Edge(e) => e.circle.map(|c| (c.0, c.1)),
            Size::Face(f) if matches!(f.kind, SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::Torus) => f.axis.map(|a| (a.0, a.1)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    pub sizes: Vec<Size>,
    /// The shortest way between the two picks' surfaces, and its ends.
    pub gap: Option<(f64, DVec3, DVec3)>,
    /// The angle between two lines, two flat faces or a line and a face, 0 to 90 degrees; of
    /// two edges that meet, the angle of the corner they make.
    pub angle: Option<f64>,
    /// From centre to centre of two round picks or points, when there is more to say than the
    /// gap.
    pub centres: Option<f64>,
    /// Between two parallel axes, square across.
    pub axes: Option<f64>,
}

pub(crate) fn angle(a: &Size, b: &Size) -> Option<f64> {
    let ((da, fa), (db, fb)) = (a.dir()?, b.dir()?);
    let deg = |c: f64| c.clamp(-1.0, 1.0).acos().to_degrees();
    if let (Size::Edge(x), Size::Edge(y)) = (a, b) {
        for (p, q) in [(x.start, x.end), (x.end, x.start)] {
            for (r, s) in [(y.start, y.end), (y.end, y.start)] {
                if p.distance(r) < 1e-6 && q.distance(s) > 1e-6 {
                    return Some(deg((q - p).normalize_or_zero().dot((s - r).normalize_or_zero())));
                }
            }
        }
    }
    let flat = deg(da.dot(db).abs());
    Some(if fa == fb { flat } else { 90.0 - flat })
}

impl Engine {
    /// Sizes of one or two picks of the last recompute.
    pub fn measure(&mut self, picks: &[Pick]) -> Result<Measured, String> {
        if picks.is_empty() || picks.len() > 2 {
            return Err("pick one or two things to measure".into());
        }
        let mut handles = Vec::new();
        let mut sizes = Vec::new();
        for p in picks {
            let ke = |e: construct_geom::KernelError| e.to_string();
            let (h, size) = match p {
                Pick::Edge(e) => {
                    let h = self.find_edge(e)?;
                    let (all, i) = self.whole_edge(e.body, h).map_err(ke)?;
                    (all, Size::Edge(i))
                }
                Pick::Corner(e, near) => {
                    let h = self.find_edge(e)?;
                    let i = self.kernel().edge_info(h).map_err(ke)?;
                    let at = if i.start.distance(*near) <= i.end.distance(*near) { i.start } else { i.end };
                    (vec![self.kernel().point(at).map_err(ke)?], Size::Corner(at))
                }
                Pick::Face(f) => {
                    let h = self.find_face(f)?;
                    let (all, i) = self.whole_face(f.body, h).map_err(ke)?;
                    (all, Size::Face(i))
                }
                Pick::Body(b) => {
                    let h = self.body_to_measure(*b).ok_or_else(|| format!("{b} has no exact geometry"))?;
                    (vec![h], Size::Body(self.kernel().mass(h).ok()))
                }
            };
            handles.push(h);
            sizes.push(size);
        }
        let mut m = Measured { gap: None, angle: None, centres: None, axes: None, sizes };
        if let [a, b] = &handles[..] {
            for x in a {
                for y in b {
                    let g = self.kernel().distance(*x, *y).map_err(|e| e.to_string())?;
                    if m.gap.is_none_or(|old| g.0 < old.0) {
                        m.gap = Some(g);
                    }
                }
            }
            let (a, b) = (&m.sizes[0], &m.sizes[1]);
            m.angle = angle(a, b);
            if let (Some(p), Some(q)) = (a.centre(), b.centre())
                && !matches!((a, b), (Size::Corner(_), Size::Corner(_)))
            {
                m.centres = Some(p.distance(q));
            }
            if let (Some((p, d)), Some((q, e))) = (a.axis(), b.axis())
                && d.cross(e).length() < 1e-9 * d.length() * e.length()
            {
                m.axes = Some((q - p).cross(d.normalize()).length());
            }
        }
        Ok(m)
    }
}

impl Engine {
    /// The kernel makes a full circle of two halves: both, when they close, as one edge.
    fn whole_edge(&mut self, body: BodyId, h: EdgeH) -> KResult<(Vec<EdgeH>, EdgeInfo)> {
        let mut i = self.kernel().edge_info(h)?;
        let (Some((c, n, r)), Some(b)) = (i.circle, self.body_to_measure(body)) else { return Ok((vec![h], i)) };
        let mut all = Vec::new();
        let mut length = 0.0;
        for e in self.kernel().edges(b)? {
            let o = self.kernel().edge_info(e)?;
            if o.circle.is_some_and(|(c2, n2, r2)| c.distance(c2) < 1e-6 && (r - r2).abs() < 1e-6 && n.cross(n2).length() < 1e-6) {
                length += o.length;
                all.push(e);
            }
        }
        if all.len() < 2 || (length - std::f64::consts::TAU * r).abs() > 1e-6 * r {
            return Ok((vec![h], i));
        }
        i.length = length;
        i.end = i.start;
        Ok((all, i))
    }

    /// The same for a round wall: its pieces that meet along a straight edge, as one face.
    fn whole_face(&mut self, body: BodyId, h: FaceH) -> KResult<(Vec<FaceH>, FaceInfo)> {
        let mut i = self.kernel().face_info(h)?;
        let (Some((c, n, r)), Some(b), SurfaceKind::Cylinder | SurfaceKind::Cone) = (i.axis, self.body_to_measure(body), i.kind) else { return Ok((vec![h], i)) };
        let map = self.kernel().edge_face_map(b)?;
        let mut all = vec![h];
        let mut at = 0;
        while at < all.len() {
            let here = all[at];
            for (e, faces) in map.iter().filter(|m| m.1.contains(&here)) {
                for f in faces {
                    if all.contains(f) || self.kernel().edge_info(*e)?.kind != CurveKind::Line {
                        continue;
                    }
                    let o = self.kernel().face_info(*f)?;
                    if o.kind == i.kind
                        && o.axis.is_some_and(|(c2, n2, r2)| (c2 - c).cross(n.normalize()).length() < 1e-6 && (r - r2).abs() < 1e-6 && n.cross(n2).length() < 1e-6)
                    {
                        i.area += o.area;
                        all.push(*f);
                    }
                }
            }
            at += 1;
        }
        Ok((all, i))
    }

    pub(crate) fn find_edge(&mut self, r: &EdgeRef) -> Result<EdgeH, String> {
        let names = self.names(r.body).ok_or_else(|| format!("{} has no exact geometry", r.body))?;
        naming::resolve_edge(self.kernel(), &names, r).get().ok_or_else(|| format!("edge {} is gone", r.name))
    }
    pub(crate) fn find_face(&mut self, r: &FaceRef) -> Result<FaceH, String> {
        let names = self.names(r.body).ok_or_else(|| format!("{} has no exact geometry", r.body))?;
        naming::resolve_face(self.kernel(), &names, r).get().ok_or_else(|| format!("face {} is gone", r.name))
    }
}
