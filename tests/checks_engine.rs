//! The checks beside a figure through the engine with the formula runtime, on PostgreSQL (provisional; SPEC 16.10). Written from
//! BRIEF-checks.md, the text and its reference before the source.
//!
//! * the vectors of the kind `checks` (`tests/vectors-checks/`), but the 8 in which another mesh says something: asking another
//!   mesh is the server's (its sum is core's `Checks::add`, tested there with those vectors);
//! * `FormulaRuntime::catches`: which bodies may catch a fault, so that the engine runs no other again;
//! * what no vector has, a world that changes between two questions, for the bodies a receipt does not tell the way of: a fault
//!   caught by `otherwise`, `asof()`, and rows found by `where`. An engine that lives through every change, one with memory 0 and one
//!   made for the question must each say what the text says.
#![cfg(feature = "engine")]

mod common;
#[path = "common/pg.rs"]
mod pg;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_core::{Arg, Args, Cell, CellRef, Checks, ClassDescriptor, FunctionDescriptor, ReceiptBuilder, Scalar};
use datumesh_engine::{Answer, Engine, EngineError, Overrides, Runtime, Solve};
use datumesh_formula::definition::define_function;
use datumesh_store::Store;
use pg::{args, cell_ref, num, receipt, Mesh};

// ---- the provisional names, one place each ------------------------------------------------------------------------------

/// No limit on the work of the walk.
const ALL: u64 = u64::MAX;

fn checks_of(
    e: &Engine,
    c: &CellRef,
    asof: Option<&str>,
    reader: &dyn Fn(&Cell) -> bool,
) -> Result<Checks, EngineError> {
    let figure = e.resolve(c, asof)?.ok_or(EngineError::NotCovered { fault: None })?;
    e.checks(&figure, asof, reader, ALL)
}

fn scenario_checks(e: &Engine, c: &CellRef, asof: Option<&str>, o: &Overrides) -> Result<Checks, EngineError> {
    e.checks(&e.whatif(c, asof, o, None)?, None, &|_| true, ALL)
}

// ---- the vectors ----------------------------------------------------------------------------------------------------------

