//! The user parameter table: named expressions that may reference each other.

use crate::expr::{Expr, ExprError};
use crate::units::{Dim, LengthUnit, Quantity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One user parameter as stored in the document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    /// Expression text, for example `40 mm` or `width / 2`.
    pub expr: String,
    #[serde(default)]
    pub comment: String,
}

/// The parameters of a document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParamTable {
    pub params: Vec<Param>,
}

/// The evaluated table: each parameter's value, or the reason it has none.
#[derive(Debug, Clone, Default)]
pub struct Evaluated {
    pub values: BTreeMap<String, Result<Quantity, ExprError>>,
    /// Bare numbers in parameter expressions are taken in this unit (internal units per user unit).
    pub default_length: f64,
}

impl Evaluated {
    pub fn get(&self, name: &str) -> Option<Quantity> {
        self.values.get(name).and_then(|r| r.as_ref().ok().copied())
    }

    /// Evaluates a field expression against these parameters, expecting dimension `want`.
    pub fn eval_field(&self, text: &str, want: Dim) -> Result<f64, ExprError> {
        let e = Expr::parse(text)?;
        let default = if want == Dim::LENGTH {
            self.default_length
        } else if want == Dim::ANGLE {
            std::f64::consts::PI / 180.0
        } else {
            1.0
        };
        // why a parameter has no value says more than that it has none
        if let Some(Err(why)) = e.references().iter().filter_map(|r| self.values.get(r)).find(|r| r.is_err()) {
            return Err(why.clone());
        }
        e.eval_as_in(want, default, self.default_length, &|n| self.get(n))
    }
}

pub fn is_valid_name(name: &str) -> bool {
    let mut c = name.chars();
    match c.next() {
        Some(f) if f.is_alphabetic() || f == '_' => {}
        _ => return false,
    }
    c.all(|ch| ch.is_alphanumeric() || ch == '_')
        && !matches!(name, "pi" | "e")
        && crate::units::lookup_unit(name).is_none()
        && !matches!(
            name,
            "sin"
                | "cos"
                | "tan"
                | "asin"
                | "acos"
                | "atan"
                | "atan2"
                | "sqrt"
                | "abs"
                | "floor"
                | "ceil"
                | "round"
                | "min"
                | "max"
                | "if"
                | "and"
                | "or"
                | "not"
        )
}

impl ParamTable {
    pub fn get(&self, name: &str) -> Option<&Param> {
        self.params.iter().find(|p| p.name == name)
    }

    pub fn names(&self) -> BTreeSet<String> {
        self.params.iter().map(|p| p.name.clone()).collect()
    }

    /// Evaluates every parameter in dependency order. Cycles and errors are reported per
    /// parameter; a parameter depending on a failed one fails with the same root cause.
    pub fn evaluate(&self, length_unit: LengthUnit) -> Evaluated {
        let mut ev = Evaluated {
            values: BTreeMap::new(),
            default_length: length_unit.factor(),
        };
        let mut parsed: BTreeMap<&str, Result<Expr, ExprError>> = BTreeMap::new();
        for p in &self.params {
            let e = if parsed.contains_key(p.name.as_str()) { Err(ExprError::Duplicate(p.name.clone())) } else { Expr::parse(&p.expr) };
            parsed.insert(&p.name, e);
        }
        // Depth first, with a stack of its own: a file may have a chain of any length.
        for p in &self.params {
            let mut open: Vec<(String, Vec<String>)> = Vec::new();
            let mut on = BTreeSet::new();
            let mut next = Some(p.name.clone());
            loop {
                if let Some(name) = next.take() {
                    if ev.values.contains_key(&name) {
                        // known already
                    } else {
                        match parsed.get(name.as_str()) {
                            Some(Ok(e)) => {
                                on.insert(name.clone());
                                open.push((name, e.references().into_iter().rev().collect()));
                            }
                            Some(Err(e)) => drop(ev.values.insert(name, Err(e.clone()))),
                            None => {}
                        }
                    }
                }
                let Some((name, left)) = open.last_mut() else { break };
                let mut fault = None;
                while let Some(r) = left.last() {
                    match ev.values.get(r) {
                        Some(Ok(_)) => drop(left.pop()),
                        Some(Err(e)) => fault = Some(e.clone()),
                        None if on.contains(r) => fault = Some(ExprError::Cycle(r.clone())),
                        None if !parsed.contains_key(r.as_str()) => fault = Some(ExprError::UnknownName(r.clone())),
                        None => next = Some(r.clone()),
                    }
                    if fault.is_some() || next.is_some() {
                        break;
                    }
                }
                if next.is_some() {
                    continue;
                }
                let res = match (fault, &parsed[name.as_str()]) {
                    (Some(e), _) => Err(e),
                    (None, Err(e)) => Err(e.clone()),
                    (None, Ok(e)) => e.eval_in(ev.default_length, &|n| ev.get(n)),
                };
                let (name, _) = open.pop().unwrap();
                on.remove(&name);
                ev.values.insert(name, res);
            }
        }
        ev
    }

