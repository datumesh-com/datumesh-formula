//! The word that stops through the engine on PostgreSQL (provisional; SPEC 15.12, 15.13, 8.2 rule 2): the 28 `formula-eval`
//! vectors of the word (`tests/vectors-stop/`), as `engine_vectors.rs` runs the others, and what the engine decides from the
//! formula runtime: which functions can stop (`Runtime::stopping` of the body, the names it reads as of the asof or before, a
//! rebinding that came later) and what that changes in a list.
//!
//! A valid vector gives the vector's value, lineage, receipt asof and hash and its fuel; an invalid one answers as 15.12 says:
//! a stop is `Answer::Stopped` with the cell whose own formula stopped (its canonical call) and its text; a fault is
//! `not_covered` with the fault; and the others as `engine_vectors.rs` takes them.
#![cfg(feature = "engine")]

mod common;
#[path = "common/engine.rs"]
mod engine;
#[path = "common/pg.rs"]
mod pg;

use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_core::{Arg, Cell, CellRef, Scalar, Type};
use datumesh_engine::{Answer, EngineError, Runtime};
use datumesh_formula::memory::DEFAULT_FUEL;
use pg::{cell_ref, num, receipt, Mesh};

fn stop_vectors(kind: &str) -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-stop");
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

fn valid(v: &Value) -> bool {
    common::boolean(v, "valid") == Some(true)
}

#[test]
fn a_vector_count() {
    let all = stop_vectors("formula-eval");
    assert_eq!((all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count()), (10, 18));
}

#[test]
fn the_valid_stop_vectors_through_the_engine() {
    let valid: Vec<_> = stop_vectors("formula-eval").into_iter().filter(|(_, v)| valid(v)).collect();
    let n = engine::check_kind(valid, false, "stop formula-eval (valid)");
    assert_eq!(n, 10);
}

/// The canonical call of a cell, as a stop writes it: `<name>(<arg>: <value>, ...)`, the arguments in name order.
fn call_of(cell: &Cell) -> String {
    let args: Vec<String> = cell
        .args
        .iter()
        .map(|(k, a)| match a {
            Arg::Value(s) => format!("{k}: {}", s.lexical()),
            other => panic!("an open argument in a stop's cell: {other:?}"),
        })
        .collect();
    format!("{}/{}({})", cell.ns, cell.fn_name, args.join(", "))
}

fn vector_cell(v: &Value) -> CellRef {
    let cell = v.get("cell").unwrap();
    let name = common::string(cell, "fn").unwrap();
    let (ns, f) = name.rsplit_once('/').unwrap();
    let mut a = datumesh_core::Args::new();
    for (k, x) in cell.get("args").unwrap().as_object().unwrap() {
        let ty = Type::from_name(common::string(x, "type").unwrap()).unwrap();
        let s = match x.get("value").unwrap() {
            Value::Bool(b) => Scalar::Boolean(*b),
            other => Scalar::from_lexical(ty, other.as_str().unwrap()).unwrap(),
        };
        a.insert(k.clone(), Arg::Value(s));
    }
    CellRef { ns: ns.into(), fn_name: f.into(), args: a, asof: None }
}

fn check_invalid(path: &str, v: &Value) -> Result<(), String> {
    let asof = common::string(v, "asof").unwrap();
    let want = common::string(v, "error").unwrap();
    let fuel = v.get("fuel").map(common::integer).unwrap_or(DEFAULT_FUEL);
    let mesh = engine::world_mesh(v, false);
    mesh.clock.set(asof);
    let (b, _) = mesh.builder();
    let got = b.fuel(fuel).work_limit(u64::MAX).build().unwrap().get(&vector_cell(v), Some(asof));
    let ok = match (&got, want) {
        (Ok(Answer::Stopped(s)), "E_FORMULA_STOP") => {
            let w = v.get("stop").expect("an invalid vector with a stop says which");
            s.text == common::string(w, "text").unwrap() && call_of(&s.cell) == common::string(w, "cell").unwrap()
        }
        (Ok(Answer::NotCovered { fault: None }), "E_FORMULA_NOT_COVERED") => true,
        (Ok(Answer::NotCovered { fault: Some(f) }), w) => f.as_str() == w,
        (Err(EngineError::BudgetExceeded { .. }), "E_FORMULA_BUDGET") => true,
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{path}: got {got:?}, expected {want} {:?}", v.get("stop").map(|s| String::from_utf8(s.to_jcs()))))
    }
}

