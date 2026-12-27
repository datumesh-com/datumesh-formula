//! The built-in `has_value(link, target)` (SPEC 15.13 "Whether a value is recorded", provisional, the class layer; the
//! accounting pack's question 5). It takes what `follow` takes, with the same rules for the two, and gives for each member
//! of `link` a boolean: whether `target` has a member at the thing it names. Where `follow` is `E_FORMULA_ABSENT` for a
//! member with no target, `has_value` is false. Its lineage is the same two slices, so a receipt proves an absence as it
//! proves a value: by the list in which it is not found.
//!
//! Written from the spec text, before the code, on the model of `follow.rs` (the same worlds, `links_world::docs_world`).
//! The refusals are `follow`'s: the same codes for the same mistakes. Fuel is not specified for `has_value` and not tested.
//!
//! The value of a boolean slice is read through `if ... then 1 else 0` and through counts of the true and false
//! members, since `links_world::value_text` reads lexical values.
//!
//! Names are provisional.

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_formula::canonical_ast;
use links_world::*;

const LINK: &str = r#"books.example.org/row_doc(company: "acme", row: *)"#;
const TARGET: &str = r#"books.example.org/doc_date(company: "acme", document: *)"#;
const MISS: &str = r#"books.example.org/row_doc_miss(company: "acme", row: *)"#;
const PLAIN_LINK: &str = r#"books.example.org/row_plain(company: "acme", row: *)"#;
const PLAIN_TARGET: &str = "books.example.org/doc_date_plain(document: *)";
const NET_R: &str = r#"books.example.org/row_net(company: "acme", row: *)"#;

fn ok(w: &W, src: &str, ret: &str) -> String {
    value_text(&w.eval(src, ret).unwrap_or_else(|c| panic!("{src}: {c}")))
}

fn code_eval(w: &W, src: &str, ret: &str) -> String {
    match w.eval(src, ret) {
        Ok(r) => panic!("{src}: evaluated to {}", value_text(&r)),
        Err(c) => c,
    }
}

/// How many members of `has_value(link, target)` are true, and how many are false.
fn counts(w: &W, link: &str, target: &str) -> (String, String) {
    let t = ok(w, &format!("sum(map(filter(has_value({link}, {target}), ok -> ok), ok -> 1))"), ONE);
    let f = ok(w, &format!("sum(map(filter(has_value({link}, {target}), ok -> not ok), ok -> 1))"), ONE);
    (t, f)
}

/// 1 if `has_value` is true at `row`, 0 if false.
fn at_row(w: &W, link: &str, target: &str, row: &str) -> String {
    ok(w, &format!("if at(has_value({link}, {target}), \"{row}\") then 1 else 0"), ONE)
}

// ---------------------------------------------------------------------------------------------
// Parse, check, print.

#[test]
fn has_value_parses_and_checks_as_a_boolean_with_the_keys_of_the_link() {
    let w = docs_world();
    let src = format!("at(has_value({LINK}, {TARGET}), \"r1\")");
    let (body, inputs) = w.body_of(&src, &[], BOOL);
    assert_eq!(body, format!("{src}\n"));
    assert_eq!(inputs, vec!["books.example.org/doc_date", "books.example.org/row_doc"]);
    // The class-typed link and the plain one both check; a number target gives a boolean too.
    w.body_of(&format!("count(has_value({PLAIN_LINK}, {PLAIN_TARGET}))"), &[], COUNT);
    let mut w2 = docs_world();
    w2.stored("books.example.org/doc_amount", &[("company", KEY_S), ("document", KEY_S)], EUR);
    w2.body_of(
        &format!("count(has_value({LINK}, books.example.org/doc_amount(company: \"acme\", document: *)))"),
        &[],
        COUNT,
    );
}

#[test]
fn labelled_arguments_print_positionally_and_in_either_order() {
    let w = docs_world();
    let want = format!("at(has_value({LINK}, {TARGET}), \"r1\")\n");
    for src in [
        format!("at(has_value(link: {LINK}, target: {TARGET}), \"r1\")"),
        format!("at(has_value(target: {TARGET}, link: {LINK}), \"r1\")"),
        format!("at(has_value({LINK}, target: {TARGET}), \"r1\")"),
        format!("at(HAS_VALUE({LINK}, {TARGET}), \"r1\")"),
    ] {
        assert_eq!(w.body_of(&src, &[], BOOL).0, want, "{src}");
    }
}

