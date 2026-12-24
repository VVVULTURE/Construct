//! A small, dimension-checked expression language.
//!
//! Grammar (precedence low → high):
//! ```text
//! expr    := sum (('<' | '<=' | '>' | '>=' | '==' | '!=') sum)?
//! sum     := term (('+' | '-') term)*
//! term    := unary (('*' | '/') unary)*
//! unary   := '-' unary | power
//! power   := postfix ('^' unary)?
//! postfix := primary unit?            -- "10 mm", "2.5in", "(a+b) mm" is not allowed
//! primary := number | ident | ident '(' args ')' | '(' expr ')'
//! ```
//! A number immediately followed by a unit symbol is a quantity in that unit. A bare number
//! is dimensionless; [`Expr::eval_as`] then applies the field's default unit, which is how
//! typing `10` into a length box means 10 of the document's length unit.
//!
//! By this grammar `100 mm^2` is (100 mm)^2, and people mean 100 square mm by it, so a number
//! other than 1 with a unit straight before `^` has no value: it says how to write either.
//!
//! A comparison is 1 where it holds and 0 where it does not; two values that differ only in the
//! last digits are equal, as 0.1 + 0.2 and 0.3 are. `if(test, a, b)` is `a` where the test is not
//! 0, else `b`, and what is not taken may have no value: `if(n > 0, l / n, l)`. `and(..)`,
//! `or(..)` and `not(..)` put tests together. Between arguments `;` is as good as `,`.
//!
//! `sin`, `cos` and `tan` take a bare number as radians, as in `sin(pi/6)`, though a bare number
//! in an angle field is degrees: `sin(30 deg)`.

use crate::units::{Dim, Quantity, lookup_unit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Error, Serialize, Deserialize)]
pub enum ExprError {
    #[error("syntax error at position {pos}: {msg}")]
    Syntax { pos: usize, msg: String },
    #[error("unknown name `{0}`")]
    UnknownName(String),
    #[error("unknown function `{0}`")]
    UnknownFunction(String),
    #[error("`{func}` expects {expected} argument(s), got {got}")]
    Arity {
        func: String,
        expected: usize,
        got: usize,
    },
    #[error("cannot {op} {a} and {b}")]
    DimensionMismatch { op: String, a: String, b: String },
    #[error("expected {expected}, got {got}")]
    WrongDimension { expected: String, got: String },
    #[error("the result is not a finite number")]
    NotFinite,
    #[error("{0}")]
    Unclear(String),
    #[error("circular reference through `{0}`")]
    Cycle(String),
    #[error("there is more than one parameter called `{0}`")]
    Duplicate(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ast {
    Num(f64),
    Quantity(f64, Dim),
    Name(String),
    Neg(Box<Ast>),
    Bin(char, Box<Ast>, Box<Ast>),
    /// A power that can be read in two ways, and what to write for either.
    Unclear(Box<Ast>, String),
    Call(String, Vec<Ast>),
}

/// A parsed expression together with its source text.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub text: String,
    pub ast: Ast,
}

impl Expr {
    pub fn parse(text: &str) -> Result<Expr, ExprError> {
        let toks = lex(text)?;
        let mut p = Parser { toks, i: 0, steps: 0, deep: 0 };
        let ast = p.expr()?;
        if p.i < p.toks.len() {
            return Err(ExprError::Syntax {
                pos: p.toks[p.i].pos,
                msg: format!("unexpected `{}`", p.toks[p.i].text()),
            });
        }
        Ok(Expr {
            text: text.to_string(),
            ast,
        })
    }

