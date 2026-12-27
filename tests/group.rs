//! The built-in `group(slice, by, aggregate)` (SPEC 15.7 and 15.13 "Groups", provisional, the class layer;
//! DESIGN-object-lists-and-slices.md 9.8, 10, 11 and test block F). Written before the code, from the
//! spec text on the branch: a member of `slice` without a member of `by` is `E_FORMULA_ABSENT` (the text
//! overrides the design's inner join).
//!
//! In-memory worlds (`links_world`): parse and check refusals, the values by hand on six rows, the
//! group keys, each aggregate, key order and ties, every code the text names, empty slices, the
//! lineage and the fuel, and the composite of section 10 (the running balance of each day and the year's
//! lowest balance) on 40 made-up rows against sums worked out here in integers. The engine runs are in
//! `links_engine.rs`.
//!
//! Names are provisional: the world's functions and `F` are the tests' own.

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_formula::canonical_ast;
use links_world::*;

const AMOUNT: &str = "books.example.org/amount(row: *)";
const DAY: &str = "books.example.org/day(row: *)";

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
// The builder itself, on built-ins that exist today (these pass before `group` is built).

#[test]
fn the_world_evaluates_the_existing_built_ins_with_the_fuel_the_text_gives() {
    let w = rows_world();
    let r = w.eval(&format!("sum({AMOUNT})"), EUR).unwrap();
    assert_eq!(value_text(&r), "112");
    // sum and the read: 2 nodes; the read 1 + 6; the aggregate 6.
    assert_eq!(r.fuel_used, 15);
    assert_eq!(lineage(&r), vec![w.slice_entry("books.example.org/amount", &[("row", None)], ASOF)]);
    let r = w.eval(&format!("last_by({AMOUNT}, {DAY})"), EUR).unwrap();
    // The latest date is 2025-01-03, of r4 (5) and r6 (7): a tie goes to the later key.
    assert_eq!(value_text(&r), "7");
}

// ---------------------------------------------------------------------------------------------
// Parse, check, print.

#[test]
fn group_parses_and_checks_with_the_unit_of_the_aggregate() {
    let w = rows_world();
    let src = format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-01)");
    let (body, inputs) = w.body_of(&src, &[], EUR);
    assert_eq!(body, format!("{src}\n"));
    assert_eq!(inputs, vec!["books.example.org/amount", "books.example.org/day"]);
    // count gives the unit `count`; the others keep the unit of the values.
    w.body_of(&format!("at(group({AMOUNT}, {DAY}, count), 2025-01-01)"), &[], COUNT);
    for agg in ["sum", "mean", "min", "max", "first", "last", "median", "stdev", "stdev_p"] {
        w.body_of(&format!("at(group({AMOUNT}, {DAY}, {agg}), 2025-01-01)"), &[], EUR);
    }
}

#[test]
fn labelled_arguments_print_positionally_and_in_either_order() {
    let w = rows_world();
    let want = format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-01)\n");
    for src in [
        format!("at(group(slice: {AMOUNT}, by: {DAY}, aggregate: sum), 2025-01-01)"),
        format!("at(group(aggregate: sum, by: {DAY}, slice: {AMOUNT}), 2025-01-01)"),
        format!("at(group({AMOUNT}, by: {DAY}, aggregate: sum), 2025-01-01)"),
    ] {
        assert_eq!(w.body_of(&src, &[], EUR).0, want, "{src}");
    }
}

#[test]
fn the_name_is_a_built_in_in_any_case() {
    let w = rows_world();
    let want = format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-01)\n");
    assert_eq!(w.body_of(&format!("at(GROUP({AMOUNT}, {DAY}, sum), 2025-01-01)"), &[], EUR).0, want);
    assert_eq!(w.body_of(&format!("at(Group({AMOUNT}, {DAY}, sum), 2025-01-01)"), &[], EUR).0, want);
}

