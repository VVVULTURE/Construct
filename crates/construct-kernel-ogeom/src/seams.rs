//! The seam of a round wall that was joined from pieces, in one: joining the pieces of the wall leaves
//! the line where it closes on itself in as many parts as there were pieces. Their ends lie on that wall
//! only, and nothing says where they go when it moves.

use super::*;
use ogeom::core::OgeomResult;
use ogeom::geom::{Curve2d as _, Line2d};
use ogeom::math::{Point2, Vector2};
use ogeom::topo::{EdgeRepr, Location, NodeData, Orientation, TShapeId, SurfaceId};

/// An edge of a ring as it is walked: its own ends, and where they are on the unrolled wall.
struct Use {
    edge: Shape,
    ends: [Shape; 2],
    at: [Point2; 2],
}

fn uses(m: &Model, wire: &Shape, on: SurfaceId) -> OgeomResult<Option<Vec<Use>>> {
    let mut all = vec![];
    for edge in m.ordered_children_of(wire)? {
        let back = edge.orientation() == Orientation::Reversed;
        let Some(data) = m.node(&edge).and_then(|n| n.data().as_edge()) else { return Ok(None) };
        let (curve, range) = match data.pcurve_for(on, edge.location()) {
            Some(EdgeRepr::PCurve { curve, range, .. }) => (*curve, *range),
            Some(EdgeRepr::Seam { forward, reversed, range, .. }) => (if back { *reversed } else { *forward }, *range),
            _ => return Ok(None),
        };
        let Some(curve) = m.geometry().pcurve(curve) else { return Ok(None) };
        let (a, b) = if back { (range.1, range.0) } else { range };
        let at = [curve.point_at(a, T)?, curve.point_at(b, T)?];
        let Some((a, b)) = ogeom::algo::edge_vertices(m, &edge)? else { return Ok(None) };
        all.push(Use { edge, ends: [a, b], at });
    }
    Ok(Some(all))
}

