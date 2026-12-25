//! How a part will be made, and what of it has to be alike: cells that share one density.

use super::*;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Making {
    /// Alike on both sides of the middle of the part, across x, y and z.
    pub mirror: [bool; 3],
    /// Cut from a plate: the same outline all the way through along this axis (0 x, 1 y, 2 z).
    pub plate: Option<usize>,
    /// Printed layer by layer.
    pub print: Option<Build>,
    /// Milled out of its room.
    pub mill: Option<Milling>,
    /// How strong a print is against being pulled apart across its layers, as a share of the material's strength (over 0 to
    /// 1); none where that is not known: then it is taken to be as strong as solid material.
    pub across: Option<f64>,
}

/// Straight tools and the directions they come from.
#[derive(Debug, Clone, PartialEq)]
pub struct Milling {
    /// Each by a step out of the part towards the tool: (0, 0, 1) from above, (1, 0, 1) tilted by 45°.
    pub from: Vec<[i64; 3]>,
    /// The smallest tool's radius (mm); 0 for one as thin as needed.
    pub radius: f64,
}

impl Milling {
    /// From some of the six sides: an axis, and whether from its high end.
    pub fn sides(sides: &[(usize, bool)], radius: f64) -> Milling {
        Milling { from: sides.iter().map(|(a, high)| { let mut d = [0; 3]; d[*a % 3] = if *high { 1 } else { -1 }; d }).collect(), radius }
    }
}

/// What makes a part cell by cell.
pub enum Maker {
    Print(printing::Printer),
    Mill(milling::Mill),
    /// Milled with one outline all the way through this axis: worked out for one layer, which all others are like.
    Through(usize, milling::Mill),
}

enum Made {
    Print(printing::Print),
    Milled(milling::Milled),
}

/// How a part stands in the printer: on the end of its room, so that needs no support.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Build {
    /// Up in the printer (0 x, 1 y, 2 z), and whether it is that axis' other way.
    pub axis: usize,
    pub down: bool,
    /// The furthest a surface may lean from the build direction without support (degrees), from 45 to 70.
    pub overhang: f64,
}

/// A design at one sharpness, as it comes out.
pub struct Shaped {
    pub density: Vec<f64>,
    step: Vec<f64>,
    made: Option<Made>,
}

