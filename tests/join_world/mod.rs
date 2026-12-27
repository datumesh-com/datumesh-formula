//! Shared by `join_keys.rs`, `self_read.rs`, `lambda_keys.rs` and `link_chains.rs` (included with `#[path]`; a copy of the links worktree's builder, without its books worlds).
//! Worlds for `group` and `follow` (SPEC 15.7, 15.13, provisional),
//! built here from JSON so that every function hash is the one the receipts name, and the data
//! tables of the books worlds, which the engine file records through a store as well.
//!
//! Receipts of the in-memory world are unsigned (the evaluator does not check signatures); the
//! lineage oracle (`W::slice_entry`) is worked out here from SPEC 15.13 alone.
#![allow(dead_code)]

use std::collections::BTreeMap;

use datumesh_core::json::{self, Value};
use datumesh_core::{sha256_hex, ClassDescriptor};
use datumesh_formula::memory::{receipt_hash, run_vector, VectorResult};
use datumesh_formula::{define, Env, Signature};

pub const HOST: &str = "books.example.org";
pub const T0: &str = "2026-01-01T00:00:00.000000Z";
/// The transaction time of every recorded value, unless a test says otherwise.
pub const TX: &str = "2026-02-01T00:00:00.000000Z";
pub const ASOF: &str = "2026-06-01T00:00:00.000000Z";
/// The cell the tests define and evaluate.
pub const F: &str = "books.example.org/t";

pub const KEY_S: &str = r#"{"type":"string","valid":false}"#;
pub const KEY_D: &str = r#"{"type":"date","valid":false}"#;
pub const KEY_N: &str = r#"{"type":"number","unit":"1","valid":false}"#;
/// A date that is a valid-time argument.
pub const VALID_D: &str = r#"{"type":"date","valid":true}"#;
pub const EUR: &str = r#"{"type":"number","unit":"EUR"}"#;
pub const ONE: &str = r#"{"type":"number","unit":"1"}"#;
pub const COUNT: &str = r#"{"type":"number","unit":"count"}"#;
pub const DATE: &str = r#""date""#;
pub const TEXT: &str = r#""string""#;
pub const BOOL: &str = r#""boolean""#;

pub fn parse(text: &str) -> Value {
    json::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{text}: {e:?}"))
}

pub fn jstr(s: &str) -> String {
    String::from_utf8(Value::String(s.to_string()).to_jcs()).unwrap()
}

