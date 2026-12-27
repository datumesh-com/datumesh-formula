//! The built-in `follow(link, target)` (SPEC 15.7 and 15.13 "Following a recorded link", provisional, the class
//! layer): a slice with the keys of `link`, each value that of `target` at the thing the member names. Written
//! before the code, from the spec text on the branch (the design has no section for `follow`; its test block F is
//! for `group`).
//!
//! In-memory worlds (`links_world::docs_world`, see its table): a plain string link, a class-typed link of one
//! class and of two, two keys with one bound to the same company and a row naming another company's document,
//! `filter` and `map` over the result, the composite
//! `sum(net * map(filter(follow(...), d -> d <= as_at), d -> 1))`, a computed target (refused), `follow` over `follow`,
//! the lineage, the fuel, a corrected date between two reads, names as before. The engine runs (the receipt
//! checked from scratch, what-if) are in `links_engine.rs`.
//!
//! Names are provisional.

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_formula::canonical_ast;
use links_world::*;

const LINK: &str = r#"books.example.org/row_doc(company: "acme", row: *)"#;
const TARGET: &str = r#"books.example.org/doc_date(company: "acme", document: *)"#;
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

// ---------------------------------------------------------------------------------------------
// The builder itself, on built-ins that exist today (these pass before `follow` is built).

