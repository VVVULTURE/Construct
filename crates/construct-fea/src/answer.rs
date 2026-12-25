//! What a static study found, whichever elements it was made with.

use super::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Equal cubes.
    Cubes,
    /// Tetrahedra that follow the surface.
    Surface,
}

pub struct Answer {
    pub kind: Kind,
    /// How many elements, about how long (mm).
    pub elements: usize,
    pub cell: f64,
    /// Whether some were made smaller where the stress changes fast.
    pub finer: bool,
    /// Why the highest stress can be far off, to stand beside it.
    pub doubt: Option<String>,
    /// Set where the highest stress has no true value; the safety factor goes by the highest elsewhere then.
    pub elsewhere: Option<Elsewhere>,
    pub converged: bool,
    pub max_displacement: f64,
    pub max_von_mises: f64,
    pub safety_factor: f64,
    pub mass_g: f64,
    /// What to know before the figures are relied on.
    pub notes: Vec<String>,
    /// Von Mises stress (MPa) and movement (mm), to read anywhere on the part.
    pub stress: Field,
    pub movement: Field,
    /// Which way it moves as well, to draw it.
    pub moves: Arc<Moves>,
    /// How the load came on, if the study went beyond small movements of a springy material.
    pub path: Option<Path>,
    /// The part at each moment, if the study was one in time. The answer is that of its highest stress.
    pub times: Option<Arc<Times>>,
    /// What to tell of it, in a sentence and line by line.
    pub told: Option<(String, Vec<(&'static str, String)>)>,
}

/// How a study with large movement or yielding went. Its answer is that of the most load there was a balance at.
#[derive(Debug, Clone)]
pub struct Path {
    /// The share of the load that was reached.
    pub reached: f64,
    /// Whether it went no further.
    pub gave_way: bool,
    /// What the linear study says it moves (mm).
    pub linear: f64,
    /// The highest plastic strain, if it could yield.
    pub plastic: Option<f64>,
    /// How far it stays moved (mm) and the highest stress left (MPa) when the load is off again.
    pub left: Option<(f64, f64)>,
    /// Share of the load and how far it moves at most (mm), in the order it was put on.
    pub curve: Vec<(f64, f64)>,
}

impl Path {
    /// What to tell of it, line by line.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![("Load reached", format!("{:.1} %{}", 100.0 * self.reached, if self.gave_way { ", no balance beyond it" } else { "" })), ("The usual study would say", format!("it moves {:.6} mm", self.linear))];
        if let Some(p) = self.plastic {
            v.push(("Plastic strain, highest", if p > 0.0 { format!("{:.3} %", 100.0 * p) } else { "none: it does not yield".into() }));
        }
        if let Some((u, s)) = self.left {
            v.push(("Let go, it stays moved", format!("{u:.6} mm, with up to {s:.3} MPa left in it")));
        }
        v
    }
}

/// Values at the nodes of a mesh of tetrahedra.
pub struct OnTets {
    mesh: Arc<TetMesh>,
    /// The elements by the cells of a grid they reach into.
    by: Arc<HashMap<[i64; 3], Vec<u32>>>,
    size: f64,
    values: Vec<f64>,
}

impl OnTets {
    /// The value at a place: of the element it is in, or right beside the part of the one it is nearest to.
    pub fn at(&self, p: DVec3) -> Option<f64> {
        // curved sides reach out of the straight ones, but not by a third of the element
        let (t, w) = self.find(p, -0.35)?;
        Some(self.mesh.tets[t].iter().zip(w).map(|(n, w)| self.values[*n as usize] * w).sum())
    }

