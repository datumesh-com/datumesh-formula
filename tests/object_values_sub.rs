//! `this` as a value in a method rebuilt for a subclass (SPEC 16.3 "An object as a value": "`this` as a value is an
//! object of the class the formula is written in, also in a method rebuilt for a subclass"; "An override reaches the
//! parent's formulas"). A parent `P` has a stored `b` and a formula `tag` that returns `this` and reads `b`. A subclass
//! `S` overrides `b`, so `tag` is rebuilt as `S/tag` reading `S/b`; the object it returns is still `P`'s, the class it
//! was written in, not `S`'s. Today `this` as a value is `E_FORMULA_METHOD`, so the parent's own definition fails.
//!
//! The world is a small copy of `late_binding.rs`'s. Names are provisional.

mod common;

use datumesh_core::json::{self, Value};
use datumesh_core::{sha256_hex, ClassDescriptor};
use datumesh_formula::definition::{define_method_in_draft, define_subclasses, ClassDraft, SubclassSpec};
use datumesh_formula::{Env, Signature};

const P: &str = "calc.example.net/p";
const S: &str = "calc.example.net/s";
const AT: &str = "2026-06-01T00:00:00.000000Z";

fn v(text: &str) -> Value {
    json::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{text}: {e:?}"))
}

fn sig(returns: &str) -> Value {
    v(&format!(r#"{{"args": {{"x": {{"type": "string", "valid": false}}}}, "order": ["x"], "returns": {returns}}}"#))
}

const NUM: &str = r#"{"type": "number", "unit": "1"}"#;

fn tag_returns() -> String {
    format!(r#"{{"type": "string", "classes": ["{P}"]}}"#)
}

const KEYS: &str = r#"{"x": {"key_normalisation": "none", "type": "string"}}"#;

#[test]
fn this_as_a_value_in_a_rebuilt_method_names_the_class_it_was_written_in() {
    let (b_sig, tag_sig) = (sig(NUM), sig(&tag_returns()));
    let draft = ClassDraft::from_value(&v(&format!(
        r#"{{"keys": {KEYS}, "order": ["x"], "methods": {{"b": {}, "tag": {}}}}}"#,
        String::from_utf8(b_sig.to_jcs()).unwrap(),
        String::from_utf8(tag_sig.to_jcs()).unwrap()
    )))
    .unwrap_or_else(|e| panic!("{e}"));
    let none = Env::new("calc.example.net/none", Signature::from_value(&b_sig).unwrap());
    let b = v(&format!(
        r#"{{"code": {{"body": "", "lang": "stored"}}, "inputs": [], "signature": {}}}"#,
        String::from_utf8(b_sig.to_jcs()).unwrap()
    ));
    let tag = define_method_in_draft(
        P,
        &draft,
        "calc.example.net/p/tag",
        "if this.b() > 0 then this else this",
        &tag_sig,
        &none,
        AT,
    )
    .unwrap_or_else(|e| panic!("the parent's own tag: {e}"));
    let tag_desc = v(std::str::from_utf8(&tag.bytes).unwrap());
    let hash = |d: &Value| sha256_hex(&d.to_jcs());
    let class = ClassDescriptor::from_value(&v(&format!(
        r#"{{"keys": {KEYS}, "methods": {{"b": "{}", "tag": "{}"}}, "order": ["x"], "steward": {{"namespace": "calc.example.net", "process": "https://calc.example.net/classes/change"}}}}"#,
        hash(&b),
        hash(&tag_desc)
    )))
    .unwrap_or_else(|e| panic!("{e}"));
    let mut env = Env::new("calc.example.net/none", Signature::from_value(&b_sig).unwrap());
    env.add_function("calc.example.net/p/b", &b).unwrap();
    env.add_function("calc.example.net/p/tag", &tag_desc).unwrap();
    env.classes.insert(P, class.clone());
    // The parent's body holds the object of P.
    assert!(tag.descriptor.body.contains("calc.example.net/p("), "{}", tag.descriptor.body);

    // S overrides b (as a formula with no read), so `tag` is rebuilt.
    let sdraft = ClassDraft::from_value(&v(&format!(
        r#"{{"keys": {KEYS}, "order": ["x"], "parent": "{}", "methods": {{"b": {}}}}}"#,
        class.hash(),
        String::from_utf8(b_sig.to_jcs()).unwrap()
    )))
    .unwrap_or_else(|e| panic!("{e}"));
    let formulas = vec![("b".to_string(), "1010".to_string(), b_sig.clone())];
    let spec = SubclassSpec { class: S, draft: &sdraft, formulas: &formulas };
    let done = define_subclasses(&[spec], &env, AT).unwrap_or_else(|e| panic!("{e}"));
    let rebuilt = done[0].functions.iter().find(|f| f.method == "tag").expect("tag is rebuilt for S");
    assert_eq!(rebuilt.name, "calc.example.net/s/tag");
    let body = &rebuilt.definition.descriptor.body;
    assert!(body.contains("calc.example.net/s/b(x: x)"), "it reads S's b: {body}");
    assert!(body.contains("calc.example.net/p("), "the object is P's, the class it was written in: {body}");
    assert!(!body.contains("calc.example.net/s(x"), "not S's: {body}");
    assert_ne!(rebuilt.definition.fn_hash, tag.fn_hash);
}
