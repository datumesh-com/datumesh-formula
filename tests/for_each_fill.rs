//! What define fills in (DESIGN-object-lists-and-slices.md 4.3 and test block C; SPEC 15.13 "Slices over a class's
//! objects", provisional): a read of `N/m` that would be `E_FORMULA_UNBOUNDED` for an open or ranged class key, where `N`
//! has `extent.objects_from` and `m` takes all the class keys, becomes `for_each(N/m(..), N/x(..), ..)`, one list per name in `objects_from`,
//! in that order, with the same key arguments. Written before the code; in-memory worlds (`for_each_world`).
//!
//! Agreed since the design: no fill inside the target of `follow` or `has_value` (a computed target stays
//! `E_FORMULA_UNBOUNDED`); the fill happens in the link of `follow` and anywhere else a read may stand.
//! Stricter readings where the design is open: (1) a read inside the first argument of an `for_each` is never filled (the
//! author wrote the list); (2) a read inside a lambda is not a cell read and is not touched; (3) the fill of a read whose
//! method is not the class's (an extension function of the same shape) does not happen: `N` is bound to a class whose
//! method `m` is that function, by hash.
//! Existing hashes: every formula vector keeps its body and hash (`existing_formula_vectors_are_unchanged`).

mod common;
#[path = "for_each_world/mod.rs"]
mod for_each_world;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_core::json::{self, Value};
use datumesh_formula::definition::{define_method_in_draft, define_subclasses, ClassDraft, SubclassSpec};
use datumesh_formula::{check_descriptor, define};
use for_each_world::*;
use links_world::*;

const FILLED: &str = "sum(for_each(books.example.org/row/total(row: *), books.example.org/row/net(row: *)))\n";

fn body(w: &W, src: &str, args: &[(&str, &str)]) -> String {
    w.body_of(src, args, ONE).0
}

fn ok(w: &W, src: &str) -> String {
    value_text(&w.eval(src, ONE).unwrap_or_else(|c| panic!("{src}: {c}")))
}

// ---- 14. the fill, and the same hash as the body written out ---------------------------------------------------------------

#[test]
fn a_read_over_a_class_key_is_filled_with_the_list() {
    let w = books();
    let (b, inputs) = w.body_of("sum(books.example.org/row/total(row: *))", &[], ONE);
    assert_eq!(b, FILLED);
    assert!(inputs.contains(&"books.example.org/row/net".to_string()), "the list method is declared: {inputs:?}");
    // the body written out is the same body (so the same function hash), and means the same
    let (written, _) = w.body_of(FILLED.trim_end(), &[], ONE);
    assert_eq!(written, b);
    assert_eq!(ok(&w, "sum(books.example.org/row/total(row: *))"), "1200");
    assert_eq!(ok(&w, FILLED.trim_end()), "1200");
}

// ---- 15. bound keys, ranges, two methods, an inherited list method, an alias ---------------------------------------------------