#[test]
fn parse_of_print_is_the_ast_without_an_environment() {
    for src in [
        "has_value(a.example.org/l(k: *), a.example.org/t(d: *))",
        "has_value(link: a.example.org/l(k: *), target: a.example.org/t(d: *))",
        "count(filter(has_value(a.example.org/l(company: c, k: *), a.example.org/t(company: *, d: *)), ok -> ok))",
        "has_value(follow(a.example.org/l(k: *), a.example.org/m(d: *)), a.example.org/t(e: *))",
    ] {
        let ast = canonical_ast(src, None).unwrap_or_else(|e| panic!("{src}: {}", e.code.as_str()));
        let printed = ast.body();
        let again = canonical_ast(&printed, None).unwrap_or_else(|e| panic!("{printed:?}: {}", e.code.as_str()));
        assert_eq!(String::from_utf8(again.to_jcs()).unwrap(), String::from_utf8(ast.to_jcs()).unwrap(), "{src}");
        assert_eq!(again.hash(), ast.hash(), "{src}");
        assert_eq!(again.body(), printed, "{src}");
        assert!(String::from_utf8(ast.to_jcs()).unwrap().contains("\"fn\":\"has_value\""), "{src}");
    }
    let a = canonical_ast("has_value(a.example.org/l(k: *), a.example.org/t(d: *))", None).unwrap();
    let b = canonical_ast("has_value(target: a.example.org/t(d: *), link: a.example.org/l(k: *))", None).unwrap();
    assert_eq!(a.hash(), b.hash());
    // It is not `follow`: the hash tells them apart.
    let v = canonical_ast("follow(a.example.org/l(k: *), a.example.org/t(d: *))", None).unwrap();
    assert_ne!(a.hash(), v.hash());
}

// ---------------------------------------------------------------------------------------------
// The values by hand.

#[test]
fn every_member_with_a_target_is_true() {
    let w = docs_world();
    assert_eq!(counts(&w, LINK, TARGET), ("5".to_string(), "0".to_string()));
    for r in ["r1", "r2", "r3", "r4", "r5"] {
        assert_eq!(at_row(&w, LINK, TARGET, r), "1", "{r}");
    }
    // One member for each member of the link.
    assert_eq!(ok(&w, &format!("count(has_value({LINK}, {TARGET}))"), COUNT), "5");
}

#[test]
fn a_member_with_no_target_is_false_where_via_is_absent() {
    let w = docs_world();
    // row_doc_miss: r1 names d1 (dated), r8 names d9 (no date).
    assert_eq!(code_eval(&w, &format!("count(follow({MISS}, {TARGET}))"), COUNT), "E_FORMULA_ABSENT");
    assert_eq!(counts(&w, MISS, TARGET), ("1".to_string(), "1".to_string()));
    assert_eq!(at_row(&w, MISS, TARGET, "r1"), "1");
    assert_eq!(at_row(&w, MISS, TARGET, "r8"), "0");
    assert_eq!(ok(&w, &format!("count(has_value({MISS}, {TARGET}))"), COUNT), "2");
}

#[test]
fn a_plain_string_link_that_names_a_document_with_no_date_is_false() {
    let mut w = docs_world();
    w.put_s("books.example.org/row_plain", &[("company", COMPANY), ("row", "r9")], "string", "zz");
    assert_eq!(counts(&w, PLAIN_LINK, PLAIN_TARGET), ("5".to_string(), "1".to_string()));
    assert_eq!(at_row(&w, PLAIN_LINK, PLAIN_TARGET, "r9"), "0");
    assert_eq!(at_row(&w, PLAIN_LINK, PLAIN_TARGET, "r1"), "1");
}

#[test]
fn a_class_typed_link_that_may_name_two_classes() {
    let w = docs_world();
    let l = r#"books.example.org/row_mixed(company: "acme", row: *)"#;
    assert_eq!(counts(&w, l, TARGET), ("2".to_string(), "0".to_string()));
}

