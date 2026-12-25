//! Late binding and `super` in classes (the class layer, piece 3; SPEC 16.3 "An override reaches the parent's formulas",
//! 16.2 step 4, 16.8 `rebuilt_from`), written from `ANSWER-super-follows-the-override.md` and the coordinator's rulings of
//! 25 Dec, before any implementation. The tests assume ONE new entry point; everything else is today's API.
//!
//! PROPOSED API (provisional, `datumesh_formula::definition`), for a LIST of class pairs from the start:
//!
//! ```ignore
//! pub struct SubclassSpec<'a> {
//!     pub class: &'a str,                              // S's full name
//!     pub draft: &'a ClassDraft,                       // S's draft: parent = P's class hash; keys/order flattened as today;
//!                                                      // `methods` = signatures of the methods written in `formulas`
//!     pub formulas: &'a [(String, String, Value)],     // S's own formula methods: (name, source, signature)
//! }
//! pub struct Built {
//!     pub method: String,                              // "a" or "super_a"
//!     pub name: String,                                // "<S>/a" or "<S>/super_a"
//!     pub definition: Definition,                      // the function to publish and bind under `name`
//!     pub from: Option<String>,                        // the parent's method it was rebuilt from ("<P>/a"); None if written by the author
//! }
//! pub struct SubclassDefinition {
//!     pub class: String,
//!     pub functions: Vec<Built>,                       // S's own, rebuilt and super_ functions, each after those it reads
//!     pub descriptor: ClassDescriptor,                 // S's flattened descriptor (its `methods` hold every hash, S's own super_ ones too)
//!     pub rebuilt_from: BTreeMap<String, String>,      // 16.8: {"a": "<P>/a", "super_a": "<P>/a"}; empty when none
//! }
//! pub fn define_subclasses(specs: &[SubclassSpec], callees: &dyn Callees, at: &str)
//!     -> Result<Vec<SubclassDefinition>, DefineError>;
//! ```
//!
//! `callees` knows the parent classes and their functions by name and hash, as `Env` does. A spec's parent may be the class of
//! an earlier spec of the same call only when `callees` knows it; the tests that need three levels define level by level.
//! The result is in the order of `specs`. Errors: a circle `E_CLASS_METHOD` naming the methods; a rebuilt method of a final
//! parent that is not open `E_CLASS_FINAL` naming it and what it reads; a method written with a name `super_...`
//! `E_CLASS_MEMBER`. Evaluation (2020, 2021) is not run here: the http tests (`cl_late_binding.rs`) read the values; this file
//! pins bodies, inputs, hashes, names and descriptors. New names: all of the above, `Built::from`, `rebuilt_from`.
//!
//! The world: class `P` (key `x`) with stored `b` (10 recorded), `m`, `n`, `st`, `v(n, d default asof)`; formulas
//! `a = this.b() * 2`, `two = this.b() + this.m()`, `none = this.n() * 3`, `c = this.a() + 1`. `S` overrides `b` (and
//! sometimes `m`).

use std::collections::{BTreeMap, BTreeSet};

use datumesh_core::json::{self, Value};
use datumesh_core::{sha256_hex, ClassDescriptor};
use datumesh_formula::definition::{define_method_in_draft, ClassDraft};
use datumesh_formula::{DefineError, Env, Signature};
// ---- API under test: the one new entry point (replaced by a shim of today's behaviour in the pre-implementation run) ----
use datumesh_formula::definition::{define_subclasses, Built, SubclassDefinition, SubclassSpec};
// ---- end API ----

const P: &str = "calc.example.net/p";
const S: &str = "calc.example.net/s";
const T: &str = "calc.example.net/t";
const AT: &str = "2026-06-01T00:00:00.000000Z";

fn v(text: &str) -> Value {
    json::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{text}: {e:?}"))
}
fn hash_of(d: &Value) -> String {
    sha256_hex(&d.to_jcs())
}

const KX: &str = r#""x": {"type": "string", "valid": false}"#;
const NUM: &str = r#"{"type": "number", "unit": "1"}"#;

