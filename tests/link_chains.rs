//! Links in a row (SPEC 16.3, "Links in a row", provisional, the class layer; the accounting pack's question 1). In a
//! body, as in a request, `this.to_b().to_c().word()` follows recorded links to any depth: the classes that a link's
//! return declares are found through the definer's bindings as the walk reaches them.
//!
//! Today a body follows one link: the second says `E_FORMULA_UNRESOLVED: <class> is not bound` though the class is
//! bound. These tests give the definer an environment that holds **all** the classes (the library's side of it; the
//! gap in `datumesh-local`, where the environment is built from the names the source reads, is `link_chains_local.rs`
//! in `datumesh-local-cf`). So the tests with two or more links fail today for that reason; the one-link control
//! and the unknown-class test pass.
//!
//! The world: classes `a`, `b`, `c`, `d`, `e` with the key `k`, each with a stored `word`; `a.to_b`, `b.to_c`,
//! `c.to_d`, `d.to_e` are stored links (a method returning the key of the next class). `b2` is a second class with
//! `to_c`, and `a.to_any` returns a key of `b` or of `b2` (a link with several classes). Values: `word` of `b("b1")`
//! is `wb`, of `c("c1")` `wc`, of `d("d1")` `wd`, of `e("e1")` `we`; `a("a2").to_any` is `b2("x2")`, whose `to_c` is
//! `c("c2")`, whose `word` is `wc2`.
//!
//! Names are provisional.

mod common;
#[path = "join_world/mod.rs"]
mod join_world;

use datumesh_formula::define;
use join_world::*;

const H: &str = "books.example.org";
const A: &str = "books.example.org/a";
const B: &str = "books.example.org/b";
const B2: &str = "books.example.org/b2";
const C: &str = "books.example.org/c";
const D: &str = "books.example.org/d";
const E: &str = "books.example.org/e";

/// A class with the key `k`, a stored `word` and the stored links `(method, classes it returns)`.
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

fn key(class: &str, k: &str) -> String {
    format!(r#"{class}(k:"{k}")"#)
}

fn world() -> W {
    let mut w = W::new();
    class(&mut w, A, &[("to_b", &[B]), ("to_any", &[B, B2])]);
    class(&mut w, B, &[("to_c", &[C])]);
    class(&mut w, B2, &[("to_c", &[C])]);
    class(&mut w, C, &[("to_d", &[D])]);
    class(&mut w, D, &[("to_e", &[E])]);
    class(&mut w, E, &[]);
    let link = |w: &mut W, f: &str, from: &str, to: String| {
        w.put_s(&format!("{f}"), &[("k", from)], "string", &to);
    };
    link(&mut w, &format!("{A}/to_b"), "a1", key(B, "b1"));
    link(&mut w, &format!("{A}/to_any"), "a1", key(B, "b1"));
    link(&mut w, &format!("{A}/to_any"), "a2", key(B2, "x2"));
    link(&mut w, &format!("{B}/to_c"), "b1", key(C, "c1"));
    link(&mut w, &format!("{B2}/to_c"), "x2", key(C, "c2"));
    link(&mut w, &format!("{C}/to_d"), "c1", key(D, "d1"));
    link(&mut w, &format!("{D}/to_e"), "d1", key(E, "e1"));
    for (c, k, v) in [(B, "b1", "wb"), (C, "c1", "wc"), (C, "c2", "wc2"), (D, "d1", "wd"), (E, "e1", "we")] {
        w.put_s(&format!("{c}/word"), &[("k", k)], "string", v);
    }
    w
}

/// `src` defined as a method of `a` (`this` is the object whose key is `k`) and evaluated for `k`.
fn method(w: &W, src: &str, k: &str) -> Result<String, String> {
    let s = sig(&[("k", KEY_S)], TEXT);
    let mut env = w.env(F, &s);
    env.method_of = Some(A.to_string());
    let c = define(src, &env).map_err(|e| format!("{}: {}", e.code.as_str(), e.detail))?;
    let mut w2 = w.clone();
    let inputs: Vec<String> = c.inputs.iter().map(|i| jstr(i)).collect();
    let d = format!(
        r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[{}],"signature":{s}}}"#,
        jstr(&c.body),
        inputs.join(",")
    );
    w2.funcs.insert(F.to_string(), parse(&d));
    w2.run(F, &[("k", "string", k)], ASOF, None).map(|r| value_text(&r))
}

#[test]
fn one_link_is_followed_as_before() {
    let w = world();
    assert_eq!(method(&w, "this.to_b().word()", "a1"), Ok("wb".to_string()));
}

#[test]
fn two_links_in_a_row() {
    let w = world();
    assert_eq!(method(&w, "this.to_b().to_c().word()", "a1"), Ok("wc".to_string()));
}

#[test]
fn three_links_in_a_row() {
    let w = world();
    assert_eq!(method(&w, "this.to_b().to_c().to_d().word()", "a1"), Ok("wd".to_string()));
}

#[test]
fn four_links_in_a_row() {
    let w = world();
    assert_eq!(method(&w, "this.to_b().to_c().to_d().to_e().word()", "a1"), Ok("we".to_string()));
}

#[test]
fn the_object_form_follows_the_same_links() {
    let w = world();
    // As the request does: the walk from an object named by its key.
    let r = w.eval(&format!(r#"{A}("a1").to_b().to_c().word()"#), TEXT).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "wc");
    let r = w.eval(&format!(r#"{A}("a1").to_b().to_c().to_d().to_e().word()"#), TEXT).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(value_text(&r), "we");
}

#[test]
fn the_inputs_are_each_links_function_and_the_last_method() {
    let w = world();
    let (_, inputs) = w.body_of(&format!(r#"{A}("a1").to_b().to_c().word()"#), &[], TEXT);
    let want: Vec<String> = [format!("{A}/to_b"), format!("{B}/to_c"), format!("{C}/word")].to_vec();
    let mut got = inputs.clone();
    got.sort();
    let mut want = want;
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn a_link_with_several_classes_in_a_row() {
    let w = world();
    // a1's link is a key of b, a2's of b2: each has `to_c`, and the walk goes on through either.
    assert_eq!(method(&w, "this.to_any().to_c().word()", "a1"), Ok("wc".to_string()));
    assert_eq!(method(&w, "this.to_any().to_c().word()", "a2"), Ok("wc2".to_string()));
    // And a link with several classes after one link.
    assert_eq!(method(&w, "this.to_any().to_c().to_d().word()", "a1"), Ok("wd".to_string()));
}

#[test]
fn a_class_in_the_middle_that_is_not_known_is_a_clear_error() {
    let mut w = world();
    // `b.to_c` returns a key of `c`, but `c` is not bound in this environment.
    w.classes.remove(C);
    let e = method(&w, "this.to_b().to_c().word()", "a1").unwrap_err();
    assert!(e.starts_with("E_FORMULA_UNRESOLVED"), "{e}");
    assert!(e.contains(C), "the error names the class that is not known: {e}");
    // The class before it is fine: one link is followed.
    assert_eq!(method(&w, "this.to_b().word()", "a1"), Ok("wb".to_string()));
}

#[test]
fn a_method_the_middle_class_lacks_is_a_method_error() {
    let w = world();
    let e = method(&w, "this.to_b().to_d().word()", "a1").unwrap_err();
    assert!(e.starts_with("E_FORMULA_METHOD"), "{e}");
}