    /// Checks a proposed change before it is applied: valid name, unique, parses, no cycle.
    pub fn validate_change(
        &self,
        old_name: Option<&str>,
        new: &Param,
        length_unit: LengthUnit,
    ) -> Result<(), String> {
        if !is_valid_name(&new.name) {
            return Err(format!("`{}` is not a valid parameter name", new.name));
        }
        if self
            .params
            .iter()
            .any(|p| p.name == new.name && Some(p.name.as_str()) != old_name)
        {
            return Err(format!("a parameter named `{}` already exists", new.name));
        }
        Expr::parse(&new.expr).map_err(|e| e.to_string())?;
        let mut t = self.clone();
        match old_name.and_then(|o| t.params.iter().position(|p| p.name == o)) {
            Some(i) => t.params[i] = new.clone(),
            None => t.params.push(new.clone()),
        }
        match t.evaluate(length_unit).values.get(&new.name) {
            Some(Err(e @ ExprError::Cycle(_))) => Err(e.to_string()),
            Some(Err(e)) => Err(e.to_string()),
            _ => Ok(()),
        }
    }

    /// Parameters whose expressions reference `name`.
    pub fn dependents(&self, name: &str) -> Vec<String> {
        self.params
            .iter()
            .filter(|p| {
                Expr::parse(&p.expr)
                    .map(|e| e.references().contains(name))
                    .unwrap_or(false)
            })
            .map(|p| p.name.clone())
            .collect()
    }

    /// CSV export: name,expression,comment.
    pub fn to_csv(&self) -> String {
        let mut s = String::from("name,expression,comment\n");
        for p in &self.params {
            s.push_str(&format!(
                "{},{},{}\n",
                csv(&p.name),
                csv(&p.expr),
                csv(&p.comment)
            ));
        }
        s
    }

    /// CSV import (the format of [`ParamTable::to_csv`]).
    pub fn from_csv(text: &str) -> Result<ParamTable, String> {
        let mut t = ParamTable::default();
        for (line, f) in csv_records(text).into_iter().skip(1) {
            if f.len() == 1 && f[0].trim().is_empty() {
                continue;
            }
            if f.len() < 2 {
                return Err(format!("line {line}: expected at least name and expression"));
            }
            if !is_valid_name(&f[0]) {
                return Err(format!("line {line}: `{}` is not a valid parameter name", f[0]));
            }
            if t.get(&f[0]).is_some() {
                return Err(format!("line {line}: there is more than one parameter called `{}`", f[0]));
            }
            t.params.push(Param {
                name: f[0].clone(),
                expr: f[1].clone(),
                comment: f.get(2).cloned().unwrap_or_default(),
            });
        }
        Ok(t)
    }
}

