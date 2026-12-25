//! Links in a row through `define_method` (SPEC 16.3 "Links in a row"), where the classes come from the callees: the
//! way a store-backed definer (local's `publish`, the engine) reaches them. The callees here are an `Env` that knows
//! classes `a` to `e` (and `b2`) and their stored functions, as `link_chains.rs`'s world does for `define`. The classes
//! that a link's return leads to must be found through the callees as the walk reaches them, not only the ones the
//! source names. Today the second link says `E_FORMULA_UNRESOLVED: <class> is not bound`.
//!
//! Names are provisional.

mod common;
#[path = "join_world/mod.rs"]
mod join_world;

use std::collections::BTreeMap;

use datumesh_formula::definition::define_method;
use join_world::*;

const H: &str = "books.example.org";
const A: &str = "books.example.org/a";
const B: &str = "books.example.org/b";
const B2: &str = "books.example.org/b2";
const C: &str = "books.example.org/c";
const D: &str = "books.example.org/d";
const E: &str = "books.example.org/e";
const AT: &str = "2026-06-01T00:00:00.000000Z";

fn class(w: &mut W, name: &str, links: &[(&str, &[&str])]) {
    let k = [("k", KEY_S)];
    let mut methods = vec![("word".to_string(), format!("{name}/word"))];
    w.stored(&format!("{name}/word"), &k, TEXT);
    for (m, to) in links {
        w.stored(&format!("{name}/{m}"), &k, &classed(to));
        methods.push((m.to_string(), format!("{name}/{m}")));
    }
    methods.sort();
    let ms: Vec<String> = methods.iter().map(|(m, f)| format!("{}:\"{}\"", jstr(m), w.fn_hash(f))).collect();
    let d = format!(
        r#"{{"keys":{{"k":{{"type":"string","key_normalisation":"none"}}}},"methods":{{{}}},"order":["k"],"steward":{{"namespace":"{H}","process":"https://{H}/classes/change"}}}}"#,
        ms.join(",")
    );
    w.classes.insert(name.to_string(), parse(&d));
}

fn world() -> W {
    let mut w = W::new();
    class(&mut w, A, &[("to_b", &[B]), ("to_any", &[B, B2])]);
    class(&mut w, B, &[("to_c", &[C])]);
    class(&mut w, B2, &[("to_c", &[C])]);
    class(&mut w, C, &[("to_d", &[D])]);
    class(&mut w, D, &[("to_e", &[E])]);
    class(&mut w, E, &[]);
    w
}

fn define(w: &W, src: &str) -> Result<Vec<String>, String> {
    let s = parse(&sig(&[("k", KEY_S)], TEXT));
    let callees = w.env("books.example.org/none", &sig(&[("k", KEY_S)], TEXT));
    define_method(A, "books.example.org/a/chain", src, &s, &BTreeMap::new(), &callees, AT)
        .map(|d| d.compiled.inputs)
        .map_err(|e| e.to_string())
}

#[test]
fn one_link_is_followed_as_before() {
    let mut i = define(&world(), "this.to_b().word()").unwrap_or_else(|e| panic!("{e}"));
    i.sort();
    assert_eq!(i, [format!("{A}/to_b"), format!("{B}/word")]);
}

#[test]
fn two_three_and_four_links_in_a_row() {
    let w = world();
    let inputs = |src: &str| {
        let mut i = define(&w, src).unwrap_or_else(|e| panic!("{src}: {e}"));
        i.sort();
        i
    };
    let mut want = vec![format!("{A}/to_b"), format!("{B}/to_c"), format!("{C}/word")];
    want.sort();
    assert_eq!(inputs("this.to_b().to_c().word()"), want);
    let mut want = vec![format!("{A}/to_b"), format!("{B}/to_c"), format!("{C}/to_d"), format!("{D}/word")];
    want.sort();
    assert_eq!(inputs("this.to_b().to_c().to_d().word()"), want);
    let mut want =
        vec![format!("{A}/to_b"), format!("{B}/to_c"), format!("{C}/to_d"), format!("{D}/to_e"), format!("{E}/word")];
    want.sort();
    assert_eq!(inputs("this.to_b().to_c().to_d().to_e().word()"), want);
}

#[test]
fn a_link_with_several_classes_in_a_row() {
    let w = world();
    let i = define(&w, "this.to_any().to_c().word()").unwrap_or_else(|e| panic!("{e}"));
    assert!(i.contains(&format!("{C}/word")), "{i:?}");
    assert!(i.contains(&format!("{B}/to_c")) && i.contains(&format!("{B2}/to_c")), "{i:?}");
}

#[test]
fn a_class_in_the_middle_that_the_callees_do_not_know_is_a_clear_error() {
    let mut w = world();
    w.classes.remove(C);
    let e = define(&w, "this.to_b().to_c().word()").unwrap_err();
    assert!(e.contains("E_FORMULA_UNRESOLVED") && e.contains(C), "{e}");
}
