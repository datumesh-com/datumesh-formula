//! An override that applies from a day (the owner's second ruling, 25 Dec; SPEC 16.3 "An override that applies from a day").
//! `applying_from(method, source, signature, keys, day)` gives the source to pass to `define_subclasses`: `if <the view
//! argument> < <day> then super.m(<every argument>) else <the override>`. The class is the five days of `super_self_read.rs`
//! (moves 100, 50, -20, 30, 40) with `day` marked `view: true`, and `late` = `this.balance(day - 3 d)`.
//! Figures are the reference tool's; if the code disagrees the test is not to be bent.

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_core::json::Value;
use datumesh_formula::definition::{
    applying_from, define_method_in_draft, define_subclasses, ClassDraft, SubclassSpec,
};
use datumesh_formula::{Env, Signature};
use links_world::*;

const P: &str = "books.example.org/acct";
const S: &str = "books.example.org/sacct";
const T: &str = "books.example.org/tacct";
const DAYS: [&str; 5] = ["2026-01-01", "2026-01-02", "2026-01-03", "2026-01-04", "2026-01-05"];

const VIEW_D: &str = r#"{"type":"date","valid":false,"view":true}"#;

fn sig_day() -> Value {
    parse(&sig(&[("account", KEY_S), ("day", VIEW_D)], ONE))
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
    w.stored(&format!("{P}/moves"), &[("account", KEY_S), ("day", VIEW_D)], ONE);
    for (d, v) in DAYS.iter().zip(["100", "50", "-20", "30", "40"]) {
        w.put(&format!("{P}/moves"), &[("account", "string", "a"), ("day", "date", d)], "number", v, TX);
    }
    let src = "if day <= 2026-01-01 then this.moves(day) else this.balance(day - 1 d) + this.moves(day)";
    let env = Env::new("books.example.org/none", Signature::from_value(&sig_day()).unwrap());
    let d = define_method_in_draft(
        P,
        &draft(None, &["moves", "balance", "peek", "late"]),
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
        &draft(None, &["moves", "balance", "peek", "late"]),
        &format!("{P}/peek"),
        &peek_src,
        &sig_day(),
        &env,
        ASOF,
    )
    .unwrap_or_else(|e| panic!("peek: {e}"));
    w.funcs.insert(format!("{P}/peek"), parse(std::str::from_utf8(&dp.bytes).unwrap()));
    let dl = define_method_in_draft(
        P,
        &draft(None, &["moves", "balance", "peek", "late"]),
        &format!("{P}/late"),
        "this.balance(day - 3 d)",
        &sig_day(),
        &env,
        ASOF,
    )
    .unwrap_or_else(|e| panic!("late: {e}"));
    w.funcs.insert(format!("{P}/late"), parse(std::str::from_utf8(&dl.bytes).unwrap()));
    let class = parse(&format!(
        r#"{{"keys":{{"account":{{"key_normalisation":"none","type":"string"}}}},"methods":{{"balance":"{}","late":"{}","moves":"{}","peek":"{}"}},"order":["account"],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
        w.fn_hash(&format!("{P}/balance")),
        w.fn_hash(&format!("{P}/late")),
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

fn at(w: &W, function: &str, day: &str) -> String {
    let r = w
        .run(function, &[("account", "string", "a"), ("day", "date", day)], ASOF, None)
        .unwrap_or_else(|c| panic!("{function} {day}: {c}"));
    value_text(&r)
}

fn days(w: &W, function: &str) -> Vec<String> {
    DAYS.iter().map(|d| at(w, function, d)).collect()
}

fn keys() -> Vec<String> {
    vec!["account".to_string()]
}

/// S/balance = `super.balance(day) + 10` from 3 January: 100, 150, 140, 180, 230; its super copy 100, 150, 130, 170, 220; and
/// `late` of the parent (balance three days earlier) is the override's figure of the earlier day on the days 4 and 5.
#[test]
fn an_override_from_a_day() {
    let (mut w, ph) = world();
    let src = applying_from("balance", "super.balance(day) + 10", &sig_day(), &keys(), "2026-01-03")
        .unwrap_or_else(|e| panic!("{e}"));
    with_sub(&mut w, &ph, &[("balance", &src)]);
    assert_eq!(days(&w, &format!("{S}/balance")), ["100", "150", "140", "180", "230"]);
    assert_eq!(days(&w, &format!("{S}/super_balance")), ["100", "150", "130", "170", "220"]);
    assert_eq!(at(&w, &format!("{S}/late"), "2026-01-04"), "100");
    assert_eq!(at(&w, &format!("{S}/late"), "2026-01-05"), "150");
    assert_eq!(days(&w, &format!("{P}/balance")), ["100", "150", "130", "160", "200"]);
}

/// T over S with a day of its own (+1 from 5 January): both days apply: 180 on day 4 (S's figure only), 231 on day 5.
#[test]
fn a_subclass_with_a_day_of_its_own_has_both() {
    let (mut w, ph) = world();
    let s_src = applying_from("balance", "super.balance(day) + 10", &sig_day(), &keys(), "2026-01-03").unwrap();
    let s = with_sub(&mut w, &ph, &[("balance", &s_src)]);
    let t_src = applying_from("balance", "super.balance(day) + 1", &sig_day(), &keys(), "2026-01-05").unwrap();
    try_sub_of(&mut w, T, &s.descriptor.hash(), &[("balance", &t_src)]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(at(&w, &format!("{T}/balance"), "2026-01-04"), "180");
    assert_eq!(at(&w, &format!("{T}/balance"), "2026-01-05"), "231");
}

fn refused(signature: &Value, day: &str) -> String {
    let e = applying_from("balance", "super.balance(day) + 10", signature, &keys(), day).err().expect("refused");
    assert_eq!(e.code(), "E_CLASS_METHOD", "{e}");
    e.to_string()
}

/// No argument marked view, two marked, a marked argument that is no day, a month for a date: `E_CLASS_METHOD`.
#[test]
fn the_refusals() {
    refused(&parse(&sig(&[("account", KEY_S), ("day", KEY_D)], ONE)), "2026-01-03");
    let two = sig(&[("account", KEY_S), ("day", VIEW_D), ("also", VIEW_D)], ONE);
    refused(&parse(&two), "2026-01-03");
    let not_a_day = sig(&[("account", KEY_S), ("day", r#"{"type":"string","valid":false,"view":true}"#)], ONE);
    refused(&parse(&not_a_day), "2026-01-03");
    refused(&sig_day(), "2026-01");
    refused(&sig_day(), "not a day");
}

/// A syntax error in the override alone is told as such (a formula code, not `E_CLASS_METHOD`), and `1) + (2` as an override
/// is refused: the wrapping must not make it valid.
#[test]
fn a_syntax_error_in_the_override_is_its_own() {
    let e = applying_from("balance", "super.balance(day) +", &sig_day(), &keys(), "2026-01-03").err().expect("refused");
    assert!(e.code().starts_with("E_FORMULA_"), "{e}");
    let e = applying_from("balance", "1) + (2", &sig_day(), &keys(), "2026-01-03").err().expect("refused");
    assert_ne!(e.code(), "E_CLASS_MEMBER", "{e}");
}

/// A month argument and a year argument take a month and a year as the day.
#[test]
fn a_month_and_a_year_argument() {
    let month = sig(&[("account", KEY_S), ("m", r#"{"type":"month","valid":false,"view":true}"#)], ONE);
    let src = applying_from("balance", "super.balance(m) + 1", &parse(&month), &keys(), "2026-03")
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(src.contains("super.balance"), "{src}");
    let year = sig(&[("account", KEY_S), ("y", r#"{"type":"year","valid":false,"view":true}"#)], ONE);
    applying_from("balance", "super.balance(y) + 1", &parse(&year), &keys(), "2026").unwrap_or_else(|e| panic!("{e}"));
    let e =
        applying_from("balance", "super.balance(y) + 1", &parse(&year), &keys(), "2026-01-01").err().expect("refused");
    assert_eq!(e.code(), "E_CLASS_METHOD", "{e}");
}
