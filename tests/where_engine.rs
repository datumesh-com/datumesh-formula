//! The rows whose value is this, `where(read, value)`, through the engine on PostgreSQL (provisional; SPEC 8.2, 15.12, 15.13;
//! CONTRACT-where-engine.md). Written from the text before the source.
//!
//! * the `formula-eval` vectors of the word (`tests/vectors-where/`), as `engine_vectors.rs` runs the others: value, lineage,
//!   `tx`, asof, receipt hash, fuel to the unit, and the receipt recomputed;
//! * rows that move BETWEEN two questions, which no vector has: an engine that lives through every move, one that keeps nothing in
//!   memory and one made for the question must each give what the rows say. The oracle is the test's own list of the rows, and
//!   the same figure by `filter` is asked beside it. A figure that stays when a row came in is the fault these tests look for.
#![cfg(feature = "engine")]

mod common;
#[path = "common/engine.rs"]
mod engine;
#[path = "common/pg.rs"]
mod pg;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_core::{verify, Args, Cell, CellRef, Fault, Level, Manifest, Receipt, ReceiptBuilder, Resolver, Scalar};
use datumesh_engine::{Answer, Engine, EngineError, Overrides};
use datumesh_store::Store;
use pg::{args, cell_ref, date, num, receipt, text, Mesh};

// ---- the vectors ----------------------------------------------------------------------------------------------------------