#[test]
fn parse_of_print_is_the_ast_without_an_environment() {
    for src in [
        "group(a.example.org/f(k: *), a.example.org/g(k: *), sum)",
        "group(slice: a.example.org/f(k: *), by: a.example.org/g(k: *), aggregate: count)",
        "scan(group(a.example.org/f(k: *), a.example.org/g(k: *), sum), sum)",
        "sum(group(filter(a.example.org/f(k: *), x -> x > 1), a.example.org/g(k: *), median))",
        "group(a.example.org/f(j: *, k: *), a.example.org/g(k: *), stdev_p)",
        "at(group(map(a.example.org/f(k: *), x -> x * 2), a.example.org/g(k: *), max), 2025-01-01)",
    ] {
        let ast = canonical_ast(src, None).unwrap_or_else(|e| panic!("{src}: {}", e.code.as_str()));
        let printed = ast.body();
        let again = canonical_ast(&printed, None).unwrap_or_else(|e| panic!("{printed:?}: {}", e.code.as_str()));
        assert_eq!(String::from_utf8(again.to_jcs()).unwrap(), String::from_utf8(ast.to_jcs()).unwrap(), "{src}");
        assert_eq!(again.hash(), ast.hash(), "{src}");
        assert_eq!(again.body(), printed, "{src}");
        let ast_text = String::from_utf8(ast.to_jcs()).unwrap();
        assert!(ast_text.contains("\"fn\":\"group\""), "{ast_text}");
    }
    // Labelled and positional spellings are one AST.
    let a = canonical_ast("group(a.example.org/f(k: *), a.example.org/g(k: *), sum)", None).unwrap();
    let b =
        canonical_ast("group(by: a.example.org/g(k: *), aggregate: sum, slice: a.example.org/f(k: *))", None).unwrap();
    assert_eq!(a.hash(), b.hash());
}

// ---------------------------------------------------------------------------------------------
// The values by hand (six rows, see `rows_world`).

#[test]
fn a_sum_by_day() {
    let w = rows_world();
    for (d, want) in [("2025-01-01", "60"), ("2025-01-02", "40"), ("2025-01-03", "12")] {
        assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {DAY}, sum), {d})"), EUR), want, "{d}");
    }
    // One member for each group; a day with no row is not there.
    assert_eq!(ok(&w, &format!("count(group({AMOUNT}, {DAY}, sum))"), COUNT), "3");
    assert_eq!(code_eval(&w, &format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-04)"), EUR), "E_FORMULA_ABSENT");
    // The total of the groups is the total of the rows.
    assert_eq!(ok(&w, &format!("sum(group({AMOUNT}, {DAY}, sum))"), EUR), "112");
}

#[test]
fn each_aggregate_over_a_number_by() {
    // seq 1: r2 20, r4 5; seq 2: r3 30, r5 40; seq 3: r1 10, r6 7 (members in key order).
    let w = rows_world();
    let seq = "books.example.org/seq(row: *)";
    let cases: [(&str, [&str; 3]); 9] = [
        ("sum", ["25", "70", "17"]),
        ("mean", ["12.5", "35", "8.5"]),
        ("min", ["5", "30", "7"]),
        ("max", ["20", "40", "10"]),
        ("first", ["20", "30", "10"]),
        ("last", ["5", "40", "7"]),
        ("median", ["12.5", "35", "8.5"]),
        ("stdev_p", ["7.5", "5", "1.5"]),
        ("count", ["2", "2", "2"]),
    ];
    for (agg, want) in cases {
        let ret = if agg == "count" { COUNT } else { EUR };
        for (k, want) in ["1", "2", "3"].iter().zip(want) {
            assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {seq}, {agg}), {k})"), ret), want, "{agg} {k}");
        }
    }
}

