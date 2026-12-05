//! The units, integer, year and month round (spec-0.7.3, D136 to D141; CONTRACT-units-year-integer.md), written by the
//! test writer before the implementation. The round's 307 spec vectors are vendored in `spec-vectors/` (their
//! description starts `spec-0.7.3: `); this library runs the 141 of its kinds:
//!
//! * 76 `formula` (39 valid, 37 invalid): integer, year and month typing, the bare-literal rules (a bare number next
//!   to a year or month in `+` or `-` is `E_FORMULA_AMBIGUOUS`: a year steps by an integer or `a`, a month by an
//!   integer or `mo`), the new built-ins, the new unit suffixes (`5 Mt`, `1Mt`), `wk` for dates and instants, `mo` and
//!   `a` refused on dates, `convert` with `wk`, reads keyed by years, the asof default of a year in the AST,
//!   `last_before` and `first_after` along years and months, no metric (`nearest`, `within`, `interpolate`, bounds);
//! * 48 `formula-eval` (38 valid, 10 invalid), with the in-memory evaluator and, with the `engine` feature, through the
//!   engine on PostgreSQL: values, faults (`E_FORMULA_RANGE` for years, months and integers at 10^34,
//!   `E_FORMULA_DOMAIN` for `integer(2.5)`, half a week and half a year in `a`, `E_FORMULA_ABSENT` for `last_before`
//!   with no member before), stored cells keyed by years, months and integers (ordered numerically);
//! * 17 `call`: integer, year and month positions of a request (5.8), and the asof default of a year.
//!
//! Item 7 of the owner's note: `date + 7 d` was already the date seven calendar days later; `date + 1 wk` is now the
//! same, and a date or instant plus `mo` or `a` is refused with an error that names the calendar step to use.
//!
//! The user's answers 2 and 3 of 5 Dec (spec-0.7.3 D138, D139): `y - 2000` is `E_FORMULA_AMBIGUOUS` (write `y - 2000 a`
//! for the step, `y - to_year(2000)` for the years between), and so is `m + 1` (write `m + 1 mo`); `last_before` and
//! `first_after` work along a year or month key.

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
    report(t, "units-round formula vectors", (39, 37));
}

#[test]
fn units_round_formula_eval_vectors() {
    let t = common::check::tally(common::units_round_vectors("formula-eval"), |p, v| {
        common::check::eval_vector("formula-eval", p, v)
    });
    report(t, "units-round formula-eval vectors", (38, 10));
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

fn period_env(name: &str, kind: &str) -> Env {
    let text = format!(
        r#"{{"aliases": {{}}, "functions": {{}}, "name": "calc.example.net/f", "signature": {{"args": {{"{name}": {{"type": "{kind}", "valid": true}}}}, "order": ["{name}"], "returns": "{kind}"}}}}"#
    );
    Env::from_value(&datumesh_core::json::parse(text.as_bytes()).unwrap()).unwrap()
}

/// spec-0.7.3 D138, D139: a bare number next to a year or a month in `+` or `-` is `E_FORMULA_AMBIGUOUS`, and the
/// message says what to write instead (the reference's wording names the same spellings).
#[test]
fn a_bare_number_next_to_a_year_or_month_is_ambiguous() {
    for (name, kind, body, hints) in [
        ("y", "year", "y - 2000", ["y - 1 a", "to_year(2000)"]),
        ("y", "year", "1 + y", ["y - 1 a", "to_year(2000)"]),
        ("m", "month", "m + 1", ["m - 1 mo", "month_of(2024-03-01)"]),
    ] {
        let err = define(body, &period_env(name, kind)).err().unwrap_or_else(|| panic!("{body}: accepted"));
        assert_eq!(err.code.as_str(), "E_FORMULA_AMBIGUOUS", "{body}: {err}");
        let text = err.to_string();
        for hint in hints {
            assert!(text.contains(hint), "{body}: names {hint}: {text}");
        }
    }
    for (name, kind, body) in [("y", "year", "y - 1 a"), ("y", "year", "1 a + y"), ("m", "month", "m + 1 mo")] {
        define(body, &period_env(name, kind)).unwrap_or_else(|err| panic!("{body}: {err}"));
    }
}
