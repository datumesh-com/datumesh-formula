//! The view mark (PLAN-class-layer piece 5; SPEC 7, 15.5, 16.3, 16.7): an argument of a function may
//! carry `"view": true`. When a formula calls a function or a method and omits an argument that is
//! marked so, the caller's own argument of the same name and type, itself marked, is passed. It is
//! filled in at define, so the stored body prints it in full and is the text written out. A
//! caller without such an argument (none of that name, another type, not marked) leaves the
//! argument missing, `E_FORMULA_ARG_MISSING`, as today. An explicit argument wins. The fill comes
//! before a default inside a formula; in a request the mark does nothing and the default serves.
//!
//! The member name `view` is provisional. Where the plan is silent the expectation is stated in a
//! comment and in the report of the test writer; the shadowing cases follow 15.8's
//! `E_FORMULA_SHADOW` and D57 (no cell reads inside lambdas).

mod common;

use datumesh_core::json;
use datumesh_core::FunctionDescriptor;
use datumesh_formula::call::{parse_call, MapCallEnv};
use datumesh_formula::definition::{define_function, define_method};
use datumesh_formula::{check_descriptor, define, Compiled, Env};

const AT: &str = "2026-06-01T00:00:00.000000Z";
const CLASS: &str = "calc.example.net/company";

// ---------------------------------------------------------------------------------------------
// The world: functions that carry the mark, and a class whose method does.

const DATE_VIEW: &str = r#""date": {"type": "date", "valid": true, "view": true}"#;
const COMPANY: &str = r#""company": {"type": "string", "valid": false}"#;
const ONE: &str = r#"{"type": "number", "unit": "1"}"#;

/// A stored function descriptor (text) with these arguments (text of the members) and order.
fn stored(args: &str, order: &str) -> String {
    format!(
        r#"{{"code": {{"body": "", "lang": "stored"}}, "inputs": [],
        "signature": {{"args": {{{args}}}, "order": [{order}], "returns": {ONE}}}}}"#
    )
}

