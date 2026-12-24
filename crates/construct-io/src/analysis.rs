//! What the Inspect analyses show: curvature combs along edges, lines of even parameter over
//! faces, how tight the inside curves are for a round tool, and what can be reached from one
//! direction.

use construct_model::BodyId;
use construct_model::engine::{Engine, Scene, SceneBody, SceneBodyKind};
use glam::{DVec2, DVec3};
use std::collections::HashMap;

/// Points along a line, each with the way it bends there, as long as the curvature in 1/mm.
pub type Comb = Vec<(DVec3, DVec3)>;

/// What to work out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ask {
    pub edges: Vec<(BodyId, String)>,
    /// Teeth along each edge, 2 to 100.
    pub edge_teeth: usize,
    pub faces: Vec<(BodyId, String)>,
    /// Lines over each face, one way and the other, up to 20.
    pub lines: (usize, usize),
    pub line_teeth: usize,
    /// Inside radii of the visible bodies.
    pub inside: bool,
    /// What the visible bodies show to this side.
    pub reach: Option<DVec3>,
    /// How the visible solids would be to mould, the mould opening along this.
    pub advice: Option<DVec3>,
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    pub edges: Vec<Comb>,
    pub lines: Vec<Comb>,
    pub inside: Vec<Inside>,
    pub reach: Vec<Reach>,
    pub advice: Vec<crate::advice::Advice>,
    /// What could not be worked out.
    pub notes: Vec<String>,
}

/// How tightly a body curves inwards, which is what a round tool has to fit.
#[derive(Debug, Clone, PartialEq)]
pub struct Inside {
    pub body: BodyId,
    /// The inward curvature (1/mm, 0 where there is none) at every corner of every triangle.
    pub corners: Vec<f32>,
    /// The tightest inside radius, if anything curves inwards.
    pub tightest: Option<f64>,
    /// Edges where two faces meet in a sharp inside corner, by their place in the body's mesh.
    pub sharp: Vec<usize>,
}

/// What of a body can be reached from one side.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    pub body: BodyId,
    /// For each face, its area and how much of that can be reached.
    pub faces: Vec<(f64, f64)>,
    /// The body's triangles, cut up where the answer changes.
    pub pieces: Vec<Piece>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub at: [DVec3; 3],
    /// The surface's normal at each corner.
    pub normals: [DVec3; 3],
    /// Whether it can be reached.
    pub free: bool,
}

/// Works out everything asked for.
pub fn analyse(engine: &mut Engine, scene: &Scene, ask: &Ask) -> Found {
    let mut out = Found::default();
    let of = |list: &[(BodyId, String)], faces: bool, out: &mut Found| -> Vec<u32> {
        let mut hs = Vec::new();
        for (id, name) in list {
            let at = scene.body(*id).and_then(|b| {
                let names = if faces { &b.face_names } else { &b.edge_names };
                let i = names.iter().position(|n| n == name)?;
                (!matches!(b.kind, SceneBodyKind::Mesh)).then(|| if faces { b.mesh.faces[i] } else { b.mesh.edges[i].0 })
            });
            match at {
                Some(h) => hs.push(h),
                None => out.notes.push(match scene.body(*id) {
                    None => format!("{name}: its body is not in the design any more"),
                    Some(b) if matches!(b.kind, SceneBodyKind::Mesh) => format!("{name} has no exact geometry to read"),
                    Some(b) => format!("{name} is not on {} any more", b.name),
                }),
            }
        }
        hs
    };
    for h in of(&ask.edges, false, &mut out) {
        match engine.kernel().edge_comb(h, ask.edge_teeth.clamp(2, 100)) {
            Ok(c) => out.edges.push(c),
            Err(e) => out.notes.push(e.to_string()),
        }
    }
    for h in of(&ask.faces, true, &mut out) {
        match engine.kernel().isolines(h, ask.lines.0.min(20), ask.lines.1.min(20), ask.line_teeth.clamp(2, 400)) {
            Ok(c) => out.lines.extend(c),
            Err(e) => out.notes.push(e.to_string()),
        }
    }
    if ask.inside {
        for b in scene.bodies.iter().filter(|b| b.visible) {
            match inside_radii(engine, b) {
                Ok(Some(i)) => out.inside.push(i),
                Ok(None) => {}
                Err(e) => out.notes.push(format!("{}: {e}", b.name)),
            }
        }
    }
    if let Some(d) = ask.reach {
        match reach(engine, scene, d) {
            Ok(r) => out.reach = r,
            Err(e) => out.notes.push(e),
        }
    }
    if let Some(d) = ask.advice {
        for b in scene.bodies.iter().filter(|b| b.visible && !matches!(b.kind, SceneBodyKind::Sheet { .. })) {
            match crate::advice::advise(engine, scene, b.id, d) {
                Ok(a) => out.advice.push(a),
                Err(e) => out.notes.push(e),
            }
        }
    }
    out
}

