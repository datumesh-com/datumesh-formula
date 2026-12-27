//! Shared by `group.rs`, `follow.rs` and `links_engine.rs` (included with `#[path]`; a directory, so
//! it is not a test target of its own). Worlds for `group` and `follow` (SPEC 15.7, 15.13, provisional),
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

// ---------------------------------------------------------------------------------------------
// The books world of the group tests: six rows.
//
// row | amount | day        | cat | flag  | seq | rank | qty
// r1  | 10     | 2025-01-02 | b   | true  | 3   | 10   | 2
// r2  | 20     | 2025-01-01 | a   | false | 1   | 2    | 4
// r3  | 30     | 2025-01-02 | b   | true  | 2   | 10   | 6
// r4  | 5      | 2025-01-03 | a   | false | 1   | 2    | 8
// r5  | 40     | 2025-01-01 | c   | true  | 2   | 9    | 10
// r6  | 7      | 2025-01-03 | a   | true  | 3   | 100  | 12
//
// `day_partial` is `day` without r6. `line(row, region)` has five cells (below).

/// (row, amount, day, cat, flag, seq, rank, qty).
pub type RowData = (&'static str, i64, &'static str, &'static str, bool, &'static str, &'static str, &'static str);

pub const ROWS: [RowData; 6] = [
    ("r1", 10, "2025-01-02", "b", true, "3", "10", "2"),
    ("r2", 20, "2025-01-01", "a", false, "1", "2", "4"),
    ("r3", 30, "2025-01-02", "b", true, "2", "10", "6"),
    ("r4", 5, "2025-01-03", "a", false, "1", "2", "8"),
    ("r5", 40, "2025-01-01", "c", true, "2", "9", "10"),
    ("r6", 7, "2025-01-03", "a", true, "3", "100", "12"),
];

/// `line(row, region)`: (row, region, value).
pub const LINES: [(&str, &str, &str); 5] =
    [("r1", "n", "1"), ("r1", "s", "2"), ("r2", "n", "3"), ("r3", "s", "4"), ("r3", "n", "5")];
/// `line_day(row)` for the rows of `line`.
pub const LINE_DAYS: [(&str, &str); 3] = [("r1", "2025-01-01"), ("r2", "2025-01-01"), ("r3", "2025-01-02")];