#[test]
fn an_object_of_another_company_has_no_member_where_the_company_is_bound() {
    let w = docs_world();
    // row_doc_x: r7 names the company "other"'s d2. With `company` bound to acme the target has no member for it: false;
    // with both arguments open the member is found, whose date is 2030-01-01.
    let l = r#"books.example.org/row_doc_x(company: "acme", row: *)"#;
    assert_eq!(at_row(&w, l, TARGET, "r7"), "0");
    assert_eq!(at_row(&w, l, TARGET, "r1"), "1");
    let both_open = "books.example.org/doc_date(company: *, document: *)";
    assert_eq!(at_row(&w, l, both_open, "r7"), "1");
    assert_eq!(counts(&w, l, both_open), ("6".to_string(), "0".to_string()));
}

#[test]
fn an_empty_link_gives_an_empty_slice() {
    let w = docs_world();
    let l = r#"books.example.org/row_doc(company: "nobody", row: *)"#;
    assert_eq!(ok(&w, &format!("count(has_value({l}, {TARGET}))"), COUNT), "0");
}

#[test]
fn has_value_joins_with_any_slice_over_the_links_keys_and_leaves_members_out() {
    // The pack's case: the net of the rows that have a document, and of those that have not. r6 names the document d9,
    // which has no date; its net is 50.
    let mut w = docs_world();
    w.put_s("books.example.org/row_net", &[("company", COMPANY), ("row", "r6")], "number", "50");
    w.put_s(
        "books.example.org/row_doc",
        &[("company", COMPANY), ("row", "r6")],
        "string",
        &obj(DOC, COMPANY, "document", "d9"),
    );
    let have = format!("sum({NET_R} * map(filter(has_value({LINK}, {TARGET}), ok -> ok), ok -> 1))");
    let lack = format!("sum({NET_R} * map(filter(has_value({LINK}, {TARGET}), ok -> not ok), ok -> 1))");
    assert_eq!(ok(&w, &have, EUR), "1500");
    assert_eq!(ok(&w, &lack, EUR), "50");
    assert_eq!(ok(&w, &format!("sum({NET_R})"), EUR), "1550");
    // Where `follow` stops the whole list, `has_value` does not.
    assert_eq!(code_eval(&w, &format!("count(follow({LINK}, {TARGET}))"), COUNT), "E_FORMULA_ABSENT");
}

// ---------------------------------------------------------------------------------------------
// Refusals at define time: follow's, for the same mistakes.

#[test]
fn a_computed_target_is_unbounded() {
    let w = docs_world();
    let src = format!("count(has_value({LINK}, books.example.org/doc_due(company: \"acme\", document: *)))");
    assert_eq!(w.refused(&src, &[], COUNT), "E_FORMULA_UNBOUNDED");
}

#[test]
fn a_target_that_is_not_a_read_is_a_placement_error() {
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(has_value({LINK}, 1))"), &[], COUNT), "E_FORMULA_PLACEMENT");
    assert_eq!(w.refused(&format!("count(has_value({LINK}, sum({NET_R})))"), &[], COUNT), "E_FORMULA_PLACEMENT");
    assert_eq!(
        w.refused(
            &format!("count(has_value({LINK}, books.example.org/doc_date(company: \"acme\", document: \"d1\")))"),
            &[],
            COUNT
        ),
        "E_FORMULA_PLACEMENT"
    );
}

#[test]
fn the_keys_of_every_class_must_fit_the_target() {
    let w = docs_world();
    assert_eq!(
        w.refused(&format!("count(has_value({LINK}, books.example.org/doc_kind(document: *, kind: *)))"), &[], COUNT),
        "E_FORMULA_JOIN"
    );
    let l = r#"books.example.org/row_note(company: "acme", row: *)"#;
    assert_eq!(w.refused(&format!("count(has_value({l}, {TARGET}))"), &[], COUNT), "E_FORMULA_JOIN");
    let l = r#"books.example.org/row_rec(company: "acme", row: *)"#;
    assert_eq!(w.refused(&format!("count(has_value({l}, {TARGET}))"), &[], COUNT), "E_FORMULA_JOIN");
    assert_eq!(
        w.refused(
            &format!(
                "count(has_value({LINK}, books.example.org/doc_date_kind(company: \"acme\", document: *, kind: \"x\")))"
            ),
            &[],
            COUNT
        ),
        "E_FORMULA_JOIN"
    );
    w.body_of(&format!("count(has_value({LINK}, books.example.org/doc_date(company: *, document: *)))"), &[], COUNT);
}

