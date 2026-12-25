//! The class layer's vectors (datumesh-spec-over `vectors/**/*layer-*`, made by `tools/gen_vectors_class_layer.py`; 112 of
//! them, descriptions beginning "class-layer: "), vendored in `tests/vectors-layer/` (a copy of those files, so the counts
//! of `spec-vectors/` stay). Run here: the kinds `formula` (define: ast, body, inputs; or the code), `formula-eval`
//! (memory world) and the new `subclass`.
//!
//! `subclass` (schemas/vector.schema.json): `input` is the class as its author writes it (a method is a function hash, or
//! `{"formula", "signature"}`; keys and order its own only), `name`, `env` {classes, functions (by name, the descriptor
//! itself), descriptors (held by hash only), aliases}. The runner flattens the keys and order onto the parent's (found in
//! `env.classes` by the `parent` hash), calls `define_subclasses` (the entry point of `late_binding.rs`), and compares every
//! made function (body, `fn_hash`, inputs; none more, none fewer) with `methods`, then `rebuilt_from`, `class_hash` and
//! `flattened`; an invalid one compares the code.
//! The counts: 112 files: formula 8 + 12, formula-eval 55 + 4, subclass 18 + 6 (the others, class and function, are core's).

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_core::ClassDescriptor;
use datumesh_formula::definition::{applying_from, define_subclasses, ClassDraft, SubclassSpec};
use datumesh_formula::Env;

const AT: &str = "2026-06-01T00:00:00.000000Z";