    /// The element there or nearest, at most `out` of it outside, and the weights of its nodes.
    fn find(&self, p: DVec3, out: f64) -> Option<(usize, [f64; 10])> {
        let near = self.by.get(&cell(p, self.size))?;
        // the four weights by the corners; the least of them says how far outside it is
        let best = near
            .iter()
            .map(|t| {
                let c = [0, 1, 2, 3].map(|k| self.mesh.nodes[self.mesh.tets[*t as usize][k] as usize]);
                let six = |a: DVec3, b: DVec3, c: DVec3, d: DVec3| (b - a).cross(c - a).dot(d - a);
                let v = six(c[0], c[1], c[2], c[3]);
                let l = [six(p, c[1], c[2], c[3]) / v, six(c[0], p, c[2], c[3]) / v, six(c[0], c[1], p, c[3]) / v, six(c[0], c[1], c[2], p) / v];
                (l.iter().copied().fold(f64::INFINITY, f64::min), *t, l)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))?;
        if best.0 < out {
            return None;
        }
        let l = best.2.map(|v| v.max(0.0));
        let whole: f64 = l.iter().sum();
        Some((best.1 as usize, tet::weights(l.map(|v| v / whole))))
    }
}

/// How far and which way each place of a part moves, to draw it so.
pub struct Moves {
    by: By,
    /// The furthest any place moves.
    pub most: f64,
    /// About how long the elements are (mm).
    pub cell: f64,
}

enum By {
    Tets(Arc<OnTets>, Vec<DVec3>),
    Cells(HashMap<[i64; 3], DVec3>, DVec3),
}

impl Moves {
    fn new(by: By, all: &[DVec3], cell: f64) -> Moves {
        Moves { by, most: all.iter().map(|u| u.length()).fold(0.0, f64::max), cell }
    }

    /// From movements at the corners of cells: a study on cubes, or the shape a part buckles or swings in.
    pub fn of_cells(nodes: &[[usize; 3]], moves: &[DVec3], origin: DVec3, cell: f64) -> Moves {
        Moves::new(By::Cells(nodes.iter().zip(moves).map(|(n, u)| (n.map(|v| v as i64), *u)).collect(), origin), moves, cell)
    }

    /// From movements at the nodes of elements: shapes a part swings in.
    pub fn of_tets(mesh: TetMesh, size: f64, shapes: Vec<Vec<DVec3>>) -> Vec<Moves> {
        let (mesh, by) = places(mesh, size);
        let on = Arc::new(OnTets { mesh, by, size, values: vec![] });
        shapes.into_iter().map(|u| { let most = u.iter().map(|u| u.length()).fold(0.0, f64::max); Moves { by: By::Tets(on.clone(), u), most, cell: size } }).collect()
    }

    /// Of a place in the part or on its surface, by the element there.
    pub fn at(&self, p: DVec3) -> DVec3 {
        match &self.by {
            By::Tets(on, u) => on.find(p, f64::NEG_INFINITY).map(|(t, w)| on.mesh.tets[t].iter().zip(w).map(|(n, w)| u[*n as usize] * w).sum()),
            By::Cells(u, origin) => blend(u, *origin, self.cell, p),
        }
        .unwrap_or(DVec3::ZERO)
    }

    /// How far each place moves, for its colours.
    pub fn field(&self) -> Field {
        match &self.by {
            By::Tets(on, u) => Field { origin: DVec3::ZERO, cell: self.cell, values: Default::default(), low: 0.0, high: self.most, on: Some(Arc::new(OnTets { mesh: on.mesh.clone(), by: on.by.clone(), size: on.size, values: u.iter().map(|u| u.length()).collect() })) },
            By::Cells(u, origin) => Field { origin: *origin, cell: self.cell, values: u.iter().map(|(k, u)| (*k, u.length())).collect(), low: 0.0, high: self.most, on: None },
        }
    }
}

/// A whole number in groups of three.
fn grouped(n: usize) -> String {
    let s = n.to_string();
    s.chars().enumerate().flat_map(|(i, c)| (i > 0 && (s.len() - i) % 3 == 0).then_some(',').into_iter().chain([c])).collect()
}

fn cell(p: DVec3, size: f64) -> [i64; 3] {
    (p / size).floor().to_array().map(|v| v as i64)
}

/// The elements, and which of them reach into each cell of a grid.
#[allow(clippy::type_complexity)]
fn places(mesh: TetMesh, size: f64) -> (Arc<TetMesh>, Arc<HashMap<[i64; 3], Vec<u32>>>) {
    let mesh = Arc::new(mesh);
    let mut by: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    for (i, t) in mesh.tets.iter().enumerate() {
        let p = t.map(|n| mesh.nodes[n as usize]);
        let (lo, hi) = p.iter().fold((p[0], p[0]), |(a, b), p| (a.min(*p), b.max(*p)));
        let (lo, hi) = (cell(lo - 0.1 * size, size), cell(hi + 0.1 * size, size));
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                (lo[0]..=hi[0]).for_each(|x| by.entry([x, y, z]).or_default().push(i as u32));
            }
        }
    }
    let by = Arc::new(by);
    (mesh, by)
}

