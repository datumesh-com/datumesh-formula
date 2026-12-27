//! A value is of its function's type (SPEC 8.1, the last paragraph; provisional, the class layer; REPORT-a-value-of-the-
//! wrong-type-and-a-closed-list.md part 1). A stored value whose `type` is not the declared return type of its function,
//! recorded before the rule or received from elsewhere, is never evaluated with: the evaluation fails with
//! `E_RETURN_TYPE`, and never compares, orders or adds it. Values of two types are never equal. The fault found: a number
//! recorded in a method that returns a word made `if word() = "zzz"` TRUE for every word (`cmp_v` answers Equal across
//! types). Written before the code. In-memory worlds (`links_world::docs_world`), the wrong value recorded as the latest
//! version of a cell, so the right ones stay beside it.
//!
//! Where the type pairs stand: **no silent widening.** The spec has none: the declared type is `signature.returns` (or its
//! `type` member) and a value of any other type is wrong, so integer against number, year against month and date against
//! instant are each wrong in both directions (six pairs below). That is the reading of the text, not a decision of mine;
//! if the owner wants `integer` accepted for `number` the first two pairs are the ones to drop.
//!
//! Names are provisional. Not tested here: the recording side (http and local tests of this round).

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use links_world::*;

const TX2: &str = "2026-03-01T00:00:00.000000Z";
const NET_R: &str = r#"books.example.org/row_net(company: "acme", row: *)"#;
const NET_1: &str = r#"books.example.org/row_net(company: "acme", row: "r1")"#;
const PLAIN_1: &str = r#"books.example.org/row_plain(company: "acme", row: "r1")"#;
const ROW: [(&str, &str); 2] = [("company", "acme"), ("row", "r1")];

fn wrong(w: &mut W, f: &str, ty: &str, val: &str) {
    let k: Vec<(&str, &str, &str)> = ROW.iter().map(|(a, v)| (*a, "string", *v)).collect();
    w.put(&format!("books.example.org/{f}"), &k, ty, val, TX2);
}

/// The evaluation of `src` must fail with `E_RETURN_TYPE`: never a value.
fn fails(w: &W, src: &str, ret: &str) {
    match w.eval(src, ret) {
        Ok(r) => panic!("{src}: evaluated to {} (it met a value of the wrong type)", value_text(&r)),
        Err(c) => assert_eq!(c, "E_RETURN_TYPE", "{src}"),
    }
}

fn ok(w: &W, src: &str, ret: &str) -> String {
    value_text(&w.eval(src, ret).unwrap_or_else(|c| panic!("{src}: {c}")))
}

// ---- the fault itself ---------------------------------------------------------------------------------------------------