/// `solid` with the straight edges between flat faces in one piece each, where nothing else comes to the corner between
/// two parts of one. None where every one is.
pub(crate) fn edges_in_one(m: &mut Model, solid: &Shape) -> OgeomResult<Option<Built>> {
    let meet = corners(m, solid)?;
    // the outlines of the flat faces, and where in them each corner is that two edges come to
    let mut flat: Vec<(Shape, SurfaceId, Vec<Vec<Use>>, bool)> = vec![];
    let mut at: HashMap<TShapeId, Vec<(usize, usize)>> = HashMap::new();
    for face in explore_unique(m, solid, ShapeType::Face)? {
        let Some(data) = m.node(&face).and_then(|n| n.data().as_face()) else { return Ok(None) };
        let on = data.surface;
        if !data.location.is_identity() || !face.location().is_identity() || !matches!(m.geometry().surface(on), Some(SurfaceGeometry::Plane(_))) {
            continue;
        }
        let mut wires = vec![];
        for wire in m.children_of(&face.oriented(Orientation::Forward))? {
            let Some(u) = uses(m, &wire, on)? else { return Ok(None) };
            u.iter().filter(|u| meet.get(&u.ends[1].node()) == Some(&2)).for_each(|u| at.entry(u.ends[1].node()).or_default().push((flat.len(), wires.len())));
            wires.push(u);
        }
        flat.push((face, on, wires, false));
    }
    // (in the order of the faces, the same every time)
    let mut at: Vec<(TShapeId, Vec<(usize, usize)>)> = at.into_iter().collect();
    at.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    for (corner, places) in at {
        let &[p, q] = places.as_slice() else { continue };
        if p.0 == q.0 {
            continue;
        }
        // in each of the two outlines: the edge that comes to the corner, and the next, which goes straight on
        let mut two = vec![];
        for (f, w) in [p, q] {
            let ring = &flat[f].2[w];
            let Some(i) = ring.iter().position(|u| u.ends[1].node() == corner) else { continue };
            let j = (i + 1) % ring.len();
            let (a, b) = (&ring[i], &ring[j]);
            let (d, e) = (a.at[1] - a.at[0], b.at[1] - b.at[0]);
            let line = |u: &Use| m.node(&u.edge).and_then(|n| n.data().as_edge()).and_then(|e| e.curve3d()).is_some_and(|r| matches!(r, EdgeRepr::Curve3d { curve, .. } if matches!(m.geometry().curve(*curve), Some(Curve::Line(_)))));
            let on = ring.len() > 3 && line(a) && line(b) && a.at[1].distance(b.at[0]) < 1e-7 && d.dot(e) > 0.0 && (d.x * e.y - d.y * e.x).abs() < 1e-9 * d.magnitude() * e.magnitude();
            if on {
                two.push((f, w, i, j));
            }
        }
        let &[(f, w, i, j), (g, v, k, l)] = two.as_slice() else { continue };
        let (a, b, c, d) = (&flat[f].2[w][i], &flat[f].2[w][j], &flat[g].2[v][k], &flat[g].2[v][l]);
        if !(a.edge.is_partner(&d.edge) && b.edge.is_partner(&c.edge)) {
            continue;
        }
        let (from, to) = (a.ends[0].clone(), b.ends[1].clone());
        let ((p0, p1), (q0, q1)) = ((a.at[0], b.at[1]), (c.at[0], d.at[1]));
        let place = |v: &Shape| m.node(v).and_then(|n| n.data().as_vertex()).map(|v| v.point);
        let (Some(foot), Some(head)) = (place(&from), place(&to)) else { continue };
        let long = foot.distance(head);
        let edge = ogeom::algo::make_edge_between(m, ogeom::geom::LineCurve::segment(foot, head, T)?.into(), (0.0, long), &from, &to, T)?.shape;
        for (on, p, q) in [(flat[f].1, p0, p1), (flat[g].1, q1, q0)] {
            ogeom::algo::attach_pcurve(m, &edge, Line2d::segment(p, q, T)?.into(), on, Location::identity(), (0.0, p.distance(q)))?;
        }
        for (f, w, i, j, new) in [(f, w, i, j, Use { edge: edge.clone(), ends: [from.clone(), to.clone()], at: [p0, p1] }), (g, v, k, l, Use { edge: edge.reversed(), ends: [to, from], at: [q0, q1] })] {
            flat[f].2[w][i] = new;
            flat[f].2[w].remove(j);
            flat[f].3 = true;
        }
    }
    let mut new: HashMap<TShapeId, Shape> = HashMap::new();
    for (face, on, wires, _) in flat.into_iter().filter(|f| f.3) {
        let wires: Vec<Shape> = wires.iter().map(|w| Ok(ogeom::algo::make_wire(m, &w.iter().map(|u| u.edge.clone()).collect::<Vec<_>>(), T)?.shape)).collect::<OgeomResult<_>>()?;
        new.insert(face.node(), ogeom::algo::make_face_on(m, on, &wires, T)?.shape);
    }
    with_faces(m, solid, |_, f| Ok(new.get(&f.node()).map(|n| n.oriented(f.orientation()))))
}

/// How many edges come to each corner.
fn corners(m: &Model, solid: &Shape) -> OgeomResult<HashMap<TShapeId, usize>> {
    let mut meet: HashMap<TShapeId, usize> = HashMap::new();
    for e in explore_unique(m, solid, ShapeType::Edge)? {
        if let Some((a, b)) = ogeom::algo::edge_vertices(m, &e)? {
            *meet.entry(a.node()).or_default() += 1;
            *meet.entry(b.node()).or_default() += 1;
        }
    }
    Ok(meet)
}

/// `solid` with other faces where `new` gives one. None where it gives none.
fn with_faces(m: &mut Model, solid: &Shape, mut new: impl FnMut(&mut Model, &Shape) -> OgeomResult<Option<Shape>>) -> OgeomResult<Option<Built>> {
    if m.kind_of(solid)? != ShapeType::Solid || !solid.location().is_identity() {
        return Ok(None);
    }
    let mut history = History::new();
    let mut shells = vec![];
    let mut any = false;
    for shell in m.children_of(solid)? {
        let mut faces = vec![];
        for face in m.children_of(&shell.oriented(Orientation::Forward))? {
            match new(m, &face)? {
                Some(new) => {
                    history.modify(&face, new.clone());
                    faces.push(new);
                    any = true;
                }
                None => faces.push(face),
            }
        }
        shells.push(m.add_shell(&faces)?.oriented(shell.orientation()));
    }
    if !any {
        return Ok(None);
    }
    let whole = m.add_solid(&shells)?;
    Ok(Some(Built::new(whole, history)))
}