#[test]
fn a_plain_string_link_needs_one_string_open_argument() {
    let w = docs_world();
    assert_eq!(
        w.refused(
            &format!("count(has_value({PLAIN_LINK}, books.example.org/doc_date(company: *, document: *)))"),
            &[],
            COUNT
        ),
        "E_FORMULA_JOIN"
    );
    assert_eq!(
        w.refused(
            &format!("count(has_value({PLAIN_LINK}, books.example.org/doc_date_n(company: \"acme\", document: *)))"),
            &[],
            COUNT
        ),
        "E_FORMULA_JOIN"
    );
}

#[test]
fn the_link_is_a_slice_of_strings() {
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(has_value({NET_R}, {TARGET}))"), &[], COUNT), "E_FORMULA_TYPE");
    assert_eq!(w.refused(&format!("count(has_value({TARGET}, {PLAIN_TARGET}))"), &[], COUNT), "E_FORMULA_TYPE");
    assert_eq!(
        w.refused(
            &format!("count(has_value(books.example.org/row_doc(company: \"acme\", row: \"r1\"), {TARGET}))"),
            &[],
            COUNT
        ),
        "E_FORMULA_TYPE"
    );
}

#[test]
fn arity_is_two_and_the_result_is_a_slice() {
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(has_value({LINK}))"), &[], COUNT), "E_FORMULA_ARITY");
    assert_eq!(w.refused(&format!("count(has_value({LINK}, {TARGET}, {TARGET}))"), &[], COUNT), "E_FORMULA_ARITY");
    assert_eq!(w.refused(&format!("has_value({LINK}, {TARGET})"), &[], BOOL), "E_FORMULA_SLICE_VALUE");
}

// ---------------------------------------------------------------------------------------------
// Lineage and time.

#[test]
fn the_lineage_is_the_same_two_slices_as_via_reads() {
    let w = docs_world();
    let r = w.eval(&format!("count(has_value({LINK}, {TARGET}))"), COUNT).unwrap();
    let v = w.eval(&format!("count(follow({LINK}, {TARGET}))"), COUNT).unwrap();
    let c = ("company", Some(("string", COMPANY)));
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/row_doc", &[c, ("row", None)], ASOF),
            w.slice_entry("books.example.org/doc_date", &[c, ("document", None)], ASOF),
        ])
    );
    assert_eq!(lineage(&r), lineage(&v));
}

#[test]
fn an_absence_is_proved_by_the_list_in_which_it_is_not_found() {
    // The target's slice is read whole, so its members hash is that of the members that exist: d9 is not among them.
    let w = docs_world();
    let r = w.eval(&format!("count(has_value({MISS}, {TARGET}))"), COUNT).unwrap();
    let c = ("company", Some(("string", COMPANY)));
    let entry = w.slice_entry("books.example.org/doc_date", &[c, ("document", None)], ASOF);
    assert!(lineage(&r).contains(&entry), "{:?}", lineage(&r));
    // Recording d9's date later changes the entry (the list has one more member) and the answer.
    let mut w2 = docs_world();
    w2.put(
        "books.example.org/doc_date",
        &[("company", "string", COMPANY), ("document", "string", "d9")],
        "date",
        "2025-05-05",
        "2026-03-01T00:00:00.000000Z",
    );
    let r2 = w2.eval(&format!("count(has_value({MISS}, {TARGET}))"), COUNT).unwrap();
    assert!(!lineage(&r2).contains(&entry));
    assert_eq!(counts(&w2, MISS, TARGET), ("2".to_string(), "0".to_string()));
}

