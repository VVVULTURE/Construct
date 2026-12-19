//! Components: bodies that belong together, and components inside components.

use crate::{BodyId, Document};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Named bodies that move together (joints and constraints move the whole component, with the
/// components inside it) and count as one part in the bill of materials. One without bodies
/// of its own is an assembly of the components inside it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    #[serde(default)]
    pub bodies: Vec<BodyId>,
    /// Part number for the bill of materials.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part_number: String,
    /// The component it is in; empty: the design itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parent: String,
}

/// Every component has a name of its own, every body is in one at most, and none is inside
/// itself.
pub fn check(all: &[Component]) -> Result<(), String> {
    let mut bodies = BTreeSet::new();
    for (i, c) in all.iter().enumerate() {
        if c.name.trim().is_empty() {
            return Err("a component needs a name".into());
        }
        if all[..i].iter().any(|o| o.name == c.name) {
            return Err(format!("there are two components called {}", c.name));
        }
        if !c.parent.is_empty() && !all.iter().any(|o| o.name == c.parent) {
            return Err(format!("{} is in a component called {}, which there is not", c.name, c.parent));
        }
        if let Some(b) = c.bodies.iter().find(|b| !bodies.insert(**b)) {
            return Err(format!("body {b} is in two components"));
        }
    }
    match all.iter().find(|c| inside(all, &c.parent).contains(&c.name.as_str()) || c.parent == c.name) {
        Some(c) => Err(format!("{} cannot be inside itself", c.name)),
        None => Ok(()),
    }
}

/// The component called `name` and those it is in, from the inside out. Ends on a loop too,
/// as a damaged file may have.
fn inside<'a>(all: &'a [Component], name: &str) -> Vec<&'a str> {
    let mut v: Vec<&str> = Vec::new();
    let mut at = name;
    while let Some(c) = all.iter().find(|c| c.name == at && !v.contains(&c.name.as_str())) {
        v.push(&c.name);
        at = &c.parent;
    }
    v
}

/// The component called `name` and every one inside it, at any depth.
pub fn with_parts<'a>(all: &'a [Component], name: &str) -> Vec<&'a Component> {
    all.iter().filter(|c| inside(all, &c.name).contains(&name)).collect()
}

/// Takes a component away and leaves what was in it where the component was.
pub fn dissolve(all: &mut Vec<Component>, name: &str) -> Result<(), String> {
    let i = all.iter().position(|c| c.name == name).ok_or_else(|| format!("no component named {name}"))?;
    let gone = all.remove(i);
    let mut bodies = gone.bodies;
    for c in all.iter_mut() {
        if c.parent == gone.name {
            c.parent = gone.parent.clone();
        }
        if c.name == gone.parent {
            c.bodies.append(&mut bodies);
        }
    }
    Ok(())
}

/// Gives a component another name, also where others say they are in it.
pub fn rename(all: &mut [Component], from: &str, to: &str) {
    for c in all {
        if c.parent == from {
            c.parent = to.into();
        }
        if c.name == from {
            c.name = to.into();
        }
    }
}

/// Puts bodies in a component, or in none where `name` is empty, out of any they were in.
pub fn put(all: &mut [Component], bodies: &[BodyId], name: &str) {
    for c in all {
        c.bodies.retain(|b| !bodies.contains(b));
        if c.name == name {
            c.bodies.extend(bodies);
        }
    }
}

impl Document {
    /// The component holding `body`, if any.
    pub fn component_of(&self, body: BodyId) -> Option<&Component> {
        self.components.iter().find(|c| c.bodies.contains(&body))
    }

    /// The bodies that move with `body`: those of its component and of the components inside
    /// it, or just itself.
    pub fn rigid_group(&self, body: BodyId) -> Vec<BodyId> {
        match self.component_of(body) {
            Some(c) => with_parts(&self.components, &c.name).into_iter().flat_map(|c| c.bodies.iter().copied()).collect(),
            None => vec![body],
        }
    }
}
