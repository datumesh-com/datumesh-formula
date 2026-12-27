//! `for_each()` with no open argument, and the public helpers of the fill (the implementer's request of 25 Dec; written before the
//! source was compiled, tests unreleased).
//! * `sum(for_each(N/m(k: "a"), N/x(k: *)))` is `E_FORMULA_PLACEMENT`, and its text says to write `k: *` in `N/m(...)`, as in its list.
//! * the unbounded refusal (a computed read with an open class key and no list) says what to write: `for_each(N/m(k: *), <list>(k: *))`
//!   (asserted loosely: `for_each(` and the key).
//! * `definition::add_object_lists(&mut Env, &dyn Callees, at)`: an `Env` built by hand, plus `add_object_lists`, plus `define`,
//!   gives the same body as `define_function` (GUESS of the signature as the request states it).

mod common;
#[path = "for_each_world/mod.rs"]
mod for_each_world;
#[path = "links_world/mod.rs"]
mod links_world;

use datumesh_formula::definition::{add_object_lists, define_function};
use datumesh_formula::{define, Env, Signature};
use for_each_world::*;
use links_world::*;

#[test]
fn for_each_with_no_open_argument_is_a_placement_error_that_says_what_to_write() {
    let w = books();
    let env = w.env(F, &sig(&[], ONE));
    let src = format!(r#"sum(for_each(books.example.org/row/total(row: "R1"), {LIST_NET}))"#);
    let e = define(&src, &env).expect_err("refused");
    assert_eq!(e.code.as_str(), "E_FORMULA_PLACEMENT", "{}", e.detail);
    assert!(
        e.detail.contains("row: *") && e.detail.contains("books.example.org/row/total("),
        "says what to write: {}",
        e.detail
    );
}

#[test]
fn the_unbounded_refusal_says_to_write_for_each() {
    let w = books();
    // a computed read with an open key, no `objects_from`: `line_total` is a plain function (no class)
    let env = w.env(F, &sig(&[], ONE));
    let e = define("sum(books.example.org/line_total(region: *, row: *))", &env).expect_err("refused");
    assert_eq!(e.code.as_str(), "E_FORMULA_UNBOUNDED", "{}", e.detail);
    assert!(e.detail.contains("for_each("), "{}", e.detail);
}

/// An environment built by hand, with the lists added by `add_object_lists`, defines to the body `define_function` gives.
#[test]
fn a_hand_built_env_with_the_lists_gives_the_same_body_as_define_function() {
    let w = books();
    let src = "sum(books.example.org/row/total(row: *))";
    let signature = parse(&sig(&[], ONE));
    let follow = define_function(
        F,
        src,
        &signature,
        &Default::default(),
        &w.env(F, &sig(&[], ONE)),
        "2026-06-01T00:00:00.000000Z",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // by hand: the functions, not the classes; the lists from the callees
    let mut env = Env::new(F, Signature::from_value(&signature).unwrap());
    for (n, d) in &w.funcs {
        env.add_function(n, d).unwrap();
    }
    let callees = w.env(F, &sig(&[], ONE));
    add_object_lists(&mut env, &callees, "2026-06-01T00:00:00.000000Z").unwrap_or_else(|e| panic!("{e}"));
    let by_hand = define(src, &env).unwrap_or_else(|e| panic!("{}", e.code.as_str()));
    assert_eq!(by_hand.body, follow.descriptor.body);
}
