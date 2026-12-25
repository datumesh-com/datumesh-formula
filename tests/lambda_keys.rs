//! A lambda's key under another name (SPEC 15.3 `map`, 15.5 grammar `lambda-key = name / name ":" name`, provisional,
//! the class layer; the accounting pack's question 3). `(x, day: d) -> d`: the second parameter names the open argument
//! `day` and gives its value the name `d` in the body. `(x, day: day)` is the same as `(x, day)`: the same AST, the
//! same body text and the same hash. A label that is no open argument is `E_FORMULA_LAMBDA_PARAM`; the name in the
//! body is in scope like any other, so a name already taken is `E_FORMULA_SHADOW`.
//!
//! Today `(x, day: d)` does not parse (`E_FORMULA_SYNTAX`), so the tests that use it fail for that reason; the ones that
//! use the old form pass.
//!
//! Names are provisional. The printed text of the renamed form is taken from the grammar: `(x, day: d) -> d`.

mod common;
#[path = "join_world/mod.rs"]
mod join_world;

use datumesh_formula::canonical_ast;
use join_world::*;

const BAL: &str = "books.example.org/bal(day: *)";
const BAL2: &str = "books.example.org/bal2(acct: *, day: *)";
const DAYS: [(&str, &str); 3] = [("2025-01-05", "10"), ("2025-02-01", "20"), ("2025-03-01", "30")];

fn world() -> W {
    let mut w = W::new();
    w.stored("books.example.org/bal", &[("day", VALID_D)], ONE);
    w.stored("books.example.org/bal2", &[("acct", KEY_S), ("day", VALID_D)], ONE);
    for (d, v) in DAYS {
        w.put("books.example.org/bal", &[("day", "date", d)], "number", v, TX);
    }
    for (a, d, v) in [("a", "2025-01-05", "1"), ("a", "2025-02-01", "2"), ("b", "2025-01-10", "4")] {
        w.put("books.example.org/bal2", &[("acct", "string", a), ("day", "date", d)], "number", v, TX);
    }
    w
}

/// `src` defined with the arguments `decl` (all dates, not valid-time) and evaluated with `args` (the dates given).
fn run(w: &W, src: &str, decl: &[&str], args: &[&str], returns: &str) -> Result<String, String> {
    let d: Vec<(&str, &str)> = decl.iter().map(|n| (*n, KEY_D)).collect();
    let a: Vec<(&str, &str, &str)> = decl.iter().zip(args).map(|(n, v)| (*n, "date", *v)).collect();
    w.eval_with(src, &d, &a, returns, ASOF, None).map(|r| value_text(&r))
}

fn code(w: &W, src: &str, decl: &[&str]) -> String {
    let d: Vec<(&str, &str)> = decl.iter().map(|n| (*n, KEY_D)).collect();
    w.refused(src, &d, DATE)
}

// ---------------------------------------------------------------------------------------------
// The question: a method with an argument `day` reads the days of a list over `day`.

#[test]
fn map_gives_the_key_another_name() {
    let w = world();
    // `day` is the function's own argument, so the lambda could not use it; `d` is the key.
    let src = format!("min(map({BAL}, (x, day: d) -> d))");
    assert_eq!(run(&w, &src, &["day"], &["2025-03-01"], DATE), Ok("2025-01-05".to_string()));
    // The body can use both the key's new name and the argument.
    let src = format!("max(filter(map({BAL}, (x, day: d) -> d), (v, day: d) -> d <= day))");
    assert_eq!(run(&w, &src, &["day"], &["2025-02-15"], DATE), Ok("2025-02-01".to_string()));
}

#[test]
fn filter_gives_the_key_another_name() {
    let w = world();
    let src = format!("count(filter({BAL}, (x, day: d) -> d >= day))");
    let r = w.eval_with(&src, &[("day", KEY_D)], &[("day", "date", "2025-02-01")], COUNT, ASOF, None).unwrap();
    assert_eq!(value_text(&r), "2");
}

#[test]
fn the_value_and_the_key_are_both_readable_in_the_body() {
    let w = world();
    // The first day on which the balance is at least 20: the value `x`, the key `d`, the argument `day` beside them.
    let src = format!("min(map(filter({BAL}, (x, day: d) -> x >= 20), (x, day: d) -> d))");
    assert_eq!(run(&w, &src, &["day"], &["2025-03-01"], DATE), Ok("2025-02-01".to_string()));
}

#[test]
fn two_keys_one_renamed_and_either_order() {
    let w = world();
    for lambda in [
        r#"(x, acct, day: d) -> if acct = "b" then d else 2030-01-01"#,
        r#"(x, day: d, acct) -> if acct = "b" then d else 2030-01-01"#,
        r#"(x, acct: a, day: d) -> if a = "b" then d else 2030-01-01"#,
        r#"(x, day: d, acct: a) -> if a = "b" then d else 2030-01-01"#,
    ] {
        let src = format!("min(map({BAL2}, {lambda}))");
        assert_eq!(run(&w, &src, &["day"], &["2025-03-01"], DATE), Ok("2025-01-10".to_string()), "{lambda}");
    }
}

// ---------------------------------------------------------------------------------------------
// What is refused.