fn layer_vectors(kind: &str) -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-layer");
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                let v = json::parse(&std::fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
                if v.get("kind").and_then(Value::as_str) == Some(kind) {
                    out.push((p.strip_prefix(&root).unwrap().display().to_string(), v));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_else(|| panic!("no {k}"))
}

fn valid(v: &Value) -> bool {
    v.get("valid") == Some(&Value::Bool(true))
}

#[test]
fn the_layer_formula_vectors() {
    let all = layer_vectors("formula");
    assert_eq!((all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count()), (8, 12));
    let t = common::check::tally(all, common::check::formula_vector);
    t.report("class-layer formula vectors");
    assert!(t.failures.is_empty());
}

#[test]
fn the_layer_formula_eval_vectors() {
    let all = layer_vectors("formula-eval");
    assert_eq!((all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count()), (55, 4));
    let t = common::check::tally(all, |p, v| common::check::eval_vector("formula-eval", p, v));
    t.report("class-layer formula-eval vectors");
    assert!(t.failures.is_empty());
}

/// One `subclass` vector.
fn subclass_vector(path: &str, v: &Value) -> Result<(), String> {
    let name = s(v, "name");
    let input = json::parse(s(v, "input").as_bytes()).map_err(|e| format!("{path}: input: {e:?}"))?;
    let envv = v.get("env").unwrap();
    let mut env = Env::new(
        "books.example.org/none",
        datumesh_formula::Signature::from_value(
            &json::parse(br#"{"args": {}, "order": [], "returns": {"type": "number", "unit": "1"}}"#).unwrap(),
        )
        .unwrap(),
    );
    if let Some(Value::Object(fs)) = envv.get("functions") {
        for (n, d) in fs {
            env.add_function(n, d).map_err(|e| format!("{path}: function {n}: {e:?}"))?;
        }
    }
    if let Some(Value::Array(ds)) = envv.get("descriptors") {
        for (i, d) in ds.iter().enumerate() {
            env.add_function(&format!("held.example.org/descriptor/{i}"), d).map_err(|e| format!("{path}: {e:?}"))?;
        }
    }
    if let Some(Value::Object(cs)) = envv.get("classes") {
        for (n, d) in cs {
            env.classes.insert(n, ClassDescriptor::from_value(d).map_err(|e| format!("{path}: class {n}: {e:?}"))?);
        }
    }
    // the draft: keys and order flattened onto the parent's; the methods a signature (written) or a hash
    let parent_hash = input.get("parent").and_then(Value::as_str).map(str::to_string);
    let parent = parent_hash.as_ref().and_then(|h| env.classes.by_hash(h).map(|(_, d)| d.clone()));
    let mut keys: Vec<(String, Value)> = Vec::new();
    let mut order: Vec<Value> = Vec::new();
    if let Some(p) = &parent {
        let pv = p.to_value();
        if let Some(Value::Object(ks)) = pv.get("keys") {
            keys.extend(ks.iter().cloned());
        }
        if let Some(Value::Array(os)) = pv.get("order") {
            order.extend(os.iter().cloned());
        }
    }
    if let Some(Value::Object(ks)) = input.get("keys") {
        keys.extend(ks.iter().cloned());
    }
    if let Some(Value::Array(os)) = input.get("order") {
        order.extend(os.iter().cloned());
    }
    let mut draft_methods: Vec<(String, Value)> = Vec::new();
    let mut formulas: Vec<(String, String, Value)> = Vec::new();
    let mut pre_err: Option<datumesh_formula::DefineError> = None;
    if let Some(Value::Object(ms)) = input.get("methods") {
        for (m, d) in ms {
            match d {
                Value::String(_) => draft_methods.push((m.clone(), d.clone())),
                Value::Object(_) => {
                    let sig = d.get("signature").cloned().ok_or_else(|| format!("{path}: {m}: no signature"))?;
                    let src =
                        d.get("formula").and_then(Value::as_str).ok_or_else(|| format!("{path}: {m}: no formula"))?;
                    draft_methods.push((m.clone(), sig.clone()));
                    // an override that applies from a day: the wrapped source (16.3), or the refusal of the wrapping
                    let src = match d.get("applies_from").and_then(Value::as_str) {
                        Some(day) => {
                            let key_names: Vec<String> = match &keys {
                                ks => ks.iter().map(|(k, _)| k.clone()).collect(),
                            };
                            match applying_from(m, src, &sig, &key_names, day) {
                                Ok(wrapped) => wrapped,
                                Err(e) => {
                                    pre_err = Some(e);
                                    src.to_string()
                                }
                            }
                        }
                        None => src.to_string(),
                    };
                    formulas.push((m.clone(), src, sig));
                }
                _ => return Err(format!("{path}: {m}: a method is a hash or a formula")),
            }
        }
    }
    let mut members = vec![
        ("keys".to_string(), Value::Object(keys.clone())),
        ("order".to_string(), Value::Array(order)),
        ("methods".to_string(), Value::Object(draft_methods)),
    ];
    if let Some(h) = &parent_hash {
        members.push(("parent".to_string(), Value::String(h.clone())));
    }
    let draft = ClassDraft::from_value(&Value::Object(members)).map_err(|e| format!("{path}: draft: {e}"))?;
    let got = match pre_err {
        Some(e) => Err(e),
        None => define_subclasses(&[SubclassSpec { class: name, draft: &draft, formulas: &formulas }], &env, AT),
    };
    if !valid(v) {
        return match got {
            Ok(_) => Err(format!("{path}: accepted, wanted {}", s(v, "error"))),
            Err(e) if e.code() == s(v, "error") => Ok(()),
            Err(e) => Err(format!("{path}: {} wanted {}: {e}", e.code(), s(v, "error"))),
        };
    }
    let out = got.map_err(|e| format!("{path}: unexpected {e}"))?.remove(0);
    let mut problems = Vec::new();
    let want = match v.get("methods") {
        Some(Value::Object(m)) => m.clone(),
        _ => Vec::new(),
    };
    let made: BTreeMap<&str, &datumesh_formula::definition::Built> =
        out.functions.iter().map(|b| (b.method.as_str(), b)).collect();
    for (m, w) in &want {
        match made.get(m.as_str()) {
            None => problems.push(format!("{m} not made")),
            Some(b) => {
                if b.definition.descriptor.body != s(w, "body") {
                    problems.push(format!("{m} body {:?} want {:?}", b.definition.descriptor.body, s(w, "body")));
                }
                if b.definition.fn_hash != s(w, "fn_hash") {
                    problems.push(format!("{m} fn_hash {}", b.definition.fn_hash));
                }
                let inputs: Vec<String> = match w.get("inputs") {
                    Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    _ => Vec::new(),
                };
                let mut got_inputs = b.definition.compiled.inputs.clone();
                got_inputs.sort();
                let mut want_inputs = inputs;
                want_inputs.sort();
                if got_inputs != want_inputs {
                    problems.push(format!("{m} inputs {got_inputs:?} want {want_inputs:?}"));
                }
            }
        }
    }
    for m in made.keys() {
        if !want.iter().any(|(n, _)| n == m) {
            problems.push(format!("{m} made and not expected"));
        }
    }
    let want_from: BTreeMap<String, String> = match v.get("rebuilt_from") {
        Some(Value::Object(m)) => {
            m.iter().filter_map(|(k, x)| x.as_str().map(|x| (k.clone(), x.to_string()))).collect()
        }
        _ => BTreeMap::new(),
    };
    if out.rebuilt_from != want_from {
        problems.push(format!("rebuilt_from {:?} want {want_from:?}", out.rebuilt_from));
    }
    if out.descriptor.hash() != s(v, "class_hash") {
        problems.push(format!("class_hash {}", out.descriptor.hash()));
    }
    if String::from_utf8(out.descriptor.canonical()).unwrap() != s(v, "flattened") {
        problems.push("flattened".to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{path}: {}", problems.join("; ")))
    }
}

#[test]
fn the_layer_subclass_vectors() {
    let all = layer_vectors("subclass");
    assert_eq!((all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count()), (18, 6));
    let t = common::check::tally(all, subclass_vector);
    t.report("class-layer subclass vectors");
    assert!(t.failures.is_empty(), "{:?}", t.failures);
}

/// The three kinds that are core's are vendored too, only counted here: they are run in datumesh-core (`class_layer_vectors.rs`).
#[test]
fn the_vendored_set_is_the_whole_set() {
    let n: usize =
        ["formula", "formula-eval", "subclass", "class", "function"].iter().map(|k| layer_vectors(k).len()).sum();
    assert_eq!(n, 112);
}