/// The signature (text) of a function being defined, with these arguments and order.
fn sig(args: &str, order: &str) -> String {
    format!(r#"{{"args": {{{args}}}, "order": [{order}], "returns": {ONE}}}"#)
}

fn hash_of(descriptor: &str) -> String {
    FunctionDescriptor::from_value(&json::parse(descriptor.as_bytes()).unwrap())
        .unwrap_or_else(|e| panic!("{descriptor}: {e:?}"))
        .hash()
}

/// The functions of the world, by name.
fn functions() -> Vec<(String, String)> {
    let key = r#""id": {"type": "string", "valid": false, "key_normalisation": "upper_ascii"}"#;
    vec![
        // The callee with a view argument.
        ("calc.example.net/leaf".into(), stored(&format!("{COMPANY}, {DATE_VIEW}"), r#""company", "date""#)),
        // Both a view mark and `default: asof`.
        (
            "calc.example.net/leaf_default".into(),
            stored(
                &format!(r#"{COMPANY}, "date": {{"type": "date", "valid": true, "view": true, "default": "asof"}}"#),
                r#""company", "date""#,
            ),
        ),
        // A literal default beside the mark.
        (
            "calc.example.net/leaf_literal".into(),
            stored(
                &format!(
                    r#"{COMPANY}, "basis": {{"type": "string", "valid": false, "view": true, "default": "gaap"}}"#
                ),
                r#""company", "basis""#,
            ),
        ),
        // The same argument without the mark: required.
        (
            "calc.example.net/leaf_plain".into(),
            stored(&format!(r#"{COMPANY}, "date": {{"type": "date", "valid": true}}"#), r#""company", "date""#),
        ),
        // The mark on an argument of another type under the same name.
        (
            "calc.example.net/leaf_instant".into(),
            stored(
                &format!(r#"{COMPANY}, "date": {{"type": "instant", "valid": true, "view": true}}"#),
                r#""company", "date""#,
            ),
        ),
        // Two marked arguments.
        (
            "calc.example.net/leaf_two".into(),
            stored(
                &format!(r#"{COMPANY}, {DATE_VIEW}, "scenario": {{"type": "string", "valid": false, "view": true}}"#),
                r#""company", "date", "scenario""#,
            ),
        ),
        // A marked argument that is not last in the order.
        (
            "calc.example.net/leaf_first".into(),
            stored(&format!(r#"{DATE_VIEW}, "kind": {{"type": "string", "valid": false}}"#), r#""date", "kind""#),
        ),
        // The method of the class.
        (format!("{CLASS}/revenue"), stored(&format!("{key}, {DATE_VIEW}"), r#""id", "date""#)),
        // The method whose body the this tests define (a placeholder of its signature).
        (format!("{CLASS}/total"), stored(&format!("{key}, {DATE_VIEW}"), r#""id", "date""#)),
    ]
}

fn class_text() -> String {
    let fs = functions();
    let h = |n: &str| hash_of(&fs.iter().find(|(k, _)| k == &format!("{CLASS}/{n}")).unwrap().1);
    format!(
        r#"{{"keys": {{"id": {{"key_normalisation": "upper_ascii", "type": "string"}}}},
        "methods": {{"revenue": "{}", "total": "{}"}}, "order": ["id"],
        "steward": {{"namespace": "calc.example.net", "process": "https://calc.example.net/classes/change"}}}}"#,
        h("revenue"),
        h("total")
    )
}

/// The environment text of a definition: its name, signature and optionally the class it is a method of.
fn env_text(name: &str, signature: &str, method_of: Option<&str>) -> String {
    let fns: Vec<String> = functions().iter().map(|(n, d)| format!("\"{n}\": {d}")).collect();
    let m = method_of.map(|c| format!(r#", "method_of": "{c}""#)).unwrap_or_default();
    format!(
        r#"{{"name": "{name}", "signature": {signature}, "functions": {{{}}}, "classes": {{"{CLASS}": {}}}{m}}}"#,
        fns.join(", "),
        class_text()
    )
}

fn env(name: &str, signature: &str, method_of: Option<&str>) -> Env {
    let text = env_text(name, signature, method_of);
    Env::from_value(&json::parse(text.as_bytes()).unwrap()).unwrap_or_else(|e| panic!("env: {e}"))
}

/// The callers' signatures.
fn caller_view() -> String {
    sig(&format!("{COMPANY}, {DATE_VIEW}"), r#""company", "date""#)
}
fn caller_unmarked() -> String {
    sig(&format!(r#"{COMPANY}, "date": {{"type": "date", "valid": true}}"#), r#""company", "date""#)
}
fn caller_without() -> String {
    sig(COMPANY, r#""company""#)
}
fn caller_instant() -> String {
    sig(&format!(r#"{COMPANY}, "date": {{"type": "instant", "valid": true, "view": true}}"#), r#""company", "date""#)
}
fn caller_other_name() -> String {
    sig(&format!(r#"{COMPANY}, "day": {{"type": "date", "valid": true, "view": true}}"#), r#""company", "day""#)
}

fn def(src: &str, caller: &str) -> Result<Compiled, String> {
    define(src, &env("calc.example.net/caller", caller, None)).map_err(|e| e.code.as_str().to_string())
}

fn ok(src: &str, caller: &str) -> Compiled {
    define(src, &env("calc.example.net/caller", caller, None)).unwrap_or_else(|e| panic!("{src}: {e}"))
}

fn jcs(c: &Compiled) -> String {
    String::from_utf8(c.ast.to_jcs()).unwrap()
}

const MISSING: &str = "E_FORMULA_ARG_MISSING";

// ---------------------------------------------------------------------------------------------
// The fill, and what it prints.

/// The omitted argument is the caller's own, filled in at define: the body prints it in full, and is
/// the body, the AST, the hash and the inputs of the text written out.
#[test]
fn an_omitted_view_argument_is_filled_in_and_printed_in_full() {
    let short = ok("calc.example.net/leaf(company: company)", &caller_view());
    assert_eq!(short.body, "calc.example.net/leaf(company: company, date: date)\n");
    assert_eq!(short.inputs, ["calc.example.net/leaf"]);
    let full = ok("calc.example.net/leaf(company: company, date: date)", &caller_view());
    assert_eq!(short.body, full.body);
    assert_eq!(jcs(&short), jcs(&full));
    assert_eq!(short.ast.hash(), full.ast.hash());
    assert_eq!(short.inputs, full.inputs);
    // A positional argument before the omitted one: the mark fills the rest.
    let positional = ok("calc.example.net/leaf(company)", &caller_view());
    assert_eq!(positional.body, short.body);
    // Inside an expression.
    assert_eq!(
        ok("calc.example.net/leaf(company: company) * 2", &caller_view()).body,
        "calc.example.net/leaf(company: company, date: date) * 2\n"
    );
    // A marked argument that is not last in the order is filled by name, not by place.
    assert_eq!(
        ok(r#"calc.example.net/leaf_first(kind: "x")"#, &caller_view()).body,
        "calc.example.net/leaf_first(date: date, kind: \"x\")\n"
    );
}

/// Two marked arguments are each filled from the caller's own.
#[test]
fn every_marked_argument_is_filled() {
    let caller = sig(
        &format!(r#"{COMPANY}, {DATE_VIEW}, "scenario": {{"type": "string", "valid": false, "view": true}}"#),
        r#""company", "date", "scenario""#,
    );
    let c = ok("calc.example.net/leaf_two(company: company)", &caller);
    assert_eq!(c.body, "calc.example.net/leaf_two(company: company, date: date, scenario: scenario)\n");
    // One of them explicit: only the other is filled.
    let c = ok(r#"calc.example.net/leaf_two(company: company, scenario: "base")"#, &caller);
    assert_eq!(c.body, "calc.example.net/leaf_two(company: company, date: date, scenario: \"base\")\n");
    // The caller has one of the two only: the other is missing.
    assert_eq!(def("calc.example.net/leaf_two(company: company)", &caller_view()).unwrap_err(), MISSING);
}

/// A formula that prints a filled body defines the same function as the one written out: the
/// descriptor and so the function hash are the same, and the body reads back to itself.
#[test]
fn the_filled_body_is_the_function_written_out_and_parses_back() {
    let callees = env("calc.example.net/unused", &caller_view(), None);
    let signature = json::parse(caller_view().as_bytes()).unwrap();
    let no_aliases = Default::default();
    let short = define_function(
        "calc.example.net/caller",
        "calc.example.net/leaf(company: company)",
        &signature,
        &no_aliases,
        &callees,
        AT,
    )
    .unwrap();
    let full = define_function(
        "calc.example.net/caller",
        "calc.example.net/leaf(company: company, date: date)",
        &signature,
        &no_aliases,
        &callees,
        AT,
    )
    .unwrap();
    assert_eq!(short.fn_hash, full.fn_hash);
    assert_eq!(short.bytes, full.bytes);
    assert_eq!(short.descriptor.canonical(), full.descriptor.canonical());
    assert_eq!(short.callees, full.callees);
    // The stored body has no trace of the omission and is a valid stored body (check_descriptor).
    let body = &short.compiled.body;
    assert_eq!(body, "calc.example.net/leaf(company: company, date: date)\n");
    let e = env("calc.example.net/caller", &caller_view(), None);
    check_descriptor("calc.example.net/caller", &json::parse(&short.bytes).unwrap(), &e).unwrap();
    // Parse back: the printed body defines to the same AST and the same body.
    let again = define(body, &e).unwrap();
    assert_eq!(again.body, *body);
    assert_eq!(again.ast, short.compiled.ast);
}

/// The mark is in the descriptor, so a function that uses it has its own hash; the marked and the
/// unmarked signature of one body are two functions (7: part of the cell's address like any argument).
#[test]
fn a_function_that_carries_the_mark_has_its_own_hash() {
    let callees = env("calc.example.net/unused", &caller_view(), None);
    let no_aliases = Default::default();
    let define_with = |signature: &str, src: &str| {
        define_function(
            "calc.example.net/caller",
            src,
            &json::parse(signature.as_bytes()).unwrap(),
            &no_aliases,
            &callees,
            AT,
        )
        .unwrap()
    };
    let src = "calc.example.net/leaf_plain(company: company, date: date)";
    let marked = define_with(&caller_view(), src);
    let unmarked = define_with(&caller_unmarked(), src);
    assert_eq!(marked.compiled.body, unmarked.compiled.body);
    assert_ne!(marked.fn_hash, unmarked.fn_hash);
    // Two month ends of one marked function are two cells: the mark does not take `date` out of the address.
    let sig_value = json::parse(caller_view().as_bytes()).unwrap();
    let d = FunctionDescriptor::from_value(&marked.descriptor.to_value()).unwrap();
    assert_eq!(d.hash(), marked.fn_hash);
    let text = String::from_utf8(sig_value.to_jcs()).unwrap();
    assert!(text.contains(r#""valid":true,"view":true"#), "{text}");
}

// ---------------------------------------------------------------------------------------------
// Three levels, explicit at one, and the faults.

/// Passed through three levels: `top` calls `mid` calls `leaf` and says nothing of the date. Each
/// level is defined and stored in full; `top`'s stored body names the date for `mid`, `mid`'s for `leaf`.
#[test]
fn passed_through_three_levels() {
    let mut world = env("calc.example.net/unused", &caller_view(), None);
    let signature = json::parse(caller_view().as_bytes()).unwrap();
    let no_aliases = Default::default();
    let leaf = "calc.example.net/leaf";
    let mid = define_function(
        "calc.example.net/mid",
        &format!("{leaf}(company: company) + 1"),
        &signature,
        &no_aliases,
        &world,
        AT,
    )
    .unwrap();
    assert_eq!(mid.compiled.body, "calc.example.net/leaf(company: company, date: date) + 1\n");
    world.add_function("calc.example.net/mid", &mid.descriptor.to_value()).unwrap();
    let top = define_function(
        "calc.example.net/top",
        "calc.example.net/mid(company: company) * 2",
        &signature,
        &no_aliases,
        &world,
        AT,
    )
    .unwrap();
    assert_eq!(top.compiled.body, "calc.example.net/mid(company: company, date: date) * 2\n");
    world.add_function("calc.example.net/top", &top.descriptor.to_value()).unwrap();
    let apex = define_function(
        "calc.example.net/apex",
        "calc.example.net/top(company: company) - calc.example.net/mid(company: company)",
        &signature,
        &no_aliases,
        &world,
        AT,
    )
    .unwrap();
    assert_eq!(
        apex.compiled.body,
        "calc.example.net/top(company: company, date: date) - calc.example.net/mid(company: company, date: date)\n"
    );
    // Each level is the written-out function.
    let written = define_function(
        "calc.example.net/top",
        "calc.example.net/mid(company: company, date: date) * 2",
        &signature,
        &no_aliases,
        &world,
        AT,
    )
    .unwrap();
    assert_eq!(written.fn_hash, top.fn_hash);
    assert_eq!(top.callees.keys().collect::<Vec<_>>(), ["calc.example.net/mid"]);
}

/// An explicit argument always wins, at any one level: the caller's own `date` is not used and the
/// literal is printed as written.
#[test]
fn an_explicit_argument_wins() {
    let c = ok("calc.example.net/leaf(company: company, date: 2026-01-31)", &caller_view());
    assert_eq!(c.body, "calc.example.net/leaf(company: company, date: 2026-01-31)\n");
    // An expression of the caller's own arguments.
    let c = ok("calc.example.net/leaf(company: company, date: add_days(date, 1))", &caller_view());
    assert!(c.body.starts_with("calc.example.net/leaf(company: company, date: "), "{}", c.body);
    assert!(!c.body.contains("date: date)"), "{}", c.body);
    // An explicit one in a caller that has no view argument at all (so it needs none).
    let c = ok("calc.example.net/leaf(company: company, date: 2026-01-31)", &caller_without());
    assert_eq!(c.body, "calc.example.net/leaf(company: company, date: 2026-01-31)\n");
    // One level of three: the middle function gives its own date and the top fills only its call to mid.
    let mut world = env("calc.example.net/unused", &caller_view(), None);
    let signature = json::parse(caller_view().as_bytes()).unwrap();
    let no_aliases = Default::default();
    let mid = define_function(
        "calc.example.net/mid",
        "calc.example.net/leaf(company: company, date: 2026-01-31)",
        &signature,
        &no_aliases,
        &world,
        AT,
    )
    .unwrap();
    world.add_function("calc.example.net/mid", &mid.descriptor.to_value()).unwrap();
    let top = define_function(
        "calc.example.net/top",
        "calc.example.net/mid(company: company)",
        &signature,
        &no_aliases,
        &world,
        AT,
    )
    .unwrap();
    assert_eq!(top.compiled.body, "calc.example.net/mid(company: company, date: date)\n");
}

/// An explicit open argument or range is explicit too: the mark does not turn it into a fill.
#[test]
fn an_explicit_open_argument_is_not_filled() {
    let c = ok("sum(calc.example.net/leaf(company: *, date: *))", &caller_view());
    assert_eq!(c.body, "sum(calc.example.net/leaf(company: *, date: *))\n");
}

/// No view argument in the caller: the argument is missing, as it is today.
#[test]
fn a_caller_without_the_argument_leaves_it_missing() {
    assert_eq!(def("calc.example.net/leaf(company: company)", &caller_without()).unwrap_err(), MISSING);
    // A caller whose argument has another name.
    assert_eq!(def("calc.example.net/leaf(company: company)", &caller_other_name()).unwrap_err(), MISSING);
    // Not marked in the caller: a plain argument is not a view argument.
    assert_eq!(def("calc.example.net/leaf(company: company)", &caller_unmarked()).unwrap_err(), MISSING);
    // The same fault, with the same code, for an unmarked callee: the mark of the caller alone fills nothing.
    assert_eq!(def("calc.example.net/leaf_plain(company: company)", &caller_view()).unwrap_err(), MISSING);
    // Without a view argument anywhere the fault is today's for a required argument.
    assert_eq!(def("calc.example.net/leaf_plain(company: company)", &caller_unmarked()).unwrap_err(), MISSING);
}

/// A caller's argument of the same name and another type is not passed.
#[test]
fn an_argument_of_another_type_is_not_passed() {
    // The callee's `date` is a date, the caller's an instant: both marked.
    assert_eq!(def("calc.example.net/leaf(company: company)", &caller_instant()).unwrap_err(), MISSING);
    // And the other way round.
    assert_eq!(def("calc.example.net/leaf_instant(company: company)", &caller_view()).unwrap_err(), MISSING);
    // Same type: fine.
    assert_eq!(
        ok("calc.example.net/leaf_instant(company: company)", &caller_instant()).body,
        "calc.example.net/leaf_instant(company: company, date: date)\n"
    );
}

/// The caller's mark is the caller's own signature: it fills only a callee's marked argument.
#[test]
fn a_marked_caller_argument_alone_fills_nothing_else() {
    // `company` is not marked in either: omitted, it is missing.
    assert_eq!(def("calc.example.net/leaf(date: date)", &caller_view()).unwrap_err(), MISSING);
}

// ---------------------------------------------------------------------------------------------
// Methods and plain reads.

fn method_caller() -> String {
    sig(
        r#""id": {"type": "string", "valid": false, "key_normalisation": "upper_ascii"}, "date": {"type": "date", "valid": true, "view": true}"#,
        r#""id", "date""#,
    )
}

/// `this.m()`: the receiver's keys are the method's own and the marked argument is the method's own.
#[test]
fn this_m_takes_the_view_argument() {
    let e = || env(&format!("{CLASS}/total"), &method_caller(), Some(CLASS));
    let c = define("this.revenue()", &e()).unwrap_or_else(|x| panic!("{x}"));
    assert_eq!(c.body, "calc.example.net/company/revenue(date: date, id: id)\n");
    assert_eq!(c.inputs, ["calc.example.net/company/revenue"]);
    // The written-out forms give the same body and AST.
    for full in
        ["this.revenue(date)", "this.revenue(date: date)", "calc.example.net/company/revenue(id: id, date: date)"]
    {
        let f = define(full, &e()).unwrap_or_else(|x| panic!("{full}: {x}"));
        assert_eq!(f.body, c.body, "{full}");
        assert_eq!(jcs(&f), jcs(&c), "{full}");
    }
    // As a method defined through define_method, the stored body is the same.
    let world = env("calc.example.net/unused", &method_caller(), None);
    let d = define_method(
        CLASS,
        &format!("{CLASS}/total"),
        "this.revenue()",
        &json::parse(method_caller().as_bytes()).unwrap(),
        &Default::default(),
        &world,
        AT,
    )
    .unwrap();
    assert_eq!(d.compiled.body, "calc.example.net/company/revenue(date: date, id: id)\n");
    // An explicit date wins.
    assert_eq!(
        define("this.revenue(2026-01-31)", &e()).unwrap().body,
        "calc.example.net/company/revenue(date: 2026-01-31, id: id)\n"
    );
}

/// `object.m()` from a plain function: the object's keys are literals, the date the caller's.
#[test]
fn object_m_takes_the_view_argument() {
    let c = ok("calc.example.net/company(ACME).revenue()", &caller_view());
    assert_eq!(c.body, "calc.example.net/company/revenue(date: date, id: \"ACME\")\n");
    for full in [
        "calc.example.net/company(ACME).revenue(date)",
        "calc.example.net/company(ACME).revenue(date: date)",
        "calc.example.net/company/revenue(id: \"ACME\", date: date)",
    ] {
        let f = ok(full, &caller_view());
        assert_eq!(f.body, c.body, "{full}");
        assert_eq!(jcs(&f), jcs(&c), "{full}");
    }
    // A key that comes from the caller's argument.
    let c = ok("calc.example.net/company(company).revenue()", &caller_view());
    assert_eq!(c.body, "calc.example.net/company/revenue(date: date, id: company)\n");
    // An explicit date wins.
    assert_eq!(
        ok("calc.example.net/company(ACME).revenue(2026-01-31)", &caller_view()).body,
        "calc.example.net/company/revenue(date: 2026-01-31, id: \"ACME\")\n"
    );
    // Missing in the caller, as for a plain read.
    for caller in [caller_without(), caller_unmarked(), caller_instant(), caller_other_name()] {
        assert_eq!(def("calc.example.net/company(ACME).revenue()", &caller).unwrap_err(), MISSING, "{caller}");
        assert_eq!(def("calc.example.net/company/revenue(id: \"ACME\")", &caller).unwrap_err(), MISSING, "{caller}");
    }
}

/// A plain read of a method by its name takes the fill like a method call: the same body.
#[test]
fn a_plain_read_takes_the_view_argument_too() {
    let plain = ok("calc.example.net/company/revenue(id: \"ACME\")", &caller_view());
    let call = ok("calc.example.net/company(ACME).revenue()", &caller_view());
    assert_eq!(plain.body, call.body);
    assert_eq!(jcs(&plain), jcs(&call));
}

// ---------------------------------------------------------------------------------------------
// Slice patterns, lambdas, shadowing.

/// Inside a slice pattern: the open arguments stay open and the marked one is filled.
#[test]
fn inside_a_slice_pattern() {
    let c = ok("sum(calc.example.net/leaf(company: *))", &caller_view());
    assert_eq!(c.body, "sum(calc.example.net/leaf(company: *, date: date))\n");
    assert_eq!(c.inputs, ["calc.example.net/leaf"]);
    // A range on another argument.
    let c = ok(
        "sum(calc.example.net/leaf_two(company: *, scenario: [\"a\"..\"b\"]))",
        &sig(&format!(r#"{COMPANY}, {DATE_VIEW}"#), r#""company", "date""#),
    );
    assert_eq!(c.body, "sum(calc.example.net/leaf_two(company: *, date: date, scenario: [\"a\"..\"b\"]))\n");
    // The class's objects: a method read over every object.
    let c = ok("sum(calc.example.net/company/revenue(id: *))", &caller_view());
    assert_eq!(c.body, "sum(calc.example.net/company/revenue(date: date, id: *))\n");
    // A slice with the fill is the slice written out.
    assert_eq!(c.ast, ok("sum(calc.example.net/company/revenue(id: *, date: date))", &caller_view()).ast);
    // Missing in the caller: the same code as a read.
    assert_eq!(def("sum(calc.example.net/leaf(company: *))", &caller_without()).unwrap_err(), MISSING);
}

/// Inside a lambda (D57: no cell reads in lambdas): whatever the written-out read gets, the
/// short one gets the same, and a lambda's own parameter named like the view argument is a shadow.
#[test]
fn inside_a_lambda() {
    let full = def(
        "sum(map(calc.example.net/leaf(company: *, date: date), x -> x + calc.example.net/leaf(company: company, date: date)))",
        &caller_view(),
    );
    let short = def(
        "sum(map(calc.example.net/leaf(company: *, date: date), x -> x + calc.example.net/leaf(company: company)))",
        &caller_view(),
    );
    assert_eq!(full.as_ref().map(|c| c.body.clone()), short.as_ref().map(|c| c.body.clone()));
    assert_eq!(full.unwrap_err(), "E_FORMULA_LAMBDA_READ", "a cell read in a lambda is refused as today (D57)");
    // The fill outside a lambda, used inside it as a variable, is the plain case.
    let c = ok("sum(map(calc.example.net/leaf(company: *), x -> x))", &caller_view());
    assert_eq!(c.body, "sum(map(calc.example.net/leaf(company: *, date: date), x -> x))\n");
    // A parameter named like the marked argument shadows it, as today (15.8).
    let shadow = def("sum(map(calc.example.net/leaf(company: *), date -> date))", &caller_view());
    let shadow_full = def("sum(map(calc.example.net/leaf(company: *, date: date), date -> date))", &caller_view());
    assert_eq!(shadow.as_ref().map(|c| c.body.clone()), shadow_full.as_ref().map(|c| c.body.clone()));
    assert_eq!(shadow_full.unwrap_err(), "E_FORMULA_SHADOW");
}

/// A variable that shadows the name: a `let` of the name where the caller has the argument is the
/// shadow fault of today; where the caller has none, the variable is not the caller's argument,
/// so nothing is filled and the argument is missing (the fill never binds a local variable).
#[test]
fn a_variable_that_shadows_the_name() {
    // The caller has the argument: a let of the same name is E_FORMULA_SHADOW, with or without the omission.
    for src in [
        "let date = 2026-01-31 in calc.example.net/leaf(company: company, date: date)",
        "let date = 2026-01-31 in calc.example.net/leaf(company: company)",
    ] {
        assert_eq!(def(src, &caller_view()).unwrap_err(), "E_FORMULA_SHADOW", "{src}");
    }
    // The caller has no such argument: the let variable is not what the mark names.
    assert_eq!(
        def("let date = 2026-01-31 in calc.example.net/leaf(company: company)", &caller_without()).unwrap_err(),
        MISSING
    );
    // Giving it explicitly, the variable is just a variable.
    assert_eq!(
        ok("let date = 2026-01-31 in calc.example.net/leaf(company: company, date: date)", &caller_without()).body,
        "let date = 2026-01-31 in calc.example.net/leaf(company: company, date: date)\n"
    );
    // Another name is no shadow: the fill still takes the caller's argument.
    assert_eq!(
        ok("let d = 1 in calc.example.net/leaf(company: company) * d", &caller_view()).body,
        "let d = 1 in calc.example.net/leaf(company: company, date: date) * d\n"
    );
}

// ---------------------------------------------------------------------------------------------
// Defaults, requests, and what has not changed.

/// Both a mark and a default on the callee: inside a formula the fill comes first; a caller without a
/// view argument falls back to the default, as it would without the mark.
#[test]
fn the_fill_comes_before_the_default_inside_a_formula() {
    let filled = ok("calc.example.net/leaf_default(company: company)", &caller_view());
    assert_eq!(filled.body, "calc.example.net/leaf_default(company: company, date: date)\n");
    assert!(!filled.asof_dependent, "the caller's date, not the asof");
    // No view argument in the caller: the default serves, as today.
    let by_default = ok("calc.example.net/leaf_default(company: company)", &caller_without());
    assert!(by_default.asof_dependent, "{}", by_default.body);
    assert!(by_default.body.contains("date: date_of(asof())"), "{}", by_default.body);
    assert_eq!(by_default.body, "calc.example.net/leaf_default(company: company, date: date_of(asof()))\n");
    // A literal default beside the mark: the fill first, the literal when the caller has none.
    let caller = sig(
        &format!(r#"{COMPANY}, "basis": {{"type": "string", "valid": false, "view": true}}"#),
        r#""company", "basis""#,
    );
    assert_eq!(
        ok("calc.example.net/leaf_literal(company: company)", &caller).body,
        "calc.example.net/leaf_literal(basis: basis, company: company)\n"
    );
    assert_eq!(
        ok("calc.example.net/leaf_literal(company: company)", &caller_without()).body,
        "calc.example.net/leaf_literal(basis: \"gaap\", company: company)\n"
    );
    // Explicit still wins over both.
    assert_eq!(
        ok("calc.example.net/leaf_default(company: company, date: 2026-01-31)", &caller_view()).body,
        "calc.example.net/leaf_default(company: company, date: 2026-01-31)\n"
    );
}

fn call_env() -> MapCallEnv {
    let fns: Vec<String> = functions().iter().map(|(n, d)| format!("\"{n}\": {d}")).collect();
    let text = format!(r#"{{"functions": {{{}}}, "classes": {{"{CLASS}": {}}}}}"#, fns.join(", "), class_text());
    MapCallEnv::from_value(&json::parse(text.as_bytes()).unwrap()).unwrap_or_else(|e| panic!("call env: {e:?}"))
}

fn call_code(src: &str) -> String {
    match parse_call(src, &call_env()) {
        Ok(c) => panic!("{src}: parsed to {}", c.uri()),
        Err(e) => match e {
            datumesh_formula::call::CallError::Code(c, _) => c.to_string(),
            other => other.to_string(),
        },
    }
}

/// A request is not a formula: it has no caller. A marked argument that is omitted is missing, as
/// before the mark; with a default the default serves; written in full it reads as it always did.
#[test]
fn a_request_that_omits_a_marked_argument_fails_as_today() {
    assert_eq!(call_code("calc.example.net/leaf(ACME)"), "E_ARG_MISSING");
    assert_eq!(call_code("calc.example.net/leaf(company: ACME)"), "E_ARG_MISSING");
    assert_eq!(call_code("calc.example.net/company(ACME).revenue()"), "E_ARG_MISSING");
    assert_eq!(call_code("calc.example.net/company/revenue(id: ACME)"), "E_ARG_MISSING");
    // The unmarked function fails the same way.
    assert_eq!(call_code("calc.example.net/leaf_plain(ACME)"), "E_ARG_MISSING");
    // Written in full it is the cell of the function with that argument: the mark is part of the address
    // like any argument (the date is in the cell URI).
    let c = parse_call("calc.example.net/leaf(ACME, 2026-03-31)", &call_env()).unwrap();
    assert_eq!(c.uri(), "cell://calc.example.net/leaf?company=ACME&date=2026-03-31");
    let c = parse_call("calc.example.net/company(ACME).revenue(2026-03-31)", &call_env()).unwrap();
    assert!(c.uri().contains("date=2026-03-31"), "{}", c.uri());
    // Two dates are two cells.
    let other = parse_call("calc.example.net/leaf(ACME, 2026-02-28)", &call_env()).unwrap();
    assert_ne!(other.cell, parse_call("calc.example.net/leaf(ACME, 2026-03-31)", &call_env()).unwrap().cell);
}

/// A default still serves a request, mark or not.
#[test]
fn a_default_still_serves_a_request() {
    let e = call_env();
    let c = parse_call("calc.example.net/leaf_default(ACME)?asof=2026-03-16T18:00:00.000000Z", &e).unwrap();
    assert_eq!(
        c.uri(),
        "cell://calc.example.net/leaf_default?company=ACME&date=2026-03-16&asof=2026-03-16T18:00:00.000000Z"
    );
    let c = parse_call("calc.example.net/leaf_literal(ACME)", &e).unwrap();
    assert_eq!(c.uri(), "cell://calc.example.net/leaf_literal?basis=gaap&company=ACME");
}

/// The existing vectors (`formula`, `formula-eval`, `call`) give what they gave: the mark changes
/// no existing definition, evaluation or request.
#[test]
fn the_existing_vectors_are_unchanged() {
    let t = common::check::tally(common::vectors_of_kind("formula"), common::check::formula_vector);
    t.report("formula vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
    let t = common::check::tally(common::vectors_of_kind("call"), common::check::call_vector);
    t.report("call vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
    let t = common::check::tally(common::vectors_of_kind("formula-eval"), |p, v| {
        common::check::eval_vector("formula-eval", p, v)
    });
    t.report("formula-eval vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}

/// An argument declaration is the schema error of today for a bad `view`, also through the formula
/// library's own descriptor reader (the world of a definition).
#[test]
fn a_bad_view_member_is_the_schema_error() {
    for bad in ["false", "\"true\"", "1", "null"] {
        let d = stored(
            &format!(r#"{COMPANY}, "date": {{"type": "date", "valid": true, "view": {bad}}}"#),
            r#""company", "date""#,
        );
        let err = FunctionDescriptor::from_value(&json::parse(d.as_bytes()).unwrap()).unwrap_err();
        assert_eq!(err.code().as_str(), "E_SCHEMA", "view: {bad}");
    }
}