fn where_eval_vectors() -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-where");
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                let v = json::parse(&std::fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
                if common::string(&v, "kind") == Some("formula-eval") {
                    out.push((p.strip_prefix(&root).unwrap().display().to_string(), v));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The code of a recorded value of another type is the core's, which the engine carries as such and `common/engine.rs` does not
/// read: that vector is `a_filter_meets_the_value_of_another_type_and_a_where_does_not` below.
const OTHER_TYPE: &str = "invalid/formula-eval-where-other-type-filter.json";

#[test]
fn the_where_vectors_through_the_engine() {
    let all: Vec<_> = where_eval_vectors().into_iter().filter(|(p, _)| p != OTHER_TYPE).collect();
    assert_eq!(engine::check_kind(all, false, "where formula-eval"), 40);
}

#[test]
fn a_filter_meets_the_value_of_another_type_and_a_where_does_not() {
    let v = where_eval_vectors().into_iter().find(|(p, _)| p == OTHER_TYPE).unwrap().1;
    let mesh = engine::world_mesh(&v, false);
    let (e, _) = mesh.engine();
    let q = cell_ref("calc.example.net/q", &[("d", date("2026-03-01"))]);
    match e.get(&q, common::string(&v, "asof")) {
        Err(err) => {
            assert!(err.to_string().contains("E_RETURN_TYPE") || format!("{err:?}").contains("ReturnType"), "{err:?}")
        }
        other => panic!("a filter over a value of another type: {other:?}"),
    }
}

// ---- rows that move ---------------------------------------------------------------------------------------------------------

const DATE: &str = "data.example.org/date";
const AMOUNT: &str = "data.example.org/amount";
const LINE: &str = "data.example.org/line";
const D0: &str = "2026-01-01T00:00:00.000000Z";
const AHEAD: &str = "2026-08-01T00:00:00.000000Z";
const EUR: &str = r#"{"type":"number","unit":"EUR"}"#;
const COUNT: &str = r#"{"type":"number","unit":"count"}"#;
const S: &str = r#"{"type":"string","valid":false}"#;
const D: &str = r#"{"type":"date","valid":false}"#;

/// The figures of a day, the highest first: asked in this order, no lower one mends what a higher one keeps.
const FIGURES: [&str; 7] = ["above", "both", "safe", "lines", "total", "filtered", "n"];

fn sig(arguments: &[(&str, &str)], returns: &str) -> String {
    let a: Vec<String> = arguments.iter().map(|(n, d)| format!("\"{n}\":{d}")).collect();
    let o: Vec<String> = arguments.iter().map(|(n, _)| format!("\"{n}\"")).collect();
    format!(r#"{{"args":{{{}}},"order":[{}],"returns":{returns}}}"#, a.join(","), o.join(","))
}

fn day(d: u32) -> String {
    format!("2026-03-0{d}")
}

/// The k-th instant at which something is recorded.
fn at(k: u32) -> String {
    format!("2026-02-{k:02}T00:00:00.000000Z")
}

/// The rows as the test knows them, the mesh that has them, and two engines that live as long as it.
struct Rows {
    m: Mesh,
    long: Engine,
    bare: Engine,
    /// By id: the day (none: withdrawn), and the amount.
    dates: BTreeMap<String, Option<u32>>,
    amounts: BTreeMap<String, i64>,
    lines: BTreeMap<(String, String), i64>,
    k: u32,
}

impl Rows {
    fn new() -> Rows {
        let m = Mesh::new(&["data.example.org"]);
        m.stored(DATE, &sig(&[("id", S)], "\"date\""), D0);
        m.stored(AMOUNT, &sig(&[("id", S)], EUR), D0);
        m.stored(LINE, &sig(&[("id", S), ("no", S)], EUR), D0);
        let list = format!("where({DATE}(id: *), d)");
        let total = format!("sum(for_each({AMOUNT}(id: *), {list}))");
        for (f, body, ret) in [
            ("n", format!("count({list})"), COUNT),
            ("total", total.clone(), EUR),
            ("filtered", format!("sum(for_each({AMOUNT}(id: *), filter({DATE}(id: *), x -> x = d)))"), EUR),
            ("lines", format!("sum(for_each({LINE}(id: *, no: *), {list}))"), EUR),
            ("safe", format!("otherwise({total}, -1 EUR)"), EUR),
            // The whole list and the read at the keys of a day in one body.
            ("both", format!("1000 * sum({AMOUNT}(id: *)) + {total}"), EUR),
        ] {
            m.define(&format!("calc.example.net/{f}"), &body, &sig(&[("d", D)], ret), D0);
        }
        m.define("calc.example.net/above", "calc.example.net/total(d: d) + 1 EUR", &sig(&[("d", D)], EUR), D0);
        let (long, _) = m.engine();
        let bare = m.builder().0.memo_capacity(0).build().unwrap();
        m.clock.set("2026-06-01T00:00:00.000000Z");
        Rows { m, long, bare, dates: BTreeMap::new(), amounts: BTreeMap::new(), lines: BTreeMap::new(), k: 0 }
    }

    fn next(&mut self) -> String {
        self.k += 1;
        at(self.k)
    }

    fn told(&self, name: &str, a: &[(&str, Scalar)]) {
        let (ns, f) = name.rsplit_once('/').unwrap();
        let fn_hash = self.m.store.resolve_name(name, D0).unwrap().unwrap();
        let id = Cell { ns: ns.into(), fn_name: f.into(), fn_hash, args: args(a) }.id();
        self.long.stored_version_added(&id);
        self.bare.stored_version_added(&id);
    }

    fn date_at(&self, id: &str, d: u32, tx: &str, asof: &str) {
        let a = [("id", text(id))];
        self.m.record(DATE, &a, date(&day(d)), tx, asof);
        self.told(DATE, &a);
    }

    /// The row's date is `d` from now on.
    fn date(&mut self, id: &str, d: u32) {
        let t = self.next();
        self.date_at(id, d, &t, &t);
        self.dates.insert(id.into(), Some(d));
    }

    fn amount(&mut self, id: &str, v: i64) {
        let (t, a) = (self.next(), [("id", text(id))]);
        self.m.record(AMOUNT, &a, num(&v.to_string()), &t, &t);
        self.told(AMOUNT, &a);
        self.amounts.insert(id.into(), v);
    }

    fn line(&mut self, id: &str, no: &str, v: i64) {
        let (t, a) = (self.next(), [("id", text(id)), ("no", text(no))]);
        self.m.record(LINE, &a, num(&v.to_string()), &t, &t);
        self.told(LINE, &a);
        self.lines.insert((id.into(), no.into()), v);
    }

    /// The row's date is withdrawn.
    fn withdraw(&mut self, id: &str) {
        let (t, a) = (self.next(), [("id", text(id))]);
        let fn_hash = self.m.store.resolve_name(DATE, D0).unwrap().unwrap();
        let cell = Cell { ns: "data.example.org".into(), fn_name: "date".into(), fn_hash, args: args(&a) };
        let w = ReceiptBuilder::new()
            .cell(cell.clone())
            .valid(Args::new())
            .asof(&t)
            .tx(&t)
            .issued(&t)
            .publisher("data.example.org")
            .signer_host("data.example.org")
            .licence("CC-BY-4.0")
            .summary("withdrawn")
            .withdrawn("Recorded in error.")
            .sign_withdrawal(&pg::key_for("data.example.org"))
            .unwrap();
        let hash = self.m.store.put_receipt(w.canonical()).unwrap();
        self.m.store.put_version(&cell.id(), &t, &hash).unwrap();
        self.told(DATE, &a);
        self.dates.insert(id.into(), None);
    }

    fn here(&self, d: u32) -> Vec<&String> {
        self.dates.iter().filter(|(_, x)| **x == Some(d)).map(|(id, _)| id).collect()
    }

    /// What figure `f` of day `d` is, from the test's own rows; none: it has no value.
    fn truth(&self, f: &str, d: u32) -> Option<i64> {
        let ids = self.here(d);
        let total: Option<i64> = ids.iter().map(|id| self.amounts.get(*id).copied()).sum();
        match f {
            "n" => Some(ids.len() as i64),
            "total" | "filtered" => total,
            "above" => total.map(|t| t + 1),
            "safe" => Some(total.unwrap_or(-1)),
            "both" => total.map(|t| 1000 * self.amounts.values().sum::<i64>() + t),
            "lines" => ids
                .iter()
                .map(|id| {
                    let of: Vec<i64> = self.lines.iter().filter(|((i, _), _)| i == *id).map(|(_, v)| *v).collect();
                    (!of.is_empty()).then(|| of.iter().sum::<i64>())
                })
                .sum(),
            _ => panic!("{f}"),
        }
    }

    /// Every figure of every day, by the three engines.
    fn ask(&self, what: &str) {
        let (fresh, _) = self.m.engine();
        for f in FIGURES {
            for d in 1..=3 {
                let want = self.truth(f, d).map(|v| v.to_string());
                for (who, e) in
                    [("the engine that lives", &self.long), ("no memory", &self.bare), ("a new one", &fresh)]
                {
                    let got = value(e.get(&figure(f, d), None));
                    assert_eq!(got, want, "{what}: {f} of day {d}: {who}");
                }
            }
        }
    }
}

fn figure(f: &str, d: u32) -> CellRef {
    cell_ref(&format!("calc.example.net/{f}"), &[("d", date(&day(d)))])
}

fn value(a: Result<Answer, EngineError>) -> Option<String> {
    match a {
        Ok(Answer::NotCovered { fault: Some(Fault::Absent) }) => None,
        other => Some(receipt(other).1.value().lexical().to_string()),
    }
}

fn three_rows() -> Rows {
    let mut r = Rows::new();
    for (id, d, v) in [("a", 1, 10), ("b", 1, 5), ("c", 2, 7)] {
        r.date(id, d);
        r.amount(id, v);
        r.line(id, "1", v);
    }
    r.ask("three rows");
    r
}

#[test]
fn a_row_that_moves_between_two_questions_changes_both_days() {
    let mut r = three_rows();
    // Into a day whose figures are held, with a row and then without any.
    r.date("a", 2);
    r.ask("a came to day 2");
    r.date("b", 3);
    r.ask("b came to day 3, where no row ever was, and day 1 is empty");
    r.date("a", 1);
    r.ask("a is back");
    r.date("a", 1);
    r.ask("a recorded again, the same");
    // Two rows change places.
    r.date("b", 2);
    r.date("c", 3);
    r.ask("b and c moved, and nobody asked between");
}

#[test]
fn a_row_that_comes_leaves_and_comes_again_by_a_withdrawal() {
    let mut r = three_rows();
    r.withdraw("a");
    r.ask("a is withdrawn");
    r.date("a", 2);
    r.ask("a is recorded again on another day");
    r.date("d", 1);
    r.amount("d", 100);
    r.line("d", "1", 100);
    r.ask("a new row");
}

#[test]
fn the_other_column_follows_the_rows_listed_and_no_other() {
    let mut r = three_rows();
    r.amount("a", 11);
    r.amount("c", 70);
    r.ask("two amounts corrected");
    // A new line of a row that is listed is a member that was not there: found by its key, not by a member.
    r.line("a", "2", 1000);
    r.ask("a second line of a");
    // A listed row without an amount: no sum, and the fallback; then the amount comes.
    r.date("e", 1);
    r.ask("e has a date and nothing else");
    r.amount("e", 40);
    r.line("e", "1", 40);
    r.ask("and now it has the rest");
}

#[test]
fn a_move_signed_ahead_is_no_move_until_its_time_and_then_is_one() {
    let mut r = three_rows();
    let t = r.next();
    r.date_at("a", 2, &t, AHEAD);
    r.ask("signed ahead");
    r.m.clock.set("2026-07-31T23:59:59.999999Z");
    r.ask("a microsecond before");
    // Nothing is recorded at that instant.
    r.m.clock.set(AHEAD);
    r.dates.insert("a".into(), Some(2));
    r.ask("its time has come");
}

/// What the receipts of the two days rest on, and that a verifier with the engine works each out again. The value of each of them
/// changed with the move, so none is an older receipt that was kept.
#[test]
fn the_receipt_names_the_rows_of_the_day_and_the_time_of_the_move() {
    let mut r = three_rows();
    let c_amount = at(8);
    r.date("a", 2);
    let moved = at(r.k);
    let (fresh, _) = r.m.engine();
    for (f, d, members, tx) in [
        ("n", 1, vec![1], moved.clone()),
        ("total", 1, vec![1, 1], moved.clone()),
        ("n", 2, vec![2], moved.clone()),
        ("total", 2, vec![2, 2], moved.clone()),
        ("filtered", 2, vec![3, 3], moved.clone()),
        ("n", 3, vec![0], pg::MIN_INSTANT.to_string()),
    ] {
        let (bytes, rec) = receipt(fresh.get(&figure(f, d), None));
        assert_eq!(sizes(&r.m, &rec), members, "{f} of day {d}: how many cells each list has");
        assert_eq!(rec.tx(), tx, "{f} of day {d}: the move counts for the day it left and the day it came to");
        let v = verify(&bytes, &r.m.keys, Some(&fresh), None);
        assert_eq!((v.ok, v.level), (true, Some(Level::Recomputed)), "{f} of day {d}: {:?}", v.error());
    }
    // As of before the move, both days as they were.
    for (d, want) in [(1, "2"), (2, "1")] {
        for e in [&r.long, &r.bare, &fresh] {
            assert_eq!(
                receipt(e.get(&figure("n", d), Some(&c_amount))).1.value().lexical(),
                want,
                "day {d} as of then"
            );
        }
    }
}

/// How many members each list of the receipt has, ascending.
fn sizes(m: &Mesh, r: &Receipt) -> Vec<usize> {
    let mut n: Vec<usize> = r
        .inputs()
        .iter()
        .map(|e| {
            let bytes = m.store.manifest(e).expect("the manifest of an entry is stored");
            let man = Manifest::from_json(&bytes).unwrap();
            assert_eq!(&man.entry(), e);
            man.members().len()
        })
        .collect();
    n.sort();
    n
}

#[test]
fn a_scenario_moves_the_row_and_the_real_figures_stay() {
    let r = three_rows();
    let row = |f: &str, id: &str| cell_ref(f, &[("id", text(id))]);
    let o = Overrides::new().value(row(DATE, "a"), date(&day(2))).value(row(AMOUNT, "a"), num("100"));
    for (f, d, want) in [("n", 1, "1"), ("n", 2, "2"), ("total", 1, "5"), ("above", 2, "108"), ("filtered", 2, "107")] {
        for e in [&r.long, &r.bare] {
            let s = e.whatif(&figure(f, d), None, &o, None).unwrap();
            assert_eq!(s.value.lexical(), want, "{f} of day {d}");
        }
    }
    r.ask("after the scenario");
}
