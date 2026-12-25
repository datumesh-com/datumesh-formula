//! An object as a value (SPEC 16.3 "An object as a value", provisional; the accounting pack's question 9). Where a
//! string that names an object is expected, a body may write `this` or `N(k1, k2)` with any expressions as keys; its
//! value is the object's key encoding (16.5), each key checked as a read's key is (`E_FORMULA_KEY`). Allowed: operand
//! of `=`/`!=`, a class-typed argument or key, an `if` branch, a `let` value, what a body returns when the return
//! declares its class; elsewhere `E_FORMULA_METHOD`. A comparison with links of other classes only is `E_FORMULA_JOIN`.
//! AST node `object` (`class`, `keys`); it reads no cell and costs its nodes.
//!
//! Today `this` as a value is `E_FORMULA_METHOD`/`E_FORMULA_RESERVED`, so the accepting tests fail for that reason.
//! Guesses, to drop if wrong: the exact fuel numbers are only compared with each other; the node's JCS is only checked
//! to contain `"node":"object"`; a computed key that is not canonical is read as the fault `E_FORMULA_KEY`.
//! Not built here: a nested object key is checked at define only (its encoding is not pinned).
//!
//! Names are provisional.

mod common;
#[path = "join_world/mod.rs"]
mod join_world;

use datumesh_formula::define;
use join_world::*;

const CP: &str = "books.example.org/cp";
const ZZ: &str = "books.example.org/zz";
const CN: &str = "books.example.org/cn";
const RF: &str = "books.example.org/rf";
const QUOTED: &str = r#"Fennimore "Quick Cuts" Barbers"#;

fn two_keys() -> [(&'static str, &'static str); 2] {
    [("company", KEY_S), ("name", KEY_S)]
}

fn add_class(w: &mut W, name: &str, keys: &[(&str, &str)], kdecl: &[String]) {
    let f = format!("{name}/label");
    w.stored(&f, keys, TEXT);
    let order: Vec<String> = keys.iter().map(|(k, _)| jstr(k)).collect();
    let kd: Vec<String> = keys.iter().zip(kdecl).map(|((k, _), d)| format!("{}:{d}", jstr(k))).collect();
    let d = format!(
        r#"{{"keys":{{{}}},"methods":{{"label":"{}"}},"order":[{}],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
        kd.join(","),
        w.fn_hash(&f),
        order.join(",")
    );
    w.classes.insert(name.to_string(), parse(&d));
}