#[test]
fn a_value_recorded_later_is_not_there_as_of_an_earlier_time() {
    let mut w = docs_world();
    w.put(
        "books.example.org/doc_date",
        &[("company", "string", COMPANY), ("document", "string", "d9")],
        "date",
        "2025-05-05",
        "2026-03-01T00:00:00.000000Z",
    );
    let src = format!("sum(map(filter(has_value({MISS}, {TARGET}), ok -> ok), ok -> 1))");
    let early = w.eval_at(&src, ONE, "2026-02-15T00:00:00.000000Z", None).unwrap();
    let late = w.eval_at(&src, ONE, "2026-06-01T00:00:00.000000Z", None).unwrap();
    assert_eq!(value_text(&early), "1");
    assert_eq!(value_text(&late), "2");
}

// ---------------------------------------------------------------------------------------------
// Names usable as before where they are not calls.

#[test]
fn has_value_is_still_a_variable_an_argument_and_a_function_name() {
    let w = docs_world();
    assert_eq!(ok(&w, "let has_value = 2 in has_value * 3", ONE), "6");
    assert_eq!(
        w.eval_with("has_value + 1", &[("has_value", KEY_N)], &[("has_value", "number", "4")], ONE, ASOF, None)
            .map(|r| value_text(&r)),
        Ok("5".to_string())
    );
    let mut w = docs_world();
    w.stored("books.example.org/has_value", &[("row", KEY_S)], EUR);
    w.put_s("books.example.org/has_value", &[("row", "r1")], "number", "9");
    assert_eq!(ok(&w, "books.example.org/has_value(row: \"r1\")", EUR), "9");
}

// ---------------------------------------------------------------------------------------------
// The four refusals added for `follow`, the same for `has_value`.

#[test]
fn a_class_with_a_key_the_target_does_not_take_is_a_join_error() {
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(has_value({LINK}, {PLAIN_TARGET}))"), &[], COUNT), "E_FORMULA_JOIN");
}

#[test]
fn a_plain_string_link_onto_a_target_that_declares_classes_is_a_join_error() {
    let mut w = docs_world();
    w.stored(
        "books.example.org/by_object",
        &[("document", r#"{"type":"string","classes":["books.example.org/doc"],"valid":false}"#)],
        DATE,
    );
    assert_eq!(
        w.refused(&format!("count(has_value({PLAIN_LINK}, books.example.org/by_object(document: *)))"), &[], COUNT),
        "E_FORMULA_JOIN"
    );
}

#[test]
fn a_class_typed_link_behind_map_or_if_is_refused_at_define_and_a_let_works() {
    let w = docs_world();
    for src in [
        format!("count(has_value(map({LINK}, x -> x), {TARGET}))"),
        format!("count(has_value(if 1 = 1 then {LINK} else {LINK}, {TARGET}))"),
    ] {
        assert_eq!(w.refused(&src, &[], COUNT), "E_FORMULA_JOIN", "{src}");
    }
    assert_eq!(ok(&w, &format!("let l = {LINK} in count(filter(has_value(l, {TARGET}), ok -> ok))"), COUNT), "5");
}

#[test]
fn a_refused_form_bound_as_a_stored_body_is_false_at_evaluation() {
    // Bound without `define`: its members have no target, so `has_value` is false for each, with no define-time code.
    let mut w = docs_world();
    w.stored(
        "books.example.org/by_object",
        &[("document", r#"{"type":"string","classes":["books.example.org/doc"],"valid":false}"#)],
        DATE,
    );
    let body =
        jstr(&format!("count(filter(has_value({PLAIN_LINK}, books.example.org/by_object(document: *)), ok -> ok))\n"));
    let d = format!(
        r#"{{"code":{{"body":{body},"lang":"formula"}},"inputs":["books.example.org/by_object","books.example.org/row_plain"],"signature":{}}}"#,
        sig(&[], COUNT)
    );
    w.funcs.insert("books.example.org/raw_has_value".to_string(), parse(&d));
    assert_eq!(value_text(&w.run("books.example.org/raw_has_value", &[], ASOF, None).unwrap()), "0");
}