pub fn rows_world() -> W {
    let mut w = W::new();
    w.stored("books.example.org/amount", &[("row", KEY_S)], EUR);
    w.stored("books.example.org/day", &[("row", KEY_S)], DATE);
    w.stored("books.example.org/day_partial", &[("row", KEY_S)], DATE);
    w.stored("books.example.org/cat", &[("row", KEY_S)], TEXT);
    w.stored("books.example.org/flag", &[("row", KEY_S)], BOOL);
    w.stored("books.example.org/seq", &[("row", KEY_S)], ONE);
    w.stored("books.example.org/rank", &[("row", KEY_S)], ONE);
    w.stored("books.example.org/qty", &[("row", KEY_S)], ONE);
    w.stored("books.example.org/nothing", &[("row", KEY_S)], EUR);
    w.stored("books.example.org/nothing_day", &[("row", KEY_S)], DATE);
    w.stored("books.example.org/blob_of", &[("row", KEY_S)], r#""blob""#);
    w.stored("books.example.org/line", &[("region", KEY_S), ("row", KEY_S)], EUR);
    w.stored("books.example.org/line_day", &[("row", KEY_S)], DATE);
    // A slice with a key named `by`, and one whose unit depends on a key.
    w.stored("books.example.org/by_keyed", &[("by", KEY_S), ("row", KEY_S)], EUR);
    w.stored("books.example.org/held", &[("accession", KEY_S), ("unit", KEY_S)], EUR);
    w.stored(
        "books.example.org/size",
        &[("accession", KEY_S), ("unit", KEY_S)],
        r#"{"type":"number","unit":{"arg":"unit"}}"#,
    );
    // A date that is a valid-time argument, beside a row; and a `by` whose open argument is a number.
    w.stored("books.example.org/dated", &[("day", VALID_D), ("row", KEY_S)], EUR);
    w.stored("books.example.org/by_num", &[("row", KEY_N)], DATE);
    for (row, amount, day, cat, flag, seq, rank, qty) in ROWS {
        let k = [("row", row)];
        w.put_s("books.example.org/amount", &k, "number", &cents(amount * 100));
        w.put_s("books.example.org/day", &k, "date", day);
        if row != "r6" {
            w.put_s("books.example.org/day_partial", &k, "date", day);
        }
        w.put_s("books.example.org/cat", &k, "string", cat);
        w.put_s("books.example.org/flag", &k, "boolean", if flag { "true" } else { "false" });
        w.put_s("books.example.org/seq", &k, "number", seq);
        w.put_s("books.example.org/rank", &k, "number", rank);
        w.put_s("books.example.org/qty", &k, "number", qty);
    }
    for (row, region, v) in LINES {
        w.put_s("books.example.org/line", &[("region", region), ("row", row)], "number", v);
    }
    for (row, d) in LINE_DAYS {
        w.put_s("books.example.org/line_day", &[("row", row)], "date", d);
    }
    // dated(day, row): (2025-02-01, r1) 1, (2025-02-01, r2) 5, (2025-02-02, r1) 3.
    for (d, r, v) in [("2025-02-01", "r1", "1"), ("2025-02-01", "r2", "5"), ("2025-02-02", "r1", "3")] {
        w.put("books.example.org/dated", &[("day", "date", d), ("row", "string", r)], "number", v, TX);
    }
    // by_keyed(by, row): two cells.
    w.put_s("books.example.org/by_keyed", &[("by", "x"), ("row", "r1")], "number", "1");
    w.put_s("books.example.org/by_keyed", &[("by", "y"), ("row", "r1")], "number", "2");
    w
}

// ---------------------------------------------------------------------------------------------
// The documents world of the `follow` tests (company "acme").
//
// row | net | document      document | date
// r1  | 100 | d1            d1       | 2025-01-15
// r2  | 200 | d2            d2       | 2025-02-15
// r3  | 300 | d2            d3       | 2025-03-15
// r4  | 400 | d3            i1       | 2025-04-15  (an invoice's number, recorded in the same function)
// r5  | 500 | d1
//
// `row_doc_x` is `row_doc` and r7, which names the document d2 of the company "other" (whose date is 2030-01-01);
// `row_doc_miss` is r1 and r8, which names acme's d9, which has no date.

pub const COMPANY: &str = "acme";
pub const NET: [(&str, &str); 5] = [("r1", "100"), ("r2", "200"), ("r3", "300"), ("r4", "400"), ("r5", "500")];
pub const ROW_DOC: [(&str, &str); 5] = [("r1", "d1"), ("r2", "d2"), ("r3", "d2"), ("r4", "d3"), ("r5", "d1")];
pub const DOC_DATE: [(&str, &str); 4] =
    [("d1", "2025-01-15"), ("d2", "2025-02-15"), ("d3", "2025-03-15"), ("i1", "2025-04-15")];
pub const DOC_VENDOR: [(&str, &str); 4] = [("d1", "v1"), ("d2", "v2"), ("d3", "v1"), ("i1", "v3")];
pub const VENDOR_COUNTRY: [(&str, &str); 3] = [("v1", "NL"), ("v2", "DE"), ("v3", "FR")];
pub const VENDOR_NAME: [(&str, &str); 3] = [("v1", "Alpha"), ("v2", "Beta"), ("v3", "Gamma")];

pub const DOC: &str = "books.example.org/doc";
pub const INV: &str = "books.example.org/inv";
pub const VENDOR: &str = "books.example.org/vendor";

/// The key encoding of an object (16.5): keys labelled in ascending order, strings quoted.
pub fn obj(class: &str, company: &str, key_name: &str, key: &str) -> String {
    format!(r#"{class}(company:"{company}",{key_name}:"{key}")"#)
}

pub fn classed(classes: &[&str]) -> String {
    let c: Vec<String> = classes.iter().map(|c| jstr(c)).collect();
    format!(r#"{{"type":"string","classes":[{}]}}"#, c.join(","))
}

pub fn docs_world() -> W {
    let mut w = W::new();
    let ck = ("company", KEY_S);
    for (name, key) in [(DOC, "document"), (INV, "document"), ("books.example.org/note", "nr"), (VENDOR, "vendor")] {
        w.class(name, &[("company", "string"), (key, "string")]);
    }
    w.class("books.example.org/rec", &[("company", "string"), ("document", "number")]);
    let row = ("row", KEY_S);
    let docs = [ck, ("document", KEY_S)];
    w.stored("books.example.org/row_net", &[ck, row], EUR);
    for (f, classes) in [
        ("row_doc", &[DOC][..]),
        ("row_doc_x", &[DOC][..]),
        ("row_doc_miss", &[DOC][..]),
        ("row_mixed", &[DOC, INV][..]),
        ("row_note", &[DOC, "books.example.org/note"][..]),
        ("row_rec", &[DOC, "books.example.org/rec"][..]),
    ] {
        w.stored(&format!("books.example.org/{f}"), &[ck, row], &classed(classes));
    }
    w.stored("books.example.org/row_plain", &[ck, row], TEXT);
    w.stored("books.example.org/doc_date", &docs, DATE);
    w.stored("books.example.org/doc_date_plain", &[("document", KEY_S)], DATE);
    w.stored("books.example.org/doc_vendor_plain", &docs, TEXT);
    w.stored("books.example.org/vendor_country", &[("vendor", KEY_S)], TEXT);
    w.stored("books.example.org/doc_vendor", &docs, &classed(&[VENDOR]));
    w.stored("books.example.org/vendor_name", &[ck, ("vendor", KEY_S)], TEXT);
    // Targets the class keys do not fit.
    w.stored("books.example.org/doc_kind", &[("document", KEY_S), ("kind", KEY_S)], DATE);
    w.stored("books.example.org/doc_date_kind", &[ck, ("document", KEY_S), ("kind", KEY_S)], DATE);
    w.stored("books.example.org/doc_date_n", &[ck, ("document", KEY_N)], DATE);
    // A computed function over documents (30 days after the date): never a target.
    w.formula(
        "books.example.org/doc_due",
        "books.example.org/doc_date(company: company, document: document) + 30 d",
        &[ck, ("document", KEY_S)],
        DATE,
    );
    for (r, n) in NET {
        w.put_s("books.example.org/row_net", &[("company", COMPANY), ("row", r)], "number", n);
    }
    let put_link = |w: &mut W, f: &str, r: &str, company: &str, d: &str| {
        w.put_s(
            &format!("books.example.org/{f}"),
            &[("company", COMPANY), ("row", r)],
            "string",
            &obj(DOC, company, "document", d),
        );
    };
    for (r, d) in ROW_DOC {
        put_link(&mut w, "row_doc", r, COMPANY, d);
        put_link(&mut w, "row_doc_x", r, COMPANY, d);
        w.put_s("books.example.org/row_plain", &[("company", COMPANY), ("row", r)], "string", d);
    }
    put_link(&mut w, "row_doc_x", "r7", "other", "d2");
    put_link(&mut w, "row_doc_miss", "r1", COMPANY, "d1");
    put_link(&mut w, "row_doc_miss", "r8", COMPANY, "d9");
    w.put_s(
        "books.example.org/row_mixed",
        &[("company", COMPANY), ("row", "r1")],
        "string",
        &obj(DOC, COMPANY, "document", "d1"),
    );
    w.put_s(
        "books.example.org/row_mixed",
        &[("company", COMPANY), ("row", "r2")],
        "string",
        &obj(INV, COMPANY, "document", "i1"),
    );
    for (d, date) in DOC_DATE {
        w.put_s("books.example.org/doc_date", &[("company", COMPANY), ("document", d)], "date", date);
        if d != "i1" {
            w.put_s("books.example.org/doc_date_plain", &[("document", d)], "date", date);
        }
    }
    w.put_s("books.example.org/doc_date", &[("company", "other"), ("document", "d2")], "date", "2030-01-01");
    for (d, v) in DOC_VENDOR {
        w.put_s("books.example.org/doc_vendor_plain", &[("company", COMPANY), ("document", d)], "string", v);
        w.put_s(
            "books.example.org/doc_vendor",
            &[("company", COMPANY), ("document", d)],
            "string",
            &obj(VENDOR, COMPANY, "vendor", v),
        );
    }
    for (v, c) in VENDOR_COUNTRY {
        w.put_s("books.example.org/vendor_country", &[("vendor", v)], "string", c);
    }
    for (v, n) in VENDOR_NAME {
        w.put_s("books.example.org/vendor_name", &[("company", COMPANY), ("vendor", v)], "string", n);
    }
    w
}

// ---------------------------------------------------------------------------------------------
// The composite of DESIGN section 10: 40 made-up rows (a seeded generator), the running balance of each day and the
// year's lowest balance, against a sum worked out in integers.

pub const NROWS: usize = 40;

pub struct Row {
    pub id: String,
    pub day: String,
    pub net: i64,
    pub vat: i64,
    pub account: &'static str,
    pub other: &'static str,
}

pub fn day_of_2025(n: u32) -> String {
    let months = [31u32, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let (mut m, mut d) = (0usize, n);
    while d >= months[m] {
        d -= months[m];
        m += 1;
    }
    format!("2025-{:02}-{:02}", m + 1, d + 1)
}

pub fn made_up_rows(seed: u64) -> Vec<Row> {
    let mut rng = crate::common::generate::Rng::new(seed);
    let accounts = ["A", "B", "C"];
    (0..NROWS)
        .map(|i| {
            let account = accounts[rng.below(3)];
            let mut other = accounts[rng.below(3)];
            while other == account {
                other = accounts[rng.below(3)];
            }
            let net = 100 + rng.below(90_000) as i64;
            Row { id: format!("r{i:02}"), day: day_of_2025(rng.below(365) as u32), net, vat: net / 5, account, other }
        })
        .collect()
}

pub fn books_world(rows: &[Row]) -> W {
    let mut w = W::new();
    for (f, ret) in [("mv_net", EUR), ("mv_vat", EUR), ("mv_date", DATE), ("mv_account", TEXT), ("mv_other", TEXT)] {
        w.stored(&format!("books.example.org/{f}"), &[("row", KEY_S)], ret);
    }
    for r in rows {
        let k = [("row", r.id.as_str())];
        w.put_s("books.example.org/mv_net", &k, "number", &cents(r.net));
        w.put_s("books.example.org/mv_vat", &k, "number", &cents(r.vat));
        w.put_s("books.example.org/mv_date", &k, "date", &r.day);
        w.put_s("books.example.org/mv_account", &k, "string", r.account);
        w.put_s("books.example.org/mv_other", &k, "string", r.other);
    }
    w
}

/// The lowest balance of `account` between `from` and `to` (dates, text order is date order), in cents:
/// the balance after each day that has a row, opened by the last such day before `from`.
pub fn lowest(rows: &[Row], account: &str, from: &str, to: &str) -> (i64, Vec<(String, i64)>) {
    let mut by_day: std::collections::BTreeMap<String, i64> = Default::default();
    for r in rows {
        let mut moved = 0;
        if r.account == account {
            moved += r.net;
        }
        if r.other == account {
            moved -= r.net + r.vat;
        }
        *by_day.entry(r.day.clone()).or_default() += moved;
    }
    let (mut bal, mut run) = (0i64, Vec::new());
    for (d, m) in by_day {
        bal += m;
        run.push((d, bal));
    }
    let opening = run.iter().filter(|(d, _)| d.as_str() < from).map(|(_, b)| *b).next_back().unwrap_or(0);
    let inside = run.iter().filter(|(d, _)| d.as_str() >= from && d.as_str() <= to).map(|(_, b)| *b).min();
    (opening.min(inside.unwrap_or(opening)), run)
}

pub const LOW_BODY: &str = "let moved = books.example.org/mv_net(row: *) * map(books.example.org/mv_account(row: *), a -> if a = account then 1 else 0) \
    - (books.example.org/mv_net(row: *) + books.example.org/mv_vat(row: *)) * map(books.example.org/mv_other(row: *), a -> if a = account then 1 else 0) in \
    let run = scan(group(moved, books.example.org/mv_date(row: *), sum), sum) in \
    let opening = otherwise(last_before(run, from - 1 d), 0 EUR) in \
    min(opening, otherwise(min(filter(run, (x, by) -> by >= from and by <= to)), opening))";

pub const LOW_ARGS: [(&str, &str); 3] = [("account", KEY_S), ("from", KEY_D), ("to", KEY_D)];

// The composite of the `follow` tests: the net of the rows whose document is dated by `as_at`.
pub const COMPOSITE: &str = "sum(books.example.org/row_net(company: company, row: *) * map(filter(follow(books.example.org/row_doc(company: company, row: *), books.example.org/doc_date(company: company, document: *)), d -> d <= as_at), d -> 1))";
pub const COMPOSITE_ARGS: [(&str, &str); 2] = [("company", KEY_S), ("as_at", KEY_D)];