/// A study in time: the part at each moment kept, to look at one after the other.
pub struct Times {
    pub seconds: Vec<f64>,
    /// The highest stress at each (MPa), and what the floor pushes with (N).
    pub high: Vec<f64>,
    pub floor: Vec<f64>,
    /// The moment of the highest stress of all.
    pub top: usize,
    on: Arc<OnTets>,
    stress: Vec<Vec<f32>>,
    moves: Vec<Vec<[f32; 3]>>,
    pub most: f64,
}

impl Times {
    /// Stress, how far it moves, and which way, at a moment.
    pub fn at(&self, k: usize) -> (Field, Field, Moves) {
        let u: Vec<DVec3> = self.moves[k].iter().map(|u| DVec3::from(u.map(f64::from))).collect();
        let field = |values: Vec<f64>, high: f64| Field { origin: DVec3::ZERO, cell: self.on.size, values: Default::default(), low: 0.0, high, on: Some(Arc::new(OnTets { mesh: self.on.mesh.clone(), by: self.on.by.clone(), size: self.on.size, values })) };
        let stress = field(self.stress[k].iter().map(|v| *v as f64).collect(), self.high[self.top]);
        let movement = field(u.iter().map(|u| u.length()).collect(), self.most);
        (stress, movement, Moves { by: By::Tets(self.on.clone(), u), most: self.most, cell: self.on.size })
    }

    /// Stress (MPa) and movement (mm) of one place at every moment.
    pub fn of(&self, p: DVec3) -> Vec<(f64, f64)> {
        let Some((t, w)) = self.on.find(p, f64::NEG_INFINITY) else { return vec![] };
        let nodes = self.on.mesh.tets[t];
        let sum = |f: &dyn Fn(usize) -> DVec3| nodes.iter().zip(w).map(|(n, w)| f(*n as usize) * w).sum::<DVec3>();
        self.stress.iter().zip(&self.moves).map(|(s, u)| (sum(&|n| DVec3::X * s[n] as f64).x, sum(&|n| DVec3::from(u[n].map(f64::from))).length())).collect()
    }
}

impl Answer {
    pub fn of_cubes(r: &Results) -> Answer {
        Answer {
            kind: Kind::Cubes,
            elements: r.elements.len(),
            cell: r.cell,
            finer: false,
            doubt: None,
            elsewhere: None,
            converged: r.converged,
            max_displacement: r.max_displacement,
            max_von_mises: r.max_von_mises,
            safety_factor: r.safety_factor,
            mass_g: r.mass_g,
            notes: vec![],
            stress: Field::stress(r),
            movement: Field::movement(r),
            moves: Arc::new(Moves::of_cells(&r.nodes, &r.displacement, r.origin, r.cell)),
            path: None,
            times: None,
            told: None,
        }
    }

