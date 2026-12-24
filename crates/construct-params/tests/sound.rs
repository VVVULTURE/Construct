//! Expressions that gave a wrong number without an error, and ones that ended the program.

use construct_params::*;

fn table(ps: &[(&str, &str)]) -> ParamTable {
    ParamTable { params: ps.iter().map(|(n, e)| Param { name: n.to_string(), expr: e.to_string(), comment: String::new() }).collect() }
}

fn num(text: &str) -> Result<f64, ExprError> {
    table(&[]).evaluate(LengthUnit::Millimetre).eval_field(text, Dim::NONE)
}

fn field(unit: LengthUnit, text: &str, dim: Dim) -> f64 {
    table(&[]).evaluate(unit).eval_field(text, dim).unwrap()
}

#[test]
fn a_step_without_a_result_is_not_hidden_by_the_next() {
    for t in ["1/(1/0)", "min(5, sqrt(-1))", "min(sqrt(-1), 5)", "max(0/0, 1)", "0*(1/0)", "1/(2/0) + 3", "1e999"] {
        assert_eq!(num(t), Err(ExprError::NotFinite), "{t}");
    }
}

#[test]
fn whole_parts_are_counted_as_people_do() {
    for (t, want) in [("floor(0.6/0.2)", 3.0), ("floor(0.3/0.1)", 3.0), ("ceil(0.6/0.2)", 3.0), ("ceil(3*1.1/1.1)", 3.0), ("floor(2.999999)", 2.0), ("ceil(3.000001)", 4.0), ("floor(-0.5)", -1.0), ("round(2.5)", 3.0)] {
        assert_eq!(num(t), Ok(want), "{t}");
    }
}

#[test]
fn rounding_is_in_the_unit_people_see() {
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-12 * b.abs(), "{a} is not {b}");
    near(field(LengthUnit::Millimetre, "round(44.6 deg)", Dim::ANGLE), 45f64.to_radians());
    near(field(LengthUnit::Millimetre, "floor(90 deg)", Dim::ANGLE), 90f64.to_radians());
    near(field(LengthUnit::Inch, "round(2.3 in)", Dim::LENGTH), 2.0 * 25.4);
    near(field(LengthUnit::Inch, "floor(3 in)", Dim::LENGTH), 3.0 * 25.4);
    near(field(LengthUnit::Millimetre, "floor(2.79 cm)", Dim::LENGTH), 27.0);
    // and the same in a parameter
    near(table(&[("w", "round(2.3 in)")]).evaluate(LengthUnit::Inch).eval_field("w", Dim::LENGTH).unwrap(), 2.0 * 25.4);
}

#[test]
fn exponents_do_not_come_round() {
    // 8 * 8 * 8 is 0 in eight bits, and the volume of a volume was a plain number
    for t in ["(((1 mm)^8)^8)^8", "((1 mm)^8)^8 * ((1 mm)^8)^8"] {
        assert!(matches!(num(t), Err(ExprError::WrongDimension { .. })), "{t}");
    }
}

/// Runs only where `nothing_runs_out_of_stack` starts it: a full stack ends the process.
#[test]
fn deep_ones() {
    if std::env::var_os("CONSTRUCT_DEEP").is_none() {
        return;
    }
    let n = 20_000;
    let small = std::thread::Builder::new().stack_size(1 << 20);
    let run = move || {
        for t in ["(".repeat(n) + "1" + &")".repeat(n), "-".repeat(n) + "1", "+".repeat(n) + "1", "1".to_string() + &"+1".repeat(n), "1".to_string() + &"*1".repeat(n), "2".to_string() + &"^1".repeat(n), "abs(".repeat(n) + "1" + &")".repeat(n)] {
            assert!(Expr::parse(&t).unwrap_err().to_string().contains("too long"));
        }
        // what is allowed fits, and a chain of parameters may be of any length
        for t in ["(".repeat(100) + "1" + &")".repeat(100), "1".to_string() + &"+1".repeat(500)] {
            assert!(num(&t).is_ok());
        }
        let chain = ParamTable { params: (0..n).rev().map(|i| Param { name: format!("p{i}"), expr: if i == 0 { "1 mm".into() } else { format!("p{} + 1 mm", i - 1) }, comment: String::new() }).collect() };
        assert_eq!(chain.evaluate(LengthUnit::Millimetre).get(&format!("p{}", n - 1)), Some(Quantity::length_mm(n as f64)));
    };
    small.spawn(run).unwrap().join().unwrap();
    println!("came through");
}

#[test]
fn nothing_runs_out_of_stack() {
    let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "deep_ones", "--nocapture"]).env("CONSTRUCT_DEEP", "1").output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("came through"), "{o:?}");
}

#[test]
fn a_field_says_why_its_parameter_has_no_value() {
    let e = table(&[("a", "1 mm + 2"), ("b", "c"), ("c", "b"), ("d", "1 mm"), ("d", "2 mm")]).evaluate(LengthUnit::Millimetre);
    let why = |t: &str| e.eval_field(t, Dim::LENGTH).unwrap_err();
    assert!(matches!(why("a * 2"), ExprError::DimensionMismatch { .. }));
    assert!(matches!(why("b"), ExprError::Cycle(_)));
    assert!(matches!(why("nobody"), ExprError::UnknownName(_)));
    // which of the two was meant is not known
    assert_eq!(why("d"), ExprError::Duplicate("d".into()));
}

#[test]
fn names_change_and_numbers_do_not() {
    for (t, want) in [("e3 + 1e3 + 2E3", "w + 1e3 + 2E3"), ("max(e3, e33, _e3)", "max(w, e33, _e3)"), ("45° + e3", "45° + w"), ("2*e3", "2*w"), ("é + e3", "é + w"), ("e3 $", "e3 $"), ("", "")] {
        assert_eq!(rename(t, "e3", "w"), want);
    }
}

#[test]
fn csv_keeps_comments_of_several_lines_and_refuses_what_is_no_parameter() {
    let mut t = table(&[("a", "1 mm"), ("b", "max(a, 2 mm)")]);
    t.params[0].comment = "first\nsecond, \"third\"\r\n".into();
    assert_eq!(ParamTable::from_csv(&t.to_csv()), Ok(t));
    let read = |rest: &str| ParamTable::from_csv(&format!("name,expression,comment\r\n{rest}"));
    assert_eq!(read("a,1 mm,\r\n\r\nb,2 mm").unwrap().params.len(), 2);
    assert!(read("a,1 mm\na,2 mm").unwrap_err().starts_with("line 3"));
    assert!(read("mm,1 mm").unwrap_err().starts_with("line 2"));
}

#[test]
fn a_power_of_a_number_with_a_unit_has_to_be_clear() {
    for t in ["100 mm^2", "sqrt(100 mm^2)", "2in^3", "3 * 5 mm^2 / 1 mm", "-4 mm^2"] {
        assert!(matches!(num(t), Err(ExprError::Unclear(_))), "{t}: {:?}", num(t));
    }
    assert_eq!(num("100 mm^2").unwrap_err().to_string(), "`100 mm^2` can be read in two ways: write `100 * 1 mm^2`, or `(100 mm)^2` for the power of all of it");
    let mm = |t: &str| field(LengthUnit::Millimetre, t, Dim::LENGTH);
    assert_eq!((mm("sqrt(100 * 1 mm^2)"), mm("sqrt((100 mm)^2)"), mm("sqrt(1 mm^2)")), (10.0, 100.0, 1.0));
    assert_eq!(num("2^3"), Ok(8.0));
    // what it reads is known all the same
    assert!(Expr::parse("w * 100 mm^2").unwrap().references().contains("w"));
}
