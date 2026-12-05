//! The units, integer, year and month round (spec-0.7.3, D136 to D141; CONTRACT-units-year-integer.md), written by the
//! test writer before the implementation. The round's 283 spec vectors are vendored in `spec-vectors/` (their
//! description starts `spec-0.7.3: `); this library runs the 117 of its kinds:
//!
//! * 62 `formula` (34 valid, 28 invalid): integer, year and month typing, the bare-literal rules, the new built-ins,
//!   the new unit suffixes (`5 Mt`, `1Mt`), `wk` for dates and instants, `mo` and `a` refused, `convert` with `wk`,
//!   reads keyed by years, the asof default of a year in the AST, no metric along years;
//! * 38 `formula-eval` (30 valid, 8 invalid), with the in-memory evaluator and, with the `engine` feature, through the
//!   engine on PostgreSQL: values, faults (`E_FORMULA_RANGE` for years, months and integers at 10^34,
//!   `E_FORMULA_DOMAIN` for `integer(2.5)` and half a week), stored cells keyed by years, months and integers (ordered
//!   numerically);
//! * 17 `call`: integer, year and month positions of a request (5.8), and the asof default of a year.
//!
//! Item 7 of the owner's note: `date + 7 d` was already the date seven calendar days later; `date + 1 wk` is now the
//! same, and a date or instant plus `mo` or `a` is refused with an error that names the calendar step to use.

mod common;

use datumesh_formula::{define, Env};

fn report(t: common::check::Tally, what: &str, want: (usize, usize)) {
    let counts = t.report(what);
    assert_eq!(counts, want, "{what}: the round's vectors are vendored");
    assert!(t.failures.is_empty(), "{} {what} fail:\n{}", t.failures.len(), t.failures.join("\n"));
}

#[test]
fn units_round_formula_vectors() {
    let t = common::check::tally(common::units_round_vectors("formula"), common::check::formula_vector);
    report(t, "units-round formula vectors", (34, 28));
}

#[test]
fn units_round_formula_eval_vectors() {
    let t = common::check::tally(common::units_round_vectors("formula-eval"), |p, v| {
        common::check::eval_vector("formula-eval", p, v)
    });
    report(t, "units-round formula-eval vectors", (30, 8));
}

#[test]
fn units_round_call_vectors() {
    let t = common::check::tally(common::units_round_vectors("call"), common::check::call_vector);
    report(t, "units-round call vectors", (6, 11));
}

fn env(args: &str, returns: &str) -> Env {
    let text = format!(
        r#"{{"aliases": {{}}, "functions": {{}}, "name": "calc.example.net/f", "signature": {{"args": {args}, "order": ["d"], "returns": {returns}}}}}"#
    );
    Env::from_value(&datumesh_core::json::parse(text.as_bytes()).unwrap()).unwrap()
}

/// D140: a week steps a date as seven days do; both bodies are dates.
#[test]
fn a_week_steps_a_date() {
    let e = env(r#"{"d": {"type": "date", "valid": true}}"#, r#""date""#);
    for body in ["d + 7 d", "d + 1 wk", "d - 2 wk", "1 wk + d"] {
        let c = define(body, &e).unwrap_or_else(|err| panic!("{body}: {err}"));
        assert!(c.body.starts_with(body.split(' ').next().unwrap()), "{body}: {}", c.body);
    }
}

/// D140: `mo` and `a` never step a date or an instant; the error names add_months and the step function.
#[test]
fn months_and_years_of_time_never_step_a_date() {
    for (decl, body) in [
        (r#"{"d": {"type": "date", "valid": true}}"#, "d + 1 mo"),
        (r#"{"d": {"type": "date", "valid": true}}"#, "d - 1 a"),
        (r#"{"d": {"type": "instant", "valid": true}}"#, "d + 1 a"),
    ] {
        let returns = if decl.contains("instant") { r#""instant""# } else { r#""date""# };
        let err = define(body, &env(decl, returns)).err().unwrap_or_else(|| panic!("{body}: accepted"));
        assert_eq!(err.code.as_str(), "E_FORMULA_UNIT_MISMATCH", "{body}");
        let text = err.to_string();
        assert!(text.contains("add_months"), "{body}: names add_months: {text}");
        assert!(text.contains("step(date, \"1M\")"), "{body}: names the step function: {text}");
    }
}