    /// Names of the parameters this expression reads.
    pub fn references(&self) -> BTreeSet<String> {
        fn walk(a: &Ast, out: &mut BTreeSet<String>) {
            match a {
                Ast::Name(n) => {
                    if !is_constant(n) {
                        out.insert(n.clone());
                    }
                }
                Ast::Neg(x) | Ast::Unclear(x, _) => walk(x, out),
                Ast::Bin(_, a, b) => {
                    walk(a, out);
                    walk(b, out);
                }
                Ast::Call(_, args) => args.iter().for_each(|x| walk(x, out)),
                Ast::Num(_) | Ast::Quantity(..) => {}
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.ast, &mut out);
        out
    }

    /// Evaluates with `lookup` resolving parameter names; lengths are rounded to whole mm.
    pub fn eval(&self, lookup: &dyn Fn(&str) -> Option<Quantity>) -> Result<Quantity, ExprError> {
        self.eval_in(1.0, lookup)
    }

    /// As `eval`, in a design whose length unit is `mm` millimetres: `floor`, `ceil` and `round`
    /// take lengths to whole ones of that unit, and angles to whole degrees.
    pub fn eval_in(&self, mm: f64, lookup: &dyn Fn(&str) -> Option<Quantity>) -> Result<Quantity, ExprError> {
        eval_ast(&self.ast, &Scope { mm, lookup })
    }

    /// Evaluates and checks the result has dimension `want`. A dimensionless result is
    /// promoted by multiplying with `default_unit` (internal units per user unit), so a bare
    /// `10` in a length field means 10 of the document's unit.
    pub fn eval_as(
        &self,
        want: Dim,
        default_unit: f64,
        lookup: &dyn Fn(&str) -> Option<Quantity>,
    ) -> Result<f64, ExprError> {
        self.eval_as_in(want, default_unit, if want == Dim::LENGTH { default_unit } else { 1.0 }, lookup)
    }

    /// As `eval_as`, with the design's length unit for rounding (see `eval_in`).
    pub fn eval_as_in(
        &self,
        want: Dim,
        default_unit: f64,
        mm: f64,
        lookup: &dyn Fn(&str) -> Option<Quantity>,
    ) -> Result<f64, ExprError> {
        let q = self.eval_in(mm, lookup)?;
        if is_test(&self.ast) && !want.is_none() {
            // or a length of 1 would come of it
            return Err(ExprError::Unclear("this is a comparison: to choose between two values by it, write if(test, one, other)".into()));
        }
        if q.dim == want {
            Ok(q.value)
        } else if q.dim.is_none() && !want.is_none() {
            finite(Quantity::scalar(q.value * default_unit)).map(|q| q.value)
        } else {
            Err(ExprError::WrongDimension {
                expected: want.to_string(),
                got: q.dim.to_string(),
            })
        }
    }
}

/// `text` with the parameter `from` called `to`. Only names change: the `e3` in `1e3` is part of
/// a number. Text that is no expression stays as it is.
pub fn rename(text: &str, from: &str, to: &str) -> String {
    let Ok(toks) = lex(text) else { return text.to_string() };
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut at) = (String::new(), 0);
    for t in toks.iter().filter(|t| matches!(&t.tok, Tok::Ident(n) if n == from)) {
        // `°` reads as `deg`, which no parameter can be called
        out.extend(&chars[at..t.pos]);
        out.push_str(to);
        at = t.pos + from.chars().count();
    }
    out.extend(&chars[at..]);
    out
}

/// Whether only yes or no can come of it.
fn is_test(a: &Ast) -> bool {
    match a {
        Ast::Bin(op, ..) => COMPARE.contains(*op),
        Ast::Call(f, args) => matches!(f.as_str(), "and" | "or" | "not") || f == "if" && args.iter().skip(1).any(is_test),
        _ => false,
    }
}

/// `≤`, `≥`, `=` and `≠` stand for `<=`, `>=`, `==` and `!=`.
const COMPARE: &str = "<>≤≥=≠";

fn is_constant(n: &str) -> bool {
    matches!(n, "pi" | "e")
}

/// What an expression is evaluated in.
struct Scope<'a> {
    /// Millimetres per length unit of the design.
    mm: f64,
    lookup: &'a dyn Fn(&str) -> Option<Quantity>,
}

