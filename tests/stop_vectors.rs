//! The word that stops in the formula dialect (provisional; SPEC 15.7 `stop(text)`, 15.12 "A formula that stops", the order of
//! errors of `b_stop` in the reference, tools/formula.py at a71eed1), through the in-memory world:
//!
//! * the vectors of the word (`tests/vectors-stop/`, a copy of the 52 new `formula` and `formula-eval` vectors of the specification at
//!   a71eed1: `formula/stop-*`, `formula-eval/stop-*`, `invalid/formula-stop-*`, `invalid/formula-eval-stop-*`), run as
//!   `layer_vectors.rs` runs its set; an invalid `formula-eval` vector with `stop` also gives that cell and text;
//! * what a vector cannot say: where `stop` may stand and the codes of what it may not (every case run through the reference),
//!   its text, that it costs one step and its text nothing, the cell and the text of the stop a world reports, a name taken
//!   by an argument or a `let` as another built-in's is, and the arms of coverage.
//!
//! The same vectors through the engine are `stop_engine.rs`.

mod common;

use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_core::{Scalar, Type};
use datumesh_formula::coverage::{branches, BranchKind, Coverage};
use datumesh_formula::eval::{CellKey, Fuel};
use datumesh_formula::memory::{MemoryWorld, DEFAULT_FUEL};
use datumesh_formula::{define, Code, Compiled, Env, Signature};

const ASOF: &str = "2026-06-01T00:00:00.000000Z";
const BOUND: &str = "2026-01-01T00:00:00.000000Z";
const NAME: &str = "calc.example.net/f";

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

fn stop_vector(rel: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-stop").join(rel);
    json::parse(&std::fs::read(&p).unwrap()).unwrap()
}

fn valid(v: &Value) -> bool {
    v.get("valid") == Some(&Value::Bool(true))
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_else(|| panic!("no {k}"))
}

// ---- the vectors ----------------------------------------------------------------------------------------------------------

#[test]
fn a_vector_count() {
    let counts = |kind: &str| {
        let all = stop_vectors(kind);
        (all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count())
    };
    // formula: 10 in formula/, 14 in invalid/; formula-eval: 10 in formula-eval/, 18 in invalid/.
    assert_eq!(counts("formula"), (10, 14));
    assert_eq!(counts("formula-eval"), (10, 18));
    let ids: std::collections::BTreeSet<String> = ["formula", "formula-eval"]
        .iter()
        .flat_map(|k| stop_vectors(k))
        .map(|(_, v)| s(&v, "id").to_string())
        .collect();
    assert_eq!(ids.len(), 52, "no id twice");
    assert!(ids.iter().all(|i| i.contains("stop-")), "{ids:?}");
}

#[test]
fn the_stop_formula_vectors() {
    let t = common::check::tally(stop_vectors("formula"), common::check::formula_vector);
    t.report("stop formula vectors");
    assert!(t.failures.is_empty());
    assert_eq!((t.valid, t.invalid), (10, 14));
}

/// One `formula-eval` vector evaluated in memory: the value, lineage, `tx`, receipt asof and fuel of a valid one (as
/// `layer_vectors.rs` does), the code of an invalid one, and, with `E_FORMULA_STOP`, the cell and the text of the stop.
fn eval_in_memory(path: &str, v: &Value) -> Result<(), String> {
    if valid(v) {
        return common::check::eval_vector("formula-eval", path, v);
    }
    let asof = s(v, "asof");
    let mut world = MemoryWorld::from_value(v.get("world").unwrap(), asof).map_err(|e| format!("{path}: {e}"))?;
    let cell = v.get("cell").unwrap();
    let key = CellKey { name: s(cell, "fn").to_string(), args: cell_args(cell) };
    world.fuel = Fuel::new(v.get("fuel").and_then(Value::as_number_text).map_or(DEFAULT_FUEL, |t| t.parse().unwrap()));
    let r = world.compute(&key, asof);
    let got = (r.map(|_| ()), world.stopped());
    let want = s(v, "error");
    match got {
        (Ok(()), _) => Err(format!("{path}: evaluated, expected {want}")),
        (Err(c), stop) => {
            if c.as_str() != want {
                return Err(format!("{path}: got {c}, expected {want}"));
            }
            match (v.get("stop"), stop) {
                (Some(w), Some((cell, text))) if s(w, "cell") == cell && s(w, "text") == text => Ok(()),
                (Some(w), got) => Err(format!("{path}: stop {got:?}, expected {:?}", String::from_utf8(w.to_jcs()))),
                (None, None) => Ok(()),
                (None, Some(got)) => Err(format!("{path}: stopped at {got:?}, which no stop in the vector says")),
            }
        }
    }
}

