//! A method that reads itself (SPEC 16.3, "A method that reads itself", provisional, the class layer; the accounting
//! pack's question 2). `this.m(args)` in the body of `m` is the plain read `N/m` with the method's own keys, as for
//! any other method, and has the same body and hash as that read written out. It is accepted when the method is
//! defined; a cell that reaches itself at evaluation is `E_FORMULA_CYCLE`, as any is.
//!
//! Today `this.fact(...)` in `fact` is refused at define with `E_FORMULA_CYCLE` ("reads itself through its method
//! call"), and the full name is accepted: so every test that defines the `this` form fails today for that reason.
//!
//! Ruling: `this.m` with every argument unchanged reads the very same cell and is refused at define
//! (`E_FORMULA_CYCLE`); with at least one argument given another value it is accepted. The same read by its full name
//! is accepted as before and is `E_FORMULA_CYCLE` at evaluation.
//!
//! The methods are defined through a class draft (`define_method_in_draft`, K7): the class is not bound yet, the
//! way a method is written when the class is published in one line with its methods inside.
//!
//! Names are provisional.

mod common;
#[path = "join_world/mod.rs"]
mod join_world;

use datumesh_core::json::Value;
use datumesh_formula::definition::{define_method_in_draft, ClassDraft, Definition};
use datumesh_formula::{DefineError, Env, Signature};
use join_world::*;

const CLASS: &str = "calc.example.net/fresh";
const AT: &str = "2026-06-01T00:00:00.000000Z";
const FACT: &str = "calc.example.net/fresh/fact";
const SPIN: &str = "calc.example.net/fresh/spin";
const P: &str = "calc.example.net/fresh/p";
const Q: &str = "calc.example.net/fresh/q";

const KEY_ID: &str = r#"{"type":"string","valid":false}"#;
const ARG_N: &str = r#"{"type":"number","unit":"1","valid":false}"#;

/// The signature of a method of the class with the key `id` and the argument `n`.
fn msig() -> String {
    sig(&[("id", KEY_ID), ("n", ARG_N)], ONE)
}

fn draft() -> ClassDraft {
    let m = msig();
    ClassDraft::from_value(&parse(&format!(
        r#"{{"keys":{{"id":{{"type":"string","key_normalisation":"none"}}}},"order":["id"],"methods":{{"fact":{m},"spin":{m},"p":{m},"q":{m}}}}}"#
    )))
    .unwrap_or_else(|e| panic!("{e}"))
}

fn def(src: &str, name: &str) -> Result<Definition, DefineError> {
    let m = parse(&msig());
    let callees = Env::new("calc.example.net/none", Signature::from_value(&m).unwrap());
    define_method_in_draft(CLASS, &draft(), name, src, &m, &callees, AT)
}

fn ok(src: &str, name: &str) -> Definition {
    def(src, name).unwrap_or_else(|e| panic!("{src}: {e}"))
}

const THIS_FORM: &str = "if n <= 1 then 1 else n * this.fact(n: n - 1)";
const FULL_FORM: &str = "if n <= 1 then 1 else n * calc.example.net/fresh/fact(id: id, n: n - 1)";

/// A world in which the definitions are the functions of their names.
fn world_of(defs: &[(&str, &Definition)]) -> W {
    let mut w = W::new();
    for (name, d) in defs {
        let text = String::from_utf8(d.bytes.clone()).unwrap();
        w.funcs.insert((*name).to_string(), parse(&text));
    }
    w
}

fn eval(w: &W, name: &str, n: &str) -> Result<String, String> {
    w.run(name, &[("id", "string", "a1"), ("n", "number", n)], ASOF, None).map(|r| value_text(&r))
}

#[test]
fn this_in_its_own_method_is_the_same_cell_as_the_full_name() {
    let (a, b) = (ok(THIS_FORM, FACT), ok(FULL_FORM, FACT));
    assert_eq!(a.compiled.body, b.compiled.body);
    assert_eq!(a.compiled.ast, b.compiled.ast);
    assert_eq!(a.compiled.ast.hash(), b.compiled.ast.hash());
    assert_eq!(a.compiled.inputs, b.compiled.inputs);
    assert_eq!(a.compiled.inputs, [FACT]);
    // So the same descriptor and the same function hash.
    assert_eq!(a.bytes, b.bytes);
    assert_eq!(a.fn_hash, b.fn_hash);
    // The body is the plain read of the method with its own keys.
    assert!(a.compiled.body.contains("calc.example.net/fresh/fact(id: id, n: n - 1)"), "{}", a.compiled.body);
}

#[test]
fn every_spelling_of_the_read_of_itself_is_the_same_body() {
    let want = ok(FULL_FORM, FACT).fn_hash;
    for src in [
        "if n <= 1 then 1 else n * this.fact(n - 1)",
        "if n <= 1 then 1 else n * this.fact(n: n - 1)",
        "if n <= 1 then 1 else n * calc.example.net/fresh/fact(id, n - 1)",
    ] {
        assert_eq!(ok(src, FACT).fn_hash, want, "{src}");
    }
}

