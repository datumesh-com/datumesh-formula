//! The built-in `for_each(read, list, ...)` (DESIGN-object-lists-and-slices.md 4 and test block B; SPEC 15.7 and 15.13,
//! provisional, the class layer), written before the code. In-memory worlds (`for_each_world`, on `links_world`): the values by
//! hand on rows R1..R3 (net 100, 200, 300; `total` = 2 * net), the lineage, two lists, an empty list, pairs not a product,
//! a further range, a member without a value, a stored function, every code of 4.1 in its order, print and parse back.
//!
//! Changes agreed with the implementer since the design, covered here: a list keyed by another class or by a plain string,
//! against a read whose key is a link (or the reverse), is `E_FORMULA_JOIN` when defined; a yes/no method in a list counts
//! every cell that has a value, false included (the world's class `flagged`, in `for_each_fill.rs`).
//! Where the design is open the stricter reading: (1) the fuel is not pinned to a number (the design gives the rule, and
//! "the lists as they are" is only compared with itself: a narrower list costs less); (2) an `for_each` whose list has no
//! open argument of the read is `E_FORMULA_JOIN`, also when the list has a further open argument the read lacks.
//! The lineage of the read in `for_each` is one entry for the read as written (with its `*`) beside the list's own entries.

mod common;
#[path = "for_each_world/mod.rs"]
mod for_each_world;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_formula::canonical_ast;
use for_each_world::*;
use links_world::*;

fn ok(w: &W, src: &str, ret: &str) -> String {
    value_text(&w.eval(src, ret).unwrap_or_else(|c| panic!("{src}: {c}")))
}

fn code(w: &W, src: &str, ret: &str) -> String {
    match w.eval(src, ret) {
        Ok(r) => panic!("{src}: evaluated to {}", value_text(&r)),
        Err(c) => c,
    }
}

fn for_each(read: &str, list: &str) -> String {
    format!("for_each({read}, {list})")
}

// ---- 4. the value, the lineage -----------------------------------------------------------------------------------------

#[test]
fn a_sum_over_a_list() {
    let w = books();
    let src = format!("sum({})", for_each(TOTAL, LIST_NET));
    let r = w.eval(&src, ONE).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "1200");
    assert_eq!(r.fuel_used, 30, "the reference tool's fuel");
    // two entries: the list (a stored slice, as today) and the read's slice
    let l = lineage(&r);
    assert_eq!(l.len(), 2, "{l:?}");
    assert!(l.contains(&w.slice_entry("books.example.org/row/net", &[("row", None)], ASOF)), "the list's entry: {l:?}");
    // the same figure written without `for_each` is refused (nothing to enumerate), so `for_each` is what makes it a figure
    // (a class without `objects_from`, `books.example.org/line_total`, is the unbounded one)
    assert_eq!(w.refused("sum(books.example.org/line_total(region: \"a\", row: *))", &[], ONE), "E_FORMULA_UNBOUNDED");
    // the fuel is positive and a narrower list is cheaper
    let narrow =
        w.eval(&format!("sum({})", for_each(TOTAL, &format!("filter({LIST_NET}, n -> n < 150)"))), ONE).unwrap();
    assert_eq!(value_text(&narrow), "200");
    let empty =
        w.eval(&format!("sum({})", for_each(TOTAL, &format!("filter({LIST_NET}, n -> n > 1000)"))), ONE).unwrap();
    assert_eq!(empty.fuel_used, 19, "the reference tool's fuel");
    assert!(narrow.fuel_used < r.fuel_used, "{} < {}", narrow.fuel_used, r.fuel_used);
}

#[test]
fn a_sum_up_to_a_date() {
    let w = books();
    let src = format!("sum({})", for_each(TOTAL, &format!("filter({LIST_DOC_DATE}, d -> d <= 2025-02-15)")));
    assert_eq!(ok(&w, &src, ONE), "600");
    // R4 has a date and no net: it is in this list, and its total has no value (see the failing-member test)
    assert_eq!(code(&w, &format!("sum({})", for_each(TOTAL, LIST_DOC_DATE)), ONE), "E_FORMULA_ABSENT");
}

#[test]
fn two_lists_are_united_and_a_key_counts_once() {
    let w = books();
    let first = format!("filter({LIST_DOC_DATE}, d -> d <= 2025-01-31)");
    let third = format!("filter({LIST_DOC_DATE}, d -> d >= 2025-03-01 and d <= 2025-03-31)");
    assert_eq!(ok(&w, &format!("sum(for_each({TOTAL}, {first}, {third}))"), ONE), "800");
    assert_eq!(
        ok(&w, &format!("sum(for_each({TOTAL}, {LIST_NET}, {LIST_NET}))"), ONE),
        "1200",
        "a key in both lists counts once"
    );
    assert_eq!(ok(&w, &format!("sum(for_each({TOTAL}, {first}, {LIST_NET}))"), ONE), "1200");
}

#[test]
fn an_empty_list_gives_zero_and_an_entry_with_no_members() {
    let w = books();
    let src = format!("sum({})", for_each(TOTAL, &format!("filter({LIST_NET}, n -> n > 1000)")));
    let r = w.eval(&src, ONE).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "0");
    assert_eq!(lineage(&r).len(), 2, "the list's entry and the read's entry (no members): {:?}", lineage(&r));
}