#[test]
fn the_sample_deviation_and_an_odd_median() {
    let w = rows_world();
    let cat = "books.example.org/cat(row: *)";
    // cat a: qty 4, 8, 12 (r2, r4, r6): mean 8, sample variance 16.
    let qty_a = "filter(books.example.org/qty(row: *), (v, row) -> row = \"r2\" or row = \"r4\" or row = \"r6\")";
    assert_eq!(ok(&w, &format!("at(group({qty_a}, {cat}, stdev), \"a\")"), ONE), "4");
    // A group of one has no sample deviation (15.9.2): the group's aggregate is E_FORMULA_EMPTY, and so the read.
    assert_eq!(
        code_eval(&w, &format!("at(group(books.example.org/qty(row: *), {cat}, stdev), \"a\")"), ONE),
        "E_FORMULA_EMPTY"
    );
    // cat a: amounts 20, 5, 7: the middle one is 7.
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {cat}, median), \"a\")"), EUR), "7");
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {cat}, sum), \"a\")"), EUR), "32");
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {cat}, sum), \"c\")"), EUR), "40");
}

#[test]
fn the_aggregate_is_over_the_values_in_key_order() {
    let w = rows_world();
    let cat = "books.example.org/cat(row: *)";
    // cat a: r2 20, r4 5, r6 7.
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {cat}, first), \"a\")"), EUR), "20");
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {cat}, last), \"a\")"), EUR), "7");
    // A group of one: first, last, min and max are the value.
    for agg in ["first", "last", "min", "max", "sum", "mean", "median"] {
        assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {cat}, {agg}), \"c\")"), EUR), "40", "{agg}");
    }
}

#[test]
fn a_scan_of_the_groups_is_a_running_balance_by_day() {
    // The text's example: the balance at the end of each day that has a movement.
    let w = rows_world();
    for (d, want) in [("2025-01-01", "60"), ("2025-01-02", "100"), ("2025-01-03", "112")] {
        assert_eq!(ok(&w, &format!("at(scan(group({AMOUNT}, {DAY}, sum), sum), {d})"), EUR), want, "{d}");
    }
    assert_eq!(ok(&w, &format!("last(scan(group({AMOUNT}, {DAY}, sum), sum))"), EUR), "112");
}

// ---------------------------------------------------------------------------------------------
// Group keys, and the key `by`.

#[test]
fn the_other_open_arguments_are_group_keys() {
    // line(region, row): (n, r1) 1, (s, r1) 2, (n, r2) 3, (s, r3) 4, (n, r3) 5; line_day: r1, r2 on 01-01, r3 on 01-02.
    let w = rows_world();
    let g = "group(books.example.org/line(region: *, row: *), books.example.org/line_day(row: *), sum)";
    // One member for each (day, region): (01-01, n) 4, (01-01, s) 2, (01-02, n) 5, (01-02, s) 4.
    assert_eq!(ok(&w, &format!("count({g})"), COUNT), "4");
    assert_eq!(ok(&w, &format!("at(at({g}, 2025-01-01, along: by), \"n\")"), EUR), "4");
    assert_eq!(ok(&w, &format!("at(at({g}, 2025-01-01, along: by), \"s\")"), EUR), "2");
    assert_eq!(ok(&w, &format!("at(at({g}, 2025-01-02, along: by), \"n\")"), EUR), "5");
    assert_eq!(ok(&w, &format!("sum(at({g}, 2025-01-02, along: by))"), EUR), "9");
    assert_eq!(ok(&w, &format!("sum({g})"), EUR), "15");
    // Along the group key instead: the region n over the days.
    assert_eq!(ok(&w, &format!("sum(at({g}, \"n\", along: region))"), EUR), "9");
}

