//! Keys that can never be equal (SPEC 15.3, "Keys that can never be equal", provisional, the class layer; the
//! accounting pack's question 6). An open argument that declares `classes` holds an object's key and one that does
//! not holds a plain string, so a join of the two matches nothing and its sum is 0 without a word. Wherever two
//! slices are joined (an operator, `last_by`, `first_by`, a lookup), two open arguments of one name, both strings,
//! join only when both declare `classes` with a class in common, or neither declares any; otherwise the formula is
//! `E_FORMULA_JOIN` when it is defined, naming the argument and what each side holds. Never checked when a stored
//! body is evaluated or its receipt checked.
//!
//! Written from the text of the spec and the question, before the code. In-memory worlds (`join_world`).
//!
//! * Places where this library compares key types today: `check.rs` `binary` (the operator join: `a.ty == b.ty` over
//!   the keys) and `t_by` (`k.ty == bk.ty`); `eval.rs` `last_by` (position of the key by name). The lookups
//!   (`lookup`) take a scalar key, compared by type only: `lookup_key_*` below reads the spec's "a lookup" as the
//!   scalar key that holds an object's key (a method returning `classes`) against a plain dimension. **That reading
//!   is mine**; if the owner means something else the two lookup tests are the ones to drop or change.
//! * `group` is not in this branch (it is in the links worktree): its row of the spec ("`group(slice, by, ...)` joins
//!   with the rule of `last_by`") has no test here. It needs one after the merge.
//! * What the message holds is not fixed: the tests ask that it names the argument and the class (or classes) of the
//!   side that has them, and says something about the plain side.
//!
//! Names are provisional.

mod common;
#[path = "join_world/mod.rs"]
mod join_world;

use datumesh_core::json::Value;
use datumesh_formula::{define, Env};
use join_world::*;

const D: &str = "books.example.org/d";
const E: &str = "books.example.org/e";