    pub fn of_surface(r: SurfaceResults) -> Answer {
        let size = r.size;
        let (mesh, by) = places(r.mesh, size);
        let field = |values: Vec<f64>, high: f64| Field { origin: DVec3::ZERO, cell: size, values: Default::default(), low: 0.0, high, on: Some(Arc::new(OnTets { mesh: mesh.clone(), by: by.clone(), size, values })) };
        let movement = field(r.at.displacement.iter().map(|u| u.length()).collect(), r.max_displacement);
        let on = movement.on.clone().expect("just made");
        let moves = Arc::new(Moves { most: r.max_displacement, cell: size, by: By::Tets(on, r.at.displacement) });
        Answer {
            kind: Kind::Surface,
            elements: mesh.tets.len(),
            cell: size,
            finer: r.finer,
            doubt: r.doubt,
            elsewhere: r.elsewhere,
            converged: r.at.converged,
            max_displacement: r.max_displacement,
            max_von_mises: r.max_von_mises,
            safety_factor: r.safety_factor,
            mass_g: r.mass_g,
            notes: r.notes,
            stress: field(r.at.von_mises, r.max_von_mises),
            movement,
            moves,
            path: None,
            times: None,
            told: None,
        }
    }

    /// The answer of a study in time. `falls`: how fast it hits the floor (mm/s), if it does.
    pub fn of_course(r: CourseResults, material: &Material, falls: Option<f64>) -> Answer {
        let c = r.course;
        let size = r.size;
        let far = |k: &Moment| k.displacement.iter().map(|u| u.length()).fold(0.0, f64::max);
        let high: Vec<f64> = c.moments.iter().map(|k| k.von_mises.iter().copied().fold(0.0, f64::max)).collect();
        let most = c.moments.iter().map(far).fold(0.0, f64::max);
        let floor: Vec<f64> = c.moments.iter().map(|k| k.floor).collect();
        // what comes after a falling part has left the floor is waves that meet somewhere in it: the hit counts
        let touches = floor.iter().rposition(|f| *f > 0.0).filter(|_| falls.is_some());
        let first = |to: usize| (0..=to).max_by(|a, b| high[*a].total_cmp(&high[*b])).unwrap_or(0);
        let (top, later) = match touches {
            Some(t) if r.top > t => (first(t), Some(r.top)),
            _ => (r.top, None),
        };
        let (mesh, by) = places(r.mesh, size);
        let elements = mesh.tets.len();
        let on = Arc::new(OnTets { mesh, by, size, values: vec![] });
        let times = Times {
            seconds: c.moments.iter().map(|k| k.time).collect(),
            floor,
            top,
            on,
            stress: c.moments.iter().map(|k| k.von_mises.iter().map(|v| *v as f32).collect()).collect(),
            moves: c.moments.iter().map(|k| k.displacement.iter().map(|u| u.as_vec3().to_array()).collect()).collect(),
            most,
            high,
        };
        let (stress, movement, moves) = times.at(top);
        let peak = times.high[top];
        let counts = r.elsewhere.as_ref().filter(|_| later.is_none()).map_or(peak, |e| e.highest);
        let ms = |t: f64| format!("{:.4} ms", 1e3 * t);
        let mut rows = vec![
            ("Looked at", ms(times.seconds[times.seconds.len() - 1])),
            ("Worked out by", match r.shapes {
                Some((n, taken)) => format!("the {n} slowest shapes it swings in, which take up {:.1} % of what the load does", 100.0 * taken),
                None => format!("{} small steps of {:.2e} s", grouped(c.steps), c.step),
            }), ("Highest stress at", ms(times.seconds[top]))];
        let words = if let Some(v) = falls {
            let f = times.floor.iter().copied().fold(0.0, f64::max);
            rows.push(("Hits the floor at", format!("{:.2} m/s", v / 1e3)));
            rows.push(("The floor pushes with", format!("up to {f:.0} N, by the moments kept")));
            if let Some(t) = touches {
                rows.push(("On the floor for", ms(times.seconds[t])));
            }
            if let Some(k) = later {
                rows.push(("Afterwards", format!("waves running about in it come to {:.0} MPa where they meet, at {}. That changes with the elements and fades in a real part, so it does not count here", times.high[k], ms(times.seconds[k]))));
            }
            format!("It hits the floor at {:.1} m/s. While it hits, the stress in it goes up to {counts:.0} MPa.", v / 1e3)
        } else if let Some((rest, swing)) = r.rest {
            rows.push(("At rest it would move", format!("{rest:.6} mm")));
            rows.push(("Swings once in about", ms(swing)));
            format!("It moves {most:.4} mm at most, {:.1} times as far as if the load rested on it, and swings about once in {}.", most / rest, ms(swing))
        } else {
            format!("It moves {most:.4} mm at most.")
        };
        if r.shapes.is_none() {
            rows.push(("Energy gone amiss", format!("{:.2} %", 100.0 * c.energy_off)));
        }
        Answer {
            kind: Kind::Surface,
            elements,
            cell: size,
            finer: false,
            doubt: None,
            elsewhere: r.elsewhere.filter(|_| later.is_none()),
            converged: true,
            max_displacement: most,
            max_von_mises: peak,
            safety_factor: material.yield_strength / counts,
            mass_g: r.mass_g,
            notes: r.notes,
            stress,
            movement,
            moves: Arc::new(moves),
            path: None,
            times: Some(Arc::new(times)),
            told: Some((words, rows)),
        }
    }