#[test]
fn the_key_by_is_not_a_valid_time_argument() {
    let w = rows_world();
    // Two open arguments, neither a valid-time one: a lookup needs `along`.
    let g = "group(books.example.org/line(region: *, row: *), books.example.org/line_day(row: *), sum)";
    assert_eq!(w.refused(&format!("sum(at({g}, 2025-01-01))"), &[], EUR), "E_FORMULA_ALONG");
    // With a valid-time key beside `by` (both dates), the lookup defaults to the valid-time one:
    // dated(day, row): (02-01, r1) 1, (02-01, r2) 5, (02-02, r1) 3; by = day(row): r1 01-02, r2 01-01.
    let g = "group(books.example.org/dated(day: *, row: *), books.example.org/day(row: *), sum)";
    assert_eq!(ok(&w, &format!("sum(at({g}, 2025-02-01))"), EUR), "6");
    assert_eq!(ok(&w, &format!("sum(at({g}, 2025-02-02))"), EUR), "3");
    assert_eq!(ok(&w, &format!("at(at({g}, 2025-02-01), 2025-01-01)"), EUR), "5");
}

// ---------------------------------------------------------------------------------------------
// Ties, key order and the types of `by`.

#[test]
fn groups_are_in_the_order_of_the_type_of_by() {
    let w = rows_world();
    let first_last = |by: &str, ret: &str| {
        (
            ok(&w, &format!("first(group({AMOUNT}, {by}, sum))"), ret),
            ok(&w, &format!("last(group({AMOUNT}, {by}, sum))"), ret),
        )
    };
    // Dates, chronologically.
    assert_eq!(first_last(DAY, EUR), ("60".to_string(), "12".to_string()));
    // Strings, by code point: a (r2 + r4 + r6), c (r5).
    assert_eq!(first_last("books.example.org/cat(row: *)", EUR), ("32".to_string(), "40".to_string()));
    // Booleans, false before true: false r2 + r4; true r1 + r3 + r5 + r6.
    assert_eq!(first_last("books.example.org/flag(row: *)", EUR), ("25".to_string(), "87".to_string()));
    // Numbers, numerically (2, 9, 10, 100; as text "10" would come first): rank 2 is r2 + r4, rank 100 is r6.
    assert_eq!(first_last("books.example.org/rank(row: *)", EUR), ("25".to_string(), "7".to_string()));
    // The second group by number is rank 9.
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, books.example.org/rank(row: *), sum), 9)"), EUR), "40");
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, books.example.org/flag(row: *), sum), true)"), EUR), "87");
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, books.example.org/flag(row: *), sum), false)"), EUR), "25");
}

#[test]
fn ties_in_by_are_one_group_whose_members_are_in_key_order() {
    let w = rows_world();
    // r2 and r4 share seq 1 and rank 2: first is the earlier key (r2 = 20), last the later (r4 = 5).
    let seq = "books.example.org/seq(row: *)";
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {seq}, first), 1)"), EUR), "20");
    assert_eq!(ok(&w, &format!("at(group({AMOUNT}, {seq}, last), 1)"), EUR), "5");
    // The groups are three, not six, and the number of members is kept.
    assert_eq!(ok(&w, &format!("count(group({AMOUNT}, {seq}, count))"), COUNT), "3");
    assert_eq!(ok(&w, &format!("sum(group({AMOUNT}, {seq}, count))"), COUNT), "6");
}

#[test]
fn by_may_be_the_same_slice_and_it_is_read_once() {
    let w = rows_world();
    // Every amount is distinct: six groups of one. The same slice read twice is one lineage entry.
    let src = format!("count(group({AMOUNT}, {AMOUNT}, count))");
    let r = w.eval(&src, COUNT).unwrap();
    assert_eq!(value_text(&r), "6");
    assert_eq!(lineage(&r), vec![w.slice_entry("books.example.org/amount", &[("row", None)], ASOF)]);
}

// ---------------------------------------------------------------------------------------------
// Empty slices.

