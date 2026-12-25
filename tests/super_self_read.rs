//! `super` on a method that reads itself (SPEC 16.3, "`super` on a method that reads itself", provisional, the class layer),
//! the example of the spec, evaluated in the memory world. The figures are the spec's; if the code disagrees, the code is
//! to be looked at, not the figures.
//!
//! P (key `account`): stored `moves(account, day)` 100, 50, -20, 30, 40 on 2026-01-01 .. 05; `balance` =
//! `if day <= 2026-01-01 then this.moves(day) else this.balance(day - 1 d) + this.moves(day)`; `peek` reads `balance` of ANOTHER
//! object. RULING (owner, 25 Dec, "the C++ rule", SPEC 16.3 "A method that reads itself", "Circles"): a read the parent's `a`
//! makes of itself is a read of `a` by name: in `S/super_a`, and in a rebuilt `S/a`, it is of `S/a`. A circle is refused
//! (`E_CLASS_METHOD`) only when every read along it passes every argument unchanged. The figures are the reference tool's; if
//! the code disagrees the test is not to be bent.
//! Uses the one new entry point of `late_binding.rs` (`define_subclasses`, `SubclassSpec`).

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_core::json::Value;
use datumesh_formula::definition::{define_method_in_draft, define_subclasses, ClassDraft, SubclassSpec};
use datumesh_formula::{Env, Signature};
use links_world::*;

const P: &str = "books.example.org/acct";
const S: &str = "books.example.org/sacct";
const T: &str = "books.example.org/tacct";
const DAYS: [&str; 5] = ["2026-01-01", "2026-01-02", "2026-01-03", "2026-01-04", "2026-01-05"];

fn sig_day() -> Value {
    parse(&sig(&[("account", KEY_S), ("day", KEY_D)], ONE))
}

fn str_of(v: &Value) -> String {
    String::from_utf8(v.to_jcs()).unwrap()
}

fn draft(parent: Option<&str>, methods: &[&str]) -> ClassDraft {
    let ms: Vec<String> = methods.iter().map(|m| format!("{}: {}", jstr(m), str_of(&sig_day()))).collect();
    let p = parent.map(|h| format!(r#""parent": "{h}","#)).unwrap_or_default();
    ClassDraft::from_value(&parse(&format!(
        r#"{{"keys": {{"account": {{"key_normalisation": "none", "type": "string"}}}}, "order": ["account"], {p}
        "methods": {{{}}}}}"#,
        ms.join(", ")
    )))
    .unwrap_or_else(|e| panic!("{e}"))
}