/// The inside radii of one body; none for a mesh, which has no exact curvature.
pub fn inside_radii(engine: &mut Engine, b: &SceneBody) -> Result<Option<Inside>, String> {
    let h = match &b.kind {
        SceneBodyKind::Solid { h, .. } | SceneBodyKind::Sheet { h, .. } => *h,
        SceneBodyKind::Mesh => return Ok(None),
    };
    let m = &b.mesh;
    let mut corners = vec![0f32; m.indices.len()];
    let mut tightest = 0f64;
    let mut by_face: Vec<Vec<usize>> = vec![Vec::new(); m.faces.len()];
    for t in 0..m.indices.len() / 3 {
        by_face[m.tri_face[t] as usize].push(t);
    }
    for (f, tris) in by_face.iter().enumerate() {
        let mut ids: Vec<u32> = tris.iter().flat_map(|t| m.indices[t * 3..t * 3 + 3].iter().copied()).collect();
        ids.sort_unstable();
        ids.dedup();
        let at: Vec<DVec3> = ids.iter().map(|i| glam::Vec3::from(m.positions[*i as usize]).as_dvec3()).collect();
        let k = engine.kernel().curvature_at(m.faces[f], &at).map_err(|e| format!("{}: {e}", b.face_names[f]))?;
        for t in tris {
            let own: [f64; 3] = std::array::from_fn(|j| ids.binary_search(&m.indices[t * 3 + j]).map_or(0.0, |i| k[i].1));
            // the tip of a cone has no curvature of its own: it goes by the other corners
            let most = own.iter().copied().filter(|v| v.is_finite()).fold(0.0, f64::max);
            tightest = tightest.max(most);
            for j in 0..3 {
                corners[t * 3 + j] = (if own[j].is_finite() { own[j].max(0.0) } else { most }) as f32;
            }
        }
    }
    let mut sharp = Vec::new();
    for (i, (e, _)) in m.edges.iter().enumerate() {
        // a line where a round face closes on itself is no edge, and has no fold to read
        if let Ok(Some(turn)) = engine.kernel().edge_fold(h, *e)
            && turn > 1f64.to_radians()
        {
            sharp.push(i);
        }
    }
    Ok(Some(Inside { body: b.id, corners, tightest: (tightest > 1e-9).then(|| 1.0 / tightest), sharp }))
}

/// The inside radii, sharp inside edges and reach of one body in words, for the command line
/// and assistants.
pub fn report(engine: &mut Engine, scene: &Scene, body: BodyId, from: DVec3) -> Result<String, String> {
    let b = scene.body(body).ok_or_else(|| format!("body {body} is not in the model"))?;
    let mut o = String::new();
    if let Some(i) = inside_radii(engine, b)? {
        o += &i.tightest.map_or("nothing curves inwards\n".into(), |r| format!("tightest inside radius {r:.4} mm\n"));
        o += &format!("sharp inside edges: {}\n", i.sharp.len());
        for e in &i.sharp {
            o += &format!("  {}\n", b.edge_names[*e]);
        }
    }
    let d = from.normalize_or_zero();
    o += &format!("reached straight in from the side of ({}, {}, {}), past the other visible bodies:\n", d.x, d.y, d.z);
    let all = reach(engine, scene, from)?;
    let r = all.iter().find(|r| r.body == body).ok_or("the body is hidden, so its reach is not looked at")?;
    for (n, (whole, got)) in b.face_names.iter().zip(&r.faces) {
        o += &format!("  {n}: {got:.2} of {whole:.2} mm2\n");
    }
    Ok(o)
}

/// The triangles of all bodies seen along one direction, sorted into squares.
pub(crate) struct Shade {
    x: DVec3,
    y: DVec3,
    d: DVec3,
    low: DVec2,
    cell: f64,
    n: [usize; 2],
    cells: Vec<Vec<u32>>,
    tris: Vec<[(DVec2, f64); 3]>,
}