#[test]
fn an_empty_slice_gives_an_empty_slice() {
    let w = rows_world();
    let g = format!("group(books.example.org/nothing(row: *), {DAY}, sum)");
    assert_eq!(ok(&w, &format!("count({g})"), COUNT), "0");
    assert_eq!(ok(&w, &format!("sum({g})"), EUR), "0");
    assert_eq!(code_eval(&w, &format!("min({g})"), EUR), "E_FORMULA_EMPTY");
    assert_eq!(code_eval(&w, &format!("mean({g})"), EUR), "E_FORMULA_EMPTY");
    assert_eq!(code_eval(&w, &format!("at({g}, 2025-01-01)"), EUR), "E_FORMULA_ABSENT");
    assert_eq!(ok(&w, &format!("otherwise(min({g}), 0 EUR)"), EUR), "0");
    // Both slices are read, so the empty one is an entry too (15.13: an entry with no members).
    let r = w.eval(&format!("count({g})"), COUNT).unwrap();
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/nothing", &[("row", None)], ASOF),
            w.slice_entry("books.example.org/day", &[("row", None)], ASOF),
        ])
    );
    // nodes 4; the reads (1 + 0) and (1 + 6); no member to group or count.
    assert_eq!(r.fuel_used, 12);
}

#[test]
fn a_by_with_no_member_leaves_every_member_without_a_partner() {
    let w = rows_world();
    let src = format!("count(group({AMOUNT}, books.example.org/nothing_day(row: *), sum))");
    assert_eq!(code_eval(&w, &src, COUNT), "E_FORMULA_ABSENT");
}

// ---------------------------------------------------------------------------------------------
// A member without a partner: `E_FORMULA_ABSENT` (the text overrides the design), caught by `otherwise`.

#[test]
fn a_member_without_a_by_fails_and_otherwise_catches_it() {
    let w = rows_world();
    // r6 has no day_partial.
    let g = format!("group({AMOUNT}, books.example.org/day_partial(row: *), sum)");
    assert_eq!(code_eval(&w, &format!("sum({g})"), EUR), "E_FORMULA_ABSENT");
    assert_eq!(ok(&w, &format!("otherwise(sum({g}), 0 EUR)"), EUR), "0");
    assert_eq!(ok(&w, &format!("otherwise(sum({g}), sum({AMOUNT}))"), EUR), "112");
    // To leave members out, filter first: the body then says which.
    let g = format!("group(filter({AMOUNT}, (v, row) -> row <> \"r6\"), books.example.org/day_partial(row: *), sum)");
    assert_eq!(ok(&w, &format!("sum({g})"), EUR), "105");
    // `last_by` over the same pair leaves the member out (an inner join), so the two differ.
    assert_eq!(ok(&w, &format!("last_by({AMOUNT}, books.example.org/day_partial(row: *))"), EUR), "5");
}

// ---------------------------------------------------------------------------------------------
// Every code the text names, at define time.

#[test]
fn join_refusals() {
    let w = rows_world();
    // `by` has an open argument that `slice` binds or does not have (the rule of `last_by`).
    assert_eq!(
        w.refused(&format!("sum(group({AMOUNT}, books.example.org/line(region: *, row: *), sum))"), &[], EUR),
        "E_FORMULA_JOIN"
    );
    assert_eq!(
        w.refused(
            "sum(group(books.example.org/line(region: \"n\", row: *), books.example.org/line(region: *, row: *), sum))",
            &[],
            EUR
        ),
        "E_FORMULA_JOIN"
    );
    // The same open name with another key type.
    assert_eq!(
        w.refused(&format!("sum(group({AMOUNT}, books.example.org/by_num(row: *), sum))"), &[], EUR),
        "E_FORMULA_JOIN"
    );
    // A group key named `by`.
    assert_eq!(
        w.refused(&format!("sum(group(books.example.org/by_keyed(by: *, row: *), {DAY}, sum))"), &[], EUR),
        "E_FORMULA_JOIN"
    );
}