/// The world with P: stored `moves` and its three cells, `balance` defined as a method of P (it reads itself), and the class.
fn world() -> (W, String) {
    let mut w = W::new();
    w.stored(&format!("{P}/moves"), &[("account", KEY_S), ("day", KEY_D)], ONE);
    for (d, v) in DAYS.iter().zip(["100", "50", "-20", "30", "40"]) {
        w.put(&format!("{P}/moves"), &[("account", "string", "a"), ("day", "date", d)], "number", v, TX);
    }
    let src = "if day <= 2026-01-01 then this.moves(day) else this.balance(day - 1 d) + this.moves(day)";
    let env = Env::new("books.example.org/none", Signature::from_value(&sig_day()).unwrap());
    let d = define_method_in_draft(
        P,
        &draft(None, &["moves", "balance", "peek"]),
        &format!("{P}/balance"),
        src,
        &sig_day(),
        &env,
        ASOF,
    )
    .unwrap_or_else(|e| panic!("a method that reads itself: {e}"));
    w.funcs.insert(format!("{P}/balance"), parse(std::str::from_utf8(&d.bytes).unwrap()));
    let peek_src = format!(r#"{P}/balance(account: "z", day: day)"#);
    let dp = define_method_in_draft(
        P,
        &draft(None, &["moves", "balance", "peek"]),
        &format!("{P}/peek"),
        &peek_src,
        &sig_day(),
        &env,
        ASOF,
    )
    .unwrap_or_else(|e| panic!("peek: {e}"));
    w.funcs.insert(format!("{P}/peek"), parse(std::str::from_utf8(&dp.bytes).unwrap()));
    let class = parse(&format!(
        r#"{{"keys":{{"account":{{"key_normalisation":"none","type":"string"}}}},"methods":{{"balance":"{}","moves":"{}","peek":"{}"}},"order":["account"],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
        w.fn_hash(&format!("{P}/balance")),
        w.fn_hash(&format!("{P}/moves")),
        w.fn_hash(&format!("{P}/peek"))
    ));
    let h = datumesh_core::ClassDescriptor::from_value(&class).unwrap().hash();
    w.classes.insert(P.to_string(), class);
    (w, h)
}

/// Define `class` over the parent `parent_hash` with these written methods (the functions and the class go into the world).
fn try_sub_of(
    w: &mut W,
    class: &str,
    parent_hash: &str,
    written: &[(&str, &str)],
) -> Result<datumesh_formula::definition::SubclassDefinition, datumesh_formula::DefineError> {
    let names: Vec<&str> = written.iter().map(|(m, _)| *m).collect();
    let d = draft(Some(parent_hash), &names);
    let formulas: Vec<(String, String, Value)> =
        written.iter().map(|(m, s)| (m.to_string(), s.to_string(), sig_day())).collect();
    let env = w.env(F, &sig(&[], ONE));
    let mut out = define_subclasses(&[SubclassSpec { class, draft: &d, formulas: &formulas }], &env, ASOF)?;
    let out = out.remove(0);
    for b in &out.functions {
        w.funcs.insert(b.name.clone(), parse(std::str::from_utf8(&b.definition.bytes).unwrap()));
    }
    w.classes.insert(class.to_string(), parse(std::str::from_utf8(&out.descriptor.canonical()).unwrap()));
    Ok(out)
}

fn try_sub(
    w: &mut W,
    parent_hash: &str,
    written: &[(&str, &str)],
) -> Result<datumesh_formula::definition::SubclassDefinition, datumesh_formula::DefineError> {
    try_sub_of(w, S, parent_hash, written)
}

fn with_sub(
    w: &mut W,
    parent_hash: &str,
    written: &[(&str, &str)],
) -> datumesh_formula::definition::SubclassDefinition {
    try_sub(w, parent_hash, written).unwrap_or_else(|e| panic!("{e}"))
}

fn values(w: &W, function: &str) -> Vec<String> {
    DAYS.iter()
        .map(|d| {
            let r = w
                .run(function, &[("account", "string", "a"), ("day", "date", d)], ASOF, None)
                .unwrap_or_else(|c| panic!("{function} {d}: {c}"));
            value_text(&r)
        })
        .collect()
}

fn has(out: &datumesh_formula::definition::SubclassDefinition, m: &str) -> bool {
    out.functions.iter().any(|b| b.method == m)
}

fn on_five_days(w: &W, function: &str) -> Vec<String> {
    values(w, function)
}

/// The value on the fifth day only: a method like `before` reads the day before and has no figure on the first.
fn day5(w: &W, function: &str) -> String {
    let r = w
        .run(function, &[("account", "string", "a"), ("day", "date", DAYS[4])], ASOF, None)
        .unwrap_or_else(|c| panic!("{function} {}: {c}", DAYS[4]));
    value_text(&r)
}

/// The owner's example: S writes `balance` = `super.balance(day) + 10`. S/super_balance reads S/balance (the parent's read of
/// itself is of the object's own); S/balance reads S/super_balance: a circle of methods, none of cells.
#[test]
fn super_on_a_method_that_reads_itself_follows_the_subclass() {
    let (mut w, ph) = world();
    assert_eq!(on_five_days(&w, &format!("{P}/balance")), ["100", "150", "130", "160", "200"]);
    let out = with_sub(&mut w, &ph, &[("balance", "super.balance(day) + 10")]);
    assert!(has(&out, "super_balance"));
    let body = |m: &str| out.functions.iter().find(|b| b.method == m).unwrap().definition.descriptor.body.clone();
    assert!(body("super_balance").contains(&format!("{S}/balance(")), "{}", body("super_balance"));
    assert!(body("balance").contains(&format!("{S}/super_balance(")), "{}", body("balance"));
    assert_eq!(on_five_days(&w, &format!("{S}/super_balance")), ["100", "160", "150", "190", "240"]);
    assert_eq!(on_five_days(&w, &format!("{S}/balance")), ["110", "170", "160", "200", "250"]);
    assert_eq!(
        on_five_days(&w, &format!("{P}/balance")),
        ["100", "150", "130", "160", "200"],
        "the parent's cells did not change"
    );
}

/// Only `moves` overridden (+100): `balance` is rebuilt and reads itself as S/balance.
#[test]
fn only_moves_overridden_rebuilds_balance() {
    let (mut w, ph) = world();
    let out = with_sub(&mut w, &ph, &[("moves", "super.moves(day) + 100")]);
    assert!(has(&out, "balance") && !has(&out, "super_balance"));
    assert_eq!(on_five_days(&w, &format!("{S}/balance")), ["200", "350", "430", "560", "700"]);
    assert_eq!(out.rebuilt_from.get("balance").map(String::as_str), Some(format!("{P}/balance").as_str()));
}

/// Three levels: T writes `balance` = `super.balance(day) + 1` over S's (+10): 255 on day 5.
#[test]
fn three_levels_with_balance_at_both() {
    let (mut w, ph) = world();
    let s = with_sub(&mut w, &ph, &[("balance", "super.balance(day) + 10")]);
    let sh = s.descriptor.hash();
    try_sub_of(&mut w, T, &sh, &[("balance", "super.balance(day) + 1")]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(day5(&w, &format!("{T}/balance")), "255");
}

/// `before` = `super.balance(day - 1 d)` in S: 190 on day 5 (S/super_balance of day 4).
#[test]
fn a_super_call_with_another_day() {
    let (mut w, ph) = world();
    with_sub(&mut w, &ph, &[("balance", "super.balance(day) + 10"), ("before", "super.balance(day - 1 d)")]);
    assert_eq!(day5(&w, &format!("{S}/before")), "190");
}

/// A new method `next` = `super.balance(day) + 1`, nothing overridden: the parent's cell by its hash (no `super_balance`), 201
/// on day 5.
#[test]
fn a_new_method_with_nothing_overridden_reads_the_parents_cell() {
    let (mut w, ph) = world();
    let out = with_sub(&mut w, &ph, &[("next", "super.balance(day) + 1")]);
    assert!(
        !has(&out, "super_balance") && !has(&out, "balance"),
        "{:?}",
        out.functions.iter().map(|b| &b.method).collect::<Vec<_>>()
    );
    let b = &out.functions.iter().find(|b| b.method == "next").unwrap().definition.descriptor.body;
    assert!(b.contains(&format!("{P}/balance@")), "the parent's function by its hash: {b}");
    assert_eq!(day5(&w, &format!("{S}/next")), "201");
}

/// A circle that changes nothing is refused: S's `moves` reads the rebuilt `balance`, which reads `moves` of the same day.
#[test]
fn a_circle_that_changes_no_argument_is_refused() {
    let (mut w, ph) = world();
    let e = try_sub(&mut w, &ph, &[("moves", "this.balance(day) + 1")]).err().expect("refused");
    assert_eq!(e.code(), "E_CLASS_METHOD", "{e}");
    let words: Vec<String> =
        e.to_string().split(|c: char| !(c.is_alphanumeric() || c == '_')).map(str::to_string).collect();
    assert!(words.iter().any(|x| x == "moves") && words.iter().any(|x| x == "balance"), "names the methods: {e}");
}

/// A read of `balance` on ANOTHER object in the parent (`peek`) is not a circle and not refused.
#[test]
fn super_on_a_method_that_reads_another_objects_balance_is_not_refused() {
    let (mut w, ph) = world();
    with_sub(&mut w, &ph, &[("peek", "super.peek(day) + 1")]);
}

/// A parent whose `total` comes back through `part` (the two plain functions defined first, the class made of their hashes):
/// S's `total` = `super.total(day) + 1` is 101, 102, 103 (the parent's `part` reads `S/total` of the day before).
#[test]
fn a_parent_whose_total_comes_back_through_part() {
    let mut w = W::new();
    w.stored(&format!("{P}/moves"), &[("account", KEY_S), ("day", KEY_D)], ONE);
    for (d, v) in DAYS.iter().zip(["100", "50", "-20", "30", "40"]) {
        w.put(&format!("{P}/moves"), &[("account", "string", "a"), ("day", "date", d)], "number", v, TX);
    }
    let args = [("account", KEY_S), ("day", KEY_D)];
    w.stored(&format!("{P}/part"), &args, ONE);
    w.formula(&format!("{P}/total"), &format!("{P}/part(account: account, day: day)"), &args, ONE);
    w.formula(
        &format!("{P}/part"),
        &format!("if day <= 2026-01-01 then {P}/moves(account: account, day: day) else {P}/total(account: account, day: day - 1 d)"),
        &args,
        ONE,
    );
    let ms: Vec<String> =
        ["moves", "part", "total"].iter().map(|m| format!("\"{m}\":\"{}\"", w.fn_hash(&format!("{P}/{m}")))).collect();
    let class = parse(&format!(
        r#"{{"keys":{{"account":{{"key_normalisation":"none","type":"string"}}}},"methods":{{{}}},"order":["account"],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
        ms.join(",")
    ));
    let ph = datumesh_core::ClassDescriptor::from_value(&class).unwrap().hash();
    w.classes.insert(P.to_string(), class);
    with_sub(&mut w, &ph, &[("total", "super.total(day) + 1")]);
    assert_eq!(on_five_days(&w, &format!("{S}/total"))[..3], ["101", "102", "103"]);
}

/// `up` = `this.down(day + 1 d)` and `down` = `this.up(day - 1 d)`: a day changes on the way, so define accepts them; the cell
/// comes back to itself, `E_FORMULA_CYCLE` when it is evaluated.
#[test]
fn a_circle_that_changes_the_day_is_accepted_and_is_a_cycle_when_evaluated() {
    let (mut w, ph) = world();
    with_sub(&mut w, &ph, &[("up", "this.down(day + 1 d)"), ("down", "this.up(day - 1 d)")]);
    let r = w.run(&format!("{S}/up"), &[("account", "string", "a"), ("day", "date", "2026-01-03")], ASOF, None);
    assert_eq!(r.err().as_deref(), Some("E_FORMULA_CYCLE"));
}

/// A method whose author wrote exactly the text the rebuild would give is the same function, and is named in `rebuilt_from`.
#[test]
fn rebuilt_from_names_a_method_written_as_the_rebuild_would_be() {
    let (mut w, ph) = world();
    let moves = format!("{S}/moves(account: account, day: day)");
    let text =
        format!("if day <= 2026-01-01 then {moves} else {S}/balance(account: account, day: day - 1 d) + {moves}");
    let out = with_sub(&mut w, &ph, &[("moves", "super.moves(day) + 100"), ("balance", &text)]);
    assert_eq!(
        out.rebuilt_from.get("balance").map(String::as_str),
        Some(format!("{P}/balance").as_str()),
        "{:?}",
        out.rebuilt_from
    );
    assert_eq!(day5(&w, &format!("{S}/balance")), "700");
}