    /// The lines on how it went, of a study that is more than the usual one.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        self.path.iter().flat_map(|p| p.rows()).chain(self.told.iter().flat_map(|t| t.1.clone())).collect()
    }

    /// The answer of a study with large movement or yielding, from the linear one on the same elements.
    pub fn of_way(mut r: SurfaceResults, way: Way, yields: bool) -> Result<Answer, String> {
        let far = |s: &Stage| s.displacement.iter().map(|u| u.length()).fold(0.0, f64::max);
        let high = |s: &Stage| s.von_mises.iter().copied().fold(0.0, f64::max);
        let most = way.stages.iter().map(|s| s.share).fold(0.0, f64::max);
        let Some(at) = way.stages.iter().find(|s| s.share == most) else { return Err(way.gave_up.unwrap_or_else(|| "there is no load to put on".into())) };
        let path = Path {
            reached: most,
            gave_way: way.gave_up.is_some(),
            linear: r.max_displacement,
            plastic: yields.then(|| way.stages.iter().flat_map(|s| &s.plastic).copied().fold(0.0, f64::max)),
            left: way.stages.last().filter(|s| s.share == 0.0).map(|s| (far(s), high(s))),
            curve: way.stages.iter().map(|s| (s.share, far(s))).collect(),
        };
        let strength = r.safety_factor * r.elsewhere.as_ref().map_or(r.max_von_mises, |e| e.highest);
        (r.max_displacement, r.max_von_mises) = (far(at), high(at));
        if let Some(e) = &mut r.elsewhere {
            let best = (0..at.von_mises.len()).filter(|n| e.away[*n]).max_by(|a, b| at.von_mises[*a].total_cmp(&at.von_mises[*b])).unwrap_or(0);
            (e.highest, e.at) = (at.von_mises[best], r.mesh.nodes[best]);
        }
        // (where it yields the stress has a bound, and at an edge as well)
        r.elsewhere = r.elsewhere.filter(|e| !yields && e.highest < r.max_von_mises);
        r.safety_factor = strength / r.elsewhere.as_ref().map_or(r.max_von_mises, |e| e.highest);
        (r.at.displacement, r.at.von_mises, r.at.stress) = (at.displacement.clone(), at.von_mises.clone(), at.stress.clone());
        r.notes.extend(way.gave_up);
        let mut a = Answer::of_surface(r);
        a.path = Some(path);
        Ok(a)
    }

    /// The answer to whether it bends a lot or stays bent, in plain words.
    pub fn plain(&self) -> Option<String> {
        if let Some((words, _)) = &self.told {
            return Some(words.clone());
        }
        let p = self.path.as_ref()?;
        let mm = |v: f64| if v >= 0.1 { format!("{v:.2} mm") } else { format!("{v:.4} mm") };
        if p.gave_way {
            return Some(format!("It carries {:.0} % of the load and has moved {} by then. With more than that it gives way.", (100.0 * p.reached).floor(), mm(self.max_displacement)));
        }
        let moves = format!("It moves {} under the load", mm(self.max_displacement));
        Some(match (p.plastic, p.left) {
            (Some(s), Some((left, _))) if s > 0.0 => format!("{moves}. When the load is off, {} of that stays: it does not spring back all the way.", mm(left)),
            (Some(s), None) if s > 0.0 => format!("{moves}, and does not spring back all the way."),
            (Some(_), _) => format!("{moves} and springs back all the way."),
            (None, _) => format!("{moves}. The usual study would say {}.", mm(p.linear)),
        })
    }

    /// The safety factor in words.
    pub fn safety(&self) -> String {
        match self.path.as_ref().and_then(|p| p.plastic) {
            Some(p) if p > 0.0 => "below 1: it yields".into(),
            _ => match &self.elsewhere {
                Some(e) => format!("{:.2}  (strength ÷ highest stress, not counting that {})", self.safety_factor, e.what),
                None => format!("{:.2}  (strength ÷ highest stress)", self.safety_factor),
            },
        }
    }

    /// The highest stress in words, and beside it why it can be far off.
    pub fn highest(&self) -> String {
        let doubt = self.doubt.as_ref().map_or(String::new(), |d| format!(" ({d})"));
        match &self.elsewhere {
            Some(e) => format!("{:.3} MPa {}, where a finer study would only give more; {:.3} MPa elsewhere, at ({:.1}, {:.1}, {:.1}){doubt}", self.max_von_mises, e.what, e.highest, e.at.x, e.at.y, e.at.z),
            None => format!("{:.3} MPa{doubt}", self.max_von_mises),
        }
    }

    /// What it was made with, in words.
    pub fn made_with(&self) -> String {
        match self.kind {
            Kind::Cubes => format!("{} cubes of {:.3} mm", self.elements, self.cell),
            Kind::Surface => format!("{} elements that follow the surface, about {:.3} mm{}", self.elements, self.cell, if self.finer { ", smaller where the stress changes fast" } else { "" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fill::tests::block;
    use super::*;

    /// A hanging bar: its stress is read right at any place in it, on its skin, and nowhere off it.
    #[test]
    fn a_field_on_elements_is_read_anywhere() {
        let b = block(DVec3::ZERO, DVec3::new(60.0, 10.0, 10.0));
        let end: Patch = (0..b.triangle_count()).map(|t| b.tri(t)).filter(|t| t.iter().all(|p| p.x < 1e-6)).collect();
        let mut s = Study::new(Material { poisson: 0.0, ..Material::STEEL }, 4.0);
        s.fixed = vec![end];
        s.loads = vec![Load::Gravity { acceleration: DVec3::X * 9_810_000.0 }];
        let a = Answer::of_surface(solve_on_surface(&b, &s).unwrap());
        assert_eq!(a.kind, Kind::Surface);
        for p in [DVec3::new(20.3, 4.1, 7.7), DVec3::new(0.0, 0.0, 0.0), DVec3::new(33.0, 10.0, 5.0), DVec3::new(59.0, 9.9, 0.1)] {
            let expected = 7.85e-9 * 9.81e6 * (60.0 - p.x);
            assert!((a.stress.at(p).unwrap() - expected).abs() < 1e-3, "{p}: {:?} {expected}", a.stress.at(p));
        }
        assert!(a.stress.at(DVec3::new(20.0, 14.0, 5.0)).is_none() && a.stress.at(DVec3::splat(500.0)).is_none());
        assert!((a.movement.at(DVec3::new(60.0, 5.0, 5.0)).unwrap() - a.max_displacement).abs() < 1e-9);
        assert!(a.made_with().contains("follow the surface"));
    }
}
