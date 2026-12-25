//! A mesh made into a form: the steps of the design for it, and words about how well it fits.

use construct_generative::Organic;
use construct_model::command::Command;
use construct_model::{BodyId, BodyOp, FeatureKind, OriginPlane, PlaneRef};

/// Adds the form as bodies of their own, and hides the mesh it was made of.
pub fn organic_steps(of: BodyId, name: &str, o: &Organic) -> Vec<Command> {
    vec![
        Command::AddFeature {
            name: Some(format!("Form of {name}")),
            kind: FeatureKind::Form { cage: o.cage.clone(), plane: PlaneRef::Origin(OriginPlane::XY), op: BodyOp::NewBody, targets: vec![] },
            index: None,
        },
        Command::SetBodyVisible { body: of, visible: false },
    ]
}

/// A line each.
pub fn organic_words(o: &Organic) -> Vec<String> {
    let mut v = vec![format!("{} faces. Off the mesh by {:.3} mm on average and {:.3} mm at most.", o.cage.faces.len(), o.rms, o.most)];
    if o.most > 5.0 * o.rms && o.most > 0.05 {
        v.push("Where it is off most there are likely edges or fine details: a form rounds those. More faces follow them closer.".into());
    }
    if o.holes > 0 {
        v.push(if o.holes == 1 { "A hole of the mesh was closed first.".into() } else { format!("{} holes of the mesh were closed first.", o.holes) });
    }
    match o.crumbs {
        0 => {}
        1 => v.push("One small part of the mesh was left out.".into()),
        n => v.push(format!("{n} small parts of the mesh were left out.")),
    }
    v
}
