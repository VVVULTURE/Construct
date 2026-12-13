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
        e.eval_as(want, default, &|n| self.get(n))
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
        let parsed: BTreeMap<String, Result<Expr, ExprError>> = self
            .params
            .iter()
            .map(|p| (p.name.clone(), Expr::parse(&p.expr)))
            .collect();
        // Depth-first evaluation with cycle detection.
        fn visit(
            name: &str,
            parsed: &BTreeMap<String, Result<Expr, ExprError>>,
            ev: &mut Evaluated,
            stack: &mut Vec<String>,
        ) -> Result<Quantity, ExprError> {
            if let Some(r) = ev.values.get(name) {
                return r.clone();
            }
            if stack.iter().any(|s| s == name) {
                return Err(ExprError::Cycle(name.to_string()));
            }
            let Some(p) = parsed.get(name) else {
                return Err(ExprError::UnknownName(name.to_string()));
            };
            let e = p.clone()?;
            stack.push(name.to_string());
            let mut deps = BTreeMap::new();
            let mut err = None;
            for r in e.references() {
                match visit(&r, parsed, ev, stack) {
                    Ok(q) => {
                        deps.insert(r, q);
                    }
                    Err(x) => {
                        err = Some(x);
                        break;
                    }
                }
            }
            stack.pop();
            let res = match err {
                Some(x) => Err(x),
                None => e.eval(&|n| deps.get(n).copied()),
            };
            ev.values.insert(name.to_string(), res.clone());
            res
        }
        for p in &self.params {
            let mut stack = Vec::new();
            let _ = visit(&p.name, &parsed, &mut ev, &mut stack);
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
        let mut params = Vec::new();
        for (i, line) in text.lines().enumerate().skip(1) {
            if line.trim().is_empty() {
                continue;
            }
            let f = parse_csv_line(line);
            if f.len() < 2 {
                return Err(format!(
                    "line {}: expected at least name and expression",
                    i + 1
                ));
            }
            params.push(Param {
                name: f[0].clone(),
                expr: f[1].clone(),
                comment: f.get(2).cloned().unwrap_or_default(),
            });
        }
        Ok(ParamTable { params })
    }
}

fn csv(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match (c, q) {
            ('"', true) if it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            ('"', _) => q = !q,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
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
