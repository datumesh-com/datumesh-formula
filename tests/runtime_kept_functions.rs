//! The formula runtime keeps at most 1,000 functions compiled, in each of its maps (`FormulaRuntime`, src/runtime.rs), the
//! least recently used dropped, so that a long process that meets a new calculation for every question does not grow without
//! end (track 1, 25 Dec; test writer's). Public API only: a runtime in an engine as tests/links_engine.rs has it, on
//! PostgreSQL (feature `engine`).
//!
//! Tests:
//! - more than 1,000 different functions asked in turn, then the first ones again: every answer the same, value and receipt;
//!   one function asked all the time in between stays right; a function rebound in between gives the new figure;
//! - a child process (this binary again) whose RssAnon after 6,000 different calculations is not far above that after 2,000
//!   (read from the child's line anywhere in its text).
//!
//! The engine is built so that every ask evaluates (no memo, and a read as of a named past instant stores nothing), so that
//! the runtime has to compile a function again when it was dropped; a clock that does not move makes the receipts the same bytes.
#![cfg(feature = "engine")]

mod common;
#[path = "common/pg.rs"]
mod pg;

use pg::{cell_ref, num, receipt, Mesh};

const T0: &str = "2026-01-01T00:00:00.000000Z";
const T1: &str = "2026-03-01T00:00:00.000000Z";
const A: &str = "2026-06-01T00:00:00.000000Z";
const SIG: &str = r#"{"args":{},"order":[],"returns":{"type":"number","unit":"1"}}"#;
const BASE: &str = "rates.example.org/base";

fn name(i: usize) -> String {
    format!("calc.example.net/f{i}")
}

/// base() stored (7); f<i>() = base() + i, defined from T0.
fn world(functions: usize) -> Mesh {
    let m = Mesh::new(&["calc.example.net", "rates.example.org"]);
    m.stored(BASE, SIG, T0);
    m.record(BASE, &[], num("7"), T0, T0);
    for i in 0..functions {
        m.define(&name(i), &format!("rates.example.org/base() + {i}"), SIG, T0);
    }
    m
}

fn engine(m: &Mesh) -> datumesh_engine::Engine {
    let (b, _rt) = m.builder();
    b.memo_capacity(0).store_past_reads(false).build().unwrap()
}

fn ask(e: &datumesh_engine::Engine, i: usize) -> (Vec<u8>, String) {
    let (bytes, r) = receipt(e.get(&cell_ref(&name(i), &[]), Some(A)));
    (bytes, r.value().lexical().to_string())
}

/// More than 1,000 functions in turn, then the first ones again: the same answers, value and receipt (as bytes). One function
/// asked all the time in between stays right; a function rebound in between gives the new figure.
#[test]
fn more_than_a_thousand_functions_in_turn_then_the_first_ones_again_give_the_same_answers() {
    const N: usize = 1_200;
    let m = world(N);
    let e = engine(&m);
    let mut first = Vec::new();
    let always = ask(&e, 0);
    for i in 0..N {
        let a = ask(&e, i);
        assert_eq!(a.1, (7 + i).to_string(), "f{i}");
        first.push(a);
        if i % 50 == 0 {
            assert_eq!(ask(&e, 0), always, "the function asked all the time stays right (after {i})");
        }
    }
    // The first ones again (dropped from the runtime by now: compiled again): the same bytes.
    for (i, f) in first.iter().take(300).enumerate() {
        assert_eq!(ask(&e, i), *f, "f{i} again after more than 1,000 others");
    }
    // A function rebound in between: the new figure at once, and the others unchanged.
    m.define(&name(5), "rates.example.org/base() + 5000", SIG, T1);
    assert_eq!(ask(&e, 5).1, "5007", "f5 rebound: the new figure");
    for i in [0, 4, 6, N - 1] {
        assert_eq!(ask(&e, i), first[i], "f{i} is not the rebound one");
    }
    // And the rebound one asked among others after many others: still the new figure.
    for i in 600..700 {
        let _ = ask(&e, i);
    }
    assert_eq!(ask(&e, 5).1, "5007", "f5 rebound, after others");
}

/// The child: RssAnon after 2,000 and after 6,000 different calculations (each defined, then asked once).
fn child() {
    let m = world(0);
    let e = engine(&m);
    let mut at = Vec::new();
    for i in 0..6_000 {
        m.define(&name(i), &format!("rates.example.org/base() + {i}"), SIG, T0);
        let (_, v) = ask(&e, i);
        assert_eq!(v, (7 + i).to_string());
        if i + 1 == 2_000 || i + 1 == 6_000 {
            at.push(rss_anon_kb());
        }
    }
    println!("FK_RSSANON_KB={},{}", at[0], at[1]);
}

fn rss_anon_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("RssAnon:")).expect("RssAnon in /proc/self/status");
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// RssAnon after 6,000 different calculations is not far above that after 2,000: the compiled functions are bounded (1,000),
/// so what is held after the first 2,000 is held after the next 4,000. The margin, 64 MB, is far under what 4,000 more compiled
/// functions held without end would take, and far over allocator noise.
#[test]
#[cfg(target_os = "linux")]
fn six_thousand_different_calculations_hold_no_more_than_two_thousand() {
    if std::env::var_os("FK_CHILD").is_some() {
        child();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "six_thousand_different_calculations_hold_no_more_than_two_thousand",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("FK_CHILD", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "the child\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    // The harness prints "test <name> ... " with no line end: the child's text can follow it on the same line.
    let line = stdout.lines().find_map(|l| l.split_once("FK_RSSANON_KB=").map(|p| p.1));
    let line = line.expect("the child's measurement");
    let (a, b) = line.split_once(',').unwrap();
    let (a, b): (u64, u64) = (a.trim().parse().unwrap(), b.trim().parse().unwrap());
    assert!(b < a + 64 * 1024, "RssAnon {a} kB after 2,000, {b} kB after 6,000 calculations");
}