#[test]
fn type_refusals() {
    let w = rows_world();
    // `by` of blobs.
    assert_eq!(
        w.refused(&format!("sum(group({AMOUNT}, books.example.org/blob_of(row: *), sum))"), &[], EUR),
        "E_FORMULA_TYPE"
    );
    // Inferred from `last_by` and the word "slice" in the text: a scalar or a single-cell read is not a slice.
    assert_eq!(w.refused(&format!("sum(group({AMOUNT}, 1 EUR, sum))"), &[], EUR), "E_FORMULA_TYPE");
    assert_eq!(
        w.refused(&format!("sum(group(books.example.org/amount(row: \"r1\"), {DAY}, sum))"), &[], EUR),
        "E_FORMULA_TYPE"
    );
}

#[test]
fn a_by_whose_unit_varies_by_member_is_unit_unknown() {
    let w = rows_world();
    let src =
        "sum(group(books.example.org/held(accession: *, unit: *), books.example.org/size(accession: *, unit: *), sum))";
    assert_eq!(w.refused(src, &[], EUR), "E_FORMULA_UNIT_UNKNOWN");
}

#[test]
fn the_aggregate_is_an_aggregate_name_and_the_arity_is_three() {
    let w = rows_world();
    assert_eq!(w.refused(&format!("sum(group({AMOUNT}, {DAY}, total))"), &[], EUR), "E_FORMULA_ENUM");
    assert_eq!(w.refused(&format!("sum(group({AMOUNT}, {DAY}, \"sum\"))"), &[], EUR), "E_FORMULA_ENUM");
    assert_eq!(w.refused(&format!("sum(group({AMOUNT}, {DAY}))"), &[], EUR), "E_FORMULA_ARITY");
    assert_eq!(w.refused(&format!("sum(group({AMOUNT}))"), &[], EUR), "E_FORMULA_ARITY");
    assert_eq!(w.refused(&format!("sum(group({AMOUNT}, {DAY}, sum, sum))"), &[], EUR), "E_FORMULA_ARITY");
}

#[test]
fn the_result_is_a_slice_and_not_a_scalar_body() {
    let w = rows_world();
    assert_eq!(w.refused(&format!("group({AMOUNT}, {DAY}, sum)"), &[], EUR), "E_FORMULA_SLICE_VALUE");
}

// ---------------------------------------------------------------------------------------------
// Lineage and fuel.

#[test]
fn both_slices_are_entries_in_ascending_order() {
    let w = rows_world();
    let r = w.eval(&format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-01)"), EUR).unwrap();
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/amount", &[("row", None)], ASOF),
            w.slice_entry("books.example.org/day", &[("row", None)], ASOF),
        ])
    );
    // Only the two slices that are read: not the other functions of the world.
    assert_eq!(lineage(&r).len(), 2);
    // With a group key, the same: one entry for each function read.
    let g = "group(books.example.org/line(region: *, row: *), books.example.org/line_day(row: *), sum)";
    let r = w.eval(&format!("sum({g})"), EUR).unwrap();
    assert_eq!(
        lineage(&r),
        sorted(vec![
            w.slice_entry("books.example.org/line", &[("region", None), ("row", None)], ASOF),
            w.slice_entry("books.example.org/line_day", &[("row", None)], ASOF),
        ])
    );
}

#[test]
fn a_correction_to_by_changes_the_groups_and_the_entry() {
    // r1's day corrected from 2025-01-02 to 2025-01-03 (a later `tx`): the next read as of later has the new figures.
    let mut w = rows_world();
    let before = w.eval(&format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-03)"), EUR).unwrap();
    assert_eq!(value_text(&before), "12");
    w.put("books.example.org/day", &[("row", "string", "r1")], "date", "2025-01-03", "2026-04-01T00:00:00.000000Z");
    let early = w
        .eval_at(&format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-03)"), EUR, "2026-03-01T00:00:00.000000Z", None)
        .unwrap();
    assert_eq!(value_text(&early), "12");
    let late = w.eval(&format!("at(group({AMOUNT}, {DAY}, sum), 2025-01-03)"), EUR).unwrap();
    assert_eq!(value_text(&late), "22");
    assert_ne!(lineage(&early), lineage(&late));
    assert_eq!(lineage(&late)[..].len(), 2);
}