fn finite(q: Quantity) -> Result<Quantity, ExprError> {
    if q.value.is_finite() { Ok(q) } else { Err(ExprError::NotFinite) }
}

/// Every step has to be finite: `1/(1/0)` is not 0, and `min(5, sqrt(-1))` not 5.
fn eval_ast(a: &Ast, scope: &Scope) -> Result<Quantity, ExprError> {
    let dim = |d: Option<Dim>| d.ok_or_else(|| ExprError::WrongDimension { expected: "a dimension with smaller exponents".into(), got: "one past 127".into() });
    finite(match a {
        Ast::Num(v) => Quantity::scalar(*v),
        Ast::Quantity(v, d) => Quantity::new(*v, *d),
        Ast::Name(n) => match n.as_str() {
            "pi" => Quantity::scalar(std::f64::consts::PI),
            "e" => Quantity::scalar(std::f64::consts::E),
            _ => (scope.lookup)(n).ok_or_else(|| ExprError::UnknownName(n.clone()))?,
        },
        Ast::Neg(x) => {
            let q = eval_ast(x, scope)?;
            Quantity::new(-q.value, q.dim)
        }
        Ast::Unclear(_, why) => return Err(ExprError::Unclear(why.clone())),
        Ast::Bin(op, x, y) => {
            let a = eval_ast(x, scope)?;
            let b = eval_ast(y, scope)?;
            match op {
                op if COMPARE.contains(*op) => {
                    let (a, b) = unify(a, b, "compare")?;
                    let (x, y) = (a.value, b.value);
                    let same = (x - y).abs() <= 1e-9 * x.abs().max(y.abs());
                    Quantity::scalar(f64::from(match op {
                        '<' => !same && x < y,
                        '>' => !same && x > y,
                        '≤' => same || x < y,
                        '≥' => same || x > y,
                        '=' => same,
                        _ => !same,
                    }))
                }
                '+' | '-' => {
                    let (a, b) = unify(a, b, if *op == '+' { "add" } else { "subtract" })?;
                    Quantity::new(
                        if *op == '+' {
                            a.value + b.value
                        } else {
                            a.value - b.value
                        },
                        a.dim,
                    )
                }
                '*' => Quantity::new(a.value * b.value, dim(a.dim.mul(b.dim))?),
                '/' => Quantity::new(a.value / b.value, dim(a.dim.div(b.dim))?),
                '^' => {
                    if !b.dim.is_none() {
                        return Err(ExprError::WrongDimension {
                            expected: "dimensionless exponent".into(),
                            got: b.dim.to_string(),
                        });
                    }
                    if a.dim.is_none() {
                        Quantity::scalar(a.value.powf(b.value))
                    } else {
                        let n = b.value.round();
                        if (b.value - n).abs() > 1e-12 || n.abs() > 8.0 {
                            return Err(ExprError::WrongDimension {
                                expected: "a small whole exponent for a dimensioned base".into(),
                                got: format!("{}", b.value),
                            });
                        }
                        Quantity::new(a.value.powi(n as i32), dim(a.dim.powi(n as i8))?)
                    }
                }
                _ => unreachable!(),
            }
        }
        Ast::Call(f, args) if f == "if" => {
            let [test, a, b] = &args[..] else { return Err(ExprError::Arity { func: f.clone(), expected: 3, got: args.len() }) };
            let (one, other) = if truth(eval_ast(test, scope)?)? { (a, b) } else { (b, a) };
            let q = eval_ast(one, scope)?;
            // the other may have no value now, but if it has one it is of the same kind
            if let Ok(o) = eval_ast(other, scope) {
                unify(q, o, "choose between")?;
            }
            q
        }
        Ast::Call(f, args) => {
            let vals = args
                .iter()
                .map(|x| eval_ast(x, scope))
                .collect::<Result<Vec<_>, _>>()?;
            call(f, &vals, scope.mm)?
        }
    })
}