/// `solid` with the seam of each cylinder in one piece. None where every one is.
pub(crate) fn in_one(m: &mut Model, solid: &Shape) -> OgeomResult<Option<Built>> {
    let meet = corners(m, solid)?;
    with_faces(m, solid, |m, f| mended(m, f, &meet))
}

/// The pieces of a round wall that lie one after the other along its axis, in one face. The engine joins them itself
/// where a single circle is between them; a mirrored piece is on a cylinder that points the other way, and the ring
/// between is in two arcs. None where there are no such pieces.
pub(crate) fn walls_in_one(m: &mut Model, solid: &Shape) -> OgeomResult<Option<Built>> {
    if m.kind_of(solid)? != ShapeType::Solid || !solid.location().is_identity() {
        return Ok(None);
    }
    let mut history = History::new();
    let mut shells = vec![];
    let mut any = false;
    for shell in m.children_of(solid)? {
        let mut faces: Vec<(Shape, Vec<Shape>)> = m.children_of(&shell.oriented(Orientation::Forward))?.into_iter().map(|f| (f.clone(), vec![f])).collect();
        let mut a = 0;
        while a < faces.len() {
            let mut met = None;
            for b in 0..faces.len() {
                if b != a && let Some(one) = spliced(m, &faces[a].0, &faces[b].0)? {
                    met = Some((b, one));
                    break;
                }
            }
            match met {
                Some((b, one)) => {
                    let mut from = std::mem::take(&mut faces[a].1);
                    from.append(&mut faces[b].1);
                    faces[a] = (one, from);
                    faces.remove(b);
                    a -= usize::from(b < a);
                    any = true;
                }
                None => a += 1,
            }
        }
        for (now, from) in &faces {
            for f in from.iter().filter(|f| !f.is_same(now)) {
                history.modify(f, now.clone());
            }
        }
        let faces: Vec<Shape> = faces.into_iter().map(|f| f.0).collect();
        shells.push(m.add_shell(&faces)?.oriented(shell.orientation()));
    }
    if !any {
        return Ok(None);
    }
    let whole = m.add_solid(&shells)?;
    Ok(Some(Built::new(whole, history)))
}

/// The pieces a face was divided into in one again, whatever surface they are on. None where no face is divided.
pub(crate) fn pieces_in_one(m: &mut Model, solid: &Shape) -> OgeomResult<Option<Built>> {
    let mut groups: Vec<(SurfaceId, Vec<Shape>)> = vec![];
    for f in ogeom::topo::explore_unique(m, solid, ShapeType::Face)? {
        let Some(on) = m.node(&f).and_then(|n| n.data().as_face()).map(|d| d.surface) else { continue };
        match groups.iter_mut().find(|g| g.0 == on || m.geometry().surface(g.0) == m.geometry().surface(on)) {
            Some(g) => g.1.push(f),
            None => groups.push((on, vec![f])),
        }
    }
    groups.retain(|g| g.1.len() > 1);
    if groups.is_empty() {
        return Ok(None);
    }
    let groups: Vec<Vec<Shape>> = groups.into_iter().map(|g| g.1).collect();
    let (built, joined) = ogeom_algo::unify_pieces(m, solid, &groups, T)?;
    if joined == 0 {
        return Ok(None);
    }
    same_curves_once(m, &built.shape)?;
    Ok(Some(built))
}

/// Edges on equal copies of one curve, on that curve: the pieces of an edge that was cut each have their own, and are taken
/// for one again only where they share it.
fn same_curves_once(m: &mut Model, s: &Shape) -> OgeomResult<()> {
    let (mut curves, mut traces) = (vec![], vec![]);
    for e in ogeom::topo::explore_unique(m, s, ShapeType::Edge)? {
        let Some(mut data) = m.node(&e).and_then(|n| n.data().as_edge()).cloned() else { continue };
        let store = m.geometry();
        for r in &mut data.representations {
            match r {
                EdgeRepr::Curve3d { curve, .. } => match curves.iter().find(|c| store.curve(**c) == store.curve(*curve)) {
                    Some(c) => *curve = *c,
                    None => curves.push(*curve),
                },
                EdgeRepr::PCurve { curve, surface, .. } => match traces.iter().find(|c: &&(SurfaceId, _)| c.0 == *surface && store.pcurve(c.1) == store.pcurve(*curve)) {
                    Some(c) => *curve = c.1,
                    None => traces.push((*surface, *curve)),
                },
                _ => {}
            }
        }
        if let Some(NodeData::Edge(d)) = m.node_mut(&e).map(|n| n.data_mut()) {
            **d = data;
        }
    }
    Ok(())
}

