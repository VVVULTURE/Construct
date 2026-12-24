//! The annotations on the model as a STEP file has them: sizes with what they allow, tolerances
//! and datums, as figures another program can read.

use construct_drawing::sheet::Tolerance;
use construct_drawing::{AnnotationKind, Characteristic, MaterialCondition};
use construct_geom::{BodyH, StepDatum, StepNotes, StepSize, StepTolerance};
use construct_model::Document;
use construct_model::callout::{Callout, Says, SizeOf};
use construct_model::engine::Engine;

/// What each geometric tolerance is called there.
fn word(c: Characteristic) -> &'static str {
    match c {
        Characteristic::Straightness => "straightness",
        Characteristic::Flatness => "flatness",
        Characteristic::Circularity => "roundness",
        Characteristic::Cylindricity => "cylindricity",
        Characteristic::ProfileOfLine => "line_profile",
        Characteristic::ProfileOfSurface => "surface_profile",
        Characteristic::Angularity => "angularity",
        Characteristic::Perpendicularity => "perpendicularity",
        Characteristic::Parallelism => "parallelism",
        Characteristic::Position => "position",
        Characteristic::Concentricity => "concentricity",
        Characteristic::Symmetry => "symmetry",
        Characteristic::CircularRunout => "circular_runout",
        Characteristic::TotalRunout => "total_runout",
    }
}

/// How far over and under a size may be, in mm or degrees.
fn bounds(t: &Tolerance, value: f64) -> Result<(f64, f64), String> {
    Ok(match t {
        Tolerance::Equal(d) => (d.abs(), -d.abs()),
        Tolerance::Deviations { upper, lower } => (*upper, *lower),
        Tolerance::Limits { upper, lower } => (*upper, *lower),
        Tolerance::Fit { class, .. } => {
            let (lower, upper) = construct_drawing::fits::deviations(class, value)?;
            (upper, lower)
        }
    })
}

/// Those of the bodies that go into the file, and why others do not.
pub(crate) fn of(engine: &mut Engine, doc: &Document, bodies: &[BodyH]) -> (StepNotes, Vec<String>) {
    let (mut out, mut left) = (StepNotes::default(), vec![]);
    let is_datum = |c: &&Callout| matches!(c.says, Says::Symbol(AnnotationKind::Datum { .. }));
    // datums first: a tolerance that names one needs it
    let all: Vec<(usize, &Callout)> = doc.callouts.iter().enumerate().collect();
    let (datums, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|x| is_datum(&x.1));
    for (i, c) in datums.into_iter().chain(others) {
        if !c.on.iter().all(|s| engine.body_handle(s.on.body()).is_some_and(|h| bodies.contains(&h))) {
            continue;
        }
        if let Err(e) = one(engine, doc, i, c, &mut out) {
            left.push(format!("annotation {}: {e}", i + 1));
        }
    }
    (out, left)
}

fn one(engine: &mut Engine, doc: &Document, i: usize, c: &Callout, out: &mut StepNotes) -> Result<(), String> {
    let on = c.on.iter().map(|s| engine.callout_shape(&s.on)).collect::<Result<Vec<_>, _>>()?;
    let first = *on.first().ok_or("it stands on nothing")?;
    let name = format!("Annotation {}", i + 1);
    match &c.says {
        Says::Size { of, tolerance, .. } => {
            let value = engine.callout_value(c)?;
            let bounds = tolerance.as_ref().map(|t| bounds(t, value)).transpose()?;
            let angle = *of == SizeOf::Angle;
            let own = |v: f64| if angle { v.to_radians() } else { v };
            let what = match of {
                SizeOf::Diameter => "diameter",
                SizeOf::Radius => "radius",
                SizeOf::Length => "curve length",
                SizeOf::Distance => "linear distance",
                SizeOf::Angle => "angle",
            };
            out.sizes.push(StepSize { what: what.into(), value: own(value), angle, bounds: bounds.map(|(u, l)| (own(u), own(l))), on });
        }
        Says::Symbol(AnnotationKind::Datum { letter }) => {
            let letter = letter.trim().to_string();
            if letter.is_empty() || out.datums.iter().any(|d| d.letter == letter) {
                return Err(format!("the datum '{letter}' has no name of its own"));
            }
            out.datums.push(StepDatum { letter, on: first });
        }
        Says::Symbol(AnnotationKind::FeatureControl { characteristic, tolerance, diameter, condition, datums }) => {
            let size: f64 = tolerance.trim().replace(',', ".").parse().map_err(|_| format!("'{tolerance}' is no figure"))?;
            if !(size.is_finite() && size >= 0.0) {
                return Err(format!("'{tolerance}' is no tolerance"));
            }
            // without one of its datums it would say something else
            if let Some(d) = datums.iter().find(|d| !out.datums.iter().any(|x| x.letter == d.trim())) {
                return Err(format!("its datum {d} is not on the model"));
            }
            out.tolerances.push(StepTolerance {
                name,
                kind: word(*characteristic).into(),
                size: size * doc.units.factor(),
                round: *diameter,
                condition: condition.map(|c| if c == MaterialCondition::Mmc { "maximum_material_requirement" } else { "least_material_requirement" }.into()),
                datums: datums.iter().map(|d| d.trim().to_string()).collect(),
                on: first,
            });
        }
        Says::Symbol(k) => {
            let what = match k {
                AnnotationKind::SurfaceTexture { .. } => "a surface texture",
                AnnotationKind::Weld { .. } => "a weld",
                _ => "a note",
            };
            return Err(format!("{what} is not written to STEP yet"));
        }
    }
    Ok(())
}