#[test]
fn fuel_is_the_members_of_slice_besides_its_nodes_and_reads() {
    let w = rows_world();
    // count, group and two reads: 4 nodes; the reads 7 + 7; group 6; count over the 3 groups: 3.
    let src = format!("count(group({AMOUNT}, {DAY}, sum))");
    assert_eq!(w.eval(&src, COUNT).unwrap().fuel_used, 27);
    assert_eq!(w.eval_at(&src, COUNT, ASOF, Some(27)).unwrap().fuel_used, 27);
    assert_eq!(w.eval_at(&src, COUNT, ASOF, Some(26)).unwrap_err(), "E_FORMULA_BUDGET");
    // The aggregate does not change the charge, but a median costs n times the bit length of n: 6 * 3 = 18, not 6.
    let med = format!("count(group({AMOUNT}, {DAY}, median))");
    assert_eq!(w.eval(&med, COUNT).unwrap().fuel_used, 27 + 12);
    for agg in ["mean", "min", "max", "first", "last", "stdev_p", "count"] {
        let s = format!("count(group({AMOUNT}, {DAY}, {agg}))");
        assert_eq!(w.eval(&s, COUNT).unwrap().fuel_used, 27, "{agg}");
    }
}

// ---------------------------------------------------------------------------------------------
// The composite of section 10: the running balance of each day, and the year's lowest balance.

#[test]
fn the_lowest_balance_of_the_year_on_40_made_up_rows() {
    for seed in [0x5eed_0001u64, 0x5eed_0002, 0x5eed_0003] {
        let rows = made_up_rows(seed);
        let w = books_world(&rows);
        let mut seen_negative = false;
        for account in ["A", "B", "C"] {
            for (from, to) in [
                ("2025-01-01", "2025-12-31"),
                ("2025-03-01", "2025-09-30"),
                ("2025-06-15", "2025-06-15"),
                ("2024-01-01", "2024-12-31"),
                ("2025-11-01", "2026-12-31"),
            ] {
                let (want, _) = lowest(&rows, account, from, to);
                seen_negative |= want < 0;
                let got = w
                    .eval_with(
                        LOW_BODY,
                        &LOW_ARGS,
                        &[("account", "string", account), ("from", "date", from), ("to", "date", to)],
                        EUR,
                        ASOF,
                        None,
                    )
                    .unwrap_or_else(|c| panic!("seed {seed:#x} {account} {from}..{to}: {c}"));
                assert_eq!(value_text(&got), cents(want), "seed {seed:#x} {account} {from}..{to}");
            }
        }
        assert!(seen_negative, "the data should reach a negative balance (seed {seed:#x})");
    }
}

#[test]
fn the_running_balance_of_each_day_is_the_scan_of_the_groups() {
    let rows = made_up_rows(0x5eed_0004);
    let w = books_world(&rows);
    let (_, run) = lowest(&rows, "A", "2025-01-01", "2025-12-31");
    assert!(run.len() > 20, "{}", run.len());
    let body = "let moved = books.example.org/mv_net(row: *) * map(books.example.org/mv_account(row: *), a -> if a = account then 1 else 0) \
        - (books.example.org/mv_net(row: *) + books.example.org/mv_vat(row: *)) * map(books.example.org/mv_other(row: *), a -> if a = account then 1 else 0) in \
        at(scan(group(moved, books.example.org/mv_date(row: *), sum), sum), day)";
    for (d, bal) in &run {
        let got = w
            .eval_with(
                body,
                &[("account", KEY_S), ("day", KEY_D)],
                &[("account", "string", "A"), ("day", "date", d)],
                EUR,
                ASOF,
                None,
            )
            .unwrap_or_else(|c| panic!("{d}: {c}"));
        assert_eq!(value_text(&got), cents(*bal), "{d}");
    }
    // A day without a row has no member.
    let quiet = (0..365).map(day_of_2025).find(|d| !run.iter().any(|(r, _)| r == d)).unwrap();
    let c = w
        .eval_with(
            body,
            &[("account", KEY_S), ("day", KEY_D)],
            &[("account", "string", "A"), ("day", "date", &quiet)],
            EUR,
            ASOF,
            None,
        )
        .unwrap_err();
    assert_eq!(c, "E_FORMULA_ABSENT");
}