#[test]
fn the_documents_world_evaluates_and_a_computed_method_is_defined() {
    let w = docs_world();
    assert_eq!(ok(&w, &format!("sum({NET_R})"), EUR), "1500");
    assert_eq!(ok(&w, r#"books.example.org/doc_due(company: "acme", document: "d1")"#, DATE), "2025-02-14");
    // The link function's value is the key encoding of an object (16.5).
    assert_eq!(
        ok(&w, r#"books.example.org/row_doc(company: "acme", row: "r1")"#, &classed(&[DOC])),
        r#"books.example.org/doc(company:"acme",document:"d1")"#
    );
}

// ---------------------------------------------------------------------------------------------
// Parse, check, print.

#[test]
fn follow_parses_and_checks_with_the_type_and_unit_of_target() {
    let w = docs_world();
    let src = format!("at(follow({LINK}, {TARGET}), \"r1\")");
    let (body, inputs) = w.body_of(&src, &[], DATE);
    assert_eq!(body, format!("{src}\n"));
    assert_eq!(inputs, vec!["books.example.org/doc_date", "books.example.org/row_doc"]);
    // A number target keeps its unit: the amount of a document.
    let mut w2 = docs_world();
    w2.stored("books.example.org/doc_amount", &[("company", KEY_S), ("document", KEY_S)], EUR);
    w2.body_of(&format!("sum(follow({LINK}, books.example.org/doc_amount(company: \"acme\", document: *)))"), &[], EUR);
    // The class-typed link and the plain one both check.
    w.body_of(&format!("count(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), &[], COUNT);
}

#[test]
fn labelled_arguments_print_positionally_and_in_either_order() {
    let w = docs_world();
    let want = format!("at(follow({LINK}, {TARGET}), \"r1\")\n");
    for src in [
        format!("at(follow(link: {LINK}, target: {TARGET}), \"r1\")"),
        format!("at(follow(target: {TARGET}, link: {LINK}), \"r1\")"),
        format!("at(follow({LINK}, target: {TARGET}), \"r1\")"),
    ] {
        assert_eq!(w.body_of(&src, &[], DATE).0, want, "{src}");
    }
    assert_eq!(w.body_of(&format!("at(FOLLOW({LINK}, {TARGET}), \"r1\")"), &[], DATE).0, want);
}

#[test]
fn parse_of_print_is_the_ast_without_an_environment() {
    for src in [
        "follow(a.example.org/l(k: *), a.example.org/t(d: *))",
        "follow(link: a.example.org/l(k: *), target: a.example.org/t(d: *))",
        "follow(a.example.org/l(company: c, k: *), a.example.org/t(company: *, d: *))",
        "follow(follow(a.example.org/l(k: *), a.example.org/m(d: *)), a.example.org/t(e: *))",
        "sum(net * map(filter(follow(a.example.org/l(k: *), a.example.org/t(d: *)), d -> d <= as_at), d -> 1))",
        "count(follow(a.example.org/l(k: *), a.example.org/t(d: [2025-01-01..2025-12-31])))",
        "group(follow(a.example.org/l(k: *), a.example.org/t(d: *)), a.example.org/g(k: *), count)",
    ] {
        let ast = canonical_ast(src, None).unwrap_or_else(|e| panic!("{src}: {}", e.code.as_str()));
        let printed = ast.body();
        let again = canonical_ast(&printed, None).unwrap_or_else(|e| panic!("{printed:?}: {}", e.code.as_str()));
        assert_eq!(String::from_utf8(again.to_jcs()).unwrap(), String::from_utf8(ast.to_jcs()).unwrap(), "{src}");
        assert_eq!(again.hash(), ast.hash(), "{src}");
        assert_eq!(again.body(), printed, "{src}");
        assert!(String::from_utf8(ast.to_jcs()).unwrap().contains("\"fn\":\"follow\""), "{src}");
    }
    let a = canonical_ast("follow(a.example.org/l(k: *), a.example.org/t(d: *))", None).unwrap();
    let b = canonical_ast("follow(target: a.example.org/t(d: *), link: a.example.org/l(k: *))", None).unwrap();
    assert_eq!(a.hash(), b.hash());
}

// ---------------------------------------------------------------------------------------------
// The values by hand.

#[test]
fn a_plain_string_link() {
    let w = docs_world();
    // row_plain names the document by its number; doc_date_plain has one open argument, a string.
    for (r, d) in
        [("r1", "2025-01-15"), ("r2", "2025-02-15"), ("r3", "2025-02-15"), ("r4", "2025-03-15"), ("r5", "2025-01-15")]
    {
        assert_eq!(ok(&w, &format!("at(follow({PLAIN_LINK}, {PLAIN_TARGET}), \"{r}\")"), DATE), d, "{r}");
    }
    // The result has the keys of the link: one member for each of its members.
    assert_eq!(ok(&w, &format!("count(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), COUNT), "5");
    assert_eq!(ok(&w, &format!("max(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), DATE), "2025-03-15");
    assert_eq!(ok(&w, &format!("min(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), DATE), "2025-01-15");
}

#[test]
fn a_class_typed_link_of_one_class() {
    let w = docs_world();
    for (r, d) in
        [("r1", "2025-01-15"), ("r2", "2025-02-15"), ("r3", "2025-02-15"), ("r4", "2025-03-15"), ("r5", "2025-01-15")]
    {
        assert_eq!(ok(&w, &format!("at(follow({LINK}, {TARGET}), \"{r}\")"), DATE), d, "{r}");
    }
    assert_eq!(ok(&w, &format!("last(follow({LINK}, {TARGET}))"), DATE), "2025-01-15", "the last key is r5");
    assert_eq!(ok(&w, &format!("first(follow({LINK}, {TARGET}))"), DATE), "2025-01-15", "the first key is r1");
    assert_eq!(ok(&w, &format!("max(follow({LINK}, {TARGET}))"), DATE), "2025-03-15");
    // The result joins with any slice over the link's keys (here the rows): the amounts of the rows dated after 2025-02-01.
    assert_eq!(
        ok(&w, &format!("sum({NET_R} * map(filter(follow({LINK}, {TARGET}), d -> d > 2025-02-01), d -> 1))"), EUR),
        "900"
    );
}

#[test]
fn a_class_typed_link_that_may_name_two_classes() {
    // r1 names the document d1, r2 the invoice i1; both have the keys company and document, and the target
    // reads both by them.
    let w = docs_world();
    let l = r#"books.example.org/row_mixed(company: "acme", row: *)"#;
    assert_eq!(ok(&w, &format!("at(follow({l}, {TARGET}), \"r1\")"), DATE), "2025-01-15");
    assert_eq!(ok(&w, &format!("at(follow({l}, {TARGET}), \"r2\")"), DATE), "2025-04-15");
    assert_eq!(ok(&w, &format!("count(follow({l}, {TARGET}))"), COUNT), "2");
}

#[test]
fn two_keys_one_bound_to_the_same_company_and_one_naming_another_companys_document() {
    let w = docs_world();
    // Both open: each member is read at its own (company, document) pair; r7's is the company "other".
    let l = r#"books.example.org/row_doc_x(company: "acme", row: *)"#;
    let both_open = "books.example.org/doc_date(company: *, document: *)";
    assert_eq!(ok(&w, &format!("at(follow({l}, {both_open}), \"r7\")"), DATE), "2030-01-01");
    assert_eq!(ok(&w, &format!("at(follow({l}, {both_open}), \"r2\")"), DATE), "2025-02-15");
    assert_eq!(ok(&w, &format!("count(follow({l}, {both_open}))"), COUNT), "6");
    // `company` bound to acme: r7's object has the company "other", so there is no member of the target for it (the
    // date recorded for other's d2 is not read), and as for any member of the link without one, the read is absent.
    assert_eq!(code_eval(&w, &format!("count(follow({l}, {TARGET}))"), COUNT), "E_FORMULA_ABSENT");
    assert_eq!(code_eval(&w, &format!("at(follow({l}, {TARGET}), \"r1\")"), DATE), "E_FORMULA_ABSENT");
    // Bound to "other" instead, the members that name acme's documents have no member of the target.
    let other = r#"books.example.org/doc_date(company: "other", document: *)"#;
    assert_eq!(code_eval(&w, &format!("count(follow({l}, {other}))"), COUNT), "E_FORMULA_ABSENT");
}

#[test]
fn a_member_without_a_target_fails_and_otherwise_catches_it() {
    let w = docs_world();
    // r8 names acme's document d9, which has no date.
    let l = r#"books.example.org/row_doc_miss(company: "acme", row: *)"#;
    assert_eq!(code_eval(&w, &format!("count(follow({l}, {TARGET}))"), COUNT), "E_FORMULA_ABSENT");
    assert_eq!(code_eval(&w, &format!("at(follow({l}, {TARGET}), \"r1\")"), DATE), "E_FORMULA_ABSENT");
    assert_eq!(ok(&w, &format!("otherwise(sum(map(follow({l}, {TARGET}), d -> 1)), 0)"), ONE), "0");
    assert_eq!(ok(&w, &format!("otherwise(max(follow({l}, {TARGET})), 2000-01-01)"), DATE), "2000-01-01");
    // And a plain link to a document that has no date.
    let mut w2 = docs_world();
    w2.put_s("books.example.org/row_plain", &[("company", COMPANY), ("row", "r9")], "string", "zz");
    assert_eq!(code_eval(&w2, &format!("count(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), COUNT), "E_FORMULA_ABSENT");
}

#[test]
fn an_empty_link_gives_an_empty_slice() {
    let w = docs_world();
    let l = r#"books.example.org/row_doc(company: "nobody", row: *)"#;
    assert_eq!(ok(&w, &format!("count(follow({l}, {TARGET}))"), COUNT), "0");
    assert_eq!(code_eval(&w, &format!("max(follow({l}, {TARGET}))"), DATE), "E_FORMULA_EMPTY");
}

#[test]
fn filter_and_map_over_its_result() {
    let w = docs_world();
    // Rows whose document is dated on or before 2025-02-20: r1, r2, r3, r5.
    assert_eq!(ok(&w, &format!("count(filter(follow({LINK}, {TARGET}), d -> d <= 2025-02-20))"), COUNT), "4");
    assert_eq!(
        ok(&w, &format!("count(map(filter(follow({LINK}, {TARGET}), d -> d <= 2025-02-20), d -> 1))"), COUNT),
        "4"
    );
    assert_eq!(ok(&w, &format!("sum(map(follow({LINK}, {TARGET}), d -> 1))"), ONE), "5");
    // A lambda with the key: the member's row.
    assert_eq!(
        ok(
            &w,
            &format!("count(filter(follow({LINK}, {TARGET}), (d, row) -> row <> \"r1\" and d < 2025-03-01))"),
            COUNT
        ),
        "3"
    );
    // The days from a date, a number in days, mapped.
    assert_eq!(
        ok(&w, &format!("max(map(follow({LINK}, {TARGET}), d -> d - 2025-01-01))"), r#"{"type":"number","unit":"d"}"#),
        "73"
    );
}

fn composite(w: &W, as_at: &str, asof: &str) -> Result<datumesh_formula::memory::VectorResult, String> {
    w.eval_with(
        COMPOSITE,
        &COMPOSITE_ARGS,
        &[("company", "string", COMPANY), ("as_at", "date", as_at)],
        EUR,
        asof,
        None,
    )
}

#[test]
fn the_net_of_the_rows_whose_document_is_dated_by_as_at() {
    let w = docs_world();
    for (as_at, want) in [
        ("2025-01-01", "0"),
        ("2025-01-15", "600"),  // r1, r5
        ("2025-02-20", "1100"), // r1, r2, r3, r5
        ("2025-03-15", "1500"),
        ("2030-01-01", "1500"),
    ] {
        let r = composite(&w, as_at, ASOF).unwrap_or_else(|c| panic!("{as_at}: {c}"));
        assert_eq!(value_text(&r), want, "{as_at}");
    }
}

#[test]
fn the_composite_reads_three_slices_and_nothing_else() {
    let w = docs_world();
    let r = composite(&w, "2025-02-20", ASOF).unwrap();
    let c = ("company", Some(("string", COMPANY)));
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/row_net", &[c, ("row", None)], ASOF),
            w.slice_entry("books.example.org/row_doc", &[c, ("row", None)], ASOF),
            w.slice_entry("books.example.org/doc_date", &[c, ("document", None)], ASOF),
        ])
    );
}

// ---------------------------------------------------------------------------------------------
// Refusals at define time.

#[test]
fn a_computed_target_is_unbounded() {
    let w = docs_world();
    // doc_due is a formula (it reads doc_date): not a stored function, so its slice cannot be enumerated.
    let src = format!("count(follow({LINK}, books.example.org/doc_due(company: \"acme\", document: *)))");
    assert_eq!(w.refused(&src, &[], COUNT), "E_FORMULA_UNBOUNDED");
}

#[test]
fn a_target_that_is_not_a_read_is_a_placement_error() {
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(follow({LINK}, 1))"), &[], COUNT), "E_FORMULA_PLACEMENT");
    assert_eq!(w.refused(&format!("count(follow({LINK}, sum({NET_R})))"), &[], COUNT), "E_FORMULA_PLACEMENT");
    // A read with no open argument is not what the text asks for ("with at least one open argument"):
    // read as `E_FORMULA_PLACEMENT`, as for `for_each` in the design (4.1), the code the text gives for "not a read".
    assert_eq!(
        w.refused(
            &format!("count(follow({LINK}, books.example.org/doc_date(company: \"acme\", document: \"d1\")))"),
            &[],
            COUNT
        ),
        "E_FORMULA_PLACEMENT"
    );
}

#[test]
fn the_keys_of_every_class_must_fit_the_target() {
    let w = docs_world();
    // An open argument of the target that is no key of the class.
    assert_eq!(
        w.refused(&format!("count(follow({LINK}, books.example.org/doc_kind(document: *, kind: *)))"), &[], COUNT),
        "E_FORMULA_JOIN"
    );
    // A class of the link without a key of the target (the class `note` has `nr`, not `document`).
    let l = r#"books.example.org/row_note(company: "acme", row: *)"#;
    assert_eq!(w.refused(&format!("count(follow({l}, {TARGET}))"), &[], COUNT), "E_FORMULA_JOIN");
    // A key of the same name with another type (the class `rec` has a number `document`).
    let l = r#"books.example.org/row_rec(company: "acme", row: *)"#;
    assert_eq!(w.refused(&format!("count(follow({l}, {TARGET}))"), &[], COUNT), "E_FORMULA_JOIN");
    // An argument that the target binds and the class does not have as a key.
    assert_eq!(
        w.refused(
            &format!(
                "count(follow({LINK}, books.example.org/doc_date_kind(company: \"acme\", document: *, kind: \"x\")))"
            ),
            &[],
            COUNT
        ),
        "E_FORMULA_JOIN"
    );
    // All the open arguments among the keys is fine.
    w.body_of(&format!("count(follow({LINK}, books.example.org/doc_date(company: *, document: *)))"), &[], COUNT);
}

#[test]
fn a_plain_string_link_needs_one_string_open_argument() {
    let w = docs_world();
    // Two open arguments.
    assert_eq!(
        w.refused(
            &format!("count(follow({PLAIN_LINK}, books.example.org/doc_date(company: *, document: *)))"),
            &[],
            COUNT
        ),
        "E_FORMULA_JOIN"
    );
    // One open argument of another type.
    assert_eq!(
        w.refused(
            &format!("count(follow({PLAIN_LINK}, books.example.org/doc_date_n(company: \"acme\", document: *)))"),
            &[],
            COUNT
        ),
        "E_FORMULA_JOIN"
    );
}

#[test]
fn the_link_is_a_slice_of_strings() {
    let w = docs_world();
    // A slice of numbers, a slice of dates and a single cell.
    assert_eq!(w.refused(&format!("count(follow({NET_R}, {TARGET}))"), &[], COUNT), "E_FORMULA_TYPE");
    assert_eq!(w.refused(&format!("count(follow({TARGET}, {PLAIN_TARGET}))"), &[], COUNT), "E_FORMULA_TYPE");
    assert_eq!(
        w.refused(
            &format!("count(follow(books.example.org/row_doc(company: \"acme\", row: \"r1\"), {TARGET}))"),
            &[],
            COUNT
        ),
        "E_FORMULA_TYPE"
    );
}

#[test]
fn arity_is_two_and_the_result_is_a_slice() {
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(follow({LINK}))"), &[], COUNT), "E_FORMULA_ARITY");
    assert_eq!(w.refused(&format!("count(follow({LINK}, {TARGET}, {TARGET}))"), &[], COUNT), "E_FORMULA_ARITY");
    assert_eq!(w.refused(&format!("follow({LINK}, {TARGET})"), &[], DATE), "E_FORMULA_SLICE_VALUE");
}

#[test]
fn a_link_value_that_is_no_key_of_a_class_it_may_name_is_a_dispatch_key_fault() {
    // The link may name `doc`; its value is the key of `inv`, a class outside the set, or not an encoding at all
    // (16.6: a fault of the cell, `E_FORMULA_DISPATCH_KEY`, a property of the data not of the body).
    for bad in [
        r#"books.example.org/inv(company:"acme",document:"i1")"#,
        "not an object key",
        r#"books.example.org/doc(company:"acme")"#,
    ] {
        let mut w = docs_world();
        w.put_s("books.example.org/row_doc", &[("company", COMPANY), ("row", "r6")], "string", bad);
        assert_eq!(
            code_eval(&w, &format!("count(follow({LINK}, {TARGET}))"), COUNT),
            "E_FORMULA_DISPATCH_KEY",
            "{bad}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Classes and targets that do not fit; a link seen through other forms.

#[test]
fn a_class_with_a_key_the_target_does_not_take_is_a_join_error() {
    // The class `doc` has company and document; the target takes only `document`.
    let w = docs_world();
    assert_eq!(w.refused(&format!("count(follow({LINK}, {PLAIN_TARGET}))"), &[], COUNT), "E_FORMULA_JOIN");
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
        w.refused(&format!("count(follow({PLAIN_LINK}, books.example.org/by_object(document: *)))"), &[], COUNT),
        "E_FORMULA_JOIN"
    );
}

#[test]
fn a_class_typed_link_behind_map_or_if_is_refused_at_define_and_a_let_works() {
    let w = docs_world();
    // Seen through `map` or `if` the class is not known: refused (SPEC 15.13), not read as plain text.
    for src in [
        format!("count(follow(map({LINK}, x -> x), {TARGET}))"),
        format!("count(follow(if 1 = 1 then {LINK} else {LINK}, {TARGET}))"),
    ] {
        assert_eq!(w.refused(&src, &[], COUNT), "E_FORMULA_JOIN", "{src}");
    }
    // A `let` bound to the link keeps its class.
    assert_eq!(ok(&w, &format!("let l = {LINK} in count(follow(l, {TARGET}))"), COUNT), "5");
}

#[test]
fn a_stored_body_with_these_forms_is_evaluated_as_it_was() {
    let mut w = docs_world();
    let src = format!("let l = {LINK} in count(follow(l, {TARGET}))");
    w.formula("books.example.org/stored_follow", &src, &[], COUNT);
    // Defining the canonical body again gives the same body, and the stored function evaluates to the same figure.
    let (body, _) = w.body_of(&src, &[], COUNT);
    assert_eq!(w.body_of(body.trim_end(), &[], COUNT).0, body);
    let r = w.run("books.example.org/stored_follow", &[], ASOF, None).unwrap();
    assert_eq!(value_text(&r), "5");
    // And read from another body.
    assert_eq!(ok(&w, "books.example.org/stored_follow()", COUNT), "5");
    // The plain-string form too.
    w.formula("books.example.org/stored_plain", &format!("count(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), &[], COUNT);
    assert_eq!(value_text(&w.run("books.example.org/stored_plain", &[], ASOF, None).unwrap()), "5");
}

// ---------------------------------------------------------------------------------------------
// Follow over follow.

#[test]
fn two_links_in_a_row_with_plain_strings() {
    // row -> document (an object) -> vendor (a plain string) -> country.
    let w = docs_world();
    let first = r#"follow(books.example.org/row_doc(company: "acme", row: *), books.example.org/doc_vendor_plain(company: "acme", document: *))"#;
    let both = format!("follow({first}, books.example.org/vendor_country(vendor: *))");
    for (r, c) in [("r1", "NL"), ("r2", "DE"), ("r3", "DE"), ("r4", "NL"), ("r5", "NL")] {
        assert_eq!(ok(&w, &format!("at({both}, \"{r}\")"), TEXT), c, "{r}");
    }
    assert_eq!(ok(&w, &format!("count({both})"), COUNT), "5");
    // Three slices are read, and the result of the first `follow` is not one of them.
    let r = w.eval(&format!("count({both})"), COUNT).unwrap();
    let c = ("company", Some(("string", COMPANY)));
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/row_doc", &[c, ("row", None)], ASOF),
            w.slice_entry("books.example.org/doc_vendor_plain", &[c, ("document", None)], ASOF),
            w.slice_entry("books.example.org/vendor_country", &[("vendor", None)], ASOF),
        ])
    );
}

#[test]
fn two_links_in_a_row_with_objects() {
    // row -> document (an object of `doc`) -> vendor (an object of `vendor`, the target's `classes`) -> name.
    let w = docs_world();
    let first = r#"follow(books.example.org/row_doc(company: "acme", row: *), books.example.org/doc_vendor(company: "acme", document: *))"#;
    let both = format!("follow({first}, books.example.org/vendor_name(company: \"acme\", vendor: *))");
    for (r, n) in [("r1", "Alpha"), ("r2", "Beta"), ("r3", "Beta"), ("r4", "Alpha"), ("r5", "Alpha")] {
        assert_eq!(ok(&w, &format!("at({both}, \"{r}\")"), TEXT), n, "{r}");
    }
}

#[test]
fn a_follow_over_a_follow_is_absent_when_a_second_member_has_no_target() {
    let mut w = docs_world();
    // A vendor of d3 that has no name.
    w.put(
        "books.example.org/doc_vendor_plain",
        &[("company", "string", COMPANY), ("document", "string", "d3")],
        "string",
        "v9",
        "2026-03-01T00:00:00.000000Z",
    );
    let first = r#"follow(books.example.org/row_doc(company: "acme", row: *), books.example.org/doc_vendor_plain(company: "acme", document: *))"#;
    let both = format!("follow({first}, books.example.org/vendor_country(vendor: *))");
    assert_eq!(code_eval(&w, &format!("count({both})"), COUNT), "E_FORMULA_ABSENT");
}

// ---------------------------------------------------------------------------------------------
// Lineage, fuel and time.

#[test]
fn the_lineage_is_the_two_slices_as_they_are_read() {
    let w = docs_world();
    let r = w.eval(&format!("count(follow({LINK}, {TARGET}))"), COUNT).unwrap();
    let c = ("company", Some(("string", COMPANY)));
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/row_doc", &[c, ("row", None)], ASOF),
            w.slice_entry("books.example.org/doc_date", &[c, ("document", None)], ASOF),
        ])
    );
    // The target is read as a whole, not only at the keys the link names: the four documents of acme, not the
    // company "other".
    assert_eq!(lineage(&r).len(), 2);
    // A plain link: the target's slice has no bound argument.
    let r = w.eval(&format!("count(follow({PLAIN_LINK}, {PLAIN_TARGET}))"), COUNT).unwrap();
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/row_plain", &[c, ("row", None)], ASOF),
            w.slice_entry("books.example.org/doc_date_plain", &[("document", None)], ASOF),
        ])
    );
}

#[test]
fn follow_costs_one_for_each_member_of_the_link_besides_its_nodes_and_reads() {
    let w = docs_world();
    // count, follow, two reads and their two bound arguments: 6 nodes; the link read 1 + 5; the target read 1 + 4;
    // follow over 5 members: 5; count over the 5 members of the result: 5.
    let src = format!("count(follow({LINK}, {TARGET}))");
    assert_eq!(w.eval(&src, COUNT).unwrap().fuel_used, 27);
    assert_eq!(w.eval_at(&src, COUNT, ASOF, Some(27)).unwrap().fuel_used, 27);
    assert_eq!(w.eval_at(&src, COUNT, ASOF, Some(26)).unwrap_err(), "E_FORMULA_BUDGET");
    // A link of two members: follow costs 2 whatever the target has (6 + 3 + 5 + 2 + 2).
    let l2 = r#"books.example.org/row_mixed(company: "acme", row: *)"#;
    assert_eq!(w.eval(&format!("count(follow({l2}, {TARGET}))"), COUNT).unwrap().fuel_used, 6 + 3 + 5 + 2 + 2);
    // An empty link costs nothing besides its nodes and reads.
    let none = r#"books.example.org/row_doc(company: "nobody", row: *)"#;
    assert_eq!(w.eval(&format!("count(follow({none}, {TARGET}))"), COUNT).unwrap().fuel_used, 6 + 1 + 5);
}

#[test]
fn a_documents_date_corrected_between_two_reads_gives_the_new_figure() {
    // d2's date is corrected from 2025-02-15 to 2025-03-20 (a later `tx`): the rows r2 and r3 fall out of "by 2025-02-20".
    let mut w = docs_world();
    let early = "2026-03-01T00:00:00.000000Z";
    let late = "2026-05-01T00:00:00.000000Z";
    let before = composite(&w, "2025-02-20", late).unwrap();
    assert_eq!(value_text(&before), "1100");
    w.put(
        "books.example.org/doc_date",
        &[("company", "string", COMPANY), ("document", "string", "d2")],
        "date",
        "2025-03-20",
        "2026-04-01T00:00:00.000000Z",
    );
    let r_early = composite(&w, "2025-02-20", early).unwrap();
    let r_late = composite(&w, "2025-02-20", late).unwrap();
    assert_eq!(value_text(&r_early), "1100", "read as of before the correction");
    assert_eq!(value_text(&r_late), "600", "r1 and r5 only");
    // The entry of the corrected slice changed, the others did not.
    let (le, ll) = (lineage(&r_early), lineage(&r_late));
    assert_eq!(le.len(), 3);
    assert_eq!(le.iter().filter(|e| ll.contains(e)).count(), 2);
    let c = ("company", Some(("string", COMPANY)));
    assert!(ll.contains(&w.slice_entry("books.example.org/doc_date", &[c, ("document", None)], late)));
    assert!(le.contains(&w.slice_entry("books.example.org/doc_date", &[c, ("document", None)], early)));
}

// ---------------------------------------------------------------------------------------------
// Names usable as before where they are not calls.

#[test]
fn follow_is_still_a_variable_an_argument_a_label_and_a_lambda_parameter() {
    let w = docs_world();
    assert_eq!(ok(&w, "let follow = 2 in follow * 3", ONE), "6");
    assert_eq!(
        w.eval_with("follow + 1", &[("follow", KEY_N)], &[("follow", "number", "4")], ONE, ASOF, None)
            .map(|r| value_text(&r)),
        Ok("5".to_string())
    );
    assert_eq!(ok(&w, &format!("sum(map({NET_R}, follow -> follow * 2))"), EUR), "3000");
    // A function with an argument called `via`, read by label, and passed a variable of that name (the vectors'
    // `fx_pair/cross(..., via: via)`).
    let mut w = docs_world();
    w.stored("books.example.org/by_via", &[("via", KEY_S)], EUR);
    w.put_s("books.example.org/by_via", &[("via", "x")], "number", "8");
    assert_eq!(ok(&w, "books.example.org/by_via(via: \"x\")", EUR), "8");
    assert_eq!(
        w.eval_with(
            "books.example.org/by_via(via: via)",
            &[("via", KEY_S)],
            &[("via", "string", "x")],
            EUR,
            ASOF,
            None
        )
        .map(|r| value_text(&r)),
        Ok("8".to_string())
    );
}

#[test]
fn a_qualified_function_or_an_alias_called_follow_or_group_is_read_as_before() {
    let mut w = docs_world();
    w.stored("books.example.org/follow", &[("row", KEY_S)], EUR);
    w.put_s("books.example.org/follow", &[("row", "r1")], "number", "9");
    assert_eq!(ok(&w, "books.example.org/follow(row: \"r1\")", EUR), "9");
    assert_eq!(ok(&w, "sum(books.example.org/follow(row: *))", EUR), "9");
    // An alias `@follow` or `@group` is a name of the resolver's map, never the built-in.
    let mut env = w.env(F, &sig(&[], DATE));
    env.aliases.insert("follow".to_string(), "books.example.org/doc_date_plain".to_string());
    env.aliases.insert("group".to_string(), "books.example.org/doc_date_plain".to_string());
    for alias in ["follow", "group"] {
        let c = datumesh_formula::define(&format!("@{alias}(document: \"d1\")"), &env)
            .unwrap_or_else(|e| panic!("@{alias}: {}", e.code.as_str()));
        assert_eq!(c.body, "books.example.org/doc_date_plain(document: \"d1\")\n");
    }
}

#[test]
fn a_refused_form_bound_as_a_stored_body_is_absent_at_evaluation() {
    // A plain link onto a target whose open argument declares classes is refused when defined; a descriptor bound in
    // the world without `define` (as a function stored before the rule) reaches evaluation. Its members have no
    // target: `follow` is absent, with no define-time code.
    let mut w = docs_world();
    w.stored(
        "books.example.org/by_object",
        &[("document", r#"{"type":"string","classes":["books.example.org/doc"],"valid":false}"#)],
        DATE,
    );
    let body = jstr(&format!("count(follow({PLAIN_LINK}, books.example.org/by_object(document: *)))\n"));
    let d = format!(
        r#"{{"code":{{"body":{body},"lang":"formula"}},"inputs":["books.example.org/by_object","books.example.org/row_plain"],"signature":{}}}"#,
        sig(&[], COUNT)
    );
    w.funcs.insert("books.example.org/raw_follow".to_string(), parse(&d));
    assert_eq!(w.run("books.example.org/raw_follow", &[], ASOF, None).unwrap_err(), "E_FORMULA_ABSENT");
}