fn csv(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// The records of a CSV text, each with the line it starts on; a quoted field may go on over
/// several lines.
fn csv_records(text: &str) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    let mut rec = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let (mut line, mut start) = (1, 1);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        line += usize::from(c == '\n');
        match (c, q) {
            ('"', true) if it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            ('"', _) => q = !q,
            (',', false) => rec.push(std::mem::take(&mut cur)),
            ('\r', false) if it.peek() == Some(&'\n') => {}
            ('\n', false) => {
                rec.push(std::mem::take(&mut cur));
                out.push((start, std::mem::take(&mut rec)));
                start = line;
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() || !rec.is_empty() {
        rec.push(cur);
        out.push((start, rec));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(ps: &[(&str, &str)]) -> ParamTable {
        ParamTable {
            params: ps
                .iter()
                .map(|(n, e)| Param {
                    name: n.to_string(),
                    expr: e.to_string(),
                    comment: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn evaluates_in_dependency_order() {
        let tb = t(&[
            ("height", "width / 2"),
            ("width", "40 mm"),
            ("area", "width * height"),
        ]);
        let ev = tb.evaluate(LengthUnit::Millimetre);
        assert_eq!(ev.get("height"), Some(Quantity::length_mm(20.0)));
        assert_eq!(ev.get("area").unwrap().dim, Dim::AREA);
        assert_eq!(
            ev.eval_field("width + 5", Dim::LENGTH).ok(),
            None,
            "bare 5 added to a length is ambiguous"
        );
        assert_eq!(ev.eval_field("width + 5 mm", Dim::LENGTH).unwrap(), 45.0);
        assert_eq!(ev.eval_field("2", Dim::LENGTH).unwrap(), 2.0);
    }

    #[test]
    fn detects_cycles_and_propagates_errors() {
        let tb = t(&[
            ("a", "b + 1 mm"),
            ("b", "a"),
            ("c", "a * 2"),
            ("ok", "3 mm"),
        ]);
        let ev = tb.evaluate(LengthUnit::Millimetre);
        assert!(matches!(ev.values["a"], Err(ExprError::Cycle(_))));
        assert!(ev.values["c"].is_err());
        assert_eq!(ev.get("ok"), Some(Quantity::length_mm(3.0)));
        assert!(
            tb.validate_change(
                Some("ok"),
                &Param {
                    name: "ok".into(),
                    expr: "c".into(),
                    comment: String::new()
                },
                LengthUnit::Millimetre
            )
            .is_err()
        );
    }

    #[test]
    fn validates_names() {
        assert!(is_valid_name("wall_t2"));
        assert!(!is_valid_name("2x"));
        assert!(!is_valid_name("mm"));
        assert!(!is_valid_name("pi"));
        assert!(!is_valid_name("sin"));
        let tb = t(&[("a", "1 mm")]);
        assert!(
            tb.validate_change(
                None,
                &Param {
                    name: "a".into(),
                    expr: "2 mm".into(),
                    comment: String::new()
                },
                LengthUnit::Millimetre
            )
            .is_err()
        );
    }

    #[test]
    fn csv_round_trip() {
        let mut tb = t(&[("a", "1 mm"), ("b", "max(a, 2 mm)")]);
        tb.params[1].comment = "uses \"a\", clamps".into();
        let back = ParamTable::from_csv(&tb.to_csv()).unwrap();
        assert_eq!(back, tb);
    }

    #[test]
    fn inch_documents_take_bare_numbers_in_inches() {
        let tb = t(&[("w", "2")]);
        let ev = tb.evaluate(LengthUnit::Inch);
        // A bare number parameter stays dimensionless; it is the *field* that applies the unit.
        assert_eq!(ev.get("w"), Some(Quantity::scalar(2.0)));
        assert_eq!(ev.eval_field("w", Dim::LENGTH).unwrap(), 50.8);
    }
}
