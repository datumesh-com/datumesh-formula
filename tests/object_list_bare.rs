//! `definition::object_list` of a name that is no class: a host alone (`calc.example.net`) or a function straight under a host
//! (`calc.example.net/f`, no class of that name) has no list: `Ok(None)`, never an error (a fault CI found: `E_CANON_NAME`
//! came back, so a slice of a computed function with no `extent` was not refused as `E_FORMULA_UNBOUNDED`).

use datumesh_core::json;
use datumesh_formula::definition::object_list;
use datumesh_formula::{Env, Signature};

const AT: &str = "2026-06-01T00:00:00.000000Z";

fn env() -> Env {
    let sig = json::parse(br#"{"args": {"x": {"type": "string", "valid": false}}, "order": ["x"], "returns": {"type": "number", "unit": "1"}}"#)
        .unwrap();
    let mut env = Env::new("calc.example.net/none", Signature::from_value(&sig).unwrap());
    let f = json::parse(
        br#"{"code": {"body": "1\n", "lang": "formula"}, "inputs": [], "signature": {"args": {"x": {"type": "string", "valid": false}}, "order": ["x"], "returns": {"type": "number", "unit": "1"}}}"#,
    )
    .unwrap();
    env.add_function("calc.example.net/f", &f).unwrap();
    env
}

#[test]
fn a_bare_host_or_a_function_under_a_host_has_no_list() {
    let env = env();
    for name in ["calc.example.net", "calc.example.net/f", "calc.example.net/nope", "nohost"] {
        let r = object_list(name, &env, AT).unwrap_or_else(|e| panic!("{name}: an error, not None: {e}"));
        assert!(r.is_none(), "{name}");
    }
}