impl Shade {
    pub(crate) fn new(d: DVec3, tris: impl Iterator<Item = [DVec3; 3]>) -> Self {
        let (x, y) = d.any_orthonormal_pair();
        let tris: Vec<[(DVec2, f64); 3]> = tris.map(|t| t.map(|p| (DVec2::new(p.dot(x), p.dot(y)), p.dot(d)))).collect();
        let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        for p in tris.iter().flatten() {
            lo = lo.min(p.0);
            hi = hi.max(p.0);
        }
        let side = (tris.len() as f64).sqrt().ceil().clamp(1.0, 512.0);
        let cell = if tris.is_empty() { 1.0 } else { ((hi - lo).max_element() / side).max(1e-9) };
        let n = if tris.is_empty() { [0, 0] } else { [0, 1].map(|k| (((hi - lo)[k] / cell) as usize + 1).min(513)) };
        let mut s = Shade { x, y, d, low: lo, cell, n, cells: vec![Vec::new(); n[0] * n[1]], tris };
        for (i, t) in s.tris.iter().enumerate() {
            let a = s.square(t[0].0.min(t[1].0).min(t[2].0));
            let b = s.square(t[0].0.max(t[1].0).max(t[2].0));
            for v in a[1]..=b[1] {
                for u in a[0]..=b[0] {
                    s.cells[v * s.n[0] + u].push(i as u32);
                }
            }
        }
        s
    }

    fn square(&self, p: DVec2) -> [usize; 2] {
        [0, 1].map(|k| (((p[k] - self.low[k]) / self.cell).max(0.0) as usize).min(self.n[k] - 1))
    }

    /// Whether anything stands further along than a point.
    pub(crate) fn covered(&self, q: DVec3, slack: f64) -> bool {
        let (p, h) = (DVec2::new(q.dot(self.x), q.dot(self.y)), q.dot(self.d));
        let c = self.square(p);
        self.cells[c[1] * self.n[0] + c[0]].iter().any(|i| {
            let [a, b, c] = self.tris[*i as usize];
            let area = (b.0 - a.0).perp_dot(c.0 - a.0);
            if area.abs() < 1e-12 * self.cell * self.cell {
                return false;
            }
            let u = (b.0 - p).perp_dot(c.0 - p) / area;
            let v = (c.0 - p).perp_dot(a.0 - p) / area;
            let w = 1.0 - u - v;
            u >= 0.0 && v >= 0.0 && w >= 0.0 && a.1 * u + b.1 * v + c.1 * w > h + slack
        })
    }
}

/// The way each face looks at the corners of its triangles, by corner and face, not always of
/// length 1.
pub(crate) fn corner_normals(engine: &mut Engine, b: &SceneBody) -> Result<HashMap<(u32, u32), DVec3>, String> {
    let corners = |b: &SceneBody, t: usize| -> [DVec3; 3] { std::array::from_fn(|j| glam::Vec3::from(b.mesh.positions[b.mesh.indices[t * 3 + j] as usize]).as_dvec3()) };
    // the way each face looks at the corners it shares with others, whose normals in the
    // mesh may be the other face's: from the surface itself, or from the triangles of a mesh
    let mut turned: HashMap<(u32, u32), DVec3> = HashMap::new();
    for t in 0..b.mesh.indices.len() / 3 {
        let tri = corners(b, t);
        for j in 0..3 {
            *turned.entry((b.mesh.indices[t * 3 + j], b.mesh.tri_face[t])).or_insert(DVec3::ZERO) += (tri[1] - tri[0]).cross(tri[2] - tri[0]);
        }
    }
    if !matches!(b.kind, SceneBodyKind::Mesh) {
        let mut on = vec![0u32; b.mesh.positions.len()];
        for (i, _) in turned.keys() {
            on[*i as usize] += 1;
        }
        let mut shared: Vec<Vec<u32>> = vec![Vec::new(); b.mesh.faces.len()];
        for (i, f) in turned.keys().filter(|k| on[k.0 as usize] > 1) {
            shared[*f as usize].push(*i);
        }
        for ((i, _), n) in turned.iter_mut().filter(|(k, _)| on[k.0 as usize] == 1) {
            if let Some(v) = b.mesh.normals.get(*i as usize) {
                *n = glam::Vec3::from(*v).as_dvec3();
            }
        }
        for (f, ids) in shared.iter().enumerate() {
            let at: Vec<DVec3> = ids.iter().map(|i| glam::Vec3::from(b.mesh.positions[*i as usize]).as_dvec3()).collect();
            let n = engine.kernel().normals_at(b.mesh.faces[f], &at).map_err(|e| format!("{}: {e}", b.face_names[f]))?;
            turned.extend(ids.iter().zip(n).filter(|(_, n)| *n != DVec3::ZERO).map(|(i, n)| ((*i, f as u32), n)));
        }
    }
    Ok(turned)
}