impl Model {
    /// Ties the cells that have to be alike. What stays in one of them stays in all.
    pub fn make(&mut self, by: &Making, cell: f64) -> Result<(), String> {
        if *by == Making::default() {
            return Ok(());
        }
        let n = self.dims;
        if let Some(a) = by.across {
            if by.print.is_none() {
                return Err("only a print has a strength across its layers".into());
            }
            if !(a > 0.0 && a <= 1.0) {
                return Err("the strength across the layers is a share of the material's: more than 0 and at most all of it".into());
            }
        }
        if let Some(b) = by.print {
            if b.axis > 2 {
                return Err("printing goes up along x, y or z".into());
            }
            if by.mirror[b.axis] {
                return Err("a printed part cannot be asked to be alike above and below: what holds it is only below".into());
            }
            self.maker = Some(Maker::Print(printing::Printer::new(n, b.axis, b.down, b.overhang)?));
        }
        if let Some(t) = &by.mill {
            if by.print.is_some() {
                return Err("a part is printed or milled, not both".into());
            }
            if (0..3).any(|a| by.mirror[a] && by.plate != Some(a) && t.from.iter().any(|d| { let mut o = *d; o[a] = -o[a]; !t.from.contains(&o) })) {
                return Err("a part that is alike on both sides has to be milled from both".into());
            }
            let mill = |n| milling::Mill::new(n, &t.from, t.radius / cell);
            self.maker = Some(match by.plate.filter(|a| *a < 3) {
                Some(a) => {
                    if t.from.iter().any(|d| (0..3).any(|b| b != a && d[b] != 0)) {
                        return Err("one outline all the way through is cut along that way".into());
                    }
                    let mut flat = n;
                    flat[a] = 1;
                    Maker::Through(a, mill(flat)?)
                }
                None => Maker::Mill(mill(n)?),
            });
        }
        if by.mirror == [false; 3] && by.plate.is_none() {
            self.tell(by);
            return Ok(());
        }
        if by.plate.is_some_and(|a| a > 2) {
            return Err("a plate lies across x, y or z".into());
        }
        // the first of the cells each is like
        let first = |e: usize| {
            let mut at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]];
            for a in 0..3 {
                if by.plate == Some(a) {
                    at[a] = 0;
                } else if by.mirror[a] {
                    at[a] = at[a].min(n[a] - 1 - at[a]);
                }
            }
            ((at[2] * n[1] + at[1]) * n[0] + at[0]) as u32
        };
        let groups: Vec<u32> = (0..self.cells.len()).map(first).collect();
        let (mut stays, mut there, mut not) = (vec![false; groups.len()], vec![false; groups.len()], vec![false; groups.len()]);
        for (g, c) in groups.iter().zip(&self.cells) {
            let g = *g as usize;
            match c {
                Cell::Off => not[g] = true,
                Cell::Kept => (stays[g], there[g]) = (true, true),
                Cell::Design => there[g] = true,
            }
        }
        if there.iter().zip(&not).any(|(a, b)| *a && *b) {
            return Err(if by.plate.is_some() {
                "the room to design in, with its empty regions, is not the same all the way through the plate (or not alike on both sides of its middle)".into()
            } else {
                "the room to design in, with its empty regions, is not alike on both sides of its middle: leave the symmetry out, or make the room alike".into()
            });
        }
        for (e, g) in groups.iter().enumerate() {
            if self.cells[e] == Cell::Design && stays[*g as usize] {
                (self.cells[e], self.design[e]) = (Cell::Kept, false);
                self.filter.keep([e % n[0], e / n[0] % n[1], e / n[0] / n[1]]);
            }
        }
        if !self.design.contains(&true) {
            return Err("with this way of making it everything has to stay: nothing to optimise".into());
        }
        if let Some(a) = by.plate {
            self.filter.through(a);
        }
        self.groups = Some(groups);
        self.tell(by);
        Ok(())
    }

    /// Each free cell gets the mean of those it is like. Its own way back.
    fn alike(&self, v: Vec<f64>) -> Vec<f64> {
        let Some(groups) = &self.groups else { return v };
        let mut sum = vec![(0.0, 0.0); v.len()];
        for (e, g) in groups.iter().enumerate().filter(|(e, _)| self.design[*e]) {
            sum[*g as usize].0 += v[e];
            sum[*g as usize].1 += 1.0;
        }
        groups.iter().enumerate().map(|(e, g)| if self.design[e] { sum[*g as usize].0 / sum[*g as usize].1 } else { v[e] }).collect()
    }

    /// The density of each cell of a filtered field, once it is made; or `thinned`, which is
    /// only there to keep members whole and is not printed: its feet are smaller, and all above
    /// them would fall.
    pub fn shaped(&self, soft: &[f64], sharp: f64, thinned: bool) -> Shaped {
        self.shaped_at(soft, sharp, if thinned { THIN } else { EVEN }, thinned)
    }

    /// The same with its step at another height of the field: lower is thicker.
    pub fn shaped_at(&self, soft: &[f64], sharp: f64, at: f64, thinned: bool) -> Shaped {
        let (wanted, step) = self.density(soft, sharp, at);
        let Some(maker) = self.maker.as_ref().filter(|_| !thinned) else { return Shaped { density: wanted, step, made: None } };
        let off = |density: &mut Vec<f64>| density.iter_mut().zip(&self.cells).filter(|c| *c.1 == Cell::Off).for_each(|c| *c.0 = 0.0);
        let (density, made) = match maker {
            Maker::Print(p) => {
                let mut print = p.print(&wanted);
                off(&mut print.density);
                let mut density = print.density.clone();
                // a part that exists already is not printed, but it is there
                density.iter_mut().zip(p.own()).filter(|c| *c.1 == printing::Own::Apart).for_each(|c| *c.0 = 1.0);
                (density, Made::Print(print))
            }
            Maker::Mill(m) => {
                let milled = m.mill(&wanted);
                let mut density = milled.density.clone();
                off(&mut density);
                (density, Made::Milled(milled))
            }
            Maker::Through(a, m) => {
                let milled = m.mill(&self.layer(*a, &wanted));
                let mut density: Vec<f64> = (0..wanted.len()).map(|e| milled.density[self.under(*a, e)]).collect();
                off(&mut density);
                (density, Made::Milled(milled))
            }
        };
        Shaped { density, step, made: Some(made) }
    }

    /// How deep along an axis a cell lies, and the one it stands for where that axis has one layer only.
    fn at_depth(&self, a: usize, e: usize) -> usize {
        e / [1, self.dims[0], self.dims[0] * self.dims[1]][a] % self.dims[a]
    }

    fn under(&self, a: usize, e: usize) -> usize {
        let step = [1, self.dims[0], self.dims[0] * self.dims[1]][a];
        e / (step * self.dims[a]) * step + e % step
    }

    fn layer(&self, a: usize, v: &[f64]) -> Vec<f64> {
        (0..v.len()).filter(|e| self.at_depth(a, *e) == 0).map(|e| v[e]).collect()
    }

    /// What of a finished shape no tool takes away, if it is milled.
    pub fn leave(&self, solid: &[bool]) -> Option<Vec<bool>> {
        match self.maker.as_ref()? {
            Maker::Print(_) => None,
            Maker::Mill(m) => Some(m.leave(solid)),
            Maker::Through(a, m) => {
                let mut flat = vec![false; solid.len() / self.dims[*a]];
                (0..solid.len()).filter(|e| solid[*e]).for_each(|e| flat[self.under(*a, e)] = true);
                let left = m.leave(&flat);
                Some((0..solid.len()).map(|e| left[self.under(*a, e)]).collect())
            }
        }
    }

    /// Whether how it is made changes more than what is alike.
    pub fn printed(&self) -> bool {
        self.maker.is_some()
    }

    /// How much of what stays and can be carried is not, on the whole (0 to 1), and the slopes of that. None: nothing has to be.
    pub fn uncarried(&self, s: &Shaped) -> Option<(f64, Vec<f64>)> {
        let (Some(Maker::Print(p)), Some(Made::Print(print))) = (&self.maker, &s.made) else { return None };
        let count = p.own().iter().filter(|o| **o == printing::Own::Carried).count() as f64;
        if count == 0.0 {
            return None;
        }
        let of = |e: usize| p.own()[e] == printing::Own::Carried;
        let less = (0..print.held.len()).filter(|e| of(*e)).map(|e| 1.0 - print.held[e]).sum::<f64>() / count;
        let by: Vec<f64> = (0..print.held.len()).map(|e| if of(e) { -1.0 / count } else { 0.0 }).collect();
        let by = p.back(print, &vec![0.0; by.len()], Some(&by));
        Some((less, self.back(&by.iter().zip(&s.step).map(|(b, s)| b * s).collect::<Vec<_>>())))
    }

    /// What each cell is to the printer; empty where nothing is printed.
    pub fn own(&self) -> &[printing::Own] {
        match &self.maker {
            Some(Maker::Print(p)) => p.own(),
            _ => &[],
        }
    }

    /// Tells the printer which cells stay, once they are all known.
    fn tell(&mut self, by: &Making) {
        let (Some(Maker::Print(p)), Some(b)) = (&mut self.maker, &by.print) else { return };
        let is = |c: Cell| self.cells.iter().map(|q| *q == c).collect::<Vec<bool>>();
        let may: Vec<bool> = is(Cell::Off).iter().map(|o| !o).collect();
        p.stays(&may, &is(Cell::Kept), &self.apart, b.overhang);
    }

    /// Slopes by the made cells turned into slopes by what the optimiser moves.
    pub fn unshaped(&self, s: &Shaped, by: &[f64]) -> Vec<f64> {
        let mut by = by.to_vec();
        if let (Some(maker), Some(made)) = (&self.maker, &s.made) {
            by.iter_mut().zip(&self.cells).filter(|c| *c.1 == Cell::Off).for_each(|c| *c.0 = 0.0);
            by = match (maker, made) {
                (Maker::Print(p), Made::Print(print)) => p.back(print, &by, None),
                (Maker::Mill(m), Made::Milled(milled)) => m.back(milled, &by),
                (Maker::Through(a, m), Made::Milled(milled)) => {
                    let mut flat = vec![0.0; milled.density.len()];
                    by.iter().enumerate().for_each(|(e, v)| flat[self.under(*a, e)] += v);
                    let flat = m.back(milled, &flat);
                    // all in a column move as one: its first cell has the slope of them all
                    (0..by.len()).map(|e| if self.at_depth(*a, e) == 0 { flat[self.under(*a, e)] } else { 0.0 }).collect()
                }
                _ => by,
            };
        }
        self.back(&by.iter().zip(&s.step).map(|(b, s)| b * s).collect::<Vec<_>>())
    }

    /// The filtered field of what the optimiser moves. What lies round the part need not be alike,
    /// so cells are made alike after the filter too.
    pub fn soft(&self, x: &[f64]) -> Vec<f64> {
        self.alike(self.filter.apply(&self.alike(x.to_vec()), &self.design))
    }

    /// Slopes by the filtered field turned into slopes by what the optimiser moves.
    pub fn back(&self, by: &[f64]) -> Vec<f64> {
        self.alike(self.filter.back(&self.alike(by.to_vec()), &self.design))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;

    /// A force off to one side, which by itself gives a lopsided design.
    fn lopsided() -> Problem {
        let mut p = arm(v(40.0, 10.0, 24.0), 2.0, &[v(0.0, 0.0, -1000.0)]);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(40.0, 0.0, 0.0), v(40.0, 4.0, 8.0)), force: v(0.0, 300.0, -1500.0) }];
        p
    }

    fn made(making: Making, steps: usize) -> Lightest {
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 4.0, thickest: None, steps, threads: 0 };
        let r = lightest(&lopsided(), &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("{:?} {:.2} g", r.checked, r.mass);
        r
    }

    /// How many cells differ from the one `other` gives.
    fn differ(o: &Outcome, other: impl Fn([usize; 3]) -> [usize; 3]) -> usize {
        let n = o.dims;
        (0..o.solid.len()).filter(|e| { let q = other([e % n[0], e / n[0] % n[1], e / n[0] / n[1]]); o.solid[*e] != o.solid[(q[2] * n[1] + q[1]) * n[0] + q[0]] }).count()
    }

    fn flip(a: usize) -> impl Fn([usize; 3]) -> [usize; 3] {
        move |mut at| { at[a] = [20, 5, 12][a] - 1 - at[a]; at }
    }

    /// By itself the design is lopsided both ways.
    #[test]
    fn a_mirrored_design_is_exactly_so() {
        let free = made(Making::default(), 25).outcome;
        assert!(differ(&free, flip(1)) > 0 && differ(&free, flip(2)) > 0);
        let both = made(Making { mirror: [false, true, true], plate: None, print: None, mill: None, across: None }, 50);
        assert!(both.holds, "{:?}", both.checked);
        let both = both.outcome;
        assert_eq!((differ(&both, flip(1)), differ(&both, flip(2))), (0, 0));
    }

    #[test]
    fn a_plate_has_one_outline_all_the_way() {
        let plate = made(Making { mirror: [false; 3], plate: Some(1), print: None, mill: None, across: None }, 50);
        assert!(plate.holds, "{:?}", plate.checked);
        let plate = plate.outcome;
        assert_eq!(differ(&plate, |[i, _, k]| [i, 0, k]), 0);
        assert!(plate.kept < 0.9, "{}", plate.kept);
    }

    /// A plate thinner than its members are wide: its faces are not their edges, so the bars
    /// come out as wide as asked for, not wider.
    #[test]
    fn members_of_a_thin_plate_keep_their_width() {
        let p = arm(v(40.0, 2.0, 24.0), 1.0, &[v(0.0, 0.0, -20.0)]);
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making { mirror: [false; 3], plate: Some(1), print: None, mill: None, across: None }, member: 4.0, thickest: None, steps: 70, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("{:?} {:.2} g kept {:.3} thinnest {}", r.checked, r.mass, r.outcome.kept, r.outcome.thinnest(4.0));
        assert!(r.holds && r.outcome.thinnest(4.0) >= 3.0, "{:?} {}", r.checked, r.outcome.thinnest(4.0));
        // seen as a plain part no ball of 4 mm fits into 2 mm
        let plain = Outcome { plate: None, ..r.outcome };
        assert!(plain.thinnest(4.0) < 3.0, "{}", plain.thinnest(4.0));
    }

    #[test]
    fn slopes_go_back_through_what_is_alike() {
        let (mut m, _) = Model::new(&lopsided(), &Settings { member: 3.0, keep: 1.0, ..Default::default() }).unwrap();
        m.make(&Making { mirror: [false, false, true], plate: Some(1), print: None, mill: None, across: None }, 2.0).unwrap();
        let stop = AtomicBool::new(false);
        let x: Vec<f64> = (0..m.cells.len()).map(|e| if m.design[e] { 0.3 + 0.6 * ((e * 37 % 101) as f64 / 101.0) } else { 0.0 }).collect();
        let w = m.worth(&x, 4.0, 1e-12, &stop).unwrap();
        let free: Vec<usize> = (0..x.len()).filter(|e| m.design[*e]).collect();
        let largest = w.slope.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
        for n in 0..6 {
            let e = free[(n * 7919 + 31) % free.len()];
            let mut at = |by: f64| { let mut x = x.clone(); x[e] += by; m.worth(&x, 4.0, 1e-12, &stop).unwrap().value };
            let by = (at(1e-4) - at(-1e-4)) / 2e-4;
            assert!((by - w.slope[e]).abs() < 1e-4 * w.slope[e].abs().max(0.01 * largest), "{e}: {by} {}", w.slope[e]);
        }
    }

    #[test]
    fn a_room_that_is_not_alike_is_refused() {
        let mut p = lopsided();
        p.empty = vec![block(v(10.0, -1.0, 16.0), v(20.0, 5.0, 30.0))];
        let l = |making| Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 4.0, thickest: None, steps: 5, threads: 0 };
        let no = |making| lightest(&p, &l(making), &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(Making { mirror: [false, false, true], plate: None, print: None, mill: None, across: None }).contains("both sides"));
        assert!(no(Making { mirror: [false; 3], plate: Some(1), print: None, mill: None, across: None }).contains("through the plate"));
        assert!(no(Making { mirror: [false; 3], plate: Some(7), print: None, mill: None, across: None }).contains("across x, y or z"));
    }

    /// By itself the arm hangs free from the wall; printed, nothing does, and it still holds.
    #[test]
    fn a_printed_design_hangs_nowhere() {
        let hangs = |l: Light| {
            let r = lightest(&high(8.0, 1500.0), &Light { threads: 0, ..l }, &AtomicBool::new(false), &mut |_| true).unwrap();
            let n = unheld(&r.outcome.solid, r.outcome.dims, 2, 1, 45.0).len();
            println!("{n} hang, {:?} {:.2} g", r.checked, r.mass);
            assert!(r.holds && r.outcome.pieces == 1, "{:?} {}", r.checked, r.outcome.pieces);
            n
        };
        assert!(hangs(Light { making: Making::default(), ..printed(4.0, 45) }) > 0);
        assert_eq!(hangs(printed(4.0, 45)), 0);
    }

    /// Loads, depths, member sizes and step limits under which it once fell apart or missed.
    #[test]
    #[ignore = "a minute optimised: 48 designs"]
    fn printed_designs_hold() {
        use rayon::prelude::*;
        let mut all = vec![];
        for deep in [8.0, 12.0] {
            for member in [3.0, 4.0, 5.0] {
                for force in [300.0, 1500.0] {
                    all.extend([60, 80, 100, 150].map(|steps| (deep, member, force, steps)));
                }
            }
        }
        let bad: Vec<String> = all
            .par_iter()
            .filter_map(|&(deep, member, force, steps)| {
                let r = lightest(&high(deep, force), &printed(member, steps), &AtomicBool::new(false), &mut |_| true).unwrap();
                let hang = unheld(&r.outcome.solid, r.outcome.dims, 2, 1, 45.0).len();
                (!r.holds || hang > 0 || r.outcome.pieces != 1).then(|| format!("{deep} {member} {force} {steps}: {:?} {hang} {}", r.checked, r.outcome.pieces))
            })
            .collect();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// The same loads and sizes, milled from above, from both sides, and from the free end too.
    #[test]
    #[ignore = "a minute optimised: 36 designs"]
    fn milled_designs_hold() {
        use rayon::prelude::*;
        let mut all = vec![];
        for sides in [vec![(2, true)], vec![(2, true), (2, false)], vec![(1, true), (1, false), (0, true)]] {
            for radius in [0.0, 2.0, 3.0] {
                for force in [300.0, 1500.0] {
                    all.extend([60, 120].map(|steps| (sides.clone(), radius, force, steps)));
                }
            }
        }
        let bad: Vec<String> = all
            .par_iter()
            .filter_map(|(sides, radius, force, steps)| {
                let l = Light { making: Making { mill: Some(Milling::sides(&sides, *radius)), ..Making::default() }, ..printed(4.0, *steps) };
                let r = lightest(&high(12.0, *force), &l, &AtomicBool::new(false), &mut |_| true).unwrap();
                let out = unreached(&r.outcome.solid, &r.outcome.part, r.outcome.dims, &Milling::sides(sides, 0.0).from, radius / 2.0).len();
                println!("MILL {sides:?} {radius} {force} {steps}: {:.0} MPa {:.2} g {out} {}", r.checked[0].stress, r.mass, r.outcome.pieces);
                (!r.holds || out > 0).then(|| format!("{sides:?} {radius} {force} {steps}: {:?} {out}", r.checked))
            })
            .collect();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// A block held at x = 0 with a load on a strip high up at the far end.
    fn high(deep: f64, force: f64) -> Problem {
        let mut p = arm(v(32.0, deep, 32.0), 2.0, &[v(0.0, 0.0, -force)]);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(32.0, 0.0, 24.0), v(32.0, deep, 30.0)), force: v(0.0, 0.0, -force) }];
        p
    }

    fn printed(member: f64, steps: usize) -> Light {
        let print = Some(Build { axis: 2, down: false, overhang: 45.0 });
        Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making { print, ..Making::default() }, member, thickest: None, steps, threads: 1 }
    }

    #[test]
    fn slopes_go_back_through_the_printer() {
        let (mut m, _) = Model::new(&lopsided(), &Settings { member: 3.0, keep: 1.0, ..Default::default() }).unwrap();
        m.make(&Making { mirror: [false, true, false], plate: None, print: Some(Build { axis: 2, down: false, overhang: 45.0 }), mill: None, across: None }, 2.0).unwrap();
        let x: Vec<f64> = (0..m.cells.len()).map(|e| if m.design[e] { 0.3 + 0.6 * ((e * 37 % 101) as f64 / 101.0) } else { 0.0 }).collect();
        let w: Vec<f64> = (0..x.len()).map(|e| (e * 53 % 97) as f64 / 97.0 - 0.3).collect();
        let of = |x: &[f64]| m.shaped(&m.soft(x), 4.0, false).density.iter().zip(&w).zip(&m.cells).filter(|c| *c.1 != Cell::Off).map(|((a, b), _)| a * b).sum::<f64>();
        let g = m.unshaped(&m.shaped(&m.soft(&x), 4.0, false), &w);
        let largest = g.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
        for e in (0..x.len()).filter(|e| m.design[*e]).step_by(83) {
            let at = |by: f64| { let mut x = x.clone(); x[e] += by; of(&x) };
            let by = (at(1e-5) - at(-1e-5)) / 2e-5;
            assert!((by - g[e]).abs() < 1e-4 * largest, "{e}: {by} {}", g[e]);
        }
        let up = |mirror| Making { mirror, plate: None, print: Some(Build { axis: 2, down: false, overhang: 45.0 }), mill: None, across: None };
        assert!(m.make(&up([false, false, true]), 2.0).unwrap_err().contains("only below"));
    }

    /// By itself the design has pockets no tool gets into from above; milled it has none.
    #[test]
    fn a_milled_design_is_reached_everywhere() {
        let pockets = |mill: Option<Milling>| {
            let l = Light { threads: 0, making: Making { mill, ..Making::default() }, ..printed(4.0, 40) };
            let r = lightest(&high(8.0, 1500.0), &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let n = unreached(&r.outcome.solid, &r.outcome.part, r.outcome.dims, &[[0, 0, 1]], 1.0).len();
            println!("{n} not reached, {:?} {:.2} g", r.checked, r.mass);
            assert!(r.holds, "{:?}", r.checked);
            n
        };
        assert!(pockets(None) > 0);
        assert_eq!(pockets(Some(Milling::sides(&vec![(2, true)], 2.0))), 0);
    }

    #[test]
    fn slopes_go_back_through_the_mill() {
        let (mut m, _) = Model::new(&lopsided(), &Settings { member: 3.0, keep: 1.0, ..Default::default() }).unwrap();
        let mill = |sides: Vec<(usize, bool)>, radius| Making { mill: Some(Milling::sides(&sides, radius)), ..Making::default() };
        m.make(&mill(vec![(2, true), (2, false)], 2.0), 2.0).unwrap();
        let x: Vec<f64> = (0..m.cells.len()).map(|e| if m.design[e] { 0.3 + 0.6 * ((e * 37 % 101) as f64 / 101.0) } else { 0.0 }).collect();
        let w: Vec<f64> = (0..x.len()).map(|e| (e * 53 % 97) as f64 / 97.0 - 0.3).collect();
        let of = |x: &[f64]| m.shaped(&m.soft(x), 4.0, false).density.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>();
        let g = m.unshaped(&m.shaped(&m.soft(&x), 4.0, false), &w);
        let largest = g.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
        for e in (0..x.len()).filter(|e| m.design[*e]).step_by(83) {
            let at = |by: f64| { let mut x = x.clone(); x[e] += by; of(&x) };
            let by = (at(1e-6) - at(-1e-6)) / 2e-6;
            assert!((by - g[e]).abs() < 1e-4 * largest, "{e}: {by} {}", g[e]);
        }
        assert!(m.make(&Making { mirror: [false, false, true], ..mill(vec![(2, true)], 2.0) }, 2.0).unwrap_err().contains("from both"));
        assert!(m.make(&Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..mill(vec![(2, true)], 2.0) }, 2.0).unwrap_err().contains("not both"));
    }

    /// How many steps it gets decides whether a design just meets its limit or just misses it. One
    /// that misses is made a little thicker: at 130 steps this one used to end at 131 MPa of 125.
    #[test]
    #[ignore = "a quarter of a minute optimised"]
    fn a_design_that_just_misses_is_made_thicker() {
        for steps in [30, 60, 130] {
            let r = made(Making { mirror: [false; 3], plate: Some(1), print: None, mill: None, across: None }, steps);
            assert!(r.holds && r.checked[0].stress <= 125.0 && r.mass < 45.0, "{steps}: {:?} {}", r.checked, r.mass);
        }
    }

    /// What stays on one side stays on the other, and is as full to the cells beside it: with
    /// everything full, all of them are.
    #[test]
    fn what_stays_for_the_other_side_counts_as_full() {
        let mut p = arm(v(30.0, 10.0, 20.0), 1.0, &[v(0.0, 0.0, -100.0)]);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(30.0, 0.0, 0.0), v(30.0, 2.0, 4.0)), force: v(0.0, 0.0, -100.0) }];
        p.solid = vec![block(v(14.0, 4.0, 0.0), v(18.0, 8.0, 4.0))];
        for making in [Making { mirror: [false, false, true], plate: None, print: None, mill: None, across: None }, Making { mirror: [false; 3], plate: Some(1), print: None, mill: None, across: None }] {
            let (mut m, _) = Model::new(&p, &Settings { member: 4.0, keep: 1.0, ..Default::default() }).unwrap();
            m.make(&making, 1.0).unwrap();
            let x: Vec<f64> = m.design.iter().map(|d| *d as u8 as f64).collect();
            let soft = m.soft(&x);
            for at in [[13, 5, 5], [13, 5, 14], [8, 5, 10]] {
                let v = soft[(at[2] * 10 + at[1]) * 30 + at[0]];
                assert!((v - 1.0).abs() < 1e-9, "{making:?} {at:?}: {v}");
            }
        }
    }
}