/// An argument declaration holding the key of an object of one of `classes`.
fn link(classes: &[&str]) -> String {
    let c: Vec<String> = classes.iter().map(|c| jstr(c)).collect();
    format!(r#"{{"type":"string","classes":[{}],"valid":false}}"#, c.join(","))
}

/// A formula string literal (15.2): quotes doubled.
fn flit(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The key encoding of the object `code` of a class with the one key `code` (16.5).
fn okey(class: &str, code: &str) -> String {
    format!(r#"{class}(code:"{code}")"#)
}

/// The world of the question: classes `d` and `e` with the text key `code`; plain functions of `code` and
/// functions whose `code` is a link, to one class and to two; a function whose value is a key of `d`.
fn world() -> W {
    let mut w = W::new();
    w.class(D, &[("code", "string")]);
    w.class(E, &[("code", "string")]);
    let plain = [("code", KEY_S)];
    let ld = link(&[D]);
    let le = link(&[E]);
    let lde = link(&[D, E]);
    // `d/g`: the number of the question. Plain, and with a link.
    w.stored("books.example.org/d/g", &plain, ONE);
    w.stored("books.example.org/d/gdate", &plain, DATE);
    w.stored("books.example.org/d/g_l", &[("code", &ld)], ONE);
    w.stored("books.example.org/d/gdate_l", &[("code", &ld)], DATE);
    // `j/f`: code is a link to d (question 6); the same to e, to d or e, and plain.
    w.stored("books.example.org/j/f", &[("code", &ld)], ONE);
    w.stored("books.example.org/j/fdate", &[("code", &ld)], DATE);
    w.stored("books.example.org/j/f_e", &[("code", &le)], ONE);
    w.stored("books.example.org/j/fdate_e", &[("code", &le)], DATE);
    w.stored("books.example.org/j/f_de", &[("code", &lde)], ONE);
    w.stored("books.example.org/j/fdate_de", &[("code", &lde)], DATE);
    w.stored("books.example.org/j/f_plain", &plain, ONE);
    w.stored("books.example.org/j/fdate_plain", &plain, DATE);
    // A scalar that is a key of d, and a function with other names of open arguments.
    w.stored("books.example.org/j/pick", &[("row", KEY_S)], &classed(&[D]));
    w.stored("books.example.org/j/other", &[("number", KEY_S)], ONE);
    // Recorded: d("x").g is 3, and j("j1").f for the object d("x") is 5.
    w.put_s("books.example.org/d/g", &[("code", "x")], "number", "3");
    w.put_s("books.example.org/d/gdate", &[("code", "x")], "date", "2025-01-01");
    let dx = okey(D, "x");
    w.put_s("books.example.org/d/g_l", &[("code", &dx)], "number", "3");
    w.put_s("books.example.org/d/gdate_l", &[("code", &dx)], "date", "2025-01-01");
    w.put_s("books.example.org/j/f", &[("code", &dx)], "number", "5");
    w.put_s("books.example.org/j/fdate", &[("code", &dx)], "date", "2025-02-01");
    w.put_s("books.example.org/j/f_de", &[("code", &dx)], "number", "7");
    w.put_s("books.example.org/j/fdate_de", &[("code", &dx)], "date", "2025-03-01");
    w.put_s("books.example.org/j/f_plain", &[("code", "x")], "number", "7");
    w.put_s("books.example.org/j/fdate_plain", &[("code", "x")], "date", "2025-03-01");
    w
}

/// `src` as a body of `F` with no arguments: the code and the text of the refusal, or a panic if it is accepted.
fn refusal(w: &W, src: &str, returns: &str) -> (String, String) {
    let env = w.env(F, &sig(&[], returns));
    match define(src, &env) {
        Ok(c) => panic!("{src}: accepted as {:?}", c.body),
        Err(e) => (e.code.as_str().to_string(), e.detail.clone()),
    }
}

/// Refused with `E_FORMULA_JOIN`, the text naming `code` and each of `names`.
fn join_refused(w: &W, src: &str, returns: &str, names: &[&str]) {
    join_refused_arg(w, src, returns, "code", names)
}

/// The same, the open argument being called `arg`.
fn join_refused_arg(w: &W, src: &str, returns: &str, arg: &str, names: &[&str]) {
    let (code, detail) = refusal(w, src, returns);
    assert_eq!(code, "E_FORMULA_JOIN", "{src}: {detail}");
    assert!(detail.contains(arg), "{src}: the message names the argument: {detail}");
    for n in names {
        assert!(detail.contains(n), "{src}: the message names {n}: {detail}");
    }
}

fn accepted(w: &W, src: &str, returns: &str) {
    w.body_of(src, &[], returns);
}

const PLAIN_WORD: [&str; 3] = ["plain", "string", "text"];

// ---------------------------------------------------------------------------------------------
// Question 6, as the accounting pack wrote it.

#[test]
fn question_6_is_refused_when_it_is_defined() {
    let w = world();
    let src = "sum(books.example.org/j/f(code: *) * books.example.org/d/g(code: *))";
    let (code, detail) = refusal(&w, src, ONE);
    assert_eq!(code, "E_FORMULA_JOIN", "{detail}");
    // It names the argument, the class the link side holds, and that the other holds a plain string.
    assert!(detail.contains("code"), "{detail}");
    assert!(detail.contains(D), "{detail}");
    assert!(PLAIN_WORD.iter().any(|w| detail.to_lowercase().contains(w)), "{detail}");
}

#[test]
fn the_order_of_the_two_sides_does_not_matter() {
    let w = world();
    join_refused(&w, "sum(books.example.org/d/g(code: *) * books.example.org/j/f(code: *))", ONE, &[D]);
}

#[test]
fn every_operator_of_a_join_is_checked() {
    let w = world();
    for op in ["+", "-", "*", "/"] {
        let src = format!("sum(books.example.org/j/f(code: *) {op} books.example.org/d/g(code: *))");
        join_refused(&w, &src, ONE, &[D]);
    }
}

#[test]
fn the_join_is_refused_inside_other_expressions_too() {
    let w = world();
    for src in [
        "sum(map(books.example.org/j/f(code: *) * books.example.org/d/g(code: *), v -> v))",
        "let j = books.example.org/j/f(code: *) * books.example.org/d/g(code: *) in sum(j)",
        "sum(filter(books.example.org/j/f(code: *) * books.example.org/d/g(code: *), v -> v > 0))",
        "sum((books.example.org/j/f(code: *) + 1) * books.example.org/d/g(code: *))",
    ] {
        join_refused(&w, src, ONE, &[D]);
    }
}

// ---------------------------------------------------------------------------------------------
// The joins by operator: which pairs are refused.

#[test]
fn both_classed_with_a_class_in_common_is_accepted_and_gives_the_figure() {
    let w = world();
    // The pack's own fix: declare the class on both. d/g_l and j/f both hold a link to d.
    let (body, _) = w.body_of("sum(books.example.org/j/f(code: *) * books.example.org/d/g_l(code: *))", &[], ONE);
    assert_eq!(body, "sum(books.example.org/j/f(code: *) * books.example.org/d/g_l(code: *))\n");
    let r = w.eval("sum(books.example.org/j/f(code: *) * books.example.org/d/g_l(code: *))", ONE).unwrap();
    assert_eq!(value_text(&r), "15");
}

#[test]
fn one_class_in_common_among_several_is_enough() {
    let w = world();
    // f (d) against f_de (d or e); and f_de against f_e (e).
    accepted(&w, "sum(books.example.org/j/f(code: *) * books.example.org/j/f_de(code: *))", ONE);
    accepted(&w, "sum(books.example.org/j/f_de(code: *) * books.example.org/j/f_e(code: *))", ONE);
    let r = w.eval("sum(books.example.org/j/f(code: *) * books.example.org/j/f_de(code: *))", ONE).unwrap();
    assert_eq!(value_text(&r), "35");
}

#[test]
fn both_classed_with_no_class_in_common_is_refused_naming_both_sides() {
    let w = world();
    join_refused(&w, "sum(books.example.org/j/f(code: *) * books.example.org/j/f_e(code: *))", ONE, &[D, E]);
    join_refused(&w, "sum(books.example.org/j/f_e(code: *) * books.example.org/j/f(code: *))", ONE, &[D, E]);
}

#[test]
fn both_plain_is_accepted_and_gives_the_figure() {
    let w = world();
    let src = "sum(books.example.org/j/f_plain(code: *) * books.example.org/d/g(code: *))";
    accepted(&w, src, ONE);
    assert_eq!(value_text(&w.eval(src, ONE).unwrap()), "21");
}

#[test]
fn two_open_arguments_of_different_names_are_not_a_key_join() {
    let w = world();
    // `number` and `code` differ by name: the operator between slices of different keys is E_FORMULA_JOIN as before
    // (not this rule); against a scalar it is accepted whatever the key.
    let (code, _) = refusal(&w, "sum(books.example.org/j/f(code: *) * books.example.org/j/other(number: *))", ONE);
    assert_eq!(code, "E_FORMULA_JOIN");
    accepted(&w, "sum(books.example.org/j/f(code: *) * 2)", ONE);
    accepted(&w, "sum(books.example.org/j/f(code: *) * books.example.org/d/g(code: \"x\"))", ONE);
    // A link read at one object, joined to nothing, is a scalar.
    accepted(&w, &format!("books.example.org/j/f(code: {}) * 2", flit(&okey(D, "x"))), ONE);
}

// ---------------------------------------------------------------------------------------------
// last_by and first_by.

#[test]
fn last_by_and_first_by_refuse_a_link_against_a_plain_key() {
    let w = world();
    for f in ["last_by", "first_by"] {
        // The slice is plain and `by` holds a link, and the other way round.
        join_refused(
            &w,
            &format!("{f}(books.example.org/d/g(code: *), books.example.org/j/fdate(code: *))"),
            ONE,
            &[D],
        );
        join_refused(
            &w,
            &format!("{f}(books.example.org/j/f(code: *), books.example.org/d/gdate(code: *))"),
            ONE,
            &[D],
        );
    }
}

#[test]
fn last_by_and_first_by_refuse_two_links_with_no_class_in_common() {
    let w = world();
    for f in ["last_by", "first_by"] {
        join_refused(
            &w,
            &format!("{f}(books.example.org/j/f(code: *), books.example.org/j/fdate_e(code: *))"),
            ONE,
            &[D, E],
        );
    }
}

#[test]
fn last_by_and_first_by_accept_the_joins_that_can_match() {
    let w = world();
    for f in ["last_by", "first_by"] {
        // plain and plain; link and link of one class; one class in common.
        accepted(&w, &format!("{f}(books.example.org/d/g(code: *), books.example.org/d/gdate(code: *))"), ONE);
        accepted(&w, &format!("{f}(books.example.org/j/f(code: *), books.example.org/d/gdate_l(code: *))"), ONE);
        accepted(&w, &format!("{f}(books.example.org/j/f(code: *), books.example.org/j/fdate_de(code: *))"), ONE);
    }
    let r = w.eval("last_by(books.example.org/j/f(code: *), books.example.org/d/gdate_l(code: *))", ONE).unwrap();
    assert_eq!(value_text(&r), "5");
}

// ---------------------------------------------------------------------------------------------
// Lookups (the reading is mine, see the header).

#[test]
fn lookup_key_that_is_an_object_key_against_a_plain_dimension_is_refused() {
    let w = world();
    for f in ["at"] {
        join_refused(
            &w,
            &format!(r#"{f}(books.example.org/d/g(code: *), books.example.org/j/pick(row: "r1"))"#),
            ONE,
            &[D],
        );
    }
}

#[test]
fn lookup_key_that_is_an_object_key_against_a_link_dimension_is_accepted() {
    let w = world();
    accepted(&w, r#"at(books.example.org/j/f(code: *), books.example.org/j/pick(row: "r1"))"#, ONE);
    // A string literal is the encoding (16.5) and is accepted at a link dimension.
    accepted(&w, &format!("at(books.example.org/j/f(code: *), {})", flit(&okey(D, "x"))), ONE);
}

// ---------------------------------------------------------------------------------------------
// A method's key against a class's own key.

/// A class `books.example.org/p` whose one key `c` is a link to `d`, with a stored method `amt(c)`; and a class
/// `books.example.org/q` the same with `c` a link to `d` too; and a class `books.example.org/r` whose own key `c`
/// is a plain string, with a method `m(c)`.
fn class_keys_world() -> W {
    let mut w = world();
    let ld = link(&[D]);
    for (name, key, method, kdecl, arg) in [
        ("books.example.org/p", "c", "amt", format!(r#"{{"class":{}}}"#, jstr(D)), ld.clone()),
        ("books.example.org/q", "c", "amt", format!(r#"{{"class":{}}}"#, jstr(D)), ld.clone()),
        (
            "books.example.org/r",
            "c",
            "m",
            r#"{"type":"string","key_normalisation":"none"}"#.to_string(),
            KEY_S.to_string(),
        ),
    ] {
        let f = format!("{name}/{method}");
        w.stored(&f, &[(key, &arg)], ONE);
        let d = format!(
            r#"{{"keys":{{{}:{kdecl}}},"methods":{{"{method}":"{}"}},"order":[{}],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
            jstr(key),
            w.fn_hash(&f),
            jstr(key)
        );
        w.classes.insert(name.to_string(), parse(&d));
    }
    w
}

#[test]
fn a_methods_link_key_against_a_classs_own_plain_key_is_refused() {
    let w = class_keys_world();
    join_refused_arg(&w, "sum(books.example.org/p/amt(c: *) * books.example.org/r/m(c: *))", ONE, "c", &[D]);
    join_refused_arg(&w, "sum(books.example.org/r/m(c: *) * books.example.org/p/amt(c: *))", ONE, "c", &[D]);
}

#[test]
fn two_classes_whose_keys_link_to_one_class_join() {
    let w = class_keys_world();
    accepted(&w, "sum(books.example.org/p/amt(c: *) * books.example.org/q/amt(c: *))", ONE);
}

// ---------------------------------------------------------------------------------------------
// A stored body is never refused.

#[test]
fn a_body_defined_before_still_evaluates_to_zero_and_its_receipt_stays() {
    let mut w = world();
    let src = "sum(books.example.org/j/f(code: *) * books.example.org/d/g(code: *))";
    // The descriptor as it was stored before this rule: its body and inputs are given, not defined.
    let body = format!("{src}\n");
    let d = format!(
        r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":["books.example.org/d/g","books.example.org/j/f"],"signature":{}}}"#,
        jstr(&body),
        sig(&[], ONE)
    );
    w.funcs.insert(F.to_string(), parse(&d));
    let first = w.run(F, &[], ASOF, None).unwrap_or_else(|c| panic!("evaluating the stored body: {c}"));
    assert_eq!(value_text(&first), "0", "the figure the pack saw");
    // Evaluated again, the same receipt (the hash covers value, lineage and inputs).
    let again = w.run(F, &[], ASOF, None).unwrap();
    assert_eq!(first.computed.receipt_hash, again.computed.receipt_hash);
    assert_eq!(lineage(&first), lineage(&again));
    // The same text is refused as a new definition.
    let (code, _) = refusal(&w, src, ONE);
    assert_eq!(code, "E_FORMULA_JOIN");
    // ... and the stored one is still evaluated after the refusal.
    let third = w.run(F, &[], ASOF, None).unwrap();
    assert_eq!(first.computed.receipt_hash, third.computed.receipt_hash);
}

// ---------------------------------------------------------------------------------------------
// What was valid stays valid.

/// Every vendored `formula` vector (valid and invalid) gives its code or its body as before.
#[test]
fn every_formula_vector_is_unchanged() {
    let t = common::check::tally(common::vectors_of_kind("formula"), common::check::formula_vector);
    t.report("formula vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
    assert!(t.valid + t.invalid >= 388);
}

#[test]
fn every_formula_eval_vector_is_unchanged() {
    let t = common::check::tally(common::vectors_of_kind("formula-eval"), |p, v| {
        common::check::eval_vector("formula-eval", p, v)
    });
    t.report("formula-eval vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}

#[test]
fn a_formula_with_no_classes_in_it_is_defined_as_before() {
    let w = world();
    // Plain joins by operator and by last_by, as in the vectors: no class in sight.
    let env: Env = w.env(F, &sig(&[], ONE));
    for src in [
        "sum(books.example.org/j/f_plain(code: *) + books.example.org/d/g(code: *))",
        "last_by(books.example.org/j/f_plain(code: *), books.example.org/j/fdate_plain(code: *))",
    ] {
        define(src, &env).unwrap_or_else(|e| panic!("{src}: {}", e.code.as_str()));
    }
    let _ = Value::Null;
}