/// Addition of a dimensionless literal to a dimensioned value is refused: `10 mm + 2` is
/// ambiguous. Two quantities must share a dimension.
fn unify(a: Quantity, b: Quantity, op: &str) -> Result<(Quantity, Quantity), ExprError> {
    if a.dim == b.dim {
        Ok((a, b))
    } else {
        Err(ExprError::DimensionMismatch {
            op: op.into(),
            a: a.dim.to_string(),
            b: b.dim.to_string(),
        })
    }
}

/// `x` by `way` to a whole number, which a result that is one but for the last digits already is:
/// 0.6 / 0.2 is 2.9999999999999996, and three of 0.2 fit in 0.6.
fn whole(x: f64, way: fn(f64) -> f64) -> f64 {
    let n = x.round();
    if (x - n).abs() <= (1e-12 * x.abs()).clamp(1e-12, 1e-6) { n } else { way(x) }
}

fn truth(q: Quantity) -> Result<bool, ExprError> {
    if q.dim.is_none() { Ok(q.value != 0.0) } else { Err(ExprError::WrongDimension { expected: "a comparison, such as a > 5 mm".into(), got: q.dim.to_string() }) }
}

fn call(f: &str, v: &[Quantity], mm: f64) -> Result<Quantity, ExprError> {
    let arity = |n: usize| -> Result<(), ExprError> {
        if v.len() == n {
            Ok(())
        } else {
            Err(ExprError::Arity {
                func: f.into(),
                expected: n,
                got: v.len(),
            })
        }
    };
    let angle_in = |q: Quantity| -> Result<f64, ExprError> {
        // Trig functions accept angles, or plain numbers taken as radians.
        if q.dim == Dim::ANGLE || q.dim.is_none() {
            Ok(q.value)
        } else {
            Err(ExprError::WrongDimension {
                expected: "angle".into(),
                got: q.dim.to_string(),
            })
        }
    };
    let scalar_in = |q: Quantity| -> Result<f64, ExprError> {
        if q.dim.is_none() {
            Ok(q.value)
        } else {
            Err(ExprError::WrongDimension {
                expected: "dimensionless".into(),
                got: q.dim.to_string(),
            })
        }
    };
    Ok(match f {
        "sin" | "cos" | "tan" => {
            arity(1)?;
            let x = angle_in(v[0])?;
            Quantity::scalar(match f {
                "sin" => x.sin(),
                "cos" => x.cos(),
                _ => x.tan(),
            })
        }
        "asin" | "acos" | "atan" => {
            arity(1)?;
            let x = scalar_in(v[0])?;
            Quantity::angle_rad(match f {
                "asin" => x.asin(),
                "acos" => x.acos(),
                _ => x.atan(),
            })
        }
        "atan2" => {
            arity(2)?;
            let (a, b) = unify(v[0], v[1], "compare")?;
            Quantity::angle_rad(a.value.atan2(b.value))
        }
        "and" | "or" => {
            if v.is_empty() {
                arity(1)?;
            }
            let all = v.iter().map(|q| truth(*q)).collect::<Result<Vec<_>, _>>()?;
            Quantity::scalar(f64::from(if f == "and" { all.iter().all(|x| *x) } else { all.iter().any(|x| *x) }))
        }
        "not" => {
            arity(1)?;
            Quantity::scalar(f64::from(!truth(v[0])?))
        }
        "sqrt" => {
            arity(1)?;
            let d = v[0].dim;
            if d.length % 2 != 0 || d.angle % 2 != 0 || d.mass % 2 != 0 || d.time % 2 != 0 {
                return Err(ExprError::WrongDimension {
                    expected: "a square dimension".into(),
                    got: d.to_string(),
                });
            }
            Quantity::new(
                v[0].value.sqrt(),
                Dim {
                    length: d.length / 2,
                    angle: d.angle / 2,
                    mass: d.mass / 2,
                    time: d.time / 2,
                },
            )
        }
        "abs" | "floor" | "ceil" | "round" => {
            arity(1)?;
            let (x, d) = (v[0].value, v[0].dim);
            // to whole ones of the unit people see, not of the one used inside
            let unit = mm.powi(d.length.into()) * (std::f64::consts::PI / 180.0).powi(d.angle.into());
            Quantity::new(
                match f {
                    "abs" => x.abs(),
                    "floor" => whole(x / unit, f64::floor) * unit,
                    "ceil" => whole(x / unit, f64::ceil) * unit,
                    _ => (x / unit).round() * unit,
                },
                d,
            )
        }
        "min" | "max" => {
            if v.is_empty() {
                return Err(ExprError::Arity {
                    func: f.into(),
                    expected: 1,
                    got: 0,
                });
            }
            let mut acc = v[0];
            for q in &v[1..] {
                let (a, b) = unify(acc, *q, "compare")?;
                acc = if (f == "min") == (b.value < a.value) {
                    b
                } else {
                    a
                };
            }
            acc
        }
        _ => return Err(ExprError::UnknownFunction(f.into())),
    })
}