#[test]
fn the_invalid_stop_vectors_through_the_engine() {
    let all: Vec<_> = stop_vectors("formula-eval").into_iter().filter(|(_, v)| !valid(v)).collect();
    let failures: Vec<String> = all.iter().filter_map(|(p, v)| check_invalid(p, v).err()).collect();
    assert!(
        failures.is_empty(),
        "{} of {} fail through the engine:\n{}",
        failures.len(),
        all.len(),
        failures.join("\n")
    );
    assert_eq!(all.len(), 18);
}

// ---- what the engine decides from the runtime -------------------------------------------------------------------------------------

const STATE: &str = "data.example.org/state";
const LINE: &str = "calc.example.net/line";
const MID: &str = "calc.example.net/mid";
const Q: &str = "calc.example.net/q";
const STATE_SIG: &str =
    r#"{"args":{"k":{"type":"number","unit":"1","valid":false}},"order":["k"],"returns":{"type":"number","unit":"1"}}"#;
const LISTED_SIG: &str = r#"{"args":{"k":{"type":"number","unit":"1","valid":false,"extent":{"hi":"3","lo":"1"}}},"order":["k"],"returns":{"type":"number","unit":"1"}}"#;
const NONE_SIG: &str = r#"{"args":{},"order":[],"returns":{"type":"number","unit":"1"}}"#;
/// `line` stops at 2 and divides by zero at 0.
const STOPPER: &str = r#"if data.example.org/state(k: k) = 2 then stop("The line is not in order") else 10 / data.example.org/state(k: k)"#;
const PLAIN: &str = "10 / data.example.org/state(k: k)";
/// The same as `PLAIN` and a `stop(` in a string, which is nothing to stop with.
const IN_A_STRING: &str = r#"if "stop(" = "x" then 1 else 10 / data.example.org/state(k: k)"#;
const D0: &str = "2026-01-01T00:00:00.000000Z";
const D_MID: &str = "2026-01-02T00:00:00.000000Z";
const D_Q: &str = "2026-01-03T00:00:00.000000Z";
const D_REBOUND: &str = "2026-01-15T00:00:00.000000Z";
const T1: &str = "2026-02-01T00:00:00.000000Z";
const T2: &str = "2026-02-02T00:00:00.000000Z";
const T3: &str = "2026-02-03T00:00:00.000000Z";
const D_LATE: &str = "2026-05-01T00:00:00.000000Z";
const BETWEEN: &str = "2026-03-01T00:00:00.000000Z";
const LATER: &str = "2026-06-01T00:00:00.000000Z";
const OTHERWISE_SUM: &str = "otherwise(sum(calc.example.net/mid(k: *)), 7)";

/// The state recorded as `values` at T1, T2 and T3; `line` defined as `line_body` from D0; `mid` = `line(k) + 1` and
/// `q` = `otherwise(sum(mid(k: *)), 7)` after it.
fn mesh(values: [i64; 3], line_body: &str) -> Mesh {
    let m = Mesh::new(&["data.example.org"]);
    m.stored(STATE, STATE_SIG, D0);
    for (i, (v, t)) in values.iter().zip([T1, T2, T3]).enumerate() {
        m.record(STATE, &[("k", num(&(i + 1).to_string()))], num(&v.to_string()), t, t);
    }
    m.define(LINE, line_body, LISTED_SIG, D0);
    m.define(MID, "calc.example.net/line(k: k) + 1", LISTED_SIG, D_MID);
    m.define(Q, OTHERWISE_SUM, NONE_SIG, D_Q);
    m
}

fn ask(m: &Mesh, asof: &str) -> Result<Answer, EngineError> {
    let (engine, _) = m.engine();
    engine.get(&cell_ref(Q, &[]), Some(asof))
}

/// The value and the asof of the receipt of `q` as of `asof`.
fn value_and_asof(m: &Mesh, asof: &str) -> (String, String) {
    let (_, r) = receipt(ask(m, asof));
    (r.value().lexical().to_string(), r.asof().to_string())
}

fn line_2(a: &Result<Answer, EngineError>) {
    let Ok(Answer::Stopped(s)) = a else { panic!("expected a stop, got {a:?}") };
    assert_eq!(call_of(&s.cell), "calc.example.net/line(k: 2)");
    assert_eq!(s.text, "The line is not in order");
}