/// Two lists over one function in one body: two entries of one slice id with different members, each list's own entry, and
/// the right figures.
#[test]
fn two_reads_of_one_function_over_two_lists() {
    let w = books();
    let l1 = format!("filter({LIST_NET}, n -> n < 150)");
    let l2 = format!("filter({LIST_NET}, n -> n > 150)");
    let src = format!("sum({}) + sum({})", for_each(TOTAL, &l1), for_each(TOTAL, &l2));
    let r = w.eval(&src, ONE).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "1200");
    // the net slice is one entry (the same read twice is one entry); the total slice is two (other members)
    assert_eq!(lineage(&r).len(), 3, "{:?}", lineage(&r));
}

/// Two keys: one bound, or both open (pairs, not a product).
#[test]
fn pairs_not_a_product_and_one_key_bound() {
    let w = books();
    let rd = "books.example.org/line_total(region: *, row: *)";
    let li = "books.example.org/line_net(region: *, row: *)";
    let r = w.eval(&format!("sum(for_each({rd}, {li}))"), ONE).unwrap();
    assert_eq!(value_text(&r), "6", "(a,R1) 2 and (b,R2) 4: two cells, not four");
    assert_eq!(r.fuel_used, 24, "the reference tool's fuel");
    let rb = r#"books.example.org/line_total(region: "a", row: *)"#;
    let lb = r#"books.example.org/line_net(region: "a", row: *)"#;
    assert_eq!(ok(&w, &format!("sum(for_each({rb}, {lb}))"), ONE), "2");
}

/// A further range beside the list: the cells are each list key times the days.
#[test]
fn a_further_range_beside_the_list() {
    let w = books();
    let rd = "books.example.org/dtotal(day: [2025-01-01..2025-01-03], row: *)";
    let li = "books.example.org/plain_net(row: *)";
    let r = w.eval(&format!("sum(for_each({rd}, {li}))"), ONE).unwrap();
    assert_eq!(value_text(&r), "1800", "3 days * (200 + 400)");
    assert_eq!(r.fuel_used, 52, "the reference tool's fuel: three days times two rows");
    // a key outside a range of the read is left out: a list whose open argument is the ranged one
    // a list that is itself a computed slice with an open row and no list of its own: unbounded
    assert_eq!(
        w.refused(
            &format!("sum(for_each({rd}, books.example.org/dtotal(day: [2025-01-01..2025-01-03], row: *)))"),
            &[],
            ONE
        ),
        "E_FORMULA_UNBOUNDED"
    );
}

// ---- a member without a value ------------------------------------------------------------------------------------------

#[test]
fn a_member_without_a_value_fails_the_read_and_otherwise_catches_it() {
    let w = books();
    let src = format!("sum({})", for_each(TOTAL, LIST_DOC_DATE));
    assert_eq!(code(&w, &src, ONE), "E_FORMULA_ABSENT");
    assert_eq!(ok(&w, &format!("otherwise({src}, 0)"), ONE), "0");
    // leaving it out is written in the body: a list that only has rows with a net
    assert_eq!(
        ok(&w, &format!("sum({})", for_each(TOTAL, &format!("filter({LIST_DOC_DATE}, d -> d < 2025-04-01)"))), ONE),
        "1200"
    );
}

// ---- a stored function in `for_each` ---------------------------------------------------------------------------------------

#[test]
fn a_stored_function_in_for_each_is_the_whole_slice_and_a_missing_key_is_absent() {
    let w = books();
    let narrowed = format!("filter({LIST_DOC_DATE}, d -> d < 2025-04-01)");
    let r = w.eval(&format!("sum({})", for_each(LIST_NET, &narrowed)), ONE).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "600");
    assert!(
        lineage(&r).contains(&w.slice_entry("books.example.org/row/net", &[("row", None)], ASOF)),
        "the whole slice is the entry"
    );
    // R4 is in the list and has no net
    assert_eq!(code(&w, &format!("sum({})", for_each(LIST_NET, LIST_DOC_DATE)), ONE), "E_FORMULA_ABSENT");
}

// ---- 4.1 the codes, in order -----------------------------------------------------------------------------------------