#[test]
fn the_method_that_reads_itself_gives_120_for_5() {
    let d = ok(THIS_FORM, FACT);
    let w = world_of(&[(FACT, &d)]);
    assert_eq!(eval(&w, FACT, "5"), Ok("120".to_string()));
    assert_eq!(eval(&w, FACT, "1"), Ok("1".to_string()));
    assert_eq!(eval(&w, FACT, "0"), Ok("1".to_string()));
    // The full-name form of the same method gives what it gave before.
    let f = ok(FULL_FORM, FACT);
    assert_eq!(eval(&world_of(&[(FACT, &f)]), FACT, "5"), Ok("120".to_string()));
}

#[test]
fn the_exact_self_read_through_this_is_refused_at_define() {
    for src in ["this.spin(n: n)", "this.spin(n)"] {
        let e = def(src, SPIN).unwrap_err();
        assert_eq!(e.code(), "E_FORMULA_CYCLE", "{src}: {e}");
    }
}

/// A method call may not label a key (16.3): `this.spin(id: id, ...)` is a duplicate, whatever the method.
#[test]
fn a_method_call_may_not_label_a_key() {
    let e = def("this.spin(id: id, n: n + 1)", SPIN).unwrap_err();
    assert_eq!(e.code(), "E_FORMULA_ARG_DUPLICATE", "{e}");
}

/// Where the method is bound already (its class holds its hash, its function is in the environment), the exact
/// self-read through `this` is accepted, as `super` pinned to the parent's hash is: only a method first written in a
/// draft is refused.
#[test]
fn the_exact_self_read_is_accepted_where_the_method_is_bound() {
    let mut w = W::new();
    let a = "calc.example.net/bound";
    let f = format!("{a}/spin");
    w.stored(&f, &[("id", KEY_ID), ("n", ARG_N)], ONE);
    let d = format!(
        r#"{{"keys":{{"id":{{"type":"string","key_normalisation":"none"}}}},"methods":{{"spin":"{}"}},"order":["id"],"steward":{{"namespace":"calc.example.net","process":"https://calc.example.net/classes/change"}}}}"#,
        w.fn_hash(&f)
    );
    w.classes.insert(a.to_string(), parse(&d));
    let mut env = w.env(&f, &msig());
    env.method_of = Some(a.to_string());
    let c = datumesh_formula::define("this.spin(n: n)", &env)
        .unwrap_or_else(|e| panic!("{}: {}", e.code.as_str(), e.detail));
    assert_eq!(c.inputs, [f.clone()]);
}

#[test]
fn the_same_read_by_its_full_name_is_accepted_and_a_cycle_at_evaluation() {
    let d = ok("calc.example.net/fresh/spin(id: id, n: n)", SPIN);
    let w = world_of(&[(SPIN, &d)]);
    assert_eq!(eval(&w, SPIN, "3"), Err("E_FORMULA_CYCLE".to_string()));
}

#[test]
fn a_self_read_with_a_changed_argument_that_never_ends_is_a_cycle_or_the_budget() {
    for src in ["this.spin(n: n + 1)", "calc.example.net/fresh/spin(id: id, n: n + 1)"] {
        let d = ok(src, SPIN);
        let w = world_of(&[(SPIN, &d)]);
        let r = eval(&w, SPIN, "3");
        assert!(
            matches!(&r, Err(c) if ["E_FORMULA_CYCLE", "E_FORMULA_BUDGET", "E_FORMULA_DEPTH"].contains(&c.as_str())),
            "{src}: {r:?}"
        );
    }
}

#[test]
fn a_method_that_reads_another_that_reads_it_is_accepted_and_a_cycle_when_evaluated() {
    // As today: p reads q and q reads p are each defined (the class is a draft), and a cell that reaches itself through
    // the two is E_FORMULA_CYCLE.
    let p = ok("this.q(n: n)", P);
    let q = ok("this.p(n: n)", Q);
    assert_eq!(p.compiled.inputs, [Q]);
    assert_eq!(q.compiled.inputs, [P]);
    let w = world_of(&[(P, &p), (Q, &q)]);
    assert_eq!(eval(&w, P, "1"), Err("E_FORMULA_CYCLE".to_string()));
    assert_eq!(eval(&w, Q, "1"), Err("E_FORMULA_CYCLE".to_string()));
}

#[test]
fn another_method_of_the_class_is_read_as_before() {
    // `this.q(...)` in `p`, where q does not read p: the plain read, defined and evaluated.
    let q = ok("n + 1", Q);
    let p = ok("this.q(n: n) * 2", P);
    assert_eq!(p.compiled.body, ok("calc.example.net/fresh/q(id: id, n: n) * 2", P).compiled.body);
    let w = world_of(&[(P, &p), (Q, &q)]);
    assert_eq!(eval(&w, P, "4"), Ok("10".to_string()));
}

#[test]
fn a_wrong_argument_in_the_read_of_itself_is_refused_as_for_any_method() {
    // The same codes as `this.m` in another method (classes_round_api: ARG_MISSING, TYPE, METHOD).
    let e = def("this.fact()", FACT).unwrap_err();
    assert_eq!(e.code(), "E_FORMULA_ARG_MISSING", "{e}");
    let e = def("this.fact(\"x\")", FACT).unwrap_err();
    assert_eq!(e.code(), "E_FORMULA_TYPE", "{e}");
    let e = def("this.nothing(n)", FACT).unwrap_err();
    assert_eq!(e.code(), "E_FORMULA_METHOD", "{e}");
    let _ = Value::Null;
}
