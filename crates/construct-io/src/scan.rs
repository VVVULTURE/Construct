//! A scan held against the model it was made from.

use construct_mesh::TriMesh;
use construct_mesh::compare::{Compared, Fitted, Placing, Start, Surface, compare, fit};
use construct_model::engine::Engine;
use construct_model::{BodyId, Document};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ask {
    /// How the scan is laid onto the model first; none: it stays where it is.
    pub lay: Option<Start>,
    /// What is good enough (mm).
    pub tolerance: f64,
    /// Places further off than this have nothing of the model near them; none: a tenth of its size.
    pub far: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub ask: Ask,
    pub far: f64,
    pub fitted: Option<Fitted>,
    pub compared: Compared,
}

/// A body as a mesh that stands off it by no more than `chord` (mm). The engine works at its own
/// fineness again afterwards.
pub fn fine(engine: &mut Engine, doc: &Document, body: BodyId, chord: f64) -> Result<TriMesh, String> {
    let old = engine.quality;
    engine.quality.chord = chord;
    let scene = engine.recompute(doc);
    engine.quality = old;
    let b = scene.body(body).ok_or("the body is not in the design any more")?;
    Ok(TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() })
}

/// How fine the model has to be for a tolerance.
pub fn fineness(tolerance: f64) -> f64 {
    (tolerance / 10.0).clamp(0.001, 0.05)
}

pub fn against(model: &TriMesh, scan: &TriMesh, ask: Ask) -> Result<Answer, String> {
    if !(ask.tolerance > 0.0 && ask.tolerance.is_finite()) {
        return Err("the tolerance has to be above 0 mm".into());
    }
    if ask.far.is_some_and(|f| !(f > 0.0 && f.is_finite())) {
        return Err("how far to look has to be above 0 mm".into());
    }
    if let Some(p) = scan.positions.iter().flatten().find(|v| !v.is_finite()) {
        return Err(format!("the scan has a coordinate that is no number ({p})"));
    }
    let onto = Surface::new(model).ok_or("the model has no surface")?;
    if Surface::new(scan).is_none() {
        return Err("the scan has no surface".into());
    }
    let fitted = match ask.lay {
        Some(start) => Some(fit(scan, model, &onto, start).ok_or("the scan has no surface")?),
        None => None,
    };
    let far = ask.far.unwrap_or(onto.size() / 10.0).max(ask.tolerance);
    let compared = compare(scan, &onto, &fitted.as_ref().map_or(Placing::NONE, |f| f.placing), ask.tolerance, far);
    Ok(Answer { ask, far, fitted, compared })
}

impl Answer {
    /// Whether the scan fits nearly as well another way round, so that the shape alone does not say
    /// which is right.
    pub fn doubtful(&self) -> bool {
        self.fitted.as_ref().is_some_and(|f| f.other.is_some_and(|o| o < 1.5 * f.rms + self.ask.tolerance / 4.0))
    }

    /// In words, a line each.
    pub fn words(&self) -> Vec<String> {
        let c = &self.compared;
        let mut v = vec![];
        if c.nothing > 0.9999 {
            v.push(format!("Nothing of the scan is within {:.2} mm of the model.", self.far));
            return v;
        }
        let part = |x: f64| format!("{:.1} %", x * 100.0);
        v.push(format!("{} of the scan is within {} mm.", part(c.within), self.ask.tolerance));
        v.push(format!("Too much: {}. Too little: {}.", part(c.over), part(c.under)));
        if c.nothing > 0.0 {
            v.push(format!("{} has nothing of the model within {:.2} mm and is not counted below.", part(c.nothing), self.far));
        }
        v.push(format!("95 % is no further off than {:.3} mm; on average {:.3} mm, with its sign {:+.3} mm.", c.most, c.mean_size, c.mean));
        for (d, p) in [c.out, c.inside] {
            if d != 0.0 {
                v.push(format!("Furthest {}: {:.3} mm at ({:.2}, {:.2}, {:.2}).", if d > 0.0 { "out" } else { "in" }, d.abs(), p.x, p.y, p.z));
            }
        }
        if self.doubtful() {
            v.push("The scan fits nearly as well another way round: its shape alone does not say which is right. If this is the wrong one, turn the scan about right first and lay it on from there.".into());
        }
        v
    }
}
