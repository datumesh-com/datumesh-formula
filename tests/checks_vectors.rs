//! `checked_by` of a class: read from its source, flattened with the parent's, and refused (provisional; SPEC 16.1, 16.2 steps 3
//! and 7, 16.3, 16.10 "What may be a check" and "A subclass"). Written from the text and its reference before the source.
//!
//! * the vectors of the checks (`tests/vectors-checks/`, a copy of the `class`, `subclass` and `checks` vectors `*checks-*` and
//!   `checks/*` of the specification at 8ba3757; those of the kinds `envelope`, `describe`, `batch` and `whatif-cells` are core's):
//!   the kinds `class` and `subclass` here, the kind `checks` through the engine in `checks_engine.rs`;
//! * what no vector says: checks written as formulas together with their class, the methods define makes (`super_`, rebuilt),
//!   three levels, a parent defined again, and that adding a check changes the class's hash and no function's.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_core::ClassDescriptor;
use datumesh_formula::definition::{define_class, define_subclasses, ClassDraft, SubclassDefinition, SubclassSpec};
use datumesh_formula::{DefineError, Env, Signature};

const AT: &str = "2026-06-01T00:00:00.000000Z";
const HOST: &str = "books.example.org";
const LEDGER: &str = "books.example.org/ledger";

fn checks_vectors(kind: &str) -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-checks");
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                let v = json::parse(&std::fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
                if common::string(&v, "kind") == Some(kind) {
                    out.push((p.strip_prefix(&root).unwrap().display().to_string(), v));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    common::string(v, k).unwrap_or_else(|| panic!("no {k}"))
}

fn valid(v: &Value) -> bool {
    common::boolean(v, "valid") == Some(true)
}

fn parse(text: &str) -> Value {
    json::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{text}: {e:?}"))
}

fn empty_env() -> Env {
    let sig = parse(r#"{"args":{},"order":[],"returns":{"type":"number","unit":"1"}}"#);
    Env::new("books.example.org/none", Signature::from_value(&sig).unwrap())
}

/// `functions` and `classes` of a vector's `env`: a list (known by hash only) or an object (by name).
fn env_of(v: &Value) -> Env {
    let mut env = empty_env();
    let envv = v.get("env").unwrap();
    let named = |k: &str| -> Vec<(String, Value)> {
        match envv.get(k) {
            Some(Value::Object(m)) => m.clone(),
            Some(Value::Array(a)) => {
                a.iter().enumerate().map(|(i, d)| (format!("held.example.org/{k}/{i}"), d.clone())).collect()
            }
            _ => Vec::new(),
        }
    };
    for (n, d) in named("functions") {
        env.add_function(&n, &d).unwrap_or_else(|e| panic!("{n}: {e:?}"));
    }
    for (n, d) in named("classes") {
        env.classes.insert(&n, ClassDescriptor::from_value(&d).unwrap());
    }
    env
}

/// Defines the class its author writes as `input` (its own keys and order; a method is a function hash, or `{"formula",
/// "signature"}`), and puts what define made into `env`, as publishing does.
fn define(env: &mut Env, class: &str, input: &Value) -> Result<SubclassDefinition, DefineError> {
    let parent = input.get("parent").and_then(Value::as_str);
    let parent = parent.and_then(|h| env.classes.by_hash(h).map(|(_, d)| d.to_value()));
    let (mut keys, mut order) = (Vec::new(), Vec::new());
    for of in parent.iter().chain([input]) {
        keys.extend(of.get("keys").and_then(Value::as_object).unwrap_or(&[]).to_vec());
        order.extend(of.get("order").map(|o| common::array(o).to_vec()).unwrap_or_default());
    }
    let (mut methods, mut formulas) = (Vec::new(), Vec::new());
    for (m, d) in input.get("methods").and_then(Value::as_object).unwrap() {
        match d.get("formula").and_then(Value::as_str) {
            Some(src) => {
                let sig = d.get("signature").unwrap().clone();
                methods.push((m.clone(), sig.clone()));
                formulas.push((m.clone(), src.to_string(), sig));
            }
            None => methods.push((m.clone(), d.clone())),
        }
    }
    let mut members = vec![
        ("keys".to_string(), Value::Object(keys)),
        ("order".to_string(), Value::Array(order)),
        ("methods".to_string(), Value::Object(methods)),
    ];
    let written = input.as_object().unwrap().iter();
    members.extend(written.filter(|(k, _)| !["keys", "order", "methods"].contains(&k.as_str())).cloned());
    let draft = ClassDraft::from_value(&Value::Object(members)).unwrap_or_else(|e| panic!("{class}: {e}"));
    let out = define_subclasses(&[SubclassSpec { class, draft: &draft, formulas: &formulas }], &*env, AT)?.remove(0);
    for b in &out.functions {
        env.add_function(&b.name, &json::parse(&b.definition.bytes).unwrap()).unwrap();
    }
    env.classes.insert(class, out.descriptor.clone());
    Ok(out)
}

fn by(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    pairs.iter().map(|(m, cs)| (m.to_string(), cs.iter().map(|c| c.to_string()).collect())).collect()
}

// ---- the vectors ----------------------------------------------------------------------------------------------------------

#[test]
fn a_vector_count() {
    let counts = |kind: &str| {
        let all = checks_vectors(kind);
        (all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count())
    };
    assert_eq!(counts("class"), (8, 17));
    assert_eq!(counts("subclass"), (1, 1));
    assert_eq!(counts("checks"), (69, 1));
}

#[test]
fn the_class_vectors() {
    let mut problems = Vec::new();
    for (path, v) in checks_vectors("class") {
        let got = define_class(s(&v, "name"), s(&v, "input").as_bytes(), HOST, &env_of(&v), AT);
        match (valid(&v), got) {
            (true, Ok(d)) => {
                if String::from_utf8(d.bytes.clone()).unwrap() != s(&v, "flattened") {
                    problems.push(format!("{path}: flattened {}", String::from_utf8_lossy(&d.bytes)));
                }
                if d.class_hash != s(&v, "class_hash") || d.descriptor.hash() != d.class_hash {
                    problems.push(format!("{path}: class_hash {}", d.class_hash));
                }
            }
            (false, Err(e)) if e.code() == s(&v, "error") => {}
            (true, Err(e)) => problems.push(format!("{path}: refused: {e}")),
            (false, got) => problems.push(format!("{path}: wanted {}, got {:?}", s(&v, "error"), got.err())),
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_subclass_vectors() {
    for (path, v) in checks_vectors("subclass") {
        let mut env = env_of(&v);
        let got = define(&mut env, s(&v, "name"), &parse(s(&v, "input")));
        if !valid(&v) {
            assert_eq!(got.err().unwrap_or_else(|| panic!("{path}: accepted")).code(), s(&v, "error"), "{path}");
            continue;
        }
        let out = got.unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(String::from_utf8(out.descriptor.canonical()).unwrap(), s(&v, "flattened"), "{path}");
        assert_eq!(out.descriptor.hash(), s(&v, "class_hash"), "{path}");
        let want: BTreeMap<String, (String, String)> = v
            .get("methods")
            .and_then(Value::as_object)
            .unwrap()
            .iter()
            .map(|(m, w)| (m.clone(), (s(w, "body").to_string(), s(w, "fn_hash").to_string())))
            .collect();
        let made = out
            .functions
            .iter()
            .map(|b| (b.method.clone(), (b.definition.descriptor.body.clone(), b.definition.fn_hash.clone())));
        assert_eq!(made.collect::<BTreeMap<_, _>>(), want, "{path}: what define made, none more and none fewer");
        let from: BTreeMap<String, String> = v
            .get("from_parent")
            .and_then(Value::as_object)
            .unwrap()
            .iter()
            .map(|(m, p)| (m.clone(), p.as_str().unwrap().to_string()))
            .collect();
        assert_eq!(out.from_parent, from, "{path}");
    }
}

// ---- a class built on another ----------------------------------------------------------------------------------------------

/// The world of `subclass/checks-rebuilt`: `ledger`, `movement` checked by `bank_agrees` and `balance` by `total_agrees`.
fn world() -> Env {
    env_of(&checks_vectors("subclass").into_iter().find(|(_, v)| valid(v)).unwrap().1)
}

fn signature(env: &Env, name: &str) -> Value {
    env.functions[name].value.get("signature").unwrap().clone()
}

/// The source of a class built on `parent`: its formulas (name, source, the function whose signature it has), and the JSON
/// text of its `checked_by`, or nothing.
fn child(env: &Env, parent: &str, formulas: &[(&str, &str, &str)], checked_by: &str) -> Value {
    let methods = formulas.iter().map(|(m, src, like)| {
        let d = vec![
            ("formula".to_string(), Value::String(src.to_string())),
            ("signature".to_string(), signature(env, like)),
        ];
        (m.to_string(), Value::Object(d))
    });
    let steward = r#"{"namespace":"books.example.org","process":"https://books.example.org/classes/change"}"#;
    let mut members = vec![
        ("keys".to_string(), Value::Object(Vec::new())),
        ("order".to_string(), Value::Array(Vec::new())),
        ("parent".to_string(), Value::String(env.classes.get(parent).unwrap().hash())),
        ("steward".to_string(), parse(steward)),
        ("methods".to_string(), Value::Object(methods.collect())),
    ];
    if !checked_by.is_empty() {
        members.push(("checked_by".to_string(), parse(checked_by)));
    }
    Value::Object(members)
}

const DAILY: &str = "books.example.org/ledger/bank_agrees";
const YEARLY: &str = "books.example.org/ledger/total_agrees";
const MOVEMENT: &str = "books.example.org/ledger/movement";
const BALANCE: &str = "books.example.org/ledger/balance";

/// A check for a method that the class inherits and does not write: the list says it, and the method stays the parent's (its
/// hash; nothing is made for it), so that the cell read is the parent's and has the parent's checks.
#[test]
fn a_check_for_an_inherited_method_makes_it_no_method_of_its_own() {
    let mut env = world();
    let source = child(&env, LEDGER, &[("own_agrees", r#""agreed""#, DAILY)], r#"{"movement":["own_agrees"]}"#);
    let out = define(&mut env, "books.example.org/added", &source).unwrap();
    assert_eq!(out.functions.iter().map(|b| b.method.as_str()).collect::<Vec<_>>(), ["own_agrees"]);
    assert!(out.from_parent.is_empty());
    let parent = env.classes.get(LEDGER).unwrap();
    assert_eq!(out.descriptor.methods["movement"], parent.methods["movement"]);
    assert_eq!(
        out.descriptor.checked_by,
        by(&[("balance", &["total_agrees"]), ("movement", &["bank_agrees", "own_agrees"])])
    );
}

/// The methods define makes: a rebuilt one keeps the checks of the parent's, and `super_` ones have none and are none.
#[test]
fn what_define_makes_keeps_the_checks_and_super_has_none() {
    let mut env = world();
    let formulas = [("movement", "super.movement(day) + 1", MOVEMENT), ("balance", "super.balance() + 1", BALANCE)];
    let source = child(&env, LEDGER, &formulas, "");
    let out = define(&mut env, "books.example.org/both", &source).unwrap();
    assert!(out.descriptor.methods.contains_key("super_balance"), "{:?}", out.descriptor.methods);
    assert_eq!(out.from_parent.get("bank_agrees").map(String::as_str), Some(DAILY), "the check is rebuilt");
    let want = by(&[("balance", &["total_agrees"]), ("movement", &["bank_agrees"])]);
    assert_eq!(out.descriptor.checked_by, want, "and no name that begins with super_");
}

/// Three levels: each class adds, none drops, and a check that was there already is there once.
#[test]
fn over_three_levels_the_lists_grow() {
    let mut env = world();
    let first =
        child(&env, LEDGER, &[("a_agrees", r#""agreed""#, DAILY)], r#"{"movement":["a_agrees","bank_agrees"]}"#);
    let a = define(&mut env, "books.example.org/a", &first).unwrap();
    assert_eq!(a.descriptor.checked_by["movement"], ["a_agrees", "bank_agrees"]);
    // The last adds a check to the check, one to a recorded method, and overrides the figure.
    let second = child(
        &env,
        "books.example.org/a",
        &[("movement", "super.movement(day) + 0", MOVEMENT), ("z_agrees", r#""explained""#, DAILY)],
        r#"{"bank_agrees":["z_agrees"],"moved":["bank_agrees"],"movement":["z_agrees"]}"#,
    );
    let b = define(&mut env, "books.example.org/b", &second).unwrap();
    let want = by(&[
        ("balance", &["total_agrees"]),
        ("bank_agrees", &["z_agrees"]),
        ("moved", &["bank_agrees"]),
        ("movement", &["a_agrees", "bank_agrees", "z_agrees"]),
    ]);
    assert_eq!(b.descriptor.checked_by, want);
    assert_eq!(a.descriptor, *env.classes.get("books.example.org/a").unwrap(), "the class between is as it was");
}

/// A check added to the parent later reaches the subclass when that is defined again (16.3), and not before; adding it gives the
/// class another hash and none of its functions.
#[test]
fn a_check_added_to_the_parent_later() {
    let mut env = world();
    let parent = env.classes.get(LEDGER).unwrap().clone();
    let source = child(&env, LEDGER, &[("movement", "super.movement(day) + 1", MOVEMENT)], "");
    let before = define(&mut env, "books.example.org/s", &source).unwrap();
    // The parent with one check more: total_agrees looks at movement too (it takes fewer arguments).
    let Value::Object(mut members) = parent.to_value() else { panic!() };
    members.retain(|(k, _)| k != "checked_by");
    members.push((
        "checked_by".into(),
        parse(r#"{"balance":["total_agrees"],"movement":["bank_agrees","total_agrees"]}"#),
    ));
    let again = define_class(LEDGER, &Value::Object(members).to_jcs(), HOST, &env, AT).unwrap();
    assert_ne!(again.class_hash, parent.hash());
    assert_eq!(again.descriptor.methods, parent.methods, "no function changes");
    env.classes.insert(LEDGER, again.descriptor.clone());
    assert_eq!(before.descriptor.checked_by["movement"], ["bank_agrees"]);
    let source = child(&env, LEDGER, &[("movement", "super.movement(day) + 1", MOVEMENT)], "");
    let after = define(&mut env, "books.example.org/s", &source).unwrap();
    assert_eq!(after.descriptor.checked_by["movement"], ["bank_agrees", "total_agrees"]);
    let hashes = |d: &SubclassDefinition| d.descriptor.methods.clone();
    assert_eq!(hashes(&after), hashes(&before), "the subclass's functions are the same");
}

/// A class without a check has no such member, before and after define, and so the hash it had.
#[test]
fn a_class_without_checks_keeps_its_hash() {
    let mut env = world();
    let mut parent = env.classes.get(LEDGER).unwrap().clone();
    parent.checked_by.clear();
    let again = define_class(LEDGER, &parent.canonical(), HOST, &env, AT).unwrap();
    assert_eq!(again.class_hash, parent.hash());
    env.classes.insert(LEDGER, parent);
    let source = child(&env, LEDGER, &[("movement", "super.movement(day) + 1", MOVEMENT)], "");
    let out = define(&mut env, "books.example.org/s", &source).unwrap();
    assert!(out.descriptor.checked_by.is_empty());
    assert!(!String::from_utf8(out.descriptor.canonical()).unwrap().contains("checked_by"));
}

/// What may be no check (16.10), for checks written as formulas together with the class: define knows what they return and take.
#[test]
fn what_is_refused() {
    type Formulas = &'static [(&'static str, &'static str, &'static str)];
    // What it is, the formulas of the class, its `checked_by`, and the code.
    let cases: &[(&str, Formulas, &str, Result<(), &str>)] = &[
        ("a formula of its own", &[("c", r#""agreed""#, DAILY)], r#"{"movement":["c"]}"#, Ok(())),
        ("fewer arguments", &[("c", r#""agreed""#, YEARLY)], r#"{"movement":["c"]}"#, Ok(())),
        ("one check of two methods", &[("c", r#""agreed""#, YEARLY)], r#"{"balance":["c"],"movement":["c"]}"#, Ok(())),
        ("it returns a number", &[("c", "1", MOVEMENT)], r#"{"movement":["c"]}"#, Err("E_CLASS_MEMBER")),
        ("balance takes no day", &[("c", r#""agreed""#, DAILY)], r#"{"balance":["c"]}"#, Err("E_CLASS_MEMBER")),
        ("no such check", &[], r#"{"movement":["nobody"]}"#, Err("E_CLASS_MEMBER")),
        ("no such method", &[], r#"{"turnover":["bank_agrees"]}"#, Err("E_CLASS_MEMBER")),
        ("in no order", &[("c", r#""agreed""#, DAILY)], r#"{"movement":["c","bank_agrees"]}"#, Err("E_CANON_SET")),
        ("an empty list", &[], r#"{"movement":[]}"#, Err("E_SCHEMA")),
        ("empty", &[], "{}", Err("E_SCHEMA")),
    ];
    for (what, formulas, checked_by, want) in cases {
        let mut env = world();
        let source = child(&env, LEDGER, formulas, checked_by);
        let got = define(&mut env, "books.example.org/s", &source).map(|_| ()).map_err(|e| e.code().to_string());
        assert_eq!(got, (*want).map_err(str::to_string), "{what}");
    }
}
