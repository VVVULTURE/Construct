//! How a part will be made, and what of it has to be alike: cells that share one density.

use super::*;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Making {
    /// Alike on both sides of the middle of the part, across x, y and z.
    pub mirror: [bool; 3],
    /// Cut from a plate: the same outline all the way through along this axis (0 x, 1 y, 2 z).
    pub plate: Option<usize>,
}

impl Model {
    /// Ties the cells that have to be alike. What stays in one of them stays in all.
    pub fn make(&mut self, by: &Making) -> Result<(), String> {
        if *by == Making::default() {
            return Ok(());
        }
        let n = self.dims;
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
            }
        }
        if !self.design.contains(&true) {
            return Err("with this way of making it everything has to stay: nothing to optimise".into());
        }
        if let Some(a) = by.plate {
            self.filter.through(a);
        }
        self.groups = Some(groups);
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
        let l = Light { safety: 2.0, still: vec![], making, member: 4.0, steps, threads: 0 };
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
        let both = made(Making { mirror: [false, true, true], plate: None }, 50);
        assert!(both.holds, "{:?}", both.checked);
        let both = both.outcome;
        assert_eq!((differ(&both, flip(1)), differ(&both, flip(2))), (0, 0));
    }

    #[test]
    fn a_plate_has_one_outline_all_the_way() {
        let plate = made(Making { mirror: [false; 3], plate: Some(1) }, 50);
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
        let l = Light { safety: 2.0, still: vec![], making: Making { mirror: [false; 3], plate: Some(1) }, member: 4.0, steps: 70, threads: 0 };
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
        m.make(&Making { mirror: [false, false, true], plate: Some(1) }).unwrap();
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
        let l = |making| Light { safety: 2.0, still: vec![], making, member: 4.0, steps: 5, threads: 0 };
        let no = |making| lightest(&p, &l(making), &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(Making { mirror: [false, false, true], plate: None }).contains("both sides"));
        assert!(no(Making { mirror: [false; 3], plate: Some(1) }).contains("through the plate"));
        assert!(no(Making { mirror: [false; 3], plate: Some(7) }).contains("across x, y or z"));
    }
}