/// A face on a cylinder, plainly placed: its surface and how blurred it is.
fn round_face(m: &Model, face: &Shape) -> Option<(SurfaceId, ogeom::geom::CylinderSurface, ogeom::core::Tolerance)> {
    let data = m.node(face)?.data().as_face()?;
    let Some(SurfaceGeometry::Cylinder(wall)) = m.geometry().surface(data.surface) else { return None };
    (data.location.is_identity() && face.location().is_identity()).then(|| (data.surface, wall.clone(), data.tolerance))
}

/// Two faces of one cylinder with a whole ring between them as one: the outline of the second takes the place of the
/// ring in that of the first.
fn spliced(m: &mut Model, a: &Shape, b: &Shape) -> OgeomResult<Option<Shape>> {
    let (Some((on_a, wall_a, wide_a)), Some((on_b, wall_b, wide_b))) = (round_face(m, a), round_face(m, b)) else { return Ok(None) };
    let (c, d) = (wall_a.cylinder(), wall_b.cylinder());
    let (z, w) = (c.frame().z().vector(), d.frame().z().vector());
    let off = d.frame().origin() - c.frame().origin();
    if (c.radius() - d.radius()).abs() > 1e-7 || z.cross(w).magnitude() > 1e-9 || off.cross(z).magnitude() > 1e-7 || a.orientation() != b.orientation() {
        return Ok(None);
    }
    let (mut wires_a, mut wires_b) = (vec![], vec![]);
    for (face, on, all) in [(a, on_a, &mut wires_a), (b, on_b, &mut wires_b)] {
        for wire in m.children_of(&face.oriented(Orientation::Forward))? {
            let Some(u) = uses(m, &wire, on)? else { return Ok(None) };
            all.push(u);
        }
    }
    // the ring: a run of the one outline, all of it a run of the other the other way round
    let Some((i, j, k, l, n)) = ring_between(&wires_a, &wires_b) else { return Ok(None) };
    let walked = |u: &Use| (u.at[1].x - u.at[0].x).abs();
    let ((_, round), _) = ogeom::geom::Surface::domain(&wall_a);
    let (ring, other) = (&wires_a[i], &wires_b[k]);
    if ((0..n).map(|x| walked(&ring[(j + x) % ring.len()])).sum::<f64>() - round).abs() > 1e-9 {
        return Ok(None);
    }
    // where the second lies in the chart of the first: moved along, or turned half round where it points against it
    let (from, to) = (other[l].at[0], ring[(j + n - 1) % ring.len()].at[1]);
    let turn = if z.dot(w) > 0.0 { ogeom::math::Transform2::translation(Vector2::new(0.0, 0.0)) } else { ogeom::math::Transform2::rotation(Point2::new(0.0, 0.0), std::f64::consts::PI) };
    let shift = to - turn.apply(from);
    // (a wall that starts elsewhere round the axis is on another chart)
    let (x, y) = (c.frame().x().vector(), d.frame().x().vector());
    let turns = shift.x / round;
    if x.cross(y).magnitude() > 1e-9 || x.dot(y) < 0.0 || (turns - turns.round()).abs() > 1e-9 || (shift.y - off.dot(z)).abs() > 1e-7 {
        return Ok(None);
    }
    let shift = Vector2::new(turns.round() * round, off.dot(z));
    let far = |all: &[Vec<Use>]| all.iter().flatten().flat_map(|u| u.at).map(|p| p.y).fold((f64::MAX, f64::MIN), |(l, h), y| (l.min(y), h.max(y)));
    let (low, high) = far(&wires_a);
    let (l2, h2) = far(&wires_b);
    let (p, q) = ((turn.apply(Point2::new(0.0, l2)) + shift).y, (turn.apply(Point2::new(0.0, h2)) + shift).y);
    let new = ogeom::geom::CylinderSurface::new(c, (low.min(p).min(q) - 1.0, high.max(p).max(q) + 1.0))?;
    let new = m.geometry_mut().add_surface(new.into());
    let gone: Vec<TShapeId> = (0..n).map(|x| ring[(j + x) % ring.len()].edge.node()).collect();
    let mut seen: Vec<TShapeId> = vec![];
    for (all, on, second) in [(&wires_a, on_a, false), (&wires_b, on_b, true)] {
        for edge in all.iter().flatten().map(|u| &u.edge) {
            if gone.contains(&edge.node()) || seen.contains(&edge.node()) {
                continue;
            }
            seen.push(edge.node());
            let Some(repr) = m.node(edge).and_then(|n| n.data().as_edge()).and_then(|e| e.pcurve_for(on, edge.location())).cloned() else { return Ok(None) };
            let curve = |m: &Model, id| -> OgeomResult<Option<ogeom::geom::PlanarCurve>> {
                let Some(c) = m.geometry().pcurve(id) else { return Ok(None) };
                Ok(Some(if second { c.transformed(&turn, T)?.transformed(&ogeom::math::Transform2::translation(shift), T)? } else { c.clone() }))
            };
            match repr {
                EdgeRepr::PCurve { curve: c, range, .. } => {
                    let Some(c) = curve(m, c)? else { return Ok(None) };
                    ogeom::algo::attach_pcurve(m, edge, c, new, Location::identity(), range)?;
                }
                EdgeRepr::Seam { forward, reversed, range, .. } => {
                    let (Some(a), Some(b)) = (curve(m, forward)?, curve(m, reversed)?) else { return Ok(None) };
                    ogeom::algo::attach_seam(m, edge, a, b, new, Location::identity(), range)?;
                }
                _ => return Ok(None),
            }
        }
    }
    let edges = |all: &[Use], from: usize, many: usize| (0..many).map(|x| all[(from + x) % all.len()].edge.clone()).collect::<Vec<_>>();
    let mut one = edges(ring, j + n, ring.len() - n);
    one.extend(edges(other, l + n, other.len() - n));
    let mut wires = vec![one];
    wires.extend(wires_a.iter().enumerate().filter(|w| w.0 != i).map(|w| edges(w.1, 0, w.1.len())));
    wires.extend(wires_b.iter().enumerate().filter(|w| w.0 != k).map(|w| edges(w.1, 0, w.1.len())));
    let wires: Vec<Shape> = wires.iter().map(|w| Ok(ogeom::algo::make_wire(m, w, T)?.shape)).collect::<OgeomResult<_>>()?;
    let made = ogeom::algo::make_face_on(m, new, &wires, T)?.shape;
    if let Some(NodeData::Face(d)) = m.node_mut(&made).map(|n| n.data_mut()) {
        d.tolerance = if wide_a.get() > wide_b.get() { wide_a } else { wide_b };
    }
    Ok(Some(made.oriented(a.orientation())))
}