// ---------------------------------------------------------------- lexer and parser

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Sym(char),
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    pos: usize,
    /// Whether whitespace separated this token from the previous one.
    #[allow(dead_code)]
    spaced: bool,
}

impl Token {
    fn text(&self) -> String {
        match &self.tok {
            Tok::Num(v) => v.to_string(),
            Tok::Ident(s) => s.clone(),
            Tok::Sym(c) => c.to_string(),
        }
    }
}

fn lex(s: &str) -> Result<Vec<Token>, ExprError> {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    let mut spaced = false;
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            spaced = true;
            i += 1;
            continue;
        }
        let pos = i;
        if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            // exponent: 1e-3 (but not "1 e")
            if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == '+' || b[j] == '-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    i = j;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let txt: String = b[st..i].iter().collect();
            let v = txt.parse::<f64>().map_err(|_| ExprError::Syntax {
                pos,
                msg: format!("bad number `{txt}`"),
            })?;
            out.push(Token {
                tok: Tok::Num(v),
                pos,
                spaced,
            });
        } else if c.is_alphabetic() || c == '_' {
            let st = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Ident(b[st..i].iter().collect()),
                pos,
                spaced,
            });
        } else if "+-*/^(),;".contains(c) {
            out.push(Token {
                tok: Tok::Sym(if c == ';' { ',' } else { c }),
                pos,
                spaced,
            });
            i += 1;
        } else if COMPARE.contains(c) || c == '!' {
            let two = b.get(i + 1) == Some(&'=');
            let sym = match (c, two) {
                ('<', true) => '≤',
                ('>', true) => '≥',
                ('!', true) => '≠',
                ('!', false) => return Err(ExprError::Syntax { pos, msg: "write not(..) or != here".into() }),
                (c, _) => c,
            };
            i += if two { 2 } else { 1 };
            out.push(Token { tok: Tok::Sym(sym), pos, spaced });
        } else if c == '°' {
            out.push(Token {
                tok: Tok::Ident("deg".into()),
                pos,
                spaced,
            });
            i += 1;
        } else {
            return Err(ExprError::Syntax {
                pos,
                msg: format!("unexpected character `{c}`"),
            });
        }
        spaced = false;
    }
    Ok(out)
}

/// Most operators and brackets in one expression, and most of them inside each other: what is
/// read is walked by recursion, and a file must not run it out of stack.
const MAX_STEPS: usize = 500;
const MAX_DEEP: usize = 100;

struct Parser {
    toks: Vec<Token>,
    i: usize,
    steps: usize,
    deep: usize,
}