#[test]
fn bound_keys_and_ranges_are_copied_to_the_lists() {
    let w = books();
    let src = "sum(books.example.org/entry/balance(as_at: as_at, company: company, number: *))";
    let args = [("company", KEY_S), ("as_at", r#"{"type":"date","valid":false,"view":true}"#)];
    assert_eq!(
        body(&w, src, &args),
        "sum(for_each(books.example.org/entry/balance(as_at: as_at, company: company, number: *), books.example.org/entry/name(company: company, number: *)))\n"
    );
    // a range over a number key is enumerable (15.13): accepted today, so it is not filled
    let ranged = "sum(books.example.org/entry/balance(as_at: as_at, company: company, number: [1..2]))";
    assert_eq!(body(&w, ranged, &args), format!("{ranged}\n"));
    // evaluated: numbers 1 and 2 of acme, balance = name * 2 = 10 + 12
    let r = w
        .eval_with(ranged, &args, &[("company", "string", "acme"), ("as_at", "date", "2025-06-30")], ONE, ASOF, None)
        .unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "22");
    // a range over a STRING key is not enumerable: filled, the range copied to the list
    assert_eq!(
        body(&w, r#"sum(books.example.org/row/total(row: ["R1".."R2"]))"#, &[]),
        "sum(for_each(books.example.org/row/total(row: [\"R1\"..\"R2\"]), books.example.org/row/net(row: [\"R1\"..\"R2\"])))\n"
    );
    assert_eq!(ok(&w, r#"sum(books.example.org/row/total(row: ["R1".."R2"]))"#), "600");
}

/// Two methods in `objects_from`: one list each, in the order of `objects_from`.
#[test]
fn two_from_methods_give_two_lists_in_order() {
    let mut w = books();
    // the class row again, with objects_from: [doc_date, net] (a second source of objects)
    let mut c = w.classes[ROW].clone();
    if let Value::Object(m) = &mut c {
        for (k, v) in m.iter_mut() {
            if k == "extent" {
                *v = json::parse(br#"{"objects_from":["doc_date","net"]}"#).unwrap();
            }
        }
    }
    w.classes.insert(ROW.to_string(), c);
    assert_eq!(
        body(&w, "sum(books.example.org/row/total(row: *))", &[]),
        "sum(for_each(books.example.org/row/total(row: *), books.example.org/row/doc_date(row: *), books.example.org/row/net(row: *)))\n"
    );
}

/// A subclass names an inherited method in its `objects_from`: the list is read as the defining class's method (`D/m`, 16.3).
#[test]
fn an_inherited_list_method_is_read_as_the_defining_classes() {
    let mut w = books();
    let sub = "books.example.org/row2";
    w.formula("books.example.org/row2/total2", "books.example.org/row/net(row: row) * 3", &[("row", KEY_S)], ONE);
    let parent_hash = datumesh_core::ClassDescriptor::from_value(&w.classes[ROW]).unwrap().hash();
    let t2 = w.fn_hash("books.example.org/row2/total2");
    w.classes.insert(
        sub.to_string(),
        json::parse(
            format!(
                r#"{{"extent":{{"objects_from":["net"]}},"keys":{{"row":{{"key_normalisation":"none","type":"string"}}}},"methods":{{"total2":"{t2}","net":"{}"}},"order":["row"],"parent":"{parent_hash}","steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
                w.fn_hash("books.example.org/row/net")
            )
            .as_bytes(),
        )
        .unwrap(),
    );
    assert_eq!(
        body(&w, "sum(books.example.org/row2/total2(row: *))", &[]),
        "sum(for_each(books.example.org/row2/total2(row: *), books.example.org/row/net(row: *)))\n"
    );
}

#[test]
fn an_alias_is_resolved_first_and_the_class_found_by_the_full_name() {
    let w = books();
    let mut env = w.env(F, &sig(&[], ONE));
    env.aliases.insert("tot".to_string(), "books.example.org/row/total".to_string());
    let c = define("sum(@tot(row: *))", &env).unwrap_or_else(|e| panic!("{}", e.code.as_str()));
    assert_eq!(c.body, FILLED);
}

// ---- 16. no accepted body changes -----------------------------------------------------------------------------------------------

#[test]
fn accepted_bodies_are_not_changed() {
    let w = books();
    // a stored method (no fill), a read with a bound key, an enumerable range on a plain function
    for src in [
        "sum(books.example.org/row/net(row: *))",
        r#"books.example.org/row/total(row: "R1")"#,
        "sum(books.example.org/dtotal(day: [2025-01-01..2025-01-02], row: \"R1\"))",
    ] {
        let (b, _) = w.body_of(src, &[], ONE);
        assert!(!b.contains("for_each("), "{src}: {b}");
    }
    // a function with an extent: not touched (it was accepted without a list)
    let mut w = books();
    let kn = r#"{"type":"number","unit":"1","valid":false,"extent":{"lo":"1","hi":"3"}}"#;
    w.formula("books.example.org/ext_total", "1 + k", &[("k", kn)], ONE);
    assert_eq!(body(&w, "sum(books.example.org/ext_total(k: *))", &[]), "sum(books.example.org/ext_total(k: *))\n");
}

/// Every formula vector of the spec keeps its body and hash (the existing check, run again here as the pin).
#[test]
fn existing_formula_vectors_are_unchanged() {
    let t = common::check::tally(common::old_vectors_of_kind("formula"), common::check::formula_vector);
    t.report("formula vectors");
    assert!(t.failures.is_empty());
}

// ---- 17. no list, or no class key -----------------------------------------------------------------------------------------------

#[test]
fn without_a_list_it_stays_unbounded_and_says_what_to_do() {
    let mut w = books();
    // the class without `extent.objects_from`
    let mut c = w.classes[ROW].clone();
    if let Value::Object(m) = &mut c {
        m.retain(|(k, _)| k != "extent");
    }
    w.classes.insert(ROW.to_string(), c);
    let env = w.env(F, &sig(&[], ONE));
    let e = define("sum(books.example.org/row/total(row: *))", &env).expect_err("refused");
    assert_eq!(e.code.as_str(), "E_FORMULA_UNBOUNDED");
    assert!(
        e.detail.contains("objects_from") && e.detail.contains("for_each"),
        "the refusal says what to do: {}",
        e.detail
    );
    // an open argument that is no class key: unbounded, as today, with the list in place
    let w = books();
    assert_eq!(
        w.refused("sum(books.example.org/row/total_at(as_at: *, row: \"R1\"))", &[], ONE),
        "E_FORMULA_UNBOUNDED"
    );
}

// ---- 18. the class defined again; a stored body is not filled again -------------------------------------------------------------

#[test]
fn a_stored_body_is_checked_as_it_is_and_means_its_old_list() {
    let mut w = books();
    w.formula("books.example.org/report", "sum(books.example.org/row/total(row: *))", &[], ONE);
    let d = w.funcs["books.example.org/report"].clone();
    assert_eq!(d.get("code").and_then(|c| c.get("body")).and_then(Value::as_str), Some(FILLED));
    // the class now names another list; the stored body still checks, unchanged, and is not filled again
    let mut c = w.classes[ROW].clone();
    if let Value::Object(m) = &mut c {
        for (k, v) in m.iter_mut() {
            if k == "extent" {
                *v = json::parse(br#"{"objects_from":["doc_date"]}"#).unwrap();
            }
        }
    }
    let mut env = w.env("books.example.org/report", &sig(&[], ONE));
    env.classes.insert(ROW, datumesh_core::ClassDescriptor::from_value(&c).unwrap());
    check_descriptor("books.example.org/report", &d, &env).unwrap_or_else(|e| panic!("{}", e.code()));
    let again = define(FILLED.trim_end(), &env).unwrap();
    assert_eq!(again.body, FILLED, "written out, it is its own body");
    // a new definition of the same short text takes the new list
    let fresh = define("sum(books.example.org/row/total(row: *))", &env).unwrap();
    assert_eq!(
        fresh.body,
        "sum(for_each(books.example.org/row/total(row: *), books.example.org/row/doc_date(row: *)))\n"
    );
}

// ---- 19. a method that sums over its own class, in one class file ---------------------------------------------------------------

/// The class being defined has `extent.objects_from` in its draft: a method of it that sums over its own class is filled from the
/// draft (PROVISIONAL: `ClassDraft::from_value` reads an `extent` member, `{"objects_from": [...]}`).
#[test]
fn a_method_summing_over_its_own_class_is_filled_from_the_draft() {
    let class = "calc.example.net/book";
    let key = r#"{"x": {"key_normalisation": "none", "type": "string"}}"#;
    let arg = r#""x": {"type": "string", "valid": false}"#;
    let sig_x = json::parse(
        format!(r#"{{"args": {{{arg}}}, "order": ["x"], "returns": {{"type": "number", "unit": "1"}}}}"#).as_bytes(),
    )
    .unwrap();
    let draft = ClassDraft::from_value(
        &json::parse(
            format!(
                r#"{{"keys": {key}, "order": ["x"], "extent": {{"objects_from": ["net"]}},
                "methods": {{"net": {s}, "total": {s}, "report": {s}}}}}"#,
                s = String::from_utf8(sig_x.to_jcs()).unwrap()
            )
            .as_bytes(),
        )
        .unwrap(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let none =
        datumesh_formula::Env::new("calc.example.net/none", datumesh_formula::Signature::from_value(&sig_x).unwrap());
    let d = define_method_in_draft(
        class,
        &draft,
        &format!("{class}/report"),
        "sum(calc.example.net/book/total(x: *))",
        &sig_x,
        &none,
        "2026-06-01T00:00:00.000000Z",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        d.descriptor.body,
        "sum(for_each(calc.example.net/book/total(x: *), calc.example.net/book/net(x: *)))\n"
    );
}

// ---- the view mark in a filled read --------------------------------------------------------------------------------------------

/// `total_at(row, as_at)` has a view-marked `as_at`: the read leaves it out, the formula's own marked `as_at` is passed (the
/// view fill), and the list is read with the same key arguments only (it has no `as_at`).
#[test]
fn the_view_mark_and_the_fill_work_in_one_read() {
    let w = books();
    let args = [("as_at", r#"{"type":"date","valid":false,"view":true}"#)];
    assert_eq!(
        body(&w, "sum(books.example.org/row/total_at(row: *))", &args),
        "sum(for_each(books.example.org/row/total_at(as_at: as_at, row: *), books.example.org/row/net(row: *)))\n"
    );
    // without a marked `as_at` of the caller the argument is missing, as before
    assert_eq!(w.refused("sum(books.example.org/row/total_at(row: *))", &[], ONE), "E_FORMULA_ARG_MISSING");
}

// ---- follow and group over a filled slice; `follow`'s target is never filled -----------------------------------------------------------

/// `follow` follows the link of each row: the link (a computed method of the class) is filled in the first argument; the
/// target is a stored read.
#[test]
fn follow_over_a_filled_link() {
    let w = books();
    let src = "count(follow(books.example.org/row/doc_of(row: *), books.example.org/doc_date(document: *)))";
    assert_eq!(
        w.body_of(src, &[], COUNT).0,
        "count(follow(for_each(books.example.org/row/doc_of(row: *), books.example.org/row/net(row: *)), books.example.org/doc_date(document: *)))\n"
    );
    assert_eq!(value_text(&w.eval(src, COUNT).unwrap_or_else(|c| panic!("{c}"))), "3");
}

/// A computed target of `follow` or `has_value` is never filled: it stays `E_FORMULA_UNBOUNDED`.
#[test]
fn a_computed_target_of_follow_or_has_value_is_not_filled() {
    let w = books();
    let link = "books.example.org/row_doc(row: *)";
    // the target is a method of a class with a list, but a computed one: refused as before
    assert_eq!(
        w.refused(&format!("count(follow({link}, books.example.org/row/total(row: *)))"), &[], COUNT),
        "E_FORMULA_UNBOUNDED"
    );
    assert_eq!(
        w.refused(
            &format!("count(filter(has_value({link}, books.example.org/row/total(row: *)), b -> b))"),
            &[],
            COUNT
        ),
        "E_FORMULA_UNBOUNDED"
    );
}

/// `group` over a filled slice: the sum of the totals on each date of `doc_date` (a stored `by`, not filled).
#[test]
fn group_over_a_filled_slice() {
    let w = books();
    let src = "at(group(books.example.org/row/total(row: *), books.example.org/row/doc_date(row: *), sum), 2025-01-01)";
    assert_eq!(
        body(&w, src, &[]),
        "at(group(for_each(books.example.org/row/total(row: *), books.example.org/row/net(row: *)), books.example.org/row/doc_date(row: *), sum), 2025-01-01)\n"
    );
    assert_eq!(ok(&w, src), "200");
    // a `by` that is a computed method of the class is filled too; a join of the filled slice with itself is by keys
    let both = "sum(books.example.org/row/total(row: *) - books.example.org/row/total(row: *))";
    assert_eq!(ok(&w, both), "0");
}

// ---- object values and class-typed keys ---------------------------------------------------------------------------------------------

#[test]
fn a_class_with_a_link_key_is_filled_with_object_keys() {
    let w = books();
    assert_eq!(
        body(&w, "sum(books.example.org/line/adj(row: *))", &[]),
        "sum(for_each(books.example.org/line/adj(row: *), books.example.org/line/amount(row: *)))\n"
    );
    assert_eq!(ok(&w, "sum(books.example.org/line/adj(row: *))"), "32", "11 + 21: the list's keys are object keys");
}

/// A yes/no method in `objects_from` counts every cell that has a value, false included.
#[test]
fn a_boolean_list_method_counts_false() {
    let w = books();
    assert_eq!(ok(&w, "sum(books.example.org/flagged/val(k: *))"), "3");
    // when the list is read as a list, `b` is there with its false
    assert_eq!(value_text(&w.eval("count(books.example.org/flagged/ok(k: *))", COUNT).unwrap()), "3");
}

// ---- a method rebuilt for a subclass --------------------------------------------------------------------------------------------------

/// A method of the parent that sums over its own class and reads its own `net`: rebuilt for a subclass that overrides `net`,
/// the read of the own object is replaced and the slice and its list (reads of other objects, with `*`) are not.
#[test]
fn a_rebuilt_method_keeps_its_for_each_and_replaces_only_the_own_object_read() {
    let mut w = books();
    w.formula(
        "books.example.org/row/report",
        "books.example.org/row/net(row: row) + sum(books.example.org/row/total(row: *))",
        &[("row", KEY_S)],
        ONE,
    );
    let sig_row =
        json::parse(format!(r#"{{"args": {{"row": {KEY_S}}}, "order": ["row"], "returns": {ONE}}}"#).as_bytes())
            .unwrap();
    // the parent's class holds `report`
    let mut c = w.classes[ROW].clone();
    if let Value::Object(m) = &mut c {
        for (k, v) in m.iter_mut() {
            if k == "methods" {
                if let Value::Object(ms) = v {
                    ms.push(("report".into(), Value::String(w.fn_hash("books.example.org/row/report"))));
                    ms.sort_by(|a, b| a.0.cmp(&b.0));
                }
            }
        }
    }
    let parent = datumesh_core::ClassDescriptor::from_value(&c).unwrap();
    w.classes.insert(ROW.to_string(), c);
    let s = "books.example.org/srow";
    let draft = ClassDraft::from_value(
        &json::parse(
            format!(
                r#"{{"keys": {{"row": {{"key_normalisation": "none", "type": "string"}}}}, "order": ["row"], "parent": "{}",
                "methods": {{"net": {}}}}}"#,
                parent.hash(),
                String::from_utf8(sig_row.to_jcs()).unwrap()
            )
            .as_bytes(),
        )
        .unwrap(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let env = w.env(F, &sig(&[], ONE));
    let formulas = vec![("net".to_string(), "1010".to_string(), sig_row.clone())];
    let out = define_subclasses(
        &[SubclassSpec { class: s, draft: &draft, formulas: &formulas }],
        &env,
        "2026-06-01T00:00:00.000000Z",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let built = out[0].functions.iter().find(|b| b.method == "report").expect("report is rebuilt");
    let b = &built.definition.descriptor.body;
    assert!(b.starts_with("books.example.org/srow/net(row: row) + sum(for_each("), "{b}");
    assert!(
        b.contains("books.example.org/row/total(row: *)") && b.contains("books.example.org/row/net(row: *)"),
        "the slice and its list are the parent's: {b}"
    );
    // and `extent.objects_from` is not inherited: the subclass's class descriptor has none
    assert!(!String::from_utf8(out[0].descriptor.canonical()).unwrap().contains("\"objects_from\""));
}
