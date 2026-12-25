//! `super` on a method that reads itself (SPEC 16.3, "`super` on a method that reads itself", provisional, the class layer),
//! the example of the spec, evaluated in the memory world. The figures are the spec's; if the code disagrees, the code is
//! to be looked at, not the figures.
//!
//! P (key `account`): stored `moves(account, day)` 10, 20, 30 on 2026-01-01, 02, 03; `balance` =
//! `if day <= 2026-01-01 then this.moves(day) else this.balance(day - 1 d) + this.moves(day)`; `peek` reads `balance` of
//! ANOTHER object (account "z").
//! RULING (25 Dec): `super.a()` is REFUSED, `E_CLASS_METHOD` naming the method and `a`, when the parent's `a` reads itself on
//! its own object (directly, or through other methods that come back to `a`), whatever else S overrides. A read of `a` on another
//! object is not refused. Where only `moves` is overridden, `balance` is rebuilt (a method of S that is rebuilt, not written, reads
//! itself as S/balance): S/balance 110, 230, 360; P/balance 10, 30, 60. Case 3: `rebuilt_from` names a method whose author wrote
//! exactly the text the rebuild would give. NOT TESTED: "through other methods that come back to `a`": two methods of P cannot
//! read each other (a function cannot be defined after itself), so the world has no such parent.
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
const DAYS: [&str; 3] = ["2026-01-01", "2026-01-02", "2026-01-03"];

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
    for (d, v) in DAYS.iter().zip(["10", "20", "30"]) {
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

/// Define S over P with these written methods (the functions and the class go into the world on success).
fn try_sub(
    w: &mut W,
    parent_hash: &str,
    written: &[(&str, &str)],
) -> Result<datumesh_formula::definition::SubclassDefinition, datumesh_formula::DefineError> {
    let names: Vec<&str> = written.iter().map(|(m, _)| *m).collect();
    let d = draft(Some(parent_hash), &names);
    let formulas: Vec<(String, String, Value)> =
        written.iter().map(|(m, s)| (m.to_string(), s.to_string(), sig_day())).collect();
    let env = w.env(F, &sig(&[], ONE));
    let mut out = define_subclasses(&[SubclassSpec { class: S, draft: &d, formulas: &formulas }], &env, ASOF)?;
    let out = out.remove(0);
    for b in &out.functions {
        w.funcs.insert(b.name.clone(), parse(std::str::from_utf8(&b.definition.bytes).unwrap()));
    }
    w.classes.insert(S.to_string(), parse(std::str::from_utf8(&out.descriptor.canonical()).unwrap()));
    Ok(out)
}

fn with_sub(
    w: &mut W,
    parent_hash: &str,
    written: &[(&str, &str)],
) -> datumesh_formula::definition::SubclassDefinition {
    try_sub(w, parent_hash, written).unwrap_or_else(|e| panic!("{e}"))
}

/// Refused as `E_CLASS_METHOD`, the text naming the method (`balance`) and `super` or its reading.
fn refused(written: &[(&str, &str)], method: &str) {
    let (mut w, ph) = world();
    let e = try_sub(&mut w, &ph, written).err().unwrap_or_else(|| panic!("{written:?}: accepted"));
    assert_eq!(e.code(), "E_CLASS_METHOD", "{e}");
    let words: Vec<String> =
        e.to_string().split(|c: char| !(c.is_alphanumeric() || c == '_')).map(str::to_string).collect();
    assert!(words.iter().any(|x| x == method), "the text names {method}: {e}");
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

/// `super.balance()` where the parent's balance reads itself on its own object: refused, whatever else S overrides.
#[test]
fn super_on_a_method_that_reads_itself_is_refused() {
    // moves and balance overridden (the old case 1)
    refused(&[("moves", "super.moves(day) + 100"), ("balance", "super.balance(day) + 1")], "balance");
    // balance alone (the old case 2)
    refused(&[("balance", "super.balance(day) + 1")], "balance");
    // a new method of S that reads super.balance
    refused(&[("report", "super.balance(day) * 2")], "balance");
    refused(&[("moves", "super.moves(day) + 100"), ("report", "super.balance(day) * 2")], "balance");
    // super on a method that does not read itself is as before (moves is stored)
    let (mut w, ph) = world();
    with_sub(&mut w, &ph, &[("moves", "super.moves(day) + 100")]);
}

/// A read of `balance` on ANOTHER object in the parent (`peek`) is not refused.
#[test]
fn super_on_a_method_that_reads_another_objects_balance_is_not_refused() {
    let (mut w, ph) = world();
    with_sub(&mut w, &ph, &[("peek", "super.peek(day) + 1")]);
}

/// Only `moves` is overridden: `balance` is rebuilt, and (a method that is rebuilt, not written, reads itself as S/balance).
#[test]
fn a_rebuilt_balance_reads_itself() {
    let (mut w, ph) = world();
    assert_eq!(values(&w, &format!("{P}/balance")), ["10", "30", "60"]);
    let out = with_sub(&mut w, &ph, &[("moves", "super.moves(day) + 100")]);
    assert!(has(&out, "balance") && !has(&out, "super_balance"), "balance is rebuilt; no super copy");
    assert_eq!(values(&w, &format!("{S}/moves")), ["110", "120", "130"]);
    assert_eq!(values(&w, &format!("{S}/balance")), ["110", "230", "360"]);
    let b = &out.functions.iter().find(|b| b.method == "balance").unwrap().definition.descriptor.body;
    assert!(b.contains(&format!("{S}/balance(")) && b.contains(&format!("{S}/moves(")), "{b}");
    assert!(!b.contains(&format!("{P}/")), "{b}");
    assert_eq!(out.rebuilt_from.get("balance").map(String::as_str), Some(format!("{P}/balance").as_str()));
    assert_eq!(values(&w, &format!("{P}/balance")), ["10", "30", "60"]);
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
    assert_eq!(values(&w, &format!("{S}/balance")), ["110", "230", "360"]);
}
