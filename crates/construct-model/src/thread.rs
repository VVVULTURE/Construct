//! Metric threads of holes: the sizes there are, and what hole each one is cut in.

/// Diameter and pitch in mm, coarse ones first for each diameter. Pitches as in ISO 261.
pub const SIZES: &[(f64, f64)] = &[
    (1.6, 0.35),
    (2.0, 0.4),
    (2.5, 0.45),
    (3.0, 0.5),
    (3.5, 0.6),
    (4.0, 0.7),
    (5.0, 0.8),
    (6.0, 1.0),
    (8.0, 1.25),
    (8.0, 1.0),
    (10.0, 1.5),
    (10.0, 1.25),
    (10.0, 1.0),
    (12.0, 1.75),
    (12.0, 1.5),
    (12.0, 1.25),
    (14.0, 2.0),
    (14.0, 1.5),
    (16.0, 2.0),
    (16.0, 1.5),
    (18.0, 2.5),
    (18.0, 1.5),
    (20.0, 2.5),
    (20.0, 1.5),
    (22.0, 2.5),
    (24.0, 3.0),
    (27.0, 3.0),
    (30.0, 3.5),
    (30.0, 2.0),
    (33.0, 3.5),
    (36.0, 4.0),
    (36.0, 3.0),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thread {
    pub diameter: f64,
    pub pitch: f64,
}

impl Thread {
    /// Reads "M6" (coarse) or "M8x1".
    pub fn parse(text: &str) -> Result<Thread, String> {
        let no = || format!("'{}' is not a metric thread size such as M6 or M8x1", text.trim());
        let t = text.trim().to_lowercase().replace('×', "x");
        let rest = t.strip_prefix('m').ok_or_else(no)?;
        let (d, p) = match rest.split_once('x') {
            Some((d, p)) => (d, Some(p.trim().parse::<f64>().map_err(|_| no())?)),
            None => (rest, None),
        };
        let d: f64 = d.trim().parse().map_err(|_| no())?;
        SIZES
            .iter()
            .find(|s| s.0 == d && p.is_none_or(|p| s.1 == p))
            .map(|s| Thread { diameter: s.0, pitch: s.1 })
            .ok_or_else(|| format!("there is no {} among the metric threads Construct knows", text.trim()))
    }

    /// As drawings write it: the pitch only where it is a fine one.
    pub fn label(&self) -> String {
        let coarse = SIZES.iter().find(|s| s.0 == self.diameter).is_some_and(|s| s.1 == self.pitch);
        if coarse { format!("M{}", self.diameter) } else { format!("M{}x{}", self.diameter, self.pitch) }
    }

    /// The hole to drill before tapping: the diameter less the pitch.
    pub fn drill(&self) -> f64 {
        self.diameter - self.pitch
    }

    /// Whether a hole this wide can take the thread: between its crests and its full size.
    pub fn check(&self, hole: f64) -> Result<(), String> {
        // the basic minor diameter, ISO 724: D - 1.25 H, with H = P √3 / 2
        let least = self.diameter - 1.25 * self.pitch * 3f64.sqrt() / 2.0;
        if hole < least || hole >= self.diameter {
            return Err(format!("an {} thread needs a hole {:.2} to {} mm wide ({} mm to tap it); this one is {:.2} mm", self.label(), least, self.diameter, self.drill(), hole));
        }
        Ok(())
    }
}