/// A signature (JSON text) from `(name, declaration)` pairs in order.
pub fn sig(args: &[(&str, &str)], returns: &str) -> String {
    let decls: Vec<String> = args.iter().map(|(n, d)| format!("{}:{d}", jstr(n))).collect();
    let order: Vec<String> = args.iter().map(|(n, _)| jstr(n)).collect();
    format!(r#"{{"args":{{{}}},"order":[{}],"returns":{returns}}}"#, decls.join(","), order.join(","))
}

/// A typed scalar's JSON.
fn typed(ty: &str, v: &str) -> String {
    if ty == "boolean" {
        format!(r#"{{"type":"boolean","value":{v}}}"#)
    } else {
        format!(r#"{{"type":{},"value":{}}}"#, jstr(ty), jstr(v))
    }
}

/// The canonical decimal text of an amount in cents (3.1: no trailing zeros, no point for a whole number).
pub fn cents(c: i64) -> String {
    let neg = c < 0;
    let a = c.unsigned_abs();
    let (w, f) = (a / 100, a % 100);
    let mut s = if f == 0 {
        format!("{w}")
    } else if f % 10 == 0 {
        format!("{w}.{}", f / 10)
    } else {
        format!("{w}.{f:02}")
    };
    if neg && a != 0 {
        s.insert(0, '-');
    }
    s
}

/// A world: functions, classes and recorded receipts.
#[derive(Clone, Default)]
pub struct W {
    pub funcs: BTreeMap<String, Value>,
    pub classes: BTreeMap<String, Value>,
    pub receipts: Vec<Value>,
}

impl W {
    pub fn new() -> W {
        W::default()
    }

    pub fn fn_hash(&self, name: &str) -> String {
        sha256_hex(&self.funcs[name].to_jcs())
    }

    /// A stored function: `args` are `(name, declaration)` in key order; `returns` is a JSON text.
    pub fn stored(&mut self, name: &str, args: &[(&str, &str)], returns: &str) -> &mut W {
        let d = format!(r#"{{"code":{{"body":"","lang":"stored"}},"inputs":[],"signature":{}}}"#, sig(args, returns));
        self.funcs.insert(name.to_string(), parse(&d));
        self
    }

    /// A class with string keys (no normalisation) and one stored method `label` (a string), the function
    /// `<class>/label`.
    pub fn class(&mut self, name: &str, keys: &[(&str, &str)]) -> &mut W {
        let args: Vec<(&str, &str)> =
            keys.iter().map(|(k, ty)| (*k, if *ty == "number" { KEY_N } else { KEY_S })).collect();
        let method = format!("{name}/label");
        self.stored(&method, &args, TEXT);
        let kdecl: Vec<String> = keys
            .iter()
            .map(|(k, ty)| {
                if *ty == "number" {
                    format!(r#"{}:{{"type":"number","unit":"1"}}"#, jstr(k))
                } else {
                    format!(r#"{}:{{"type":"string","key_normalisation":"none"}}"#, jstr(k))
                }
            })
            .collect();
        let order: Vec<String> = keys.iter().map(|(k, _)| jstr(k)).collect();
        let d = format!(
            r#"{{"keys":{{{}}},"methods":{{"label":"{}"}},"order":[{}],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
            kdecl.join(","),
            self.fn_hash(&method),
            order.join(",")
        );
        self.classes.insert(name.to_string(), parse(&d));
        self
    }

    /// Record a value of the stored function `name`: `key` is `(argument, type, lexical)`, `ty` and `val` the value.
    pub fn put(&mut self, name: &str, key: &[(&str, &str, &str)], ty: &str, val: &str, tx: &str) -> String {
        let (ns, f) = name.rsplit_once('/').unwrap();
        let args: Vec<String> = key.iter().map(|(k, t, v)| format!("{}:{}", jstr(k), typed(t, v))).collect();
        let value = if ty == "boolean" { val.to_string() } else { jstr(val) };
        let r = format!(
            r#"{{"asof":"{tx}","cell":{{"args":{{{}}},"fn":{},"fn_hash":"{}","ns":{}}},"computed_by":"{HOST}#0","inputs":[],"issued":"{tx}","licence":"CC-BY-4.0","proto":"datumesh/1","publisher":"{HOST}","summary":"s","tx":"{tx}","type":"{ty}","valid":{{}},"value":{value}}}"#,
            args.join(","),
            jstr(f),
            self.fn_hash(name),
            jstr(ns)
        );
        let v = parse(&r);
        let h = receipt_hash(&v);
        self.receipts.push(v);
        h
    }

    /// `put` for a function keyed by strings only.
    pub fn put_s(&mut self, name: &str, key: &[(&str, &str)], ty: &str, val: &str) -> String {
        let k: Vec<(&str, &str, &str)> = key.iter().map(|(a, v)| (*a, "string", *v)).collect();
        self.put(name, &k, ty, val, TX)
    }

    /// The environment for defining a body with this signature.
    pub fn env(&self, name: &str, signature: &str) -> Env {
        let mut env = Env::new(name, Signature::from_value(&parse(signature)).unwrap());
        for (n, d) in &self.funcs {
            env.add_function(n, d).unwrap();
        }
        for (n, c) in &self.classes {
            env.classes.insert(n, ClassDescriptor::from_value(c).unwrap());
        }
        env
    }

    /// Define `src` as a formula function `name` (the canonical body and the inputs define derives) and add it.
    /// Panics with the code when `define` refuses it.
    pub fn formula(&mut self, name: &str, src: &str, args: &[(&str, &str)], returns: &str) -> &mut W {
        let s = sig(args, returns);
        let env = self.env(name, &s);
        let c = define(src, &env).unwrap_or_else(|e| panic!("define {src}: {}", e.code.as_str()));
        let inputs: Vec<String> = c.inputs.iter().map(|i| jstr(i)).collect();
        let d = format!(
            r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[{}],"signature":{s}}}"#,
            jstr(&c.body),
            inputs.join(",")
        );
        self.funcs.insert(name.to_string(), parse(&d));
        self
    }

    /// The code `define` refuses `src` with (as a body of `F` with these arguments); panics if it accepts it.
    pub fn refused(&self, src: &str, args: &[(&str, &str)], returns: &str) -> String {
        let env = self.env(F, &sig(args, returns));
        match define(src, &env) {
            Ok(c) => panic!("{src}: accepted as {:?}", c.body),
            Err(e) => e.code.as_str().to_string(),
        }
    }

    /// The canonical body of `src` as a body of `F`.
    pub fn body_of(&self, src: &str, args: &[(&str, &str)], returns: &str) -> (String, Vec<String>) {
        let env = self.env(F, &sig(args, returns));
        let c = define(src, &env).unwrap_or_else(|e| panic!("define {src}: {}", e.code.as_str()));
        (c.body.clone(), c.inputs.clone())
    }

    /// The vector (a `formula-eval` vector) evaluating `cell` as of `asof`.
    pub fn vector(&self, cell: &str, args: &[(&str, &str, &str)], asof: &str, fuel: Option<u64>) -> Value {
        let fs: Vec<String> = self
            .funcs
            .iter()
            .map(|(n, d)| {
                format!(r#"{}:{{"bound":"{T0}","descriptor":{}}}"#, jstr(n), String::from_utf8(d.to_jcs()).unwrap())
            })
            .collect();
        let cs: Vec<String> = self
            .classes
            .iter()
            .map(|(n, d)| {
                format!(r#"{}:{{"bound":"{T0}","descriptor":{}}}"#, jstr(n), String::from_utf8(d.to_jcs()).unwrap())
            })
            .collect();
        let rs: Vec<String> = self.receipts.iter().map(|r| String::from_utf8(r.to_jcs()).unwrap()).collect();
        let a: Vec<String> = args.iter().map(|(k, t, v)| format!("{}:{}", jstr(k), typed(t, v))).collect();
        let fuel = fuel.map(|f| format!(r#""fuel":{f},"#)).unwrap_or_default();
        parse(&format!(
            r#"{{{fuel}"id":"formula-eval/links","kind":"formula-eval","description":"links","valid":true,"asof":"{asof}","cell":{{"args":{{{}}},"fn":{}}},"world":{{"functions":{{{}}},"classes":{{{}}},"receipts":[{}]}}}}"#,
            a.join(","),
            jstr(cell),
            fs.join(","),
            cs.join(","),
            rs.join(",")
        ))
    }

    /// Evaluate the cell of a defined function: a code is `Err`.
    pub fn run(
        &self,
        cell: &str,
        args: &[(&str, &str, &str)],
        asof: &str,
        fuel: Option<u64>,
    ) -> Result<VectorResult, String> {
        run_vector(&self.vector(cell, args, asof, fuel)).unwrap().map_err(|c| c.as_str().to_string())
    }

    /// Define `src` as `F` with no arguments and evaluate it as of `asof`. A define code or an evaluation code is `Err`.
    pub fn eval_at(&self, src: &str, returns: &str, asof: &str, fuel: Option<u64>) -> Result<VectorResult, String> {
        self.eval_with(src, &[], &[], returns, asof, fuel)
    }

    pub fn eval(&self, src: &str, returns: &str) -> Result<VectorResult, String> {
        self.eval_at(src, returns, ASOF, None)
    }

    /// The same, with arguments: `decl` for the signature, `args` the cell's.
    pub fn eval_with(
        &self,
        src: &str,
        decl: &[(&str, &str)],
        args: &[(&str, &str, &str)],
        returns: &str,
        asof: &str,
        fuel: Option<u64>,
    ) -> Result<VectorResult, String> {
        let s = sig(decl, returns);
        let env = self.env(F, &s);
        let c = define(src, &env).map_err(|e| e.code.as_str().to_string())?;
        let mut w = self.clone();
        let inputs: Vec<String> = c.inputs.iter().map(|i| jstr(i)).collect();
        let d = format!(
            r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[{}],"signature":{s}}}"#,
            jstr(&c.body),
            inputs.join(",")
        );
        w.funcs.insert(F.to_string(), parse(&d));
        w.run(F, args, asof, fuel)
    }

    /// The inputs entry of a read of the stored function `name` as of `asof`: `pattern` is `(argument, None)` for an
    /// open argument and `(argument, Some((type, lexical)))` for a bound one. Worked out from SPEC 15.13: the slice
    /// id is SHA-256 of the slice object, the members hash that of the ascending member receipt hashes, each member
    /// the version answering as of `asof`.
    pub fn slice_entry(&self, name: &str, pattern: &[(&str, Option<(&str, &str)>)], asof: &str) -> String {
        self.slice_entry_with(name, pattern, asof, &|h| h.to_string())
    }

    /// The same where each member's receipt hash is `hash_of(the hash of the receipt here)`: a store that records the
    /// same values under signed receipts of its own has other hashes.
    pub fn slice_entry_with(
        &self,
        name: &str,
        pattern: &[(&str, Option<(&str, &str)>)],
        asof: &str,
        hash_of: &dyn Fn(&str) -> String,
    ) -> String {
        let (ns, f) = name.rsplit_once('/').unwrap();
        let mut latest: BTreeMap<String, (&str, &Value)> = BTreeMap::new();
        for r in &self.receipts {
            let c = r.get("cell").unwrap();
            if c.get("ns").and_then(Value::as_str) != Some(ns) || c.get("fn").and_then(Value::as_str) != Some(f) {
                continue;
            }
            let tx = r.get("tx").and_then(Value::as_str).unwrap();
            if r.get("asof").and_then(Value::as_str).unwrap() > asof {
                continue;
            }
            let args = c.get("args").unwrap();
            let matches = pattern.iter().all(|(k, p)| match p {
                None => args.get(k).is_some(),
                Some((t, v)) => args.get(k).is_some_and(|a| {
                    a.get("type").and_then(Value::as_str) == Some(*t)
                        && a.get("value").and_then(Value::as_str) == Some(*v)
                }),
            });
            if !matches {
                continue;
            }
            let id = String::from_utf8(args.to_jcs()).unwrap();
            if latest.get(&id).is_none_or(|(t, _)| *t < tx) {
                latest.insert(id, (tx, r));
            }
        }
        let mut hashes: Vec<String> = latest.values().map(|(_, r)| hash_of(&receipt_hash(r))).collect();
        hashes.sort();
        let members = Value::Array(hashes.into_iter().map(Value::String).collect());
        let args: Vec<String> = pattern
            .iter()
            .map(|(k, p)| match p {
                None => format!("{}:\"*\"", jstr(k)),
                Some((t, v)) => format!("{}:{}", jstr(k), typed(t, v)),
            })
            .collect();
        let slice = parse(&format!(
            r#"{{"args":{{{}}},"fn":{},"fn_hash":"{}","ns":{}}}"#,
            args.join(","),
            jstr(f),
            self.fn_hash(name),
            jstr(ns)
        ));
        format!("slice:{}:{}", sha256_hex(&slice.to_jcs()), sha256_hex(&members.to_jcs()))
    }
}

pub fn value_text(r: &VectorResult) -> String {
    r.computed.outcome.value.to_value().get("value").unwrap().as_str().unwrap().to_string()
}

pub fn lineage(r: &VectorResult) -> Vec<String> {
    r.computed.outcome.lineage.clone()
}

/// `expected` sorted: the lineage is ascending (8.1).
pub fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// A returned key of one of `classes` (7): the `returns` of a link.
pub fn classed(classes: &[&str]) -> String {
    let c: Vec<String> = classes.iter().map(|c| jstr(c)).collect();
    format!(r#"{{"type":"string","classes":[{}]}}"#, c.join(","))
}
