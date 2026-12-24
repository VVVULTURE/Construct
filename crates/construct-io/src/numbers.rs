//! Part numbers for parts that have none yet.
use crate::*;
use construct_model::command::Command;
use construct_model::{Component, Property};
use std::collections::BTreeSet;

const NUMBER: &str = "Part number";

fn is_number(p: &Property) -> bool {
    p.name.trim().eq_ignore_ascii_case(NUMBER)
}

/// What numbering comes to.
#[derive(Debug, Default)]
pub struct Numbered {
    /// What gives the parts their numbers.
    pub cmds: Vec<Command>,
    /// Which part got which number.
    pub given: Vec<(String, String)>,
    /// Equal parts with different numbers, of which some have none: nobody can tell which is meant.
    pub unsure: Vec<String>,
}

/// Gives every part of the parts list that has no number one, counting up from `first`, such as
/// "P-001", and passing over those taken. Equal parts share a number, also with one that has a
/// number already. Numbers there are stay. Assemblies and parts added by hand are left alone.
pub fn number_parts(scene: &Scene, doc: &Document, first: &str) -> Result<Numbered, String> {
    let first = first.trim();
    let head = first.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &first[head.len()..];
    let mut n: u64 = digits.parse().map_err(|_| "the first number has to end in digits, such as P-001".to_string())?;
    let of_component = |c: &Component| if c.part_number.is_empty() { c.properties.iter().find(|p| is_number(p)).map(|p| p.value.clone()).unwrap_or_default() } else { c.part_number.clone() };
    let of_body = |b: &BodyId| doc.body_properties.get(b).into_iter().flatten().find(|p| is_number(p)).map(|p| p.value.clone()).unwrap_or_default();
    // a component without a number of its own shows those of its bodies
    let number = |b: &BodyId| {
        let own = doc.component_of(*b).map(of_component).unwrap_or_default();
        if own.is_empty() { of_body(b) } else { own }
    };
    let mut taken: BTreeSet<String> = doc.components.iter().map(of_component).chain(doc.body_properties.keys().map(of_body)).collect();
    taken.extend(doc.extra_parts.iter().flat_map(|p| &p.properties).filter(|p| is_number(p)).map(|p| p.value.clone()));
    let taken: BTreeSet<String> = taken.into_iter().map(|t| t.trim().to_lowercase()).collect();
    // which parts are equal, whatever their numbers
    let mut plain = doc.clone();
    plain.components.iter_mut().for_each(|c| {
        c.part_number.clear();
        c.properties.retain(|p| !is_number(p));
    });
    plain.body_properties.values_mut().for_each(|v| v.retain(|p| !is_number(p)));
    let mut out = Numbered::default();
    let mut components = doc.components.clone();
    for row in bom(scene, &plain).into_iter().filter(|r| !r.bodies.is_empty()) {
        let bare: Vec<BodyId> = row.bodies.iter().copied().filter(|b| number(b).is_empty()).collect();
        if bare.is_empty() {
            continue;
        }
        // (bodies of a component one of which has a number: it is that part's)
        let whole = |b: &BodyId| doc.component_of(*b).is_some_and(|c| c.bodies.iter().any(|o| !of_body(o).is_empty()));
        let bare: Vec<BodyId> = bare.into_iter().filter(|b| !whole(b)).collect();
        if bare.is_empty() {
            continue;
        }
        let known: BTreeSet<String> = row.bodies.iter().map(&number).filter(|t| !t.is_empty()).collect();
        let give = match known.len() {
            0 => loop {
                let t = format!("{head}{n:0w$}", w = digits.len());
                n = n.checked_add(1).ok_or("there are no more numbers")?;
                if !taken.contains(&t.to_lowercase()) {
                    break t;
                }
            },
            1 => known.into_iter().next().unwrap_or_default(),
            _ => {
                out.unsure.push(row.name);
                continue;
            }
        };
        for b in &bare {
            if let Some(name) = doc.component_of(*b).map(|c| c.name.clone()) {
                components.iter_mut().filter(|c| c.name == name).for_each(|c| c.part_number.clone_from(&give));
            } else {
                let mut properties = doc.body_properties.get(b).cloned().unwrap_or_default();
                properties.retain(|p| !is_number(p));
                properties.push(Property { name: NUMBER.into(), value: give.clone(), listed: true });
                out.cmds.push(Command::SetBodyProperties { body: *b, properties });
            }
        }
        out.given.push((row.name, give));
    }
    if components != doc.components {
        out.cmds.push(Command::SetComponents { components });
    }
    Ok(out)
}