#[test]
fn the_name_taken_is_still_a_shadow() {
    let w = world();
    // `d` is an argument of the function; `day` is an argument; `x` is the first parameter.
    for (lambda, decl) in [
        ("(x, day: d) -> d", &["day", "d"][..]),
        ("(x, day: day) -> day", &["day"][..]),
        ("(x, day: x) -> x", &["day"][..]),
        ("(x, day) -> day", &["day"][..]),
    ] {
        let src = format!("min(map({BAL}, {lambda}))");
        assert_eq!(code(&w, &src, decl), "E_FORMULA_SHADOW", "{lambda}");
    }
    // Two keys given one name.
    let src = format!("min(map({BAL2}, (x, acct: d, day: d) -> d))");
    assert_eq!(code(&w, &src, &[]), "E_FORMULA_SHADOW");
}

#[test]
fn a_label_that_is_no_open_argument_is_a_lambda_param_error() {
    let w = world();
    for lambda in ["(x, nope: d) -> d", "(x, day: d, nope: e) -> d", "(x, nope) -> x"] {
        let src = format!("min(map({BAL}, {lambda}))");
        assert_eq!(code(&w, &src, &[]), "E_FORMULA_LAMBDA_PARAM", "{lambda}");
    }
    // The label names the open argument, not the new name: `d: day` has the roles the wrong way round.
    let src = format!("min(map({BAL}, (x, d: day) -> day))");
    assert_eq!(code(&w, &src, &[]), "E_FORMULA_LAMBDA_PARAM");
}

#[test]
fn a_key_renamed_twice_in_one_lambda_is_refused() {
    let w = world();
    // The same open argument named twice: two parameters of one lambda are equal as keys.
    let src = format!("min(map({BAL}, (x, day: d, day: e) -> d))");
    let c = code(&w, &src, &[]);
    assert!(matches!(c.as_str(), "E_FORMULA_SHADOW" | "E_FORMULA_LAMBDA_PARAM"), "{c}");
}

// ---------------------------------------------------------------------------------------------
// The AST, the text and the hash.

fn jcs(src: &str) -> (String, String, String) {
    let ast = canonical_ast(src, None).unwrap_or_else(|e| panic!("{src}: {}", e.code.as_str()));
    (String::from_utf8(ast.to_jcs()).unwrap(), ast.hash(), ast.body())
}

#[test]
fn a_key_given_its_own_name_is_the_same_ast_body_and_hash() {
    let a = jcs("sum(map(a.example.org/f(day: *), (x, day: day) -> day))");
    let b = jcs("sum(map(a.example.org/f(day: *), (x, day) -> day))");
    assert_eq!(a, b);
    assert!(b.2.contains("(x, day) -> day"), "{}", b.2);
    assert!(!a.2.contains("day: day"), "{}", a.2);
}

#[test]
fn the_old_form_is_the_ast_it_was() {
    // The lambda node of the form with no label, as in the vectors (`formula-eval/map-key`): its params in a list.
    let (jcs, _, body) = jcs("sum(map(a.example.org/f(day: *), (v, day) -> v))");
    assert!(jcs.contains(r#""node":"lambda","params":["v","day"]"#), "{jcs}");
    assert_eq!(body, "sum(map(a.example.org/f(day: *), (v, day) -> v))\n");
}

#[test]
fn print_and_parse_back_for_the_renamed_forms() {
    for src in [
        "sum(map(a.example.org/f(day: *), (x, day: d) -> d))",
        "sum(map(a.example.org/f(acct: *, day: *), (x, acct, day: d) -> d))",
        "sum(map(a.example.org/f(acct: *, day: *), (x, day: d, acct: a) -> d))",
        "count(filter(a.example.org/f(day: *), (x, day: d) -> d > 2025-01-01))",
    ] {
        let (j, h, printed) = jcs(src);
        let (j2, h2, printed2) = jcs(&printed);
        assert_eq!(j, j2, "{src}");
        assert_eq!(h, h2, "{src}");
        assert_eq!(printed, printed2, "{src}");
        assert!(printed.contains(": "), "the label is printed: {printed}");
    }
    let (_, _, p) = jcs("sum(map(a.example.org/f(day: *), (x, day: d) -> d))");
    assert_eq!(p, "sum(map(a.example.org/f(day: *), (x, day: d) -> d))\n");
}

#[test]
fn a_renamed_key_is_not_the_same_cell_as_the_plain_one() {
    // Different names in the body are different bodies: the hash must tell them apart.
    let a = jcs("sum(map(a.example.org/f(day: *), (x, day: d) -> d))");
    let b = jcs("sum(map(a.example.org/f(day: *), (x, day) -> day))");
    assert_ne!(a.1, b.1);
    assert_ne!(a.0, b.0);
}

#[test]
fn every_formula_vector_is_unchanged() {
    // No existing hash changes: the vectors carry bodies, ASTs and hashes.
    let t = common::check::tally(common::vectors_of_kind("formula"), common::check::formula_vector);
    t.report("formula vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
    let t = common::check::tally(common::vectors_of_kind("formula-eval"), |p, v| {
        common::check::eval_vector("formula-eval", p, v)
    });
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}