/// The longest run of edges that an outline of the first and one of the second share: the outline and the place it
/// starts at in the first, the same in the second, and how many edges it has.
fn ring_between(a: &[Vec<Use>], b: &[Vec<Use>]) -> Option<(usize, usize, usize, usize, usize)> {
    let against = |p: &Use, q: &Use| p.edge.is_partner(&q.edge) && p.edge.orientation() != q.edge.orientation();
    let mut best: Option<(usize, usize, usize, usize, usize)> = None;
    for (i, p) in a.iter().enumerate() {
        for (k, q) in b.iter().enumerate() {
            for j in 0..p.len() {
                for l in 0..q.len() {
                    // forwards in the first from j, backwards in the second from l
                    let n = (0..p.len().min(q.len())).take_while(|x| against(&p[(j + x) % p.len()], &q[(l + q.len() - x) % q.len()])).count();
                    if n > 0 && n < p.len() && n < q.len() && best.is_none_or(|b| n > b.4) {
                        best = Some((i, j, k, (l + q.len() + 1 - n) % q.len(), n));
                    }
                }
            }
        }
    }
    best
}

fn mended(m: &mut Model, face: &Shape, meet: &HashMap<TShapeId, usize>) -> OgeomResult<Option<Shape>> {
    let Some(data) = m.node(face).and_then(|n| n.data().as_face()) else { return Ok(None) };
    let (on, plain) = (data.surface, data.location.is_identity() && face.location().is_identity());
    let Some(SurfaceGeometry::Cylinder(wall)) = m.geometry().surface(on).cloned() else { return Ok(None) };
    if !plain {
        return Ok(None);
    }
    let mut any = false;
    let mut wires = vec![];
    for wire in m.children_of(&face.oriented(Orientation::Forward))? {
        let Some(mut ring) = uses(m, &wire, on)? else { return Ok(None) };
        // two parts of a seam one after the other, and the same two on the way back
        while let Some((i, back)) = joint(&ring, meet) {
            let n = ring.len();
            let [a, b, c, d] = [i, (i + 1) % n, back, (back + 1) % n];
            let (from, to) = (ring[a].at[0], ring[b].at[1]);
            let (home, away) = (ring[c].at[0].x, (ring[a].ends[0].clone(), ring[b].ends[1].clone()));
            // made to be walked up in the first
            let foot = ogeom::geom::Surface::point_at(&wall, from.x, from.y, T)?;
            let head = ogeom::geom::Surface::point_at(&wall, to.x, to.y, T)?;
            let line = ogeom::geom::LineCurve::segment(foot, head, T)?;
            let long = foot.distance(head);
            let edge = ogeom::algo::make_edge_between(m, line.into(), (0.0, long), &away.0, &away.1, T)?.shape;
            let up = Line2d::segment(from, Point2::new(from.x, to.y), T)?;
            let down = Line2d::segment(Point2::new(home, from.y), Point2::new(home, to.y), T)?;
            ogeom::algo::attach_seam(m, &edge, up.into(), down.into(), on, Location::identity(), (0.0, long))?;
            ring[a] = Use { edge: edge.clone(), ends: [away.0.clone(), away.1.clone()], at: [from, to] };
            ring[c] = Use { edge: edge.reversed(), ends: [away.1, away.0], at: [Point2::new(home, to.y), Point2::new(home, from.y)] };
            let (first, last) = (b.min(d), b.max(d));
            ring.remove(last);
            ring.remove(first);
            any = true;
        }
        let edges: Vec<Shape> = ring.into_iter().map(|u| u.edge).collect();
        wires.push(ogeom::algo::make_wire(m, &edges, T)?.shape);
    }
    if !any {
        return Ok(None);
    }
    let new = ogeom::algo::make_face_on(m, on, &wires, T)?.shape;
    let wide = m.node(face).and_then(|n| n.data().as_face()).map(|d| d.tolerance);
    if let (Some(wide), Some(NodeData::Face(d))) = (wide, m.node_mut(&new).map(|n| n.data_mut())) {
        d.tolerance = wide;
    }
    Ok(Some(new.oriented(face.orientation())))
}

/// Where a ring walks two straight edges on from one another along the axis, and both of them back at another place,
/// with no other edge at the corner between them: the first of the two on the way there, and on the way back.
fn joint(ring: &[Use], meet: &HashMap<TShapeId, usize>) -> Option<(usize, usize)> {
    let n = ring.len();
    let upright = |u: &Use| (u.at[0].x - u.at[1].x).abs() < 1e-9;
    (0..n).find_map(|i| {
        let (a, b) = (&ring[i], &ring[(i + 1) % n]);
        let on = n > 3 && upright(a) && upright(b) && (a.at[1].x - b.at[0].x).abs() < 1e-9 && (a.at[1].y - a.at[0].y) * (b.at[1].y - b.at[0].y) > 0.0;
        if !on || a.edge.is_partner(&b.edge) || meet.get(&a.ends[1].node()) != Some(&2) {
            return None;
        }
        let back = (0..n).find(|j| {
            let (c, d) = (&ring[*j], &ring[(j + 1) % n]);
            c.edge.is_partner(&b.edge) && d.edge.is_partner(&a.edge) && c.edge.orientation() != b.edge.orientation() && d.edge.orientation() != a.edge.orientation()
        })?;
        Some((i, back))
    })
}