fn vector_files() -> Vec<(String, Value)> {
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
                if common::string(&v, "kind") == Some("checks") {
                    out.push((p.strip_prefix(&root).unwrap().display().to_string(), v));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The vector's world in a database of its own: the classes put and bound, each as often as the vector binds it (which binds
/// their methods), the other functions bound, the recorded versions.
fn mesh_of(v: &Value) -> Mesh {
    let world = v.get("world").unwrap();
    let mesh = Mesh::new(&["books.example.org"]);
    let mut classes: Vec<(&String, &Value)> = Vec::new();
    for (name, c) in world.get("classes").and_then(Value::as_object).unwrap_or(&[]) {
        match c {
            Value::Array(bindings) => classes.extend(bindings.iter().map(|b| (name, b))),
            one => classes.push((name, one)),
        }
    }
    let is_method = |name: &str| {
        let (class, m) = name.rsplit_once('/').unwrap();
        classes.iter().any(|(n, c)| {
            n.as_str() == class
                && c.get("descriptor").and_then(|d| d.get("methods")).is_some_and(|ms| ms.get(m).is_some())
        })
    };
    for (name, f) in world.get("functions").and_then(Value::as_object).unwrap() {
        let d = f.get("descriptor").unwrap().to_jcs();
        if is_method(name) {
            mesh.store.put_descriptor(&d).unwrap();
        } else {
            mesh.bind(name, &d, common::string(f, "bound").unwrap());
        }
    }
    let put: Vec<(&String, String, &str)> = classes
        .iter()
        .map(|(name, c)| {
            let d = ClassDescriptor::from_value(c.get("descriptor").unwrap()).unwrap();
            (*name, mesh.store.put_class(&d.canonical()).unwrap(), common::string(c, "bound").unwrap())
        })
        .collect();
    // Every class is there before the first is bound: a subclass's binding looks at its parent.
    for (name, hash, at) in put {
        mesh.store.bind_class(name, &hash, at).unwrap();
    }
    let mut rs: Vec<(String, String, &Value)> = common::array(world.get("receipts").unwrap())
        .iter()
        .map(|r| {
            let (id, tx) = common::cell_id_and_tx(r);
            (id, tx, r)
        })
        .collect();
    rs.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    for (_, _, r) in rs {
        mesh.put_receipt_value(r);
    }
    mesh
}

fn scalar(v: &Value) -> Scalar {
    Scalar::from_json(&v.to_jcs()).unwrap()
}

fn cell_of(ns: &str, f: &str, a: &Value) -> CellRef {
    let a = a.as_object().unwrap().iter().map(|(k, x)| (k.clone(), Arg::Value(scalar(x)))).collect();
    CellRef { ns: ns.into(), fn_name: f.into(), args: a, asof: None }
}

/// The canonical call of a cell (5.8).
fn call(c: &Cell) -> String {
    let literal = |a: &Arg| match a.scalar().unwrap() {
        Scalar::String(s) => format!("\"{}\"", s.replace('"', "\"\"")),
        v => v.lexical().to_string(),
    };
    let list: Vec<String> = c.args.iter().map(|(k, a)| format!("{k}: {}", literal(a))).collect();
    format!("{}/{}({})", c.ns, c.fn_name, list.join(", "))
}

/// The member `checks` as it is written (5.5), so that the text of the vector is compared.
fn written(c: &Checks) -> String {
    let list = |v: &[String]| {
        String::from_utf8(Value::Array(v.iter().map(|s| Value::String(s.clone())).collect()).to_jcs()).unwrap()
    };
    let first = if c.first_not_agreed.is_empty() {
        String::new()
    } else {
        format!(r#""first_not_agreed":{},"#, list(&c.first_not_agreed))
    };
    format!(
        r#"{{"agreed":{},"explained":{},{first}"not_agreed":{},"not_checked":{},"status":"{}"{}}}"#,
        c.agreed,
        c.explained,
        c.not_agreed,
        c.not_checked,
        c.status().as_str(),
        if c.unfinished { r#","unfinished":true"# } else { "" }
    )
}

fn run(path: &str, v: &Value) -> Result<(), String> {
    let (mesh, asof) = (mesh_of(v), common::string(v, "asof").unwrap());
    let name = common::string(v.get("cell").unwrap(), "fn").unwrap();
    let (ns, f) = name.rsplit_once('/').unwrap();
    let cell = cell_of(ns, f, v.get("cell").unwrap().get("args").unwrap());
    let withheld: BTreeSet<&str> = match v.get("withheld") {
        Some(w) => common::array(w).iter().map(|x| x.as_str().unwrap()).collect(),
        None => BTreeSet::new(),
    };
    let reader = |c: &Cell| !withheld.contains(call(c).as_str());
    let overrides = v.get("overrides").map(|o| {
        common::array(o).iter().fold(Overrides::new(), |all, o| {
            let c = o.get("cell").unwrap();
            let (ns, f) = (common::string(c, "ns").unwrap(), common::string(c, "fn").unwrap());
            all.value(cell_of(ns, f, c.get("args").unwrap()), scalar(o.get("value").unwrap()))
        })
    });
    let engine = |memory: Option<usize>| {
        let (mut b, _) = mesh.builder();
        if let Some(n) = v.get("fuel").map(common::integer) {
            b = b.fuel(n).work_limit(u64::MAX);
        }
        if let Some(n) = memory {
            b = b.memo_capacity(n);
        }
        b.build().unwrap()
    };
    let ask = |e: &Engine, at: Option<&str>| match &overrides {
        Some(o) => scenario_checks(e, &cell, at, o),
        None => checks_of(e, &cell, at, &reader),
    };
    let value = |e: &Engine| match &overrides {
        Some(o) => e.whatif(&cell, Some(asof), o, None).map(|s| Some(s.value)),
        None => e.get(&cell, Some(asof)).map(|a| match a {
            Answer::Receipt(_) => Some(receipt(Ok(a)).1.value().clone()),
            _ => None,
        }),
    };
    let (long, bare) = (engine(None), engine(Some(0)));
    if common::boolean(v, "valid") != Some(true) {
        // No value, so no checks: an answer of `no_check` would say that there are none.
        for (who, e) in [("an engine", &long), ("memory 0", &bare)] {
            match e.get(&cell, Some(asof)) {
                Ok(Answer::Stopped(_)) => {}
                other => return Err(format!("{path}: {who}: a stop, got {other:?}")),
            }
            match ask(e, Some(asof)) {
                Err(EngineError::Stopped { .. }) => {}
                other => return Err(format!("{path}: {who}: checks of no figure: {other:?}")),
            }
        }
        return Ok(());
    }
    let want = String::from_utf8(v.get("checks").unwrap().to_jcs()).unwrap();
    let figure = scalar(v.get("value").unwrap());
    let mut problems = Vec::new();
    // The checks first, of a figure nobody asked for; then the figure; then again, from what is held; now, as at the instant.
    for (who, e, at) in [
        ("never asked", &long, Some(asof)),
        ("memory 0", &bare, Some(asof)),
        ("asked again", &long, Some(asof)),
        ("as of now", &long, None),
        ("a fresh engine", &engine(None), Some(asof)),
    ] {
        // Only the vectors as of the last instant of their world say what holds now.
        if at.is_none() && asof != "2026-06-01T00:00:00.000000Z" {
            continue;
        }
        match ask(e, at).map(|c| written(&c)) {
            Ok(got) if got == want => {}
            got => problems.push(format!("{who}: {got:?}, wanted {want}")),
        }
        match value(e) {
            Ok(Some(x)) if x == figure => {}
            other => problems.push(format!("{who}: the figure {other:?}")),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{path}: {}", problems.join("; ")))
    }
}

#[test]
fn the_checks_vectors_through_the_engine() {
    let all: Vec<_> = vector_files().into_iter().filter(|(_, v)| v.get("elsewhere").is_none()).collect();
    assert_eq!(all.len(), 62, "61 valid, 1 invalid; 8 more are of another mesh's answers");
    let failures: Vec<String> = all.iter().filter_map(|(p, v)| run(p, v).err()).collect();
    assert!(failures.is_empty(), "{} of {}:\n{}", failures.len(), all.len(), failures.join("\n"));
}

// ---- which bodies may catch -------------------------------------------------------------------------------------------------

const T0: &str = "2026-01-01T00:00:00.000000Z";
/// The signature of a figure without an argument.
const NONE: &str = r#"{"args":{},"order":[],"returns":{"type":"number","unit":"1"}}"#;

/// The world of the ledger of account 1: 100, 250, 1200 and 7 are moved on the days 1 to 4, the bank says 100, 200, 1250 and
/// nothing, and 50 of day 2 is noted; account 2 moved 0 on day 1, and its bank says 3.
fn ledger() -> Mesh {
    mesh_of(&vector_files().into_iter().find(|(p, _)| p == "checks/a-read-that-was-caught.json").unwrap().1)
}

fn full(src: &str) -> String {
    src.replace('@', "books.example.org/")
}

#[test]
fn a_body_may_catch_only_with_otherwise() {
    let mesh = ledger();
    let (_, rt) = mesh.engine();
    let list = "sum(@ledger/movement(account: 1, day: *))";
    for (src, want) in [
        (list.to_string(), false),
        ("1 + 1".to_string(), false),
        (r#"if len("otherwise(1, 2)") > 3 then 1 else 2"#.to_string(), false),
        (format!("let a = {list} in if a > 0 then a else 1 / a"), false),
        (format!("otherwise({list}, 0)"), true),
        (format!("let a = 1 + otherwise({list}, 0) in a * 2"), true),
        (format!("if 1 = 2 then 3 else otherwise({list}, 5)"), true),
        (format!("OTHERWISE({list}, 0)"), true),
        ("sum(map(@ledger/moved(account: 1, day: *), x -> otherwise(x, 1)))".to_string(), true),
    ] {
        let sig = json::parse(NONE.as_bytes()).unwrap();
        let d = define_function("books.example.org/q", &full(&src), &sig, &Default::default(), &*mesh.store, T0)
            .unwrap_or_else(|e| panic!("{src}: {e}"));
        let d = FunctionDescriptor::from_json(&d.bytes).unwrap();
        assert_eq!(rt.catches(&d), want, "{src}");
    }
}

// ---- a world that changes ----------------------------------------------------------------------------------------------------

/// A mesh with an engine that lives as long as it and one with memory 0; both are told of every version.
struct Books {
    m: Mesh,
    long: Engine,
    bare: Engine,
    k: u32,
}

const NOW: &str = "2026-12-01T00:00:00.000000Z";

impl Books {
    /// `extra`: figures beside the ledger, as (name, signature, source).
    fn new(extra: &[(&str, &str, &str)]) -> Books {
        let m = ledger();
        for (name, sig, src) in extra {
            m.define(&full(name), &full(src), sig, T0);
        }
        m.clock.set(NOW);
        let (long, _) = m.engine();
        let bare = m.builder().0.memo_capacity(0).build().unwrap();
        Books { m, long, bare, k: 0 }
    }

    /// Records `@ledger/<f>(account, day)`, and tells both engines. Returns the instant.
    fn put(&mut self, f: &str, account: u32, day: u32, v: i64) -> String {
        self.k += 1;
        let tx = format!("2026-07-{:02}T00:00:00.000000Z", self.k);
        let name = format!("books.example.org/ledger/{f}");
        let a = [("account", num(&account.to_string())), ("day", num(&day.to_string()))];
        let fn_hash = self.m.store.resolve_name(&name, &tx).unwrap().unwrap();
        let cell = Cell { ns: "books.example.org/ledger".into(), fn_name: f.into(), fn_hash, args: args(&a) };
        // Not by `Mesh::record`, which takes the whole namespace for the signer's host: here it is the class's name.
        let host = "books.example.org";
        let r = ReceiptBuilder::new()
            .cell(cell.clone())
            .value(num(&v.to_string()))
            .valid(Args::new())
            .asof(&tx)
            .tx(&tx)
            .issued(&tx)
            .publisher("books.example.org/ledger")
            .signer_host(host)
            .licence("CC-BY-4.0")
            .summary(format!("A recorded value of {f}."))
            .sign(&pg::key_for(host))
            .unwrap();
        let hash = self.m.store.put_receipt(&pg::receipt_json(&r)).unwrap();
        let id = cell.id();
        self.m.store.put_version(&id, &tx, &hash).unwrap();
        self.long.stored_version_added(&id);
        self.bare.stored_version_added(&id);
        tx
    }

    /// The figure and its checks (agreed, explained, not agreed, not checked; the days of those that do not agree), of all
    /// three engines, the one of `first` first.
    fn say(&self, f: &str, at: Option<&str>, value: &str, n: [u64; 4], days: &[(u32, u32)], what: &str) {
        let fresh = self.m.engine().0;
        let mut all = [("the long-lived engine", &self.long), ("memory 0", &self.bare), ("a fresh engine", &fresh)];
        all.rotate_left(self.k as usize % 3);
        let c = cell_ref(&full(f), &[]);
        let first: Vec<String> =
            days.iter().map(|(a, d)| format!("books.example.org/ledger/bank_agrees(account: {a}, day: {d})")).collect();
        for (who, e) in all {
            let got = checks_of(e, &c, at, &|_| true).unwrap_or_else(|x| panic!("{what}: {who}: {x}"));
            let counts = [got.agreed, got.explained, got.not_agreed, got.not_checked];
            assert_eq!((counts, &got.first_not_agreed), (n, &first), "{what}: {who}");
            assert!(!got.unfinished, "{what}: {who}");
            assert_eq!(receipt(e.get(&c, at)).1.value(), &num(value), "{what}: {who}");
        }
    }
}

/// A fault that was caught is named by no receipt, and neither is what the failed cell read. Below the fallback of 5 stands
/// `10 / movement(2, 1)`: with 0 it is caught, with 2 it is 5 as well, so the figure stays while its way has changed.
#[test]
fn what_a_caught_fault_rests_on_is_on_the_way() {
    let day = r#"{"args":{"day":{"type":"number","unit":"1","valid":false}},"order":["day"],"returns":{"type":"number","unit":"1"}}"#;
    let mut b = Books::new(&[
        ("@tenth", day, "10 / @ledger/movement(account: 2, day: day)"),
        ("@caught", NONE, "otherwise(sum(@tenth(day: [1..1])), 5)"),
        ("@caught_up", NONE, "@caught() + 1"),
    ]);
    let bad = [(2, 1)];
    for (f, v) in [("@caught_up", "6"), ("@caught", "5")] {
        b.say(f, None, v, [0, 0, 1, 0], &bad, "0 is caught, and the bank said 3");
    }
    b.put("bank", 2, 1, 0);
    b.say("@caught_up", None, "6", [1, 0, 0, 0], &[], "the bank says 0 too: only a cell below the caught one changed");
    let then = b.put("moved", 2, 1, 2);
    b.say("@caught_up", None, "6", [0, 0, 1, 0], &bad, "nothing is caught any more, and the figure is the same");
    b.put("noted", 2, 1, 2);
    b.say("@caught_up", None, "6", [0, 1, 0, 0], &[], "explained");
    b.say("@caught_up", Some(&then), "6", [0, 0, 1, 0], &bad, "as of before the note");
}

/// The branch by `asof()`: the receipt of one instant does not tell the way of another.
#[test]
fn a_body_that_asks_for_the_instant() {
    let src = "if date_of(asof()) < 2026-07-15 then @ledger/movement(account: 1, day: 1) else \
               @ledger/movement(account: 1, day: 3) * 0 + 100";
    let mut b = Books::new(&[("@by_day", NONE, src), ("@by_day_up", NONE, "@by_day() + 0")]);
    let early = Some("2026-07-10T00:00:00.000000Z");
    for f in ["@by_day_up", "@by_day"] {
        b.say(f, early, "100", [1, 0, 0, 0], &[], "before the day it reads day 1");
        b.say(f, None, "100", [0, 0, 1, 0], &[(1, 3)], "after it day 3, with the same value");
        b.say(f, early, "100", [1, 0, 0, 0], &[], "and before it still day 1");
    }
    b.put("noted", 1, 3, -50);
    b.say("@by_day_up", None, "100", [0, 1, 0, 0], &[], "explained since");
}

/// Rows found by their value and a computed function read at their keys only: the way has the days that were found, and moves
/// with them, also when the sum stays.
#[test]
fn rows_found_by_value_and_read_at_their_keys() {
    let found = "sum(for_each(@ledger/movement(account: 1, day: *), where(@ledger/noted(account: 1, day: *), 50)))";
    let mut b = Books::new(&[("@found", NONE, found), ("@found_up", NONE, "@found() * 1")]);
    b.say("@found_up", None, "250", [0, 1, 0, 0], &[], "day 2 is noted with 50, and that explains it");
    b.put("noted", 1, 3, 50);
    b.say("@found_up", None, "1450", [0, 1, 1, 0], &[(1, 3)], "day 3 as well: 1200 - 1250 is -50, not 50");
    b.put("noted", 1, 2, 7);
    b.say("@found_up", None, "1200", [0, 0, 1, 0], &[(1, 3)], "day 2 has left");
    b.put("noted", 1, 3, 0);
    b.say("@found_up", None, "0", [0; 4], &[], "none is found: no check, and all was looked at");
    // Day 1 comes in, and then day 4 in its place with the same movement: the sum stays.
    b.put("noted", 1, 1, 50);
    b.say("@found_up", None, "100", [1, 0, 0, 0], &[], "day 1 agrees, whatever is noted");
    b.put("moved", 1, 4, 100);
    b.put("noted", 1, 1, 0);
    b.put("noted", 1, 4, 50);
    b.say("@found_up", None, "100", [0, 0, 0, 1], &[], "day 4 has no statement: the same sum, another way");
}

/// A what-if with a solve: what must day 3 move for the balance to be 1607? 1250, as the bank says, so that its check agrees: the
/// checks are worked out with the value that was found.
#[test]
fn the_value_a_solve_found_is_in_place() {
    let b = Books::new(&[]);
    let one = [("account", num("1"))];
    let day3 = [("account", num("1")), ("day", num("3"))];
    let (balance, moved) = (cell_ref(&full("@ledger/balance"), &one), cell_ref(&full("@ledger/moved"), &day3));
    let solve = Solve::new(moved, balance.clone(), num("1607"), num("1000"), num("1500"));
    let fresh = b.m.engine().0;
    for (who, e) in [("the long-lived engine", &b.long), ("memory 0", &b.bare), ("a fresh engine", &fresh)] {
        let s = e.whatif(&balance, None, &Overrides::new(), Some(&solve)).unwrap();
        assert_eq!(s.solved.as_ref().map(|(_, v)| v.clone()), Some(num("1250")), "{who}");
        let c = e.checks(&s, None, &|_| true, ALL).unwrap();
        assert_eq!([c.agreed, c.explained, c.not_agreed, c.not_checked], [2, 1, 0, 1], "{who}");
        let c = checks_of(e, &balance, None, &|_| true).unwrap();
        assert_eq!([c.agreed, c.explained, c.not_agreed, c.not_checked], [1, 1, 1, 1], "{who}: the real figure");
    }
}