/// What of every visible body can be reached coming straight in from the side `from` points
/// to, past the other visible bodies. A wall along the direction counts if nothing stands over
/// it. Read from the display mesh.
pub fn reach(engine: &mut Engine, scene: &Scene, from: DVec3) -> Result<Vec<Reach>, String> {
    let d = from.try_normalize().ok_or("the direction is zero")?;
    let seen: Vec<&SceneBody> = scene.bodies.iter().filter(|b| b.visible).collect();
    let corners = |b: &SceneBody, t: usize| -> [DVec3; 3] { std::array::from_fn(|j| glam::Vec3::from(b.mesh.positions[b.mesh.indices[t * 3 + j] as usize]).as_dvec3()) };
    let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for p in seen.iter().flat_map(|b| &b.mesh.positions) {
        lo = lo.min(glam::Vec3::from(*p).as_dvec3());
        hi = hi.max(glam::Vec3::from(*p).as_dvec3());
    }
    let size = (hi - lo).length();
    let shade = Shade::new(d, seen.iter().flat_map(|b| (0..b.mesh.indices.len() / 3).map(move |t| corners(b, t))));
    let (off, coarse, fine) = (size * 1e-5, size / 16.0, size / 240.0);
    let mut out = Vec::new();
    for b in &seen {
        let sheet = matches!(b.kind, SceneBodyKind::Sheet { .. });
        let turned = corner_normals(engine, b)?;
        let mut r = Reach { body: b.id, faces: vec![(0.0, 0.0); b.mesh.faces.len()], pieces: Vec::new() };
        for t in 0..b.mesh.indices.len() / 3 {
            let tri = corners(b, t);
            let Some(n) = (tri[1] - tri[0]).cross(tri[2] - tri[0]).try_normalize() else { continue };
            // the surface's own normals, so that a round side ends where it does and not a
            // facet away
            let own: [DVec3; 3] = std::array::from_fn(|j| {
                let v = turned[&(b.mesh.indices[t * 3 + j], b.mesh.tri_face[t])].normalize_or(n);
                if v.dot(n) > 0.94 { v } else { n }
            });
            // how far the facet and the one above it may stand off the true surface: the ends of
            // a round wall are not cut at the same places, so a flat face at its rim can reach
            // over it by twice the height of a chord's arc
            let arc = (0..3).map(|i| (tri[(i + 1) % 3] - tri[i]).dot(own[(i + 1) % 3] - own[i]).abs() / 8.0).fold(0.0, f64::max);
            let off = off + 2.5 * arc;
            let free = |(q, n): (DVec3, DVec3)| {
                // both sides of a surface can be worked on
                let step = if sheet { d * off } else { n.normalize_or_zero() * off };
                (sheet || n.normalize_or_zero().dot(d) > -1e-4) && !shade.covered(q + step, off * 1e-2)
            };
            let mix = |a: (DVec3, DVec3), b: (DVec3, DVec3), f: f64| (a.0.lerp(b.0, f), a.1.lerp(b.1, f));
            let mut todo = vec![[0, 1, 2].map(|i| (tri[i], own[i]))];
            while let Some(p) = todo.pop() {
                let tri = p.map(|q| q.0);
                let mid = ((tri[0] + tri[1] + tri[2]) / 3.0, (p[0].1 + p[1].1 + p[2].1) / 3.0);
                let ok = free(mid);
                let sides = [0, 1, 2].map(|i| (tri[(i + 1) % 3] - tri[i]).length());
                let k = (0..3).max_by(|a, b| sides[*a].total_cmp(&sides[*b])).unwrap_or(0);
                let same = || (0..3).all(|i| free(mix(p[i], mid, 0.02)) == ok && free(mix(mix(p[i], p[(i + 1) % 3], 0.5), mid, 0.02)) == ok);
                if sides[k] <= fine || sides[k] <= coarse && same() {
                    let area = (tri[1] - tri[0]).cross(tri[2] - tri[0]).length() / 2.0;
                    let f = &mut r.faces[b.mesh.tri_face[t] as usize];
                    f.0 += area;
                    f.1 += if ok { area } else { 0.0 };
                    r.pieces.push(Piece { at: tri, normals: p.map(|q| q.1), free: ok });
                } else {
                    let (a, e, c) = (p[k], p[(k + 1) % 3], p[(k + 2) % 3]);
                    let m = mix(a, e, 0.5);
                    todo.push([a, m, c]);
                    todo.push([m, e, c]);
                }
            }
        }
        out.push(r);
    }
    Ok(out)
}
