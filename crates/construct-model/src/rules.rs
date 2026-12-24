//! Rules over the values of a design: which features are there, and which combinations of values
//! there may not be.

use crate::{Document, FeatureId};
use construct_params::{Dim, Evaluated};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    /// A comparison of parameters, such as `length > 100 mm`.
    pub when: String,
    pub then: Then,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Then {
    /// These are there only while it holds. One suppressed by hand stays away.
    Only(Vec<FeatureId>),
    /// It must not hold, and why.
    Refuse(String),
}

/// What the rules of a design come to for its values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ruled {
    /// Features that are left out, and the rule that does it.
    pub out: BTreeMap<FeatureId, String>,
    /// Why these values may not be.
    pub refused: Vec<String>,
    /// Rules that cannot be read; what they are about stays as it is.
    pub broken: Vec<String>,
}

impl Ruled {
    /// What is to be told, one line each.
    pub fn told(&self) -> impl Iterator<Item = &String> {
        self.refused.iter().chain(&self.broken)
    }
}

impl Rule {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("a rule needs a name".into());
        }
        construct_params::Expr::parse(&self.when).map_err(|e| format!("rule {}: '{}': {e}", self.name, self.when))?;
        match &self.then {
            Then::Only(f) if f.is_empty() => Err(format!("rule {}: pick the features it is about", self.name)),
            _ => Ok(()),
        }
    }
}

pub fn apply(rules: &[Rule], ev: &Evaluated) -> Ruled {
    let mut r = Ruled::default();
    for rule in rules {
        match (ev.eval_field(&rule.when, Dim::NONE), &rule.then) {
            (Err(e), _) => r.broken.push(format!("rule {}: '{}': {e}", rule.name, rule.when)),
            (Ok(0.0), Then::Only(all)) => all.iter().for_each(|f| { r.out.entry(*f).or_insert_with(|| rule.name.clone()); }),
            (Ok(v), Then::Refuse(why)) if v != 0.0 => r.refused.push(if why.trim().is_empty() { rule.name.clone() } else { format!("{}: {why}", rule.name) }),
            _ => {}
        }
    }
    r
}

impl Document {
    pub fn ruled(&self) -> Ruled {
        if self.rules.is_empty() { Ruled::default() } else { apply(&self.rules, &self.params.evaluate(self.units)) }
    }
}