fn sig(extra: &[&str], order: &[&str]) -> Value {
    let mut args = vec![KX.to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    let order: Vec<String> = order.iter().map(|o| format!("\"{o}\"")).collect();
    v(&format!(r#"{{"args": {{{}}}, "order": [{}], "returns": {NUM}}}"#, args.join(", "), order.join(", ")))
}
fn sig_x() -> Value {
    sig(&[], &["x"])
}
const ARG_N: &str = r#""n": {"type": "number", "unit": "1", "valid": false, "extent": {"lo": "1", "hi": "3"}}"#;
const ARG_D: &str = r#""d": {"type": "date", "valid": true, "default": "asof"}"#;
fn sig_v() -> Value {
    sig(&[ARG_N, ARG_D], &["x", "n", "d"])
}
fn sig_n() -> Value {
    sig(&[ARG_N], &["x", "n"])
}

fn stored(signature: &Value) -> Value {
    v(&format!(
        r#"{{"code": {{"body": "", "lang": "stored"}}, "inputs": [], "signature": {}}}"#,
        String::from_utf8(signature.to_jcs()).unwrap()
    ))
}

fn steward(ns: &str) -> String {
    format!(r#""steward": {{"namespace": "{ns}", "process": "https://{ns}/classes/change"}}"#)
}

/// A parent world: the functions by name (descriptor values), its class descriptor, and the env that knows them.
struct World {
    functions: BTreeMap<String, Value>,
    env: Env,
    class: ClassDescriptor,
    /// What each formula method of the parent compiled to: (body, hash).
    formulas: BTreeMap<String, (String, String)>,
}

struct Options {
    /// `a`'s source.
    a: &'static str,
    /// `b` as a formula (source) instead of stored.
    b_formula: Option<&'static str>,
    final_open: Option<&'static [&'static str]>,
}
const DEFAULT: Options = Options { a: "this.b() * 2", b_formula: None, final_open: None };

/// The parent class `name`, its methods defined through `define_method_in_draft` (today's API).
fn world_named(name: &str, o: &Options) -> World {
    let mut sigs: Vec<(&str, Value, Option<&str>)> =
        vec![("st", sig_x(), None), ("m", sig_x(), None), ("n", sig_n(), None), ("v", sig_v(), None)];
    match o.b_formula {
        Some(src) => sigs.push(("b", sig_x(), Some(src))),
        None => sigs.push(("b", sig_x(), None)),
    }
    let sl = "sum(this.v(n: *, d: date_of(asof())))";
    let formulas_src: Vec<(&str, Value, String)> = vec![
        ("a", sig_x(), o.a.to_string()),
        ("two", sig_x(), "this.b() + this.m()".to_string()),
        ("none", sig_n(), "this.n(n) * 3".to_string()),
        ("c", sig_x(), "this.a() + 1".to_string()),
        // other forms of the own-object read: the object written out, the plain read, a slice with further arguments, a
        // default, a let and an if
        ("forms", sig_x(), format!("this.b() + {name}(x: x).m() + {name}/st(x: x)")),
        ("sl", sig_x(), sl.to_string()),
        ("dflt", sig_n(), "this.v(n)".to_string()),
        ("branch", sig_n(), "let t = this.v(n) in if t > 0 then t * 2 else this.b()".to_string()),
        // reads of another object: a literal key, a key computed from x
        ("other", sig_x(), format!("{name}(\"z\").b() + 1")),
        ("other2", sig_x(), format!("{name}(concat(x, \"!\")).b() + 1")),
    ];
    // the draft of the parent: every method a signature
    let mut draft_methods: Vec<(String, Value)> = sigs.iter().map(|(m, s, _)| (m.to_string(), s.clone())).collect();
    draft_methods.extend(formulas_src.iter().map(|(m, s, _)| (m.to_string(), s.clone())));
    let class_name = name.to_string();
    let draft = ClassDraft::from_value(&Value::Object(vec![
        ("keys".into(), v(r#"{"x": {"key_normalisation": "none", "type": "string"}}"#)),
        ("order".into(), v(r#"["x"]"#)),
        ("methods".into(), Value::Object(draft_methods)),
    ]))
    .unwrap_or_else(|e| panic!("{e}"));
    let none = Env::new("calc.example.net/none", Signature::from_value(&sig_x()).unwrap());
    let mut functions = BTreeMap::new();
    let mut formulas = BTreeMap::new();
    for (m, s, src) in &sigs {
        match src {
            None => {
                functions.insert(format!("{class_name}/{m}"), stored(s));
            }
            Some(src) => {
                let d = define_method_in_draft(&class_name, &draft, &format!("{class_name}/{m}"), src, s, &none, AT)
                    .unwrap_or_else(|e| panic!("{m}: {e}"));
                formulas.insert(m.to_string(), (d.descriptor.body.clone(), d.fn_hash.clone()));
                functions.insert(format!("{class_name}/{m}"), v(std::str::from_utf8(&d.bytes).unwrap()));
            }
        }
    }
    for (m, s, src) in &formulas_src {
        let d = define_method_in_draft(&class_name, &draft, &format!("{class_name}/{m}"), src, s, &none, AT)
            .unwrap_or_else(|e| panic!("{m}: {e}"));
        formulas.insert(m.to_string(), (d.descriptor.body.clone(), d.fn_hash.clone()));
        functions.insert(format!("{class_name}/{m}"), v(std::str::from_utf8(&d.bytes).unwrap()));
    }
    let ms: Vec<String> =
        functions.iter().map(|(n, d)| format!("\"{}\": \"{}\"", n.rsplit('/').next().unwrap(), hash_of(d))).collect();
    let fin = o
        .final_open
        .map(|open| {
            let open: Vec<String> = open.iter().map(|x| format!("\"{x}\"")).collect();
            format!(r#""final": true, "open": [{}], "#, open.join(", "))
        })
        .unwrap_or_default();
    let ns = class_name.split('/').next().unwrap();
    let class = ClassDescriptor::from_value(&v(&format!(
        r#"{{"keys": {{"x": {{"key_normalisation": "none", "type": "string"}}}}, "methods": {{{}}}, "order": ["x"], {fin}{}}}"#,
        ms.join(", "),
        steward(ns)
    )))
    .unwrap_or_else(|e| panic!("{e}"));
    let mut env = Env::new("calc.example.net/none", Signature::from_value(&sig_x()).unwrap());
    for (n, d) in &functions {
        env.add_function(n, d).unwrap();
    }
    env.classes.insert(&class_name, class.clone());
    World { functions, env, class, formulas }
}

fn world() -> World {
    world_named(P, &DEFAULT)
}

/// The class draft of a subclass of `w` with the methods written in `formulas` (name, source, signature).
fn draft_of(w: &World, formulas: &[(&str, &str, Value)]) -> ClassDraft {
    let methods: Vec<(String, Value)> = formulas.iter().map(|(m, _, s)| (m.to_string(), s.clone())).collect();
    ClassDraft::from_value(&Value::Object(vec![
        ("keys".into(), v(r#"{"x": {"key_normalisation": "none", "type": "string"}}"#)),
        ("order".into(), v(r#"["x"]"#)),
        ("parent".into(), Value::String(w.class.hash())),
        ("methods".into(), Value::Object(methods)),
    ]))
    .unwrap_or_else(|e| panic!("{e}"))
}

type Written<'a> = &'a [(&'a str, &'a str, Value)];

fn own(f: Written) -> Vec<(String, String, Value)> {
    f.iter().map(|(m, s, g)| (m.to_string(), s.to_string(), g.clone())).collect()
}

/// Define `class` of `w` with the written methods, through the new entry point.
fn define_sub(w: &World, class: &str, f: Written, env: &Env) -> Result<SubclassDefinition, DefineError> {
    let draft = draft_of(w, f);
    let formulas = own(f);
    let spec = SubclassSpec { class, draft: &draft, formulas: &formulas };
    define_subclasses(&[spec], env, AT).map(|mut r| r.remove(0))
}

fn sub(f: Written) -> (World, SubclassDefinition) {
    let w = world();
    let s = define_sub(&w, S, f, &w.env).unwrap_or_else(|e| panic!("{e}"));
    (w, s)
}

/// b = 1010 as a formula with no read; the way the run of the answer overrides it.
fn b1010() -> (&'static str, &'static str, Value) {
    ("b", "1010", sig_x())
}

fn built<'a>(s: &'a SubclassDefinition, method: &str) -> &'a Built {
    s.functions
        .iter()
        .find(|b| b.method == method)
        .unwrap_or_else(|| panic!("no {method} among {:?}", s.functions.iter().map(|b| &b.method).collect::<Vec<_>>()))
}
fn has(s: &SubclassDefinition, method: &str) -> bool {
    s.functions.iter().any(|b| b.method == method)
}
fn body(s: &SubclassDefinition, method: &str) -> String {
    built(s, method).definition.descriptor.body.clone()
}
fn inputs(s: &SubclassDefinition, method: &str) -> Vec<String> {
    built(s, method).definition.compiled.inputs.clone()
}
/// The flattened descriptor's hash of a method.
fn hash(s: &SubclassDefinition, method: &str) -> String {
    s.descriptor.methods.get(method).unwrap_or_else(|| panic!("no method {method}")).clone()
}
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_')).map(str::to_string).collect()
}

// ---------------------------------------------------------------------------------------------
// The world today: guards that pass before the change and pin today's hashes.

/// (guard) The parent world's functions have the hashes today's build gives them, so every "unchanged" below is checked
/// against a value that was not computed by the code under test. Pinned from the build of 25 Dec (formula 0.8.0 plus the
/// unreleased `this` fix); every entry must stay.
#[test]
fn the_parent_worlds_hashes_are_pinned() {
    let w = world();
    let got: BTreeMap<String, String> = w.formulas.iter().map(|(m, (_, h))| (m.clone(), h.clone())).collect();
    // An empty table is a failure: run this test once, copy the printed table into PINNED, then it guards.
    assert!(
        !PINNED.is_empty(),
        "PINNED is empty; today's hashes are:\n{}",
        got.iter().map(|(m, h)| format!("    (\"{m}\", \"{h}\"),")).collect::<Vec<_>>().join("\n")
    );
    for (m, want) in PINNED {
        assert_eq!(got.get(*m).map(String::as_str), Some(*want), "{m}");
    }
    assert_eq!(w.formulas["a"].0, "calc.example.net/p/b(x: x) * 2\n");
}
/// Filled in from the first run (see the report).
/// Taken from the released CLI 0.7.1 (`publish --to-folder` of the same ten formulas), not from the code under test.
const PINNED: &[(&str, &str)] = &[
    ("a", "0c0463079e8cb9b1e08e1a2aa7868e79fc91f5ab8d742ebb34e8c94205bc7425"),
    ("branch", "4b82ddb6dc5c76b25d9f38f73c7ab053b51790f47ec1cf7480607b36c9d7ab89"),
    ("c", "19bd80b1b8fd9ce13ec3565196a8f4e2aa7d190a3afdc5943330f3cfce8ec1db"),
    ("dflt", "4fd09c6e3f745ef15911aefb600bc7567643155bb3942de89c44e845ca36c821"),
    ("forms", "880faa59d21614b494e47174d03154b9343ed2775cf0d892a112ae709df42742"),
    ("none", "1424254c2b126385252646c92a13e100c00e67ca8f31e90e91d874b35eb129a7"),
    ("other", "e7616d6c53c1ecb5239b02ff761dff8ecd3536908768b09e648864647cd33353"),
    ("other2", "29b4f3ff6876f19fa09366ed5d754d424a21193b9f57a16a6d2ca2fb072855e9"),
    ("sl", "5183babf97af73e051428a8c61b94cbf535f9a042ad3fe7dbfa2f39546e26744"),
    ("two", "61aec5d80d4eb224915a7534fc7271d1f7acae626003c3b2b660b63b01737bd8"),
];

// ---------------------------------------------------------------------------------------------
// The run of the answer: b overridden, a rebuilt.

/// S overrides `b`: S's `a` is its own, with the read of P/b replaced by S/b: body, input, name, and a hash that is not P's.
#[test]
fn an_overridden_read_makes_the_inherited_formula_the_subclasss_own() {
    let (w, s) = sub(&[b1010()]);
    assert_eq!(body(&s, "a"), "calc.example.net/s/b(x: x) * 2\n");
    assert_eq!(inputs(&s, "a"), ["calc.example.net/s/b"]);
    assert_eq!(built(&s, "a").name, "calc.example.net/s/a");
    assert_ne!(hash(&s, "a"), w.formulas["a"].1, "another body, another function");
    assert_eq!(hash(&s, "a"), built(&s, "a").definition.fn_hash, "the flattened descriptor holds the rebuilt hash");
    assert_eq!(built(&s, "a").from.as_deref(), Some("calc.example.net/p/a"));
    // the parent's cell is untouched: P is not redefined, and its `a` still reads P/b
    assert_eq!(w.formulas["a"].0, "calc.example.net/p/b(x: x) * 2\n");
}

/// The same when `b` of the parent is a formula (10 as `5 + 5`) and not recorded.
#[test]
fn the_same_when_the_parents_b_is_a_formula() {
    let w = world_named(P, &Options { b_formula: Some("5 + 5"), ..DEFAULT });
    let s = define_sub(&w, S, &[b1010()], &w.env).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(body(&s, "a"), "calc.example.net/s/b(x: x) * 2\n");
}

/// Keys and order are the parent's; the methods are the parent's with the overrides and the rebuilt ones; the class is a
/// subclass of P by hash.
#[test]
fn keys_and_order_as_the_parent() {
    let (w, s) = sub(&[b1010()]);
    assert_eq!(s.descriptor.keys, w.class.keys);
    assert_eq!(s.descriptor.order, w.class.order);
    assert_eq!(s.descriptor.parent.as_deref(), Some(w.class.hash().as_str()));
    let names: BTreeSet<&str> = s.descriptor.methods.keys().map(String::as_str).collect();
    for m in w.class.methods.keys() {
        assert!(names.contains(m.as_str()), "{m} is still a method of S");
    }
    assert_eq!(names.len(), w.class.methods.len(), "nothing but the parent's methods: no super_ without a super call");
}

/// A method that reads two overridden methods is rebuilt with both replaced.
#[test]
fn a_method_reading_two_overridden_ones() {
    let (_, s) = sub(&[b1010(), ("m", "2", sig_x())]);
    assert_eq!(body(&s, "two"), "calc.example.net/s/b(x: x) + calc.example.net/s/m(x: x)\n");
    let mut i = inputs(&s, "two");
    i.sort();
    assert_eq!(i, ["calc.example.net/s/b", "calc.example.net/s/m"]);
    // overriding only one of the two replaces only that read
    let (_, s) = sub(&[("m", "2", sig_x())]);
    assert_eq!(body(&s, "two"), "calc.example.net/p/b(x: x) + calc.example.net/s/m(x: x)\n");
}

/// A method that reads nothing overridden keeps the parent's cell and hash; nothing else in S changes: no function is built
/// for it, and the flattened descriptor holds the parent's hash.
#[test]
fn a_method_reading_nothing_overridden_keeps_the_parents_hash() {
    let (w, s) = sub(&[b1010()]);
    for m in ["none", "st", "n", "v", "m", "dflt"] {
        assert!(!has(&s, m), "{m} is not rebuilt");
        assert_eq!(hash(&s, m), w.class.methods[m], "{m}: the parent's hash");
    }
    let built_names: BTreeSet<&str> = s.functions.iter().map(|b| b.method.as_str()).collect();
    // b (written) and the formulas that read b, directly or through a: a, two, c, forms, branch, sl? (sl reads v), nothing more
    assert_eq!(built_names, BTreeSet::from(["a", "b", "branch", "c", "forms", "two"]));
}

/// Chains: c reads a reads b, b overridden: c and a are both S's own, c reading S/a.
#[test]
fn a_chain_of_reads_is_rebuilt_in_turn() {
    let (w, s) = sub(&[b1010()]);
    assert_eq!(body(&s, "c"), "calc.example.net/s/a(x: x) + 1\n");
    assert_eq!(inputs(&s, "c"), ["calc.example.net/s/a"]);
    assert_eq!(built(&s, "c").from.as_deref(), Some("calc.example.net/p/c"));
    assert_ne!(hash(&s, "c"), w.formulas["c"].1);
    // each function comes after the ones it reads
    let pos = |m: &str| s.functions.iter().position(|b| b.method == m).unwrap();
    assert!(pos("b") < pos("a") && pos("a") < pos("c"));
}

/// Stored and a Python-like method have no body: a stored method is never rebuilt and S's own written method never is.
#[test]
fn stored_and_own_methods_are_never_rebuilt() {
    let (w, s) = sub(&[b1010()]);
    assert_eq!(built(&s, "b").from, None, "b is the author's own");
    assert_eq!(body(&s, "b"), "1010\n");
    assert_eq!(hash(&s, "st"), w.class.methods["st"]);
}

/// `rebuilt_from` (16.8): each rebuilt method to the parent's method whose body it has; none for the author's own, and
/// empty when nothing is rebuilt.
#[test]
fn rebuilt_from_names_the_parents_method() {
    let (_, s) = sub(&[b1010()]);
    let want: BTreeMap<String, String> = ["a", "branch", "c", "forms", "two"]
        .iter()
        .map(|m| (m.to_string(), format!("calc.example.net/p/{m}")))
        .collect();
    assert_eq!(s.rebuilt_from, want);
    let (_, none) = sub(&[("extra", "1", sig_x())]);
    assert!(none.rebuilt_from.is_empty());
}

// ---------------------------------------------------------------------------------------------
// super

/// `a = super.a() + 1` in S: the parent's a as S sees it is S/super_a (the parent's body with b replaced), S's a reads it.
#[test]
fn super_follows_the_override() {
    let (w, s) = sub(&[b1010(), ("a", "super.a() + 1", sig_x())]);
    assert_eq!(body(&s, "super_a"), "calc.example.net/s/b(x: x) * 2\n");
    assert_eq!(built(&s, "super_a").name, "calc.example.net/s/super_a");
    assert_eq!(built(&s, "super_a").from.as_deref(), Some("calc.example.net/p/a"));
    assert_eq!(body(&s, "a"), "calc.example.net/s/super_a(x: x) + 1\n");
    assert_eq!(inputs(&s, "a"), ["calc.example.net/s/super_a"]);
    assert_eq!(s.rebuilt_from["super_a"], "calc.example.net/p/a");
    assert!(!s.rebuilt_from.contains_key("a"), "S's own a is written, not rebuilt");
    // the copy is the body S/a would have had without the author's a: the same hash as the plain rebuild
    let plain = sub(&[b1010()]).1;
    assert_eq!(hash(&s, "super_a"), hash(&plain, "a"));
    assert_ne!(hash(&s, "a"), w.formulas["a"].1);
}

/// `super` on a stored method of the parent is the parent's cell, pinned by hash as today: no copy.
#[test]
fn super_on_a_stored_method_stays_the_parents_cell() {
    let (w, s) = sub(&[("b", "super.b() + 1000", sig_x())]);
    assert!(!has(&s, "super_b"));
    assert_eq!(body(&s, "b"), format!("calc.example.net/p/b@{}(x: x) + 1000\n", w.class.methods["b"]));
    // a is rebuilt over S/b as before
    assert_eq!(body(&s, "a"), "calc.example.net/s/b(x: x) * 2\n");
}

/// `super.a()` where the parent's a reads nothing S overrides: the parent's cell by hash, no `super_a`, the parent's a kept.
#[test]
fn super_on_a_formula_reading_nothing_overridden_keeps_the_parents_cell() {
    let (w, s) = sub(&[("m", "2", sig_x()), ("none", "super.none(n) + 1", sig_n())]);
    assert!(!has(&s, "super_none"));
    assert_eq!(body(&s, "none"), format!("calc.example.net/p/none@{}(n: n, x: x) + 1\n", w.class.methods["none"]));
    // and the parent's `a` (which reads b only) is untouched
    assert!(!has(&s, "a"));
    assert_eq!(hash(&s, "a"), w.class.methods["a"]);
}

/// Three levels: T of S of P, with `super` at both levels. T's `a = super.a() + 1` gets `super_a`, S's a as T sees it, and
/// `super_super_a`, P's a as T sees it; c (reads a) is T's own.
#[test]
fn three_levels_with_super_at_both() {
    let w = world();
    let s = define_sub(&w, S, &[b1010(), ("a", "super.a() + 1", sig_x())], &w.env).unwrap_or_else(|e| panic!("{e}"));
    // S becomes known: its functions and its class, by name
    let mut env = w.env.clone();
    for b in &s.functions {
        env.add_function(&b.name, &v(std::str::from_utf8(&b.definition.bytes).unwrap())).unwrap();
    }
    for (m, h) in &s.descriptor.methods {
        let _ = (m, h);
    }
    env.classes.insert(S, s.descriptor.clone());
    let ws =
        World { functions: BTreeMap::new(), env: env.clone(), class: s.descriptor.clone(), formulas: BTreeMap::new() };
    let t = define_sub_of(&ws, T, &[("b", "3000", sig_x()), ("a", "super.a() + 1", sig_x())], &env)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(body(&t, "super_super_a"), "calc.example.net/t/b(x: x) * 2\n", "P's a as T sees it");
    assert_eq!(body(&t, "super_a"), "calc.example.net/t/super_super_a(x: x) + 1\n", "S's a as T sees it");
    assert_eq!(body(&t, "a"), "calc.example.net/t/super_a(x: x) + 1\n");
    assert_eq!(built(&t, "super_super_a").from.as_deref(), Some("calc.example.net/p/a"));
    assert_eq!(built(&t, "super_a").from.as_deref(), Some("calc.example.net/s/a"));
    // c reads a, which T overrides: T's own
    assert_eq!(body(&t, "c"), "calc.example.net/t/a(x: x) + 1\n");
}

/// A subclass of S that overrides b and does not use super gets none of S's copies: `super_a` of S is not inherited, and T
/// makes no copy of its own.
#[test]
fn the_copies_are_not_inherited() {
    let w = world();
    let s = define_sub(&w, S, &[b1010(), ("a", "super.a() + 1", sig_x())], &w.env).unwrap();
    assert!(s.descriptor.methods.contains_key("super_a"), "S has its copy");
    let mut env = w.env.clone();
    for b in &s.functions {
        env.add_function(&b.name, &v(std::str::from_utf8(&b.definition.bytes).unwrap())).unwrap();
    }
    env.classes.insert(S, s.descriptor.clone());
    let ws =
        World { functions: BTreeMap::new(), env: env.clone(), class: s.descriptor.clone(), formulas: BTreeMap::new() };
    let t = define_sub_of(&ws, T, &[("m", "5", sig_x())], &env).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        t.descriptor.methods.keys().all(|m| !m.starts_with("super_")),
        "{:?}",
        t.descriptor.methods.keys().collect::<Vec<_>>()
    );
    // S's own a (a method of S, reading S/super_a) is inherited by T as S's cell: T did not rebuild it, it reads nothing T overrides
    assert_eq!(t.descriptor.methods["a"], s.descriptor.methods["a"]);
}

/// `define_sub` over a parent that is itself a World of a subclass (the name of the parent class is the world's).
fn define_sub_of(w: &World, class: &str, f: Written, env: &Env) -> Result<SubclassDefinition, DefineError> {
    define_sub(w, class, f, env)
}

/// T under S under P: S writes `a = super.a() + 1` and `b`; T overrides `b` ALONE. T/a is rebuilt from S/a and reads
/// `T/super_super_a` (P's a as T sees it), which define must make: T/super_super_a is made from P/a, T/a reads it, and there is
/// no T/super_a (`subclass/layer-super-three-levels.json` pins it). A bug of the first implementation: E_FORMULA_UNRESOLVED.
#[test]
fn a_subclass_overriding_b_alone_makes_super_super_a_and_not_super_a() {
    let w = world();
    let s = define_sub(&w, S, &[b1010(), ("a", "super.a() + 1", sig_x())], &w.env).unwrap_or_else(|e| panic!("{e}"));
    let mut env = w.env.clone();
    for b in &s.functions {
        env.add_function(&b.name, &v(std::str::from_utf8(&b.definition.bytes).unwrap())).unwrap();
    }
    env.classes.insert(S, s.descriptor.clone());
    let ws =
        World { functions: BTreeMap::new(), env: env.clone(), class: s.descriptor.clone(), formulas: BTreeMap::new() };
    let t = define_sub_of(&ws, T, &[("b", "3000", sig_x())], &env).unwrap_or_else(|e| panic!("{e}"));
    assert!(has(&t, "super_super_a"), "made from P/a");
    assert_eq!(built(&t, "super_super_a").from.as_deref(), Some("calc.example.net/p/a"));
    assert_eq!(body(&t, "super_super_a"), "calc.example.net/t/b(x: x) * 2\n");
    assert!(!has(&t, "super_a"), "T writes no super call of its own: no T/super_a");
    assert_eq!(body(&t, "a"), "calc.example.net/t/super_super_a(x: x) + 1\n");
    assert_eq!(built(&t, "a").from.as_deref(), Some("calc.example.net/s/a"));
}

// ---------------------------------------------------------------------------------------------
// What is and is not "the same object"

/// Reads of the own object written out (`P(x: x).m()`, the plain read `P/st(x: x)`) are treated as `this`.
#[test]
fn a_read_with_the_own_keys_written_out_is_this() {
    let (_, s) = sub(&[b1010(), ("m", "2", sig_x())]);
    assert_eq!(
        body(&s, "forms"),
        "calc.example.net/s/b(x: x) + calc.example.net/s/m(x: x) + calc.example.net/p/st(x: x)\n"
    );
}

/// A read of ANOTHER object's method is not replaced: a literal key, a key computed from the own key. Such a method keeps
/// the parent's cell and hash.
#[test]
fn a_read_of_another_objects_method_is_not_replaced() {
    let (w, s) = sub(&[b1010()]);
    for m in ["other", "other2"] {
        assert!(!has(&s, m), "{m} reads another object");
        assert_eq!(hash(&s, m), w.class.methods[m], "{m}");
    }
}

/// Reads through slices of the own object's method with further arguments, defaults, ifs and lets are replaced exactly where
/// they read the overridden method, and print and parse back to the same hash.
#[test]
fn slices_defaults_ifs_and_lets() {
    // v overridden: sl (a slice over v with the open n), dflt (n only; d takes its default), branch (a let and an if)
    let v_over = ("v", "n + 1", sig_v());
    let (w, s) = sub(std::slice::from_ref(&v_over));
    assert_eq!(
        body(&s, "sl"),
        "sum(calc.example.net/s/v(d: date_of(asof()), n: *, x: x))\n",
        "a slice with a further argument"
    );
    assert_eq!(
        body(&s, "dflt"),
        "calc.example.net/s/v(d: date_of(asof()), n: n, x: x)\n",
        "the default stays in the body"
    );
    assert!(body(&s, "branch").contains("calc.example.net/s/v(d: date_of(asof()), n: n, x: x)"));
    assert!(body(&s, "branch").contains("calc.example.net/p/b(x: x)"), "b is not overridden: still P's");
    // print and parse back: every rebuilt body, defined again as the S method of that name, has the same hash
    let draft = draft_of(&w, std::slice::from_ref(&v_over));
    let _ = draft;
    for b in &s.functions {
        if b.from.is_none() {
            continue;
        }
        let m = b.method.as_str();
        let signature = v(&String::from_utf8(
            datumesh_core::json::parse(&b.definition.bytes).unwrap().get("signature").unwrap().to_jcs(),
        )
        .unwrap());
        let d = draft_of(&w, &[v_over.clone(), (m, "0", signature.clone())]);
        let again = define_method_in_draft(
            S,
            &d,
            &format!("{S}/{m}"),
            b.definition.descriptor.body.trim_end(),
            &signature,
            &w.env,
            AT,
        )
        .unwrap_or_else(|e| panic!("{m}: {e}"));
        assert_eq!(again.fn_hash, b.definition.fn_hash, "{m}: print and parse back");
        assert_eq!(again.descriptor.body, b.definition.descriptor.body, "{m}");
    }
}

// ---------------------------------------------------------------------------------------------
// Refusals

/// Methods that come to read each other in a circle through the replacement: S's `b` reads `a`, the parent's `a` reads `b`.
/// `E_CLASS_METHOD`, naming the methods.
#[test]
fn a_circle_is_refused_at_define() {
    let w = world();
    let e = define_sub(&w, S, &[("b", "this.a() + 1", sig_x())], &w.env).expect_err("refused");
    assert_eq!(e.code(), "E_CLASS_METHOD", "{e}");
    let named = words(&e.to_string());
    assert!(named.contains("a") && named.contains("b"), "the circle's methods are named: {e}");
}

/// A name beginning `super_` is reserved: `E_CLASS_MEMBER` for a class as its author writes it.
#[test]
fn a_reserved_name_is_refused() {
    let w = world();
    for name in ["super_a", "super_x", "super_super_a"] {
        let e = define_sub(&w, S, &[(name, "1", sig_x())], &w.env).expect_err("refused");
        assert_eq!(e.code(), "E_CLASS_MEMBER", "{name}: {e}");
    }
    // names that merely contain the prefix are fine
    assert!(define_sub(&w, S, &[("supers", "1", sig_x())], &w.env).is_ok());
}

/// A final parent: a rebuilt method counts as an override. `b` open and `a` not: `E_CLASS_FINAL`, naming `a` and what it
/// reads. With both open it defines; with neither (b not overridden) nothing is rebuilt and it defines.
#[test]
fn a_final_parent_refuses_a_rebuilt_method_that_is_not_open() {
    let w = world_named(P, &Options { final_open: Some(&["b"]), ..DEFAULT });
    let e = define_sub(&w, S, &[b1010()], &w.env).expect_err("refused");
    assert_eq!(e.code(), "E_CLASS_FINAL", "{e}");
    let named = words(&e.to_string());
    assert!(named.contains("a") && named.contains("b"), "{e}");
    let w = world_named(P, &Options { final_open: Some(&["a", "b", "branch", "c", "forms", "two"]), ..DEFAULT });
    assert!(define_sub(&w, S, &[b1010()], &w.env).is_ok());
    let w = world_named(P, &Options { final_open: Some(&["m"]), ..DEFAULT });
    assert!(define_sub(&w, S, &[("m", "2", sig_x())], &w.env).is_err(), "two reads m: not open");
}

// ---------------------------------------------------------------------------------------------
// When

/// Defining S twice gives the same hashes. A changed parent reaches S only when S is defined against it again: S defined
/// against the old P still has the old hashes (its descriptor names P by hash); against the new P its `a` differs.
#[test]
fn define_twice_and_a_changed_parent() {
    let (w, s1) = sub(&[b1010()]);
    let s2 = define_sub(&w, S, &[b1010()], &w.env).unwrap();
    assert_eq!(s1.descriptor.hash(), s2.descriptor.hash());
    for b in &s1.functions {
        assert_eq!(built(&s2, &b.method).definition.fn_hash, b.definition.fn_hash, "{}", b.method);
    }
    let w2 = world_named(P, &Options { a: "this.b() * 3", ..DEFAULT });
    let s3 = define_sub(&w2, S, &[b1010()], &w2.env).unwrap();
    assert_eq!(body(&s3, "a"), "calc.example.net/s/b(x: x) * 3\n");
    assert_ne!(s3.descriptor.hash(), s1.descriptor.hash());
    assert_eq!(s3.descriptor.parent.as_deref(), Some(w2.class.hash().as_str()));
    assert_eq!(s1.descriptor.parent.as_deref(), Some(w.class.hash().as_str()), "the old S still names the old P");
    assert_eq!(body(&s1, "a"), "calc.example.net/s/b(x: x) * 2\n");
}

/// A subclass without an override of a read method changes no hash: S adds a method and overrides `st` (read by nothing but
/// `forms`' plain read... so use `extra` only): the flattened methods are the parent's plus the new one, all parent hashes
/// equal to the pinned ones.
#[test]
fn a_class_without_an_override_of_a_read_method_changes_no_hash() {
    let (w, s) = sub(&[("extra", "1", sig_x())]);
    assert!(s.functions.iter().all(|b| b.from.is_none()), "nothing rebuilt");
    for (m, h) in &w.class.methods {
        assert_eq!(&s.descriptor.methods[m], h, "{m}");
    }
    assert!(!PINNED.is_empty(), "PINNED is empty: fill it from the_parent_worlds_hashes_are_pinned");
    for (m, want) in PINNED {
        assert_eq!(s.descriptor.methods[*m], *want, "{m}: pinned");
    }
}

// ---------------------------------------------------------------------------------------------
// A list of pairs

/// Two pairs in one call (P to S1 and P2 to S2) give what two calls give; a rebuilt method of one is not seen in the other.
#[test]
fn a_list_of_pairs_equals_the_pairs_one_by_one() {
    let w = world();
    let w2 = world_named("calc.example.net/p2", &DEFAULT);
    let mut env = w.env.clone();
    for (n, d) in &w2.functions {
        env.add_function(n, d).unwrap();
    }
    env.classes.insert("calc.example.net/p2", w2.class.clone());
    let (d1, d2) = (draft_of(&w, &[b1010()]), draft_of(&w2, &[b1010()]));
    let (f1, f2) = (own(&[b1010()]), own(&[b1010()]));
    let both = define_subclasses(
        &[
            SubclassSpec { class: "calc.example.net/s1", draft: &d1, formulas: &f1 },
            SubclassSpec { class: "calc.example.net/s2", draft: &d2, formulas: &f2 },
        ],
        &env,
        AT,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(both.len(), 2);
    let one = define_sub(&w, "calc.example.net/s1", &[b1010()], &env).unwrap();
    let two = define_sub(&w2, "calc.example.net/s2", &[b1010()], &env).unwrap();
    assert_eq!(both[0].descriptor.hash(), one.descriptor.hash());
    assert_eq!(both[1].descriptor.hash(), two.descriptor.hash());
    assert_eq!(body(&both[0], "a"), "calc.example.net/s1/b(x: x) * 2\n");
    assert_eq!(body(&both[1], "a"), "calc.example.net/s2/b(x: x) * 2\n");
    assert_eq!(both[1].rebuilt_from["a"], "calc.example.net/p2/a");
}

// ---------------------------------------------------------------------------------------------
// A recursive method

/// The parent's recursive method, written with its full name: `fact(n) = if n <= 1 then this.b() else n *
/// P/fact(x: x, n: n - 1)`. With `b` overridden, S's rebuilt `fact` reads S/b and itself (S/fact): a self-read is not the
/// refused circle. Nothing overridden: no function is built and the hash is the parent's. (Today a method that reads itself
/// cannot be defined, so the parent world of this test is made with the unreleased allowance the class layer adds; see the
/// report.)
#[test]
fn a_recursive_method_is_rebuilt_reading_itself() {
    let fact_sig = sig(&[ARG_N], &["x", "n"]);
    let src = format!("if n <= 1 then this.b() else n * {P}/fact(x: x, n: n - 1)");
    let mut w = world();
    // add `fact` to the parent: defined as a method of P (a self-read)
    let draft = ClassDraft::from_value(&Value::Object(vec![
        ("keys".into(), v(r#"{"x": {"key_normalisation": "none", "type": "string"}}"#)),
        ("order".into(), v(r#"["x"]"#)),
        ("methods".into(), Value::Object(vec![("b".into(), sig_x()), ("fact".into(), fact_sig.clone())])),
    ]))
    .unwrap();
    let d = define_method_in_draft(P, &draft, &format!("{P}/fact"), &src, &fact_sig, &w.env, AT)
        .unwrap_or_else(|e| panic!("a parent method that reads itself: {e}"));
    let fd = v(std::str::from_utf8(&d.bytes).unwrap());
    w.env.add_function(&format!("{P}/fact"), &fd).unwrap();
    let mut ms: Vec<(String, String)> = w.class.methods.iter().map(|(k, h)| (k.clone(), h.clone())).collect();
    ms.push(("fact".into(), d.fn_hash.clone()));
    let ms: Vec<String> = ms.iter().map(|(k, h)| format!("\"{k}\": \"{h}\"")).collect();
    w.class = ClassDescriptor::from_value(&v(&format!(
        r#"{{"keys": {{"x": {{"key_normalisation": "none", "type": "string"}}}}, "methods": {{{}}}, "order": ["x"], {}}}"#,
        ms.join(", "),
        steward("calc.example.net")
    )))
    .unwrap();
    w.env.classes.insert(P, w.class.clone());
    // b overridden: fact is S's own, reading S/b and S/fact
    let s = define_sub(&w, S, &[b1010()], &w.env).unwrap_or_else(|e| panic!("{e}"));
    let body = body(&s, "fact");
    assert!(
        body.contains("calc.example.net/s/b(x: x)") && body.contains("calc.example.net/s/fact(n: n - 1, x: x)"),
        "{body}"
    );
    assert!(!body.contains("calc.example.net/p/"), "{body}");
    let mut i = inputs(&s, "fact");
    i.sort();
    assert_eq!(i, ["calc.example.net/s/b", "calc.example.net/s/fact"]);
    assert_ne!(hash(&s, "fact"), d.fn_hash);
    assert_eq!(s.rebuilt_from["fact"], format!("{P}/fact"));
    // nothing overridden that it reads: it stays the parent's
    let s0 = define_sub(&w, S, &[("extra", "1", sig_x())], &w.env).unwrap();
    assert!(!has(&s0, "fact"));
    assert_eq!(hash(&s0, "fact"), d.fn_hash);
}