/// The arguments of a vector's cell.
fn cell_args(cell: &Value) -> std::collections::BTreeMap<String, Scalar> {
    let mut a = std::collections::BTreeMap::new();
    for (k, x) in cell.get("args").unwrap().as_object().unwrap() {
        let ty = Type::from_name(s(x, "type")).unwrap();
        let v = match x.get("value").unwrap() {
            Value::Bool(b) => Scalar::Boolean(*b),
            other => Scalar::from_lexical(ty, other.as_str().unwrap()).unwrap(),
        };
        a.insert(k.clone(), v);
    }
    a
}

#[test]
fn the_stop_formula_eval_vectors() {
    let t = common::check::tally(stop_vectors("formula-eval"), eval_in_memory);
    t.report("stop formula-eval vectors");
    assert!(t.failures.is_empty());
    assert_eq!((t.valid, t.invalid), (10, 18));
}

#[test]
fn the_vectors_that_stop_say_which_cell_and_what_text() {
    // Every invalid vector with the code of a stop has `stop` with a cell and a text, and no other has it.
    let mut n = 0;
    for (path, v) in stop_vectors("formula-eval") {
        let stops = !valid(&v) && s(&v, "error") == "E_FORMULA_STOP";
        assert_eq!(v.get("stop").is_some(), stops, "{path}");
        if stops {
            n += 1;
            let w = v.get("stop").unwrap();
            assert!(!s(w, "cell").is_empty() && !s(w, "text").is_empty(), "{path}");
        }
    }
    assert_eq!(n, 15);
}

// ---- the code -------------------------------------------------------------------------------------------------------------

#[test]
fn the_code_is_a_fault_nothing_catches_and_is_the_last() {
    assert_eq!(Code::Stop.as_str(), "E_FORMULA_STOP");
    assert_eq!(Code::from_name("E_FORMULA_STOP"), Some(Code::Stop));
    assert!(Code::Stop.is_fault());
    assert!(!Code::Stop.is_catchable());
    assert!(!Code::Stop.is_mesh_failure());
    assert_eq!(Code::ALL.last(), Some(&Code::Stop), "declared last");
    assert_eq!(Code::ALL.iter().filter(|c| **c == Code::Stop).count(), 1);
}

// ---- where `stop` may stand -----------------------------------------------------------------------------------------------------

fn env_of(rel: &str) -> Env {
    Env::from_value(stop_vector(rel).get("env").unwrap()).unwrap()
}

/// What `define` gives for `src`: the printed body (without its line feed) or the code.
fn defined(env: &Env, src: &str) -> Result<String, String> {
    match define(src, env) {
        Ok(c) => Ok(c.body.trim_end_matches('\n').to_string()),
        Err(e) => Err(e.code.as_str().to_string()),
    }
}