#[test]
fn the_composite_reads_the_five_row_slices_and_nothing_else() {
    let rows = made_up_rows(0x5eed_0005);
    let w = books_world(&rows);
    let r = w
        .eval_with(
            LOW_BODY,
            &LOW_ARGS,
            &[("account", "string", "A"), ("from", "date", "2025-01-01"), ("to", "date", "2025-12-31")],
            EUR,
            ASOF,
            None,
        )
        .unwrap();
    let names = ["mv_net", "mv_vat", "mv_date", "mv_account", "mv_other"];
    let want = sorted(
        names.iter().map(|n| w.slice_entry(&format!("books.example.org/{n}"), &[("row", None)], ASOF)).collect(),
    );
    assert_eq!(lineage(&r), want);
}

// ---------------------------------------------------------------------------------------------
// Names usable as before where they are not calls.

#[test]
fn group_is_still_a_variable_an_argument_and_a_lambda_parameter() {
    let w = rows_world();
    // A word not followed by `(` is a variable (15.2.1 rule 5).
    assert_eq!(ok(&w, "let group = 2 in group * 3", ONE), "6");
    assert_eq!(
        w.eval_with("group + 1", &[("group", KEY_N)], &[("group", "number", "4")], ONE, ASOF, None)
            .map(|r| value_text(&r)),
        Ok("5".to_string())
    );
    assert_eq!(ok(&w, &format!("sum(map({AMOUNT}, group -> group * 2))"), EUR), "224");
    // Also `by`, which the text uses as the name of the key.
    assert_eq!(ok(&w, &format!("sum(map({AMOUNT}, by -> by))"), EUR), "112");
}

#[test]
fn a_qualified_function_called_group_is_read_as_before() {
    let mut w = rows_world();
    w.stored("books.example.org/group", &[("row", KEY_S)], EUR);
    w.put_s("books.example.org/group", &[("row", "r1")], "number", "9");
    assert_eq!(ok(&w, "books.example.org/group(row: \"r1\")", EUR), "9");
    assert_eq!(ok(&w, "sum(books.example.org/group(row: *))", EUR), "9");
    // And a function whose argument is called `group`.
    w.stored("books.example.org/by_group", &[("group", KEY_S)], EUR);
    w.put_s("books.example.org/by_group", &[("group", "g")], "number", "3");
    assert_eq!(ok(&w, "books.example.org/by_group(group: \"g\")", EUR), "3");
}

#[test]
fn no_existing_vector_body_calls_group() {
    // Before this change `group(` was E_FORMULA_UNKNOWN_FUNCTION, so no valid body used it; the vectors that
    // mention the word use it as a name (an argument or a label), which stays as it was.
    let mut found = Vec::new();
    let mut stack =
        vec![common::root(), std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-local")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                let text = std::fs::read_to_string(&p).unwrap();
                for name in ["follow(", "group("] {
                    for (i, _) in text.match_indices(name) {
                        let before = text[..i].chars().next_back().unwrap_or(' ');
                        if !(before.is_alphanumeric() || before == '_' || before == '/' || before == '.') {
                            found.push(format!("{} {name}", p.display()));
                        }
                    }
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:?}");
}
