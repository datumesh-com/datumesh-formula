//! The units round's 48 `formula-eval` vectors (spec-0.7.3; `units_round.rs`) evaluated by the engine with the formula
//! runtime on PostgreSQL, as `engine_vectors.rs` evaluates the older ones: stored cells keyed by years, months and
//! integers (the store orders integer keys numerically), the asof default of a year, and the faults as SPEC 15.12
//! answers them.
#![cfg(feature = "engine")]

mod common;
#[path = "common/engine.rs"]
mod engine;
#[path = "common/pg.rs"]
mod pg;

#[test]
fn units_round_formula_eval_vectors_through_the_engine() {
    let vectors = common::units_round_vectors("formula-eval");
    assert_eq!(vectors.len(), 48);
    let n = engine::check_kind(vectors, false, "units-round formula-eval");
    eprintln!("units-round formula-eval: {n} vectors through the engine");
}