impl Parser {
    fn step(&mut self) -> Result<(), ExprError> {
        self.steps += 1;
        self.bounds()
    }
    fn bounds(&self) -> Result<(), ExprError> {
        if self.steps > MAX_STEPS || self.deep > MAX_DEEP {
            return Err(ExprError::Syntax { pos: self.pos(), msg: "the expression is too long: split it into parameters".into() });
        }
        Ok(())
    }
    /// Reads what stands inside something else.
    fn inside(&mut self, f: fn(&mut Self) -> Result<Ast, ExprError>) -> Result<Ast, ExprError> {
        self.deep += 1;
        self.bounds()?;
        let a = f(self)?;
        self.deep -= 1;
        Ok(a)
    }
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }
    fn pos(&self) -> usize {
        self.toks.get(self.i).map(|t| t.pos).unwrap_or(usize::MAX)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Sym(c)) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Result<Ast, ExprError> {
        let a = self.sum()?;
        let Some(op) = COMPARE.chars().find(|c| self.eat(*c)) else { return Ok(a) };
        self.step()?;
        let a = Ast::Bin(op, Box::new(a), Box::new(self.sum()?));
        if let Some(Tok::Sym(c)) = self.peek()
            && COMPARE.contains(*c)
        {
            return Err(ExprError::Syntax { pos: self.pos(), msg: "compare two at a time: and(a < b, b < c)".into() });
        }
        Ok(a)
    }
    fn sum(&mut self) -> Result<Ast, ExprError> {
        let mut a = self.term()?;
        loop {
            if self.eat('+') {
                self.step()?;
                a = Ast::Bin('+', Box::new(a), Box::new(self.term()?));
            } else if self.eat('-') {
                self.step()?;
                a = Ast::Bin('-', Box::new(a), Box::new(self.term()?));
            } else {
                return Ok(a);
            }
        }
    }
    fn term(&mut self) -> Result<Ast, ExprError> {
        let mut a = self.unary()?;
        loop {
            if self.eat('*') {
                self.step()?;
                a = Ast::Bin('*', Box::new(a), Box::new(self.unary()?));
            } else if self.eat('/') {
                self.step()?;
                a = Ast::Bin('/', Box::new(a), Box::new(self.unary()?));
            } else {
                return Ok(a);
            }
        }
    }
    fn unary(&mut self) -> Result<Ast, ExprError> {
        if self.eat('-') {
            return Ok(Ast::Neg(Box::new(self.inside(Self::unary)?)));
        }
        if self.eat('+') {
            return self.inside(Self::unary);
        }
        self.power()
    }
    fn power(&mut self) -> Result<Ast, ExprError> {
        let start = self.i;
        let base = self.postfix()?;
        if self.eat('^') {
            // `100 mm`, not `(100 mm)`
            let unit = match (&self.toks[start].tok, self.toks.get(start + 1).map(|t| &t.tok)) {
                (Tok::Num(v), Some(Tok::Ident(u))) if *v != 1.0 => Some((*v, u.clone())),
                _ => None,
            };
            let n = if let Some(Tok::Num(n)) = self.peek() { n.to_string() } else { "n".into() };
            let e = self.inside(Self::unary)?;
            let power = Ast::Bin('^', Box::new(base), Box::new(e));
            return Ok(match unit {
                Some((v, u)) => Ast::Unclear(Box::new(power), format!("`{v} {u}^{n}` can be read in two ways: write `{v} * 1 {u}^{n}`, or `({v} {u})^{n}` for the power of all of it")),
                None => power,
            });
        }
        Ok(base)
    }
    fn postfix(&mut self) -> Result<Ast, ExprError> {
        let pos = self.pos();
        match self.peek().cloned() {
            Some(Tok::Num(v)) => {
                self.i += 1;
                // A unit symbol right after a number makes a quantity: "10mm", "10 mm".
                if let Some(Tok::Ident(u)) = self.peek().cloned()
                    && let Some(def) = lookup_unit(&u)
                {
                    // `2 m` is a unit, but `2 m(` would be a function call: refuse that ambiguity.
                    self.i += 1;
                    return Ok(Ast::Quantity(v * def.to_internal, def.dim));
                }
                Ok(Ast::Num(v))
            }
            Some(Tok::Ident(name)) => {
                self.i += 1;
                if self.eat('(') {
                    let mut args = Vec::new();
                    if !self.eat(')') {
                        loop {
                            args.push(self.inside(Self::expr)?);
                            if self.eat(')') {
                                break;
                            }
                            if !self.eat(',') {
                                return Err(ExprError::Syntax {
                                    pos: self.pos(),
                                    msg: "expected `,` or `)`".into(),
                                });
                            }
                        }
                    }
                    return Ok(Ast::Call(name, args));
                }
                Ok(Ast::Name(name))
            }
            Some(Tok::Sym('(')) => {
                self.i += 1;
                let e = self.inside(Self::expr)?;
                if !self.eat(')') {
                    return Err(ExprError::Syntax {
                        pos: self.pos(),
                        msg: "expected `)`".into(),
                    });
                }
                Ok(e)
            }
            Some(t) => Err(ExprError::Syntax {
                pos,
                msg: format!(
                    "unexpected `{}`",
                    Token {
                        tok: t,
                        pos,
                        spaced: false
                    }
                    .text()
                ),
            }),
            None => Err(ExprError::Syntax {
                pos: usize::MAX,
                msg: "unexpected end of expression".into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn ev(s: &str) -> Quantity {
        Expr::parse(s)
            .unwrap()
            .eval(&|n| match n {
                "width" => Some(Quantity::length_mm(40.0)),
                "count" => Some(Quantity::scalar(3.0)),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn literals_and_units() {
        assert_eq!(ev("10 mm"), Quantity::length_mm(10.0));
        assert_eq!(ev("2in"), Quantity::length_mm(50.8));
        assert_eq!(ev("1.5 cm + 5 mm"), Quantity::length_mm(20.0));
        assert!((ev("90 deg").value - PI / 2.0).abs() < 1e-12);
        assert!((ev("45°").value - PI / 4.0).abs() < 1e-12);
        assert_eq!(ev("1e3").value, 1000.0);
        assert_eq!(ev("1e-3 m"), Quantity::length_mm(1.0));
    }

    #[test]
    fn precedence_and_functions() {
        assert_eq!(ev("2 + 3 * 4").value, 14.0);
        assert_eq!(ev("(2 + 3) * 4").value, 20.0);
        assert_eq!(ev("-2 ^ 2").value, -4.0);
        assert_eq!(ev("2 ^ 3 ^ 2").value, 512.0);
        assert_eq!(ev("width / 2"), Quantity::length_mm(20.0));
        assert_eq!(ev("width * count"), Quantity::length_mm(120.0));
        assert!((ev("sin(30 deg)").value - 0.5).abs() < 1e-12);
        assert_eq!(ev("max(1 mm, 3 mm, 2 mm)"), Quantity::length_mm(3.0));
        assert_eq!(ev("sqrt(width * width)"), Quantity::length_mm(40.0));
        assert_eq!(ev("width^2").dim, Dim::AREA);
        assert!((ev("2*pi").value - 2.0 * PI).abs() < 1e-12);
    }

    #[test]
    fn tests_and_choices() {
        for (t, v) in [("1 < 2", 1.0), ("2 < 1", 0.0), ("0.1 + 0.2 == 0.3", 1.0), ("0.1 + 0.2 < 0.3", 0.0), ("0.1 + 0.2 <= 0.3", 1.0), ("0.1 + 0.2 > 0.3", 0.0), ("3 ≥ 3", 1.0), ("3 != 3", 0.0), ("3 ≠ 4", 1.0), ("width = 4 cm", 1.0), ("0 == 0", 1.0), ("0 < 1e-15", 1.0), ("-1 < 0", 1.0),
            ("and(1 < 2, 2 < 3)", 1.0), ("and(1 < 2, 3 < 2)", 0.0), ("or(1 > 2, count == 3)", 1.0), ("or(1 > 2, 2 > 3)", 0.0), ("not(1 > 2)", 1.0), ("(1 < 2) * 5", 5.0), ("(1 < 2) + (2 < 3)", 2.0)] {
            assert_eq!(ev(t), Quantity::scalar(v), "{t}");
        }
        assert_eq!(ev("if(width > 30 mm, 5 mm, 3 mm)"), Quantity::length_mm(5.0));
        assert_eq!(ev("if(width > 50 mm; 5 mm; 3 mm)"), Quantity::length_mm(3.0));
        assert_eq!(ev("if(count, if(count > 5, 1, 2), 3)").value, 2.0);
        // what is not taken may have no value, but not one of another kind
        assert_eq!(ev("if(count > 3, 1 / (count - 3), 7)").value, 7.0);
        let why = |t: &str| Expr::parse(t).and_then(|e| e.eval_as(Dim::LENGTH, 1.0, &|n| (n == "width").then(|| Quantity::length_mm(40.0)))).unwrap_err().to_string();
        assert!(why("if(width > 1 mm, 5 mm, 3 deg)").contains("choose between"));
        assert!(why("if(width > 5, 1, 2)").contains("compare"));
        assert!(why("if(width, 1, 2)").contains("comparison"));
        assert!(why("if(1 < 2, 3)").contains("3 argument"));
        assert!(why("1 < 2 < 3").contains("two at a time"));
        assert!(why("!width").contains("not("));
        assert!(why("if(1 / 0, 1, 2)").contains("finite"));
        // a comparison is no length, wherever it stands last
        for t in ["width > 30 mm", "and(1, 1)", "if(1, 1 < 2, 0)", "not(0)"] {
            assert!(why(t).contains("if(test"), "{t}: {}", why(t));
        }
        assert_eq!(Expr::parse("if(a >= b, c, d)").unwrap().references(), ["a", "b", "c", "d"].map(String::from).into());
        assert_eq!(rename("if(a>=ab, a, 3)", "a", "long"), "if(long>=ab, long, 3)");
        assert!(Expr::parse(&"if(1, ".repeat(300)).is_err());
        // names that were free before stay readable
        assert_eq!(Expr::parse("or + 1").unwrap().eval(&|_| Some(Quantity::scalar(2.0))).unwrap().value, 3.0);
    }

    #[test]
    fn dimension_errors() {
        let e = Expr::parse("10 mm + 5 deg")
            .unwrap()
            .eval(&|_| None)
            .unwrap_err();
        assert!(matches!(e, ExprError::DimensionMismatch { .. }));
        let e = Expr::parse("10 mm + 2")
            .unwrap()
            .eval(&|_| None)
            .unwrap_err();
        assert!(matches!(e, ExprError::DimensionMismatch { .. }));
        let e = Expr::parse("sin(3 mm)")
            .unwrap()
            .eval(&|_| None)
            .unwrap_err();
        assert!(matches!(e, ExprError::WrongDimension { .. }));
    }

    #[test]
    fn default_unit_applies_to_bare_numbers() {
        let e = Expr::parse("2").unwrap();
        assert_eq!(e.eval_as(Dim::LENGTH, 25.4, &|_| None).unwrap(), 50.8);
        let e = Expr::parse("3 mm").unwrap();
        assert_eq!(e.eval_as(Dim::LENGTH, 25.4, &|_| None).unwrap(), 3.0);
        let e = Expr::parse("3 deg").unwrap();
        assert!(e.eval_as(Dim::LENGTH, 1.0, &|_| None).is_err());
    }

    #[test]
    fn syntax_errors_and_refs() {
        assert!(Expr::parse("2 +").is_err());
        assert!(Expr::parse("(2").is_err());
        assert!(Expr::parse("2 $ 3").is_err());
        assert!(Expr::parse("foo(1,").is_err());
        let r = Expr::parse("a + b*sin(c) + pi").unwrap().references();
        assert_eq!(r.into_iter().collect::<Vec<_>>(), vec!["a", "b", "c"]);
        assert!(matches!(
            Expr::parse("x").unwrap().eval(&|_| None),
            Err(ExprError::UnknownName(_))
        ));
    }
}