fn check_cases(env: &Env, cases: &[(&str, Result<&str, &str>)]) {
    let mut problems = Vec::new();
    for (src, want) in cases {
        let got = defined(env, src);
        let want = want.map(String::from).map_err(String::from);
        if got != want {
            problems.push(format!("{src:?}: got {got:?}, the reference gives {want:?}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

// The expected results of the next three tests are the reference's (tools/formula.py at a71eed1, `define`), case by case.
// The function returns a number in GBP and takes the number `k` (the environment of `formula/stop-branch`).
#[test]
fn stop_stands_as_the_whole_body_a_branch_the_body_of_a_let_and_a_fallback() {
    let env = env_of("formula/stop-branch.json");
    check_cases(
        &env,
        &[
            (r#"stop("x")"#, Ok(r#"stop("x")"#)),
            (r#"STOP("x")"#, Ok(r#"stop("x")"#)),
            (r#"Stop("x")"#, Ok(r#"stop("x")"#)),
            (r#"stop(text: "a")"#, Ok(r#"stop("a")"#)),
            (r#"(stop("x"))"#, Ok(r#"stop("x")"#)),
            (r#"if k = 0 then 0 GBP else stop ("x")"#, Ok(r#"if k = 0 then 0 GBP else stop("x")"#)),
            (r#"if k = 0 then stop("x") else 0 GBP"#, Ok(r#"if k = 0 then stop("x") else 0 GBP"#)),
            (r#"if k = 0 then 0 else stop("x")"#, Ok(r#"if k = 0 then 0 else stop("x")"#)),
            (r#"if k = 0 then stop("a") else stop("b")"#, Ok(r#"if k = 0 then stop("a") else stop("b")"#)),
            (r#"if k = 0 then (stop("x")) else 0 GBP"#, Ok(r#"if k = 0 then stop("x") else 0 GBP"#)),
            (
                r#"if k = 0 then 0 GBP else (if k = 1 then stop("a") else stop("b"))"#,
                Ok(r#"if k = 0 then 0 GBP else if k = 1 then stop("a") else stop("b")"#),
            ),
            (r#"let n = 1 GBP in stop("x")"#, Ok(r#"let n = 1 GBP in stop("x")"#)),
            (
                r#"let n = 1 GBP in if k = 0 then n else stop("x")"#,
                Ok(r#"let n = 1 GBP in if k = 0 then n else stop("x")"#),
            ),
            (r#"otherwise(1 GBP, stop("x"))"#, Ok(r#"otherwise(1 GBP, stop("x"))"#)),
        ],
    );
}

#[test]
fn stop_does_not_stand_where_a_result_cannot() {
    let env = env_of("formula/stop-branch.json");
    check_cases(
        &env,
        &[
            (r#"not stop("x")"#, Err("E_FORMULA_PLACEMENT")),
            (r#"-stop("x")"#, Err("E_FORMULA_PLACEMENT")),
            (r#"stop("x") + 0 GBP"#, Err("E_FORMULA_PLACEMENT")),
            (r#"if k = 0 then 0 GBP else stop("x") + 1 GBP"#, Err("E_FORMULA_PLACEMENT")),
            (r#"sum(stop("x"))"#, Err("E_FORMULA_PLACEMENT")),
            (r#"text(stop("x"))"#, Err("E_FORMULA_PLACEMENT")),
            (r#"if stop("x") then 1 GBP else 2 GBP"#, Err("E_FORMULA_PLACEMENT")),
            (r#"let n = stop("x") in 1 GBP"#, Err("E_FORMULA_PLACEMENT")),
            (r#"otherwise(stop("x"), 1 GBP)"#, Err("E_FORMULA_PLACEMENT")),
            (r#"stop("x")(1)"#, Err("E_FORMULA_DYNAMIC_NAME")),
        ],
    );
}

#[test]
fn the_text_of_stop_is_a_literal_that_is_not_empty_and_the_rules_of_a_string_hold() {
    let env = env_of("formula/stop-branch.json");
    let at_the_limit = format!(r#"stop("{}")"#, "a".repeat(1024));
    let two_bytes = format!(r#"stop("{}")"#, "é".repeat(512));
    let over = format!(r#"stop("{}")"#, "a".repeat(1025));
    let two_bytes_over = format!(r#"stop("{}")"#, "é".repeat(513));
    check_cases(
        &env,
        &[
            (r#"stop("é")"#, Ok(r#"stop("é")"#)),
            (at_the_limit.as_str(), Ok(at_the_limit.as_str())),
            (two_bytes.as_str(), Ok(two_bytes.as_str())),
            (over.as_str(), Err("E_FORMULA_STRING")),
            (two_bytes_over.as_str(), Err("E_FORMULA_STRING")),
            ("stop(\"cafe\u{301}\")", Err("E_FORMULA_STRING")),
            (r#"stop("")"#, Err("E_FORMULA_ENUM")),
            (r#"stop(1)"#, Err("E_FORMULA_ENUM")),
            (r#"stop(k)"#, Err("E_FORMULA_ENUM")),
            (r#"stop("a" & "b")"#, Err("E_FORMULA_ENUM")),
            (r#"if k = 0 then 0 GBP else stop(concat("a", "b"))"#, Err("E_FORMULA_ENUM")),
            (r#"stop()"#, Err("E_FORMULA_ARITY")),
            (r#"stop("a", "b")"#, Err("E_FORMULA_ARITY")),
            (r#"stop(why: "x")"#, Err("E_FORMULA_ARG_UNKNOWN")),
        ],
    );
}

#[test]
fn stop_takes_the_unit_the_other_branch_has_and_does_not_hide_a_wrong_one() {
    let env = env_of("formula/stop-branch.json");
    check_cases(
        &env,
        &[
            (r#"if k = 0 then 0 EUR else stop("x")"#, Err("E_FORMULA_RETURN_UNIT")),
            (r#"if k = 0 then stop("x") else 0 EUR"#, Err("E_FORMULA_RETURN_UNIT")),
        ],
    );
}

// The environment of `formula/stop-fallback`: the function returns a number, takes the number `k`, and reads the stored
// `data.example.org/state` and the computed `calc.example.net/line` (which can stop).
#[test]
fn stop_stands_as_the_fallback_of_an_otherwise_and_in_a_lambda_and_reads_nothing() {
    let env = env_of("formula/stop-fallback.json");
    let fb = r#"otherwise(last(data.example.org/state(k: *)), stop("No line is recorded"))"#;
    check_cases(
        &env,
        &[
            (fb, Ok(fb)),
            (
                r#"otherwise(otherwise(last(data.example.org/state(k: *)), stop("a")), stop("b"))"#,
                Ok(r#"otherwise(otherwise(last(data.example.org/state(k: *)), stop("a")), stop("b"))"#),
            ),
            (
                r#"otherwise(last(data.example.org/state(k: *)), if k = 1 then stop("a") else 0)"#,
                Ok(r#"otherwise(last(data.example.org/state(k: *)), if k = 1 then stop("a") else 0)"#),
            ),
            (
                r#"sum(map(data.example.org/state(k: *), x -> if x < 0 then stop("Below 0") else x))"#,
                Ok(r#"sum(map(data.example.org/state(k: *), x -> if x < 0 then stop("Below 0") else x))"#),
            ),
            (r#"sum(map(data.example.org/state(k: *), x -> stop("always")))"#, Err("E_FORMULA_PLACEMENT")),
            (
                r#"let a = 1 in let b = 2 in if a = b then stop("x") else a"#,
                Ok(r#"let a = 1 in let b = 2 in if a = b then stop("x") else a"#),
            ),
        ],
    );
    // The stop is no input: only the functions read are.
    let c = define(fb, &env).unwrap();
    assert_eq!(c.inputs, ["data.example.org/state"]);
    let c = define(r#"if k = 0 then calc.example.net/line(k: 1) else stop("x")"#, &env).unwrap();
    assert_eq!(c.inputs, ["calc.example.net/line"]);
    assert!(!c.asof_dependent);
}

#[test]
fn the_word_inside_a_string_is_a_string_and_the_function_has_no_stop() {
    let env = env_of("formula/stop-fallback.json");
    let src = r#"if "stop(" = "x" then 1 else 2"#;
    assert_eq!(defined(&env, src), Ok(src.to_string()));
    // And as the text of a real one.
    let src = r#"if k = 1 then stop("stop(") else 2"#;
    assert_eq!(defined(&env, src), Ok(src.to_string()));
}

// ---- `stop` as the name of an argument or of a let ----------------------------------------------------------------------------

fn name_env(args: &str, returns: &str) -> Env {
    let sig = format!(r#"{{"args":{{{args}}},"order":[{}],"returns":{returns}}}"#, order_of(args));
    Env::new(NAME, Signature::from_value(&json::parse(sig.as_bytes()).unwrap()).unwrap())
}

fn order_of(args: &str) -> String {
    // `"x":{...}` members, one argument is all these tests need.
    args.split(':').next().unwrap().to_string()
}

const NUMBER_ARG: &str = r#"{"type":"number","unit":"1","valid":false}"#;
const ONE: &str = r#"{"type":"number","unit":"1"}"#;

/// The word `stop` is not reserved: where it is not followed by `(` it is a name, as `otherwise` and `sum` are, and the reference
/// takes it as an argument's name, a let's and a lambda's alike (the reference's `define`, case by case).
#[test]
fn stop_as_the_name_of_an_argument_a_let_or_a_lambda_parameter_is_taken_as_other_built_ins_names_are() {
    for word in ["stop", "otherwise", "sum"] {
        let env = name_env(&format!(r#""{word}":{NUMBER_ARG}"#), ONE);
        assert_eq!(defined(&env, &format!("{word} + 1")), Ok(format!("{word} + 1")), "argument {word}");
        let env = env_of("formula/stop-fallback.json");
        let src = format!("let {word} = 1 in {word}");
        assert_eq!(defined(&env, &src), Ok(src.clone()), "let {word}");
        let src = format!("let {word} = k in {word} + 1");
        assert_eq!(defined(&env, &src), Ok(src.clone()), "let {word} = k");
        let src = format!("sum(map(data.example.org/state(k: *), {word} -> {word}))");
        assert_eq!(defined(&env, &src), Ok(src.clone()), "lambda {word}");
        // Not an argument: it is not a name at all.
        assert_eq!(defined(&env, &format!("{word} + 1")), Err("E_FORMULA_UNKNOWN_NAME".to_string()), "bare {word}");
    }
}

// ---- the evaluation of a stop, in memory -------------------------------------------------------------------------------------

fn descriptor(c: &Compiled, signature: &str) -> Value {
    let text = format!(
        r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[{}],"signature":{}}}"#,
        String::from_utf8(Value::String(c.body.clone()).to_jcs()).unwrap(),
        c.inputs.iter().map(|i| format!("\"{i}\"")).collect::<Vec<_>>().join(","),
        signature
    );
    json::parse(text.as_bytes()).unwrap()
}

const K_SIG: &str =
    r#"{"args":{"k":{"type":"number","unit":"1","valid":false}},"order":["k"],"returns":{"type":"number","unit":"1"}}"#;
const LISTED_SIG: &str = r#"{"args":{"k":{"type":"number","unit":"1","valid":false,"extent":{"hi":"3","lo":"1"}}},"order":["k"],"returns":{"type":"number","unit":"1"}}"#;
const NONE_SIG: &str = r#"{"args":{},"order":[],"returns":{"type":"number","unit":"1"}}"#;

/// A world: the functions of a vector's world, those added, and its stored receipts.
struct Fx {
    world: MemoryWorld,
    funcs: Vec<(String, Value)>,
}

/// What an evaluation gave: the value or the code, the fuel it used, the asof of its receipt, and the stop it ended with.
#[derive(Debug, PartialEq)]
struct Ran {
    value: Result<String, &'static str>,
    fuel: u64,
    asof: Option<String>,
    stop: Option<(String, String)>,
}

impl Fx {
    /// The world of the vector `rel` (under `tests/vectors-stop/`), receipts included.
    fn of(rel: &str) -> Fx {
        let v = stop_vector(rel);
        Fx::of_world(v.get("world").unwrap())
    }

    fn of_world(world: &Value) -> Fx {
        let funcs = world
            .get("functions")
            .and_then(Value::as_object)
            .unwrap()
            .iter()
            .map(|(n, f)| (n.clone(), f.get("descriptor").unwrap().clone()))
            .collect();
        Fx { world: MemoryWorld::from_value(world, ASOF).unwrap(), funcs }
    }

    /// A world with no function but those added.
    fn empty() -> Fx {
        Fx { world: MemoryWorld::new(ASOF), funcs: Vec::new() }
    }

    fn env(&self, name: &str, signature: &str) -> Env {
        let mut env = Env::new(name, Signature::from_value(&json::parse(signature.as_bytes()).unwrap()).unwrap());
        for (n, d) in &self.funcs {
            env.add_function(n, d).unwrap();
        }
        env
    }

    fn compile(&self, name: &str, src: &str, signature: &str) -> Compiled {
        define(src, &self.env(name, signature)).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    fn add(&mut self, name: &str, src: &str, signature: &str) -> Compiled {
        let c = self.compile(name, src, signature);
        let d = descriptor(&c, signature);
        self.world.bind(name, &d, BOUND).unwrap();
        self.funcs.push((name.to_string(), d));
        c
    }

    fn run(&mut self, name: &str, args: &[(&str, &str)]) -> Ran {
        self.run_observed(name, args, &mut Coverage::new())
    }

    fn run_observed(&mut self, name: &str, args: &[(&str, &str)], cov: &mut Coverage) -> Ran {
        let key = CellKey {
            name: name.to_string(),
            args: args.iter().map(|(k, v)| (k.to_string(), Scalar::from_lexical(Type::Number, v).unwrap())).collect(),
        };
        self.world.fuel = Fuel::new(DEFAULT_FUEL);
        let r = self.world.compute_observed(&key, ASOF, cov);
        let (value, asof) = match r {
            Ok(c) => (
                Ok(c.outcome.value.to_value().get("value").unwrap().as_str().unwrap().to_string()),
                Some(c.outcome.receipt_asof.clone()),
            ),
            Err(code) => (Err(code.as_str()), None),
        };
        Ran { value, fuel: self.world.fuel.used, asof, stop: self.world.stopped() }
    }
}

fn ran(value: Result<&str, &'static str>, fuel: u64, asof: Option<&str>, stop: Option<(&str, &str)>) -> Ran {
    Ran {
        value: value.map(String::from),
        fuel,
        asof: asof.map(String::from),
        stop: stop.map(|(c, t)| (c.to_string(), t.to_string())),
    }
}

#[test]
fn a_stop_costs_its_node_and_its_text_nothing() {
    // Counted by hand and by the reference: `stop("x")` is one step; an `if` with its condition three more; a `let` two.
    let mut fx = Fx::empty();
    fx.add("calc.example.net/a", r#"stop("x")"#, NONE_SIG);
    assert_eq!(
        fx.run("calc.example.net/a", &[]),
        ran(Err("E_FORMULA_STOP"), 1, None, Some(("calc.example.net/a()", "x")))
    );
    fx.add("calc.example.net/b", r#"if k = 0 then 5 else stop("x")"#, K_SIG);
    // The same five steps whichever branch is taken.
    assert_eq!(fx.run("calc.example.net/b", &[("k", "0")]), ran(Ok("5"), 5, Some("0001-01-01T00:00:00.000000Z"), None));
    assert_eq!(
        fx.run("calc.example.net/b", &[("k", "1")]),
        ran(Err("E_FORMULA_STOP"), 5, None, Some(("calc.example.net/b(k: 1)", "x")))
    );
    fx.add("calc.example.net/c", r#"let n = 1 in stop("x")"#, NONE_SIG);
    assert_eq!(
        fx.run("calc.example.net/c", &[]),
        ran(Err("E_FORMULA_STOP"), 3, None, Some(("calc.example.net/c()", "x")))
    );
}

#[test]
fn the_length_of_the_text_costs_nothing_and_a_branch_not_taken_does_not_stop() {
    let mut fx = Fx::empty();
    let long = "x".repeat(1000);
    fx.add("calc.example.net/e", &format!(r#"if 1 = 1 then 7 else stop("{long}")"#), NONE_SIG);
    fx.add("calc.example.net/f", r#"if 1 = 1 then 7 else stop("x")"#, NONE_SIG);
    let zero = Some("0001-01-01T00:00:00.000000Z");
    assert_eq!(fx.run("calc.example.net/e", &[]), ran(Ok("7"), 5, zero, None));
    assert_eq!(fx.run("calc.example.net/f", &[]), ran(Ok("7"), 5, zero, None));
}

#[test]
fn an_otherwise_does_not_catch_a_stop_and_a_division_by_zero_before_it_is_not_caught_either() {
    let mut fx = Fx::empty();
    fx.add("calc.example.net/d", r#"otherwise(1 / 0, stop("x"))"#, NONE_SIG);
    // 1 / 0 is E_FORMULA_DIV_ZERO, which `otherwise` does not catch: the fallback is not looked at, there is no stop.
    assert_eq!(fx.run("calc.example.net/d", &[]), ran(Err("E_FORMULA_DIV_ZERO"), 4, None, None));
    fx.add("calc.example.net/b", r#"if k = 0 then 5 else stop("x")"#, K_SIG);
    fx.add("calc.example.net/g", "otherwise(calc.example.net/b(k: 1), 9)", NONE_SIG);
    let r = fx.run("calc.example.net/g", &[]);
    assert_eq!(r.value, Err("E_FORMULA_STOP"));
    assert_eq!(
        r.stop,
        Some(("calc.example.net/b(k: 1)".to_string(), "x".to_string())),
        "the cell that stopped, not the one above"
    );
}

#[test]
fn the_stop_of_the_last_evaluation_is_the_one_reported() {
    let mut fx = Fx::empty();
    fx.add("calc.example.net/a", r#"stop("x")"#, NONE_SIG);
    fx.add("calc.example.net/v", "1", NONE_SIG);
    assert!(fx.run("calc.example.net/a", &[]).stop.is_some());
    // A later evaluation that does not stop says nothing was stopped.
    let r = fx.run("calc.example.net/v", &[]);
    assert_eq!((r.value, r.stop), (Ok("1".to_string()), None));
    assert!(fx.world.stopped().is_none());
}

// The numbers below are the reference's (tools/formula.py at a71eed1) over the world of `formula-eval/stop-fault-caught`: `state`
// recorded 0, 1, 1 at the instants 2026-02-01, -02 and -03; `line` can stop; `plain` cannot.
const T1: &str = "2026-02-01T00:00:00.000000Z";
const T3: &str = "2026-02-03T00:00:00.000000Z";
const WORLD: &str = "formula-eval/stop-fault-caught.json";

fn two_levels() -> Fx {
    let mut fx = Fx::of(WORLD);
    fx.add("calc.example.net/abovep", "calc.example.net/plain(k: k) + 1", LISTED_SIG);
    fx.add("calc.example.net/q_above", "otherwise(sum(calc.example.net/above(k: *)), 7)", NONE_SIG);
    fx.add("calc.example.net/q_abovep", "otherwise(sum(calc.example.net/abovep(k: *)), 7)", NONE_SIG);
    fx
}

#[test]
fn it_can_stop_through_two_functions_and_the_whole_list_is_looked_at() {
    let mut fx = two_levels();
    // q reads `above`, which reads `line`: the fault at line 1 does not end the read, all three are looked at, and every one counts for the asof.
    assert_eq!(fx.run("calc.example.net/q_above", &[]), ran(Ok("7"), 51, Some(T3), None));
    // Through `plain`, which cannot stop: the first fault ends it, and only line 1 counts.
    assert_eq!(fx.run("calc.example.net/q_abovep", &[]), ran(Ok("7"), 13, Some(T1), None));
}

#[test]
fn a_stop_after_a_fault_two_functions_below_is_the_stop_and_nothing_catches_it() {
    // Line 1 is 0, line 2 is 2 (its stop), line 3 is 1.
    let v = stop_vector("invalid/formula-eval-stop-after-fault.json");
    let mut fx = Fx::of_world(v.get("world").unwrap());
    fx.add("calc.example.net/abovep", "calc.example.net/plain(k: k) + 1", LISTED_SIG);
    fx.add("calc.example.net/q_above", "otherwise(sum(calc.example.net/above(k: *)), 7)", NONE_SIG);
    fx.add("calc.example.net/q_abovep", "otherwise(sum(calc.example.net/abovep(k: *)), 7)", NONE_SIG);
    let line2 = ("calc.example.net/line(k: 2)", "The line is not in order: ask state");
    assert_eq!(fx.run("calc.example.net/q_above", &[]), ran(Err("E_FORMULA_STOP"), 29, None, Some(line2)));
    // `plain` has no stop, so there is none to reach: the same figures give the fallback.
    assert_eq!(fx.run("calc.example.net/q_abovep", &[]), ran(Ok("7"), 13, Some(T1), None));
}

#[test]
fn a_check_after_a_list_that_is_absent_is_not_read_and_one_before_it_is() {
    let mut fx = Fx::of(WORLD);
    // `in_order` would stop only if line 1 were 2: it is 0, so it is 0 and no stop. Inside the otherwise, after the absent list, it is not read at all.
    fx.add(
        "calc.example.net/q_two",
        "otherwise(sum(calc.example.net/above(k: *)) + calc.example.net/in_order(), 7)",
        NONE_SIG,
    );
    assert_eq!(fx.run("calc.example.net/q_two", &[]), ran(Ok("7"), 52, Some(T3), None));
    // Outside it, first: read, and an input of the receipt. A world of its own: the first question's cells are not held in it.
    let mut fx = Fx::of(WORLD);
    fx.add(
        "calc.example.net/q_two_out",
        "calc.example.net/in_order() + otherwise(sum(calc.example.net/above(k: *)), 7)",
        NONE_SIG,
    );
    let r = fx.run("calc.example.net/q_two_out", &[]);
    assert_eq!((r.value, r.fuel, r.asof.as_deref()), (Ok("7".to_string()), 61, Some(T3)));
}

// ---- coverage -------------------------------------------------------------------------------------------------------------------

#[test]
fn an_if_with_a_stop_in_a_branch_is_a_point_of_two_arms_like_any_other() {
    let mut fx = Fx::empty();
    let c = fx.add("calc.example.net/f", r#"if k > 0 then 1 else stop("k is not positive")"#, K_SIG);
    let b = branches(&c.ast);
    assert_eq!(b.len(), 1);
    assert_eq!((b[0].kind, b[0].arms), (BranchKind::If, 2));
    let id = b[0].id;
    // The arm with a value.
    let mut first = Coverage::new();
    assert_eq!(fx.run_observed("calc.example.net/f", &[("k", "5")], &mut first).value, Ok("1".to_string()));
    assert_eq!(first.taken(), vec![(id, 0)]);
    // The arm that stops is taken, and is reported though the evaluation then ends in the stop.
    let mut second = Coverage::new();
    let r = fx.run_observed("calc.example.net/f", &[("k", "-5")], &mut second);
    assert_eq!(r.value, Err("E_FORMULA_STOP"));
    assert_eq!(second.taken(), vec![(id, 1)]);
    assert_eq!(second.missing(&b), vec![(id, 0)]);
    let mut all = first.clone();
    all.union(&second);
    assert!(all.missing(&b).is_empty());
    assert_eq!((all.covered(&b), Coverage::total(&b)), (2, 2));
}

#[test]
fn an_if_whose_two_branches_stop_has_two_arms_and_either_is_reported() {
    let mut fx = Fx::empty();
    let c = fx.add("calc.example.net/f", r#"if k > 0 then stop("positive") else stop("not positive")"#, K_SIG);
    let b = branches(&c.ast);
    assert_eq!((b.len(), b[0].arms), (1, 2));
    for (k, arm, text) in [("5", 0, "positive"), ("-5", 1, "not positive")] {
        let mut cov = Coverage::new();
        let r = fx.run_observed("calc.example.net/f", &[("k", k)], &mut cov);
        assert_eq!(r.value, Err("E_FORMULA_STOP"));
        assert_eq!(r.stop, Some((format!("calc.example.net/f(k: {k})"), text.to_string())));
        assert_eq!(cov.taken(), vec![(b[0].id, arm)]);
    }
}

/// `v`'s world with no stored receipts.
fn without_receipts(world: &Value) -> Value {
    let Value::Object(m) = world else { panic!("a world") };
    Value::Object(
        m.iter()
            .map(|(k, x)| if k == "receipts" { (k.clone(), Value::Array(Vec::new())) } else { (k.clone(), x.clone()) })
            .collect(),
    )
}

#[test]
fn an_otherwise_whose_fallback_is_a_stop_is_a_point_of_two_arms_and_the_fallback_is_the_second() {
    let src = r#"otherwise(last(data.example.org/state(k: *)), stop("No line is recorded"))"#;
    let world = stop_vector("formula-eval/stop-fallback-not-needed.json").get("world").unwrap().clone();
    // With lines recorded: the first argument has a value, the fallback is not taken.
    let mut recorded = Fx::of_world(&world);
    let c = recorded.add("calc.example.net/fb", src, NONE_SIG);
    let b = branches(&c.ast);
    assert_eq!(b.len(), 1);
    assert_eq!((b[0].kind, b[0].arms), (BranchKind::Otherwise, 2));
    let mut cov = Coverage::new();
    assert!(recorded.run_observed("calc.example.net/fb", &[], &mut cov).value.is_ok());
    assert_eq!(cov.taken(), vec![(b[0].id, 0)]);
    // With none recorded: the absence is caught, the fallback is taken, and it stops.
    let mut empty = Fx::of_world(&without_receipts(&world));
    empty.add("calc.example.net/fb", src, NONE_SIG);
    let mut cov2 = Coverage::new();
    let r = empty.run_observed("calc.example.net/fb", &[], &mut cov2);
    assert_eq!(r.value, Err("E_FORMULA_STOP"));
    assert_eq!(r.stop, Some(("calc.example.net/fb()".to_string(), "No line is recorded".to_string())));
    assert_eq!(cov2.taken(), vec![(b[0].id, 1)]);
    let mut all = cov.clone();
    all.union(&cov2);
    assert!(all.missing(&b).is_empty());
}

#[test]
fn a_run_that_ends_in_another_fault_counts_the_arm_it_took_and_no_other() {
    let mut fx = Fx::empty();
    let c = fx.add("calc.example.net/f", r#"if 1 / k > 0 then 1 else stop("x")"#, K_SIG);
    let b = branches(&c.ast);
    // The condition faults before any arm is taken.
    let mut cov = Coverage::new();
    let r = fx.run_observed("calc.example.net/f", &[("k", "0")], &mut cov);
    assert_eq!(r.value, Err("E_FORMULA_DIV_ZERO"));
    assert!(cov.taken().is_empty());
    assert_eq!(cov.covered(&b), 0);
}