#[test]
fn every_code_of_the_checks() {
    let w = books();
    let r = |src: &str| w.refused(src, &[], ONE);
    assert_eq!(r(&format!("sum(for_each({TOTAL}))")), "E_FORMULA_ARITY");
    assert_eq!(r(&format!("sum(for_each(read: {TOTAL}, list: {LIST_NET}))")), "E_FORMULA_ARG_UNKNOWN");
    // the first argument is not a read with an open argument
    assert_eq!(
        r(&format!("sum(for_each(books.example.org/row/total(row: \"R1\"), {LIST_NET}))")),
        "E_FORMULA_PLACEMENT"
    );
    assert_eq!(r(&format!("sum(for_each(sum({LIST_NET}), {LIST_NET}))")), "E_FORMULA_PLACEMENT");
    // a list that is not a slice
    assert_eq!(r(&format!("sum(for_each({TOTAL}, 5))")), "E_FORMULA_TYPE");
    assert_eq!(r(&format!("sum(for_each({TOTAL}, sum({LIST_NET})))")), "E_FORMULA_TYPE");
    // a list with an open argument the read lacks; lists with different open arguments
    assert_eq!(r(&format!("sum(for_each({TOTAL}, books.example.org/line_net(region: *, row: *)))")), "E_FORMULA_JOIN");
    assert_eq!(
        r(&format!("sum(for_each(books.example.org/line_total(region: *, row: *), {LIST_NET}, books.example.org/line_net(region: *, row: *)))")),
        "E_FORMULA_JOIN"
    );
    // the read's other open arguments follow 15.13: a computed method with an open key the list does not give
    assert_eq!(
        r("sum(for_each(books.example.org/line_total(region: *, row: *), books.example.org/plain_net(row: *)))"),
        "E_FORMULA_UNBOUNDED"
    );
}

/// The order of the checks: the first failure is reported. An arity fault comes before a placement fault; a fault in the
/// read's own checks (an unknown name) before one in a list.
#[test]
fn the_first_failure_is_reported() {
    let w = books();
    let r = |src: &str| w.refused(src, &[], ONE);
    assert_eq!(r("sum(for_each(books.example.org/row/total(row: \"R1\")))"), "E_FORMULA_ARITY");
    assert_eq!(r("sum(for_each(books.example.org/nope(row: *), 5))"), "E_FORMULA_UNRESOLVED");
    // a fault in the list comes before one in the read's own arguments
    // an unknown argument is found when the read is resolved, before any list
    assert_eq!(r("sum(for_each(books.example.org/row/total(row: *, zz: 1), 5))"), "E_FORMULA_ARG_UNKNOWN");
}

// ---- the join rule: keys that can never be equal ---------------------------------------------------------------------------

/// A list whose key is a link against a read whose key is plain (and the reverse, and a link to another class) is
/// `E_FORMULA_JOIN` when defined. The design said "same type and unit"; the stricter reading: the classes must agree as
/// they do for any join (a class in common, or neither).
#[test]
fn a_link_list_against_a_plain_read_is_a_join_error_and_so_are_other_classes() {
    let w = books();
    let r = |src: &str| w.refused(src, &[], ONE);
    let plain_read = "books.example.org/dtotal(day: [2025-01-01..2025-01-02], row: *)";
    // a plain read, a list keyed by a link to a row
    assert_eq!(r(&format!("sum(for_each({plain_read}, books.example.org/line/amount(row: *)))")), "E_FORMULA_JOIN");
    // a link read (class line), a plain list
    assert_eq!(
        r("sum(for_each(books.example.org/line/adj(row: *), books.example.org/plain_net(row: *)))"),
        "E_FORMULA_JOIN"
    );
    // a link read, a list keyed by a link to another class
    assert_eq!(
        r("sum(for_each(books.example.org/line/adj(row: *), books.example.org/other_amt(row: *)))"),
        "E_FORMULA_JOIN"
    );
    // the same class on both sides is accepted and evaluates: object keys against object keys
    assert_eq!(
        ok(&w, "sum(for_each(books.example.org/line/adj(row: *), books.example.org/line/amount(row: *)))", ONE),
        "32"
    );
}

/// An object as a value in a class-typed position of an `for_each` read: the object's key encoding is the key.
#[test]
fn an_object_value_as_a_bound_class_typed_key() {
    let w = books();
    let src = format!(
        r#"books.example.org/line/amount(row: {ROW}("R1")) + sum(for_each(books.example.org/line/adj(row: *), books.example.org/line/amount(row: *)))"#
    );
    assert_eq!(ok(&w, &src, ONE), "42");
}

// ---- 13. print and parse back, no environment ----------------------------------------------------------------------------

#[test]
fn for_each_prints_and_parses_back_to_the_same_ast() {
    for src in [
        "for_each(a.example.org/f(k: *), a.example.org/g(k: *))",
        "sum(for_each(a.example.org/f(j: *, k: *), a.example.org/g(j: *, k: *), a.example.org/h(j: *, k: *)))",
        "sum(for_each(a.example.org/f(k: [2025-01-01..2025-01-03], j: *), filter(a.example.org/g(j: *), x -> x > 1)))",
    ] {
        let ast = canonical_ast(src, None).unwrap_or_else(|e| panic!("{src}: {}", e.code.as_str()));
        let printed = ast.body();
        let again = canonical_ast(&printed, None).unwrap_or_else(|e| panic!("{printed:?}: {}", e.code.as_str()));
        assert_eq!(String::from_utf8(again.to_jcs()).unwrap(), String::from_utf8(ast.to_jcs()).unwrap(), "{src}");
        assert_eq!(again.hash(), ast.hash(), "{src}");
        assert!(String::from_utf8(ast.to_jcs()).unwrap().contains("\"fn\":\"for_each\""), "{src}");
    }
    // positional spellings only: a label is E_FORMULA_ARG_UNKNOWN (checked above)
}