#[test]
fn a_list_of_a_function_that_cannot_stop_ends_at_its_first_fault_and_only_that_member_counts() {
    // Line 1 divides by zero: the read is absent at once and the fallback is taken, as before.
    let m = mesh([0, 2, 1], PLAIN);
    assert_eq!(value_and_asof(&m, LATER), ("7".to_string(), T1.to_string()));
}

#[test]
fn a_list_of_a_function_that_can_stop_is_looked_at_whole_and_every_member_counts_for_the_asof() {
    let m = mesh([0, 1, 1], STOPPER);
    assert_eq!(value_and_asof(&m, LATER), ("7".to_string(), T3.to_string()));
}

#[test]
fn a_stop_after_the_fault_is_the_stop_through_two_functions_and_an_otherwise() {
    let m = mesh([0, 2, 1], STOPPER);
    line_2(&ask(&m, LATER));
    // A new engine, and the same again.
    line_2(&ask(&m, LATER));
}

#[test]
fn it_can_stop_through_a_name_that_meant_a_function_with_a_stop_and_has_been_rebound() {
    let m = mesh([0, 1, 1], STOPPER);
    // From 15 January `line` means a function that has no stop. As of June both bindings are at or before the asof.
    m.define(LINE, PLAIN, LISTED_SIG, D_REBOUND);
    assert_eq!(
        value_and_asof(&m, LATER),
        ("7".to_string(), T3.to_string()),
        "the earlier binding is one of the names it was"
    );
    // The rebinding is what answers: line 2 has no stop under it, so a 2 is a value, and the whole list was looked at all the same.
    let m = mesh([0, 2, 1], STOPPER);
    m.define(LINE, PLAIN, LISTED_SIG, D_REBOUND);
    assert_eq!(value_and_asof(&m, LATER), ("7".to_string(), T3.to_string()));
}

#[test]
fn a_function_that_never_had_a_stop_does_not_become_able_to_by_being_rebound() {
    let m = mesh([0, 2, 1], PLAIN);
    m.define(LINE, PLAIN, LISTED_SIG, D_REBOUND);
    assert_eq!(value_and_asof(&m, LATER), ("7".to_string(), T1.to_string()));
}

#[test]
fn a_binding_after_the_asof_does_not_make_it_able_to_stop() {
    let m = mesh([0, 2, 1], PLAIN);
    m.define(LINE, STOPPER, LISTED_SIG, D_LATE);
    // As of March the name means the function without a stop and has meant no other.
    assert_eq!(value_and_asof(&m, BETWEEN), ("7".to_string(), T1.to_string()));
    // As of June it means one with a stop, and line 2 is reached after the fault at line 1.
    line_2(&ask(&m, LATER));
}

#[test]
fn a_stop_in_a_string_is_no_stop() {
    let m = mesh([0, 2, 1], IN_A_STRING);
    assert_eq!(value_and_asof(&m, LATER), ("7".to_string(), T1.to_string()));
}

#[test]
fn the_runtime_says_of_a_body_whether_it_has_a_stop() {
    let m = Mesh::new(&["data.example.org"]);
    m.stored(STATE, STATE_SIG, D0);
    let stopper = m.define(LINE, STOPPER, LISTED_SIG, D0);
    let plain = m.define("calc.example.net/plain", PLAIN, LISTED_SIG, D0);
    let string = m.define("calc.example.net/instring", IN_A_STRING, LISTED_SIG, D0);
    let above = m.define(MID, "calc.example.net/line(k: k) + 1", LISTED_SIG, D_MID);
    let alone = m.define("calc.example.net/alone", r#"stop("x")"#, NONE_SIG, D0);
    let fallback = m.define(
        "calc.example.net/fallback",
        r#"otherwise(last(data.example.org/state(k: *)), stop("No line is recorded"))"#,
        NONE_SIG,
        D0,
    );
    let (_, rt) = m.engine();
    let own = |d: &datumesh_formula::definition::Definition| rt.stopping(&d.descriptor);
    for (what, d, want) in [
        ("an if with a stop", &stopper, true),
        ("a body that is a stop", &alone, true),
        ("a stop as a fallback", &fallback, true),
        ("no stop", &plain, false),
        ("the word in a string", &string, false),
        // It reads a function that can stop, which the engine finds out through the names; its own body has none.
        ("a reader of a function with a stop", &above, false),
    ] {
        let s = own(d);
        assert_eq!(s.own, want, "{what}");
        assert!(s.pinned.is_empty(), "{what}: no pin is read");
    }
}