/// A number in a method that returns a word, and a yes/no: `= "zzz"` and `= "vat_control"` are not true, they fail.
#[test]
fn a_number_or_a_boolean_in_a_word_method_never_equals_a_word() {
    for (ty, val) in [("number", "1"), ("boolean", "true")] {
        let mut w = docs_world();
        wrong(&mut w, "row_plain", ty, val);
        for word in ["zzz", "vat_control", "1", "true"] {
            fails(&w, &format!(r#"if {PLAIN_1} = "{word}" then 1 else 0"#), ONE);
            fails(&w, &format!(r#"if {PLAIN_1} <> "{word}" then 1 else 0"#), ONE);
        }
    }
}

// ---- where the wrong value is met ---------------------------------------------------------------------------------------

#[test]
fn read_as_a_single_cell() {
    let mut w = docs_world();
    wrong(&mut w, "row_net", "string", "oops");
    fails(&w, NET_1, EUR);
    // the other cells of the function are untouched
    assert_eq!(ok(&w, r#"books.example.org/row_net(company: "acme", row: "r2")"#, EUR), "200");
}

#[test]
fn read_in_a_slice() {
    let mut w = docs_world();
    wrong(&mut w, "row_net", "string", "oops");
    for src in [format!("sum({NET_R})"), format!("count({NET_R})"), format!("max({NET_R})")] {
        fails(&w, &src, if src.starts_with("count") { COUNT } else { EUR });
    }
}

#[test]
fn compared_ordered_added_counted() {
    let mut w = docs_world();
    wrong(&mut w, "row_net", "string", "oops");
    fails(&w, &format!("{NET_1} = 100 EUR"), BOOL);
    fails(&w, &format!("{NET_1} < 500 EUR"), BOOL);
    fails(&w, &format!("{NET_1} > 5 EUR"), BOOL);
    fails(&w, &format!("{NET_1} + 1 EUR"), EUR);
    fails(&w, &format!("{NET_1} * 2"), EUR);
    fails(&w, &format!("count(filter({NET_R}, v -> v < 150 EUR))"), COUNT);
}

/// A word that is a key of another read: the recorded word is a number.
#[test]
fn as_a_lookup_key() {
    let mut w = docs_world();
    wrong(&mut w, "row_plain", "number", "1");
    fails(&w, &format!(r#"books.example.org/row_net(company: "acme", row: {PLAIN_1})"#), EUR);
}

/// A recorded link whose value is a number, followed by `follow`.
#[test]
fn through_via() {
    let mut w = docs_world();
    wrong(&mut w, "row_doc", "number", "1");
    let link = r#"books.example.org/row_doc(company: "acme", row: *)"#;
    let target = r#"books.example.org/doc_date(company: "acme", document: *)"#;
    fails(&w, &format!(r#"at(follow({link}, {target}), "r1")"#), DATE);
    // and the target's value
    let mut w = docs_world();
    w.put(
        "books.example.org/doc_date",
        &[("company", "string", "acme"), ("document", "string", "d1")],
        "string",
        "yesterday",
        TX2,
    );
    fails(&w, &format!("count(follow({link}, {target}))"), COUNT);
}

/// A `by` slice whose value is of another type than its function declares, in `group`.
#[test]
fn through_group() {
    let mut w = docs_world();
    let ck = ("company", KEY_S);
    w.stored("books.example.org/row_day", &[ck, ("row", KEY_S)], DATE);
    for (r, _) in NET {
        w.put_s("books.example.org/row_day", &[("company", COMPANY), ("row", r)], "date", "2025-01-01");
    }
    let src = format!(r#"at(group({NET_R}, books.example.org/row_day(company: "acme", row: *), sum), 2025-01-01)"#);
    assert_eq!(ok(&w, &src, EUR), "1500", "right types: unchanged");
    wrong(&mut w, "row_day", "string", "2025-01-01");
    fails(&w, &src, EUR);
}

/// A value recorded with its declared type is evaluated as before.
#[test]
fn right_types_are_unchanged() {
    let w = docs_world();
    assert_eq!(ok(&w, &format!("sum({NET_R})"), EUR), "1500");
    assert_eq!(ok(&w, &format!("if {NET_1} = 100 EUR then 1 else 0"), ONE), "1");
    assert_eq!(ok(&w, &format!("{NET_1} + 1 EUR"), EUR), "101");
}

// ---- the type pairs -------------------------------------------------------------------------------------------------------

/// (declared return, a value of that type, another type, a value of it). No silent widening: each pair is wrong both ways.
fn pairs() -> Vec<(&'static str, &'static str, &'static str, &'static str, &'static str, &'static str)> {
    // (declared JSON, its type name, a value, the other type name, a value of it, the other's JSON)
    vec![
        (r#""integer""#, "integer", "5", "number", "5", ONE),
        (ONE, "number", "5", "integer", "5", r#""integer""#),
        (r#""year""#, "year", "2025", "month", "2025-03", r#""month""#),
        (r#""month""#, "month", "2025-03", "year", "2025", r#""year""#),
        (DATE, "date", "2025-01-01", "instant", "2025-01-01T00:00:00.000000Z", r#""instant""#),
        (r#""instant""#, "instant", "2025-01-01T00:00:00.000000Z", "date", "2025-01-01", DATE),
    ]
}

#[test]
fn declared_and_given_types_must_be_the_same_in_every_pair_both_ways() {
    for (declared, ty, val, other_ty, other_val, _) in pairs() {
        let mut w = W::new();
        w.stored("books.example.org/p/f", &[("k", KEY_S)], declared);
        w.put_s("books.example.org/p/f", &[("k", "right")], ty, val);
        w.put_s("books.example.org/p/f", &[("k", "wrong")], other_ty, other_val);
        let right = w.eval(r#"books.example.org/p/f(k: "right")"#, declared);
        assert!(right.is_ok(), "{ty}: the declared type reads: {:?}", right.err());
        match w.eval(r#"books.example.org/p/f(k: "wrong")"#, declared) {
            Ok(r) => panic!("declared {ty}, recorded {other_ty}: evaluated to {} (silent widening)", value_text(&r)),
            Err(c) => assert_eq!(c, "E_RETURN_TYPE", "declared {ty}, recorded {other_ty}"),
        }
        // in a slice too
        match w.eval("count(books.example.org/p/f(k: *))", COUNT) {
            Ok(r) => panic!("declared {ty}, recorded {other_ty}: counted {}", value_text(&r)),
            Err(c) => assert_eq!(c, "E_RETURN_TYPE"),
        }
    }
}