fn enc(name: &str) -> String {
    format!(r#"{CP}(company:"acme",name:"{}")"#, name.replace('"', "\"\""))
}

fn world() -> W {
    let mut w = W::new();
    let none = r#"{"type":"string","key_normalisation":"none"}"#.to_string();
    add_class(&mut w, CP, &two_keys(), &[none.clone(), none.clone()]);
    add_class(&mut w, ZZ, &[("k", KEY_S)], &[none.clone()]);
    add_class(
        &mut w,
        CN,
        &[("code", r#"{"type":"string","valid":false,"key_normalisation":"upper_ascii"}"#)],
        &[r#"{"type":"string","key_normalisation":"upper_ascii"}"#.to_string()],
    );
    let lcp = format!(r#"{{"type":"string","classes":["{CP}"],"valid":false}}"#);
    add_class(&mut w, RF, &[("target", &lcp)], &[format!(r#"{{"class":"{CP}"}}"#)]);
    w.stored("books.example.org/row_customer", &[("company", KEY_S), ("row", KEY_S)], &classed(&[CP]));
    w.stored("books.example.org/row_other", &[("company", KEY_S), ("row", KEY_S)], &classed(&[ZZ]));
    w.stored("books.example.org/row_mixed", &[("company", KEY_S), ("row", KEY_S)], &classed(&[CP, ZZ]));
    w.stored("books.example.org/cp_info", &[("owner", &lcp)], ONE);
    for n in [QUOTED, "Bob", "محمد، [x] (y), \"z\""] {
        for (r, name) in [("r1", n), ("r2", n), ("r3", "Other")] {
            w.put_s(
                &format!("books.example.org/row_customer"),
                &[("company", "acme"), ("row", &format!("{r}{}", n.len()))],
                "string",
                &enc(name),
            );
        }
        w.put_s("books.example.org/cp_info", &[("owner", &enc(n))], "number", "7");
    }
    w.put_s("books.example.org/row_other", &[("company", "acme"), ("row", "r1")], "string", &format!(r#"{ZZ}(k:"k")"#));
    w
}

/// `src` as a method of `cp` with its two keys as arguments, `returns` a JSON type; evaluated for `name`.
fn meth(w: &W, src: &str, returns: &str, name: &str) -> Result<datumesh_formula::memory::VectorResult, String> {
    let s = sig(&two_keys(), returns);
    let mut env = w.env(F, &s);
    env.method_of = Some(CP.to_string());
    let c = define(src, &env).map_err(|e| format!("{}: {}", e.code.as_str(), e.detail))?;
    let mut w2 = w.clone();
    let inputs: Vec<String> = c.inputs.iter().map(|i| jstr(i)).collect();
    let d = format!(
        r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[{}],"signature":{s}}}"#,
        jstr(&c.body),
        inputs.join(",")
    );
    w2.funcs.insert(F.to_string(), parse(&d));
    w2.run(F, &[("company", "string", "acme"), ("name", "string", name)], ASOF, None)
}

fn body(w: &W, src: &str, returns: &str) -> datumesh_formula::Compiled {
    let s = sig(&two_keys(), returns);
    let mut env = w.env(F, &s);
    env.method_of = Some(CP.to_string());
    define(src, &env).unwrap_or_else(|e| panic!("{src}: {}: {}", e.code.as_str(), e.detail))
}

fn code(w: &W, src: &str, returns: &str) -> String {
    let s = sig(&two_keys(), returns);
    let mut env = w.env(F, &s);
    env.method_of = Some(CP.to_string());
    match define(src, &env) {
        Ok(c) => panic!("{src}: accepted as {:?}", c.body),
        Err(e) => e.code.as_str().to_string(),
    }
}

const HITS: &str = r#"count(filter(books.example.org/row_customer(company: company, row: *), c -> c = this))"#;

#[test]
fn c_equals_this_finds_the_rows_that_point_here() {
    let w = world();
    let r = meth(&w, HITS, COUNT, QUOTED).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(value_text(&r), "2");
    assert_eq!(value_text(&meth(&w, HITS, COUNT, "Other").unwrap()), "3");
}

#[test]
fn keys_with_quotes_commas_brackets_and_arabic_letters() {
    let w = world();
    for n in [QUOTED, "محمد، [x] (y), \"z\"", "a,b", "]x[", "(p)"] {
        let r = meth(&w, HITS, COUNT, n).unwrap_or_else(|e| panic!("{n}: {e}"));
        let want = if n.len() == QUOTED.len() || n.starts_with("محمد") { "2" } else { "0" };
        assert_eq!(value_text(&r), want, "{n}");
    }
    // The value is the encoding of 16.5, the quotes doubled.
    let r = meth(&w, "this", &classed(&[CP]), QUOTED).unwrap();
    assert_eq!(value_text(&r), enc(QUOTED));
}

#[test]
fn n_of_keys_with_variables_and_expressions() {
    let w = world();
    let want = |src: &str| value_text(&meth(&w, src, &classed(&[CP]), QUOTED).unwrap_or_else(|e| panic!("{src}: {e}")));
    let this = want("this");
    assert_eq!(want("books.example.org/cp(company, name)"), this);
    assert_eq!(want("books.example.org/cp(company: company, name: name)"), this);
    assert_eq!(want(r#"books.example.org/cp(company & "", name & "")"#), this);
    assert_eq!(want(r#"books.example.org/cp(company: "acme", name: name)"#), this);
    // A key that is itself an object: checked at define.
    body(&w, "books.example.org/rf(this)", &classed(&[RF]));
    body(&w, "books.example.org/rf(target: books.example.org/cp(company, name))", &classed(&[RF]));
}

#[test]
fn a_key_not_canonical_under_its_rule_is_a_fault() {
    let w = world();
    let s = sig(&[("code", KEY_S)], &classed(&[CN]));
    let env = w.env(F, &s);
    // A literal is refused at define as a read's is; a computed one is a fault when evaluated.
    assert_eq!(
        define(r#"books.example.org/cn("abc")"#, &env).err().map(|e| e.code.as_str().to_string()),
        Some("E_FORMULA_KEY".to_string())
    );
    let c = define("books.example.org/cn(code)", &env).unwrap_or_else(|e| panic!("{}", e.code.as_str()));
    let mut w2 = w.clone();
    let d = format!(r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[],"signature":{s}}}"#, jstr(&c.body));
    w2.funcs.insert(F.to_string(), parse(&d));
    assert_eq!(w2.run(F, &[("code", "string", "abc")], ASOF, None).err(), Some("E_FORMULA_KEY".to_string()));
    assert_eq!(
        value_text(&w2.run(F, &[("code", "string", "ABC")], ASOF, None).unwrap()),
        format!(r#"{CN}(code:"ABC")"#)
    );
}

#[test]
fn as_a_class_typed_argument_of_a_read_and_as_a_returned_link() {
    let w = world();
    assert_eq!(value_text(&meth(&w, "books.example.org/cp_info(owner: this)", ONE, QUOTED).unwrap()), "7");
    assert_eq!(value_text(&meth(&w, "this", &classed(&[CP]), "Bob").unwrap()), enc("Bob"));
}

#[test]
fn in_if_and_let() {
    let w = world();
    let r = meth(
        &w,
        &format!(
            "let me = this in count(filter(books.example.org/row_customer(company: company, row: *), c -> c = me))"
        ),
        COUNT,
        QUOTED,
    )
    .unwrap();
    assert_eq!(value_text(&r), "2");
    let r = meth(&w, r#"if name = "Bob" then this else books.example.org/cp(company, "Bob")"#, &classed(&[CP]), QUOTED)
        .unwrap();
    assert_eq!(value_text(&r), enc("Bob"));
    let r = meth(
        &w,
        &format!("count(filter(books.example.org/row_customer(company: company, row: *), c -> c != this))"),
        COUNT,
        QUOTED,
    )
    .unwrap();
    assert_eq!(value_text(&r), "1");
}

#[test]
fn everywhere_else_it_is_a_method_error() {
    let w = world();
    for (src, ret) in [
        (r#"this & "x""#, r#""string""#),
        ("len(this)", ONE),
        ("text(this)", TEXT),
        ("this", TEXT), // a return that does not declare its class
        ("count(filter(books.example.org/row_customer(company: company, row: *), c -> len(this) > 1))", COUNT),
    ] {
        assert_eq!(code(&w, src, ret), "E_FORMULA_METHOD", "{src}");
    }
}

#[test]
fn a_comparison_with_other_classes_only_is_a_join_error() {
    let w = world();
    let other = "count(filter(books.example.org/row_other(company: company, row: *), c -> c = this))";
    assert_eq!(code(&w, other, COUNT), "E_FORMULA_JOIN");
    // A link that may name this class too is fine.
    body(&w, "count(filter(books.example.org/row_mixed(company: company, row: *), c -> c = this))", COUNT);
}

#[test]
fn print_parse_back_the_same_hash_and_this_written_out() {
    let w = world();
    let a = body(&w, HITS, COUNT);
    let b = body(&w, "count(filter(books.example.org/row_customer(company: company, row: *), c -> c = books.example.org/cp(company, name)))", COUNT);
    assert_eq!(a.body, b.body, "this written out is the same body");
    assert_eq!(a.ast.hash(), b.ast.hash());
    assert!(String::from_utf8(a.ast.to_jcs()).unwrap().contains(r#""node":"object""#));
    let again = body(&w, a.body.trim_end(), COUNT);
    assert_eq!(again.body, a.body);
    assert_eq!(again.ast.hash(), a.ast.hash());
    assert_eq!(a.inputs, ["books.example.org/row_customer"], "it reads no cell");
}

#[test]
fn it_reads_nothing_and_costs_its_nodes() {
    let w = world();
    let t = meth(&w, "this", &classed(&[CP]), "Bob").unwrap();
    assert!(lineage(&t).is_empty());
    let n = |src: &str| meth(&w, src, &classed(&[CP]), "Bob").unwrap().fuel_used;
    assert_eq!(n("this"), n("books.example.org/cp(company, name)"));
    // Two more nodes (an operator and a string) in one key.
    assert_eq!(n(r#"books.example.org/cp(company, name & "")"#), n("this") + 2);
}

#[test]
fn every_existing_vector_is_unchanged() {
    let t = common::check::tally(common::vectors_of_kind("formula"), common::check::formula_vector);
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
    let t = common::check::tally(common::vectors_of_kind("formula-eval"), |p, v| {
        common::check::eval_vector("formula-eval", p, v)
    });
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}
