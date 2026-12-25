//! An object as a value through the engine on a store (SPEC 16.3 "An object as a value"; question 9), as
//! `links_engine.rs` runs the links: `count(filter(row_customer(company: company, row: *), c -> c = this))` written as
//! a method of the class `cp` (keys `company`, `name`), over rows whose link holds the key encoding of an object whose
//! name has quotation marks in it (doubled in the encoding, 16.5). The answer is the count, its receipt verifies at
//! `recomputed` with a fresh engine, and where the class is not bound at evaluation the answer is an error, never a
//! count of 0.
//!
//! Needs PostgreSQL (`DATABASE_URL`; the wrapper starts one unless `NOPG=1`). Names are provisional.
#![cfg(feature = "engine")]

mod common;
#[path = "common/pg.rs"]
mod pg;

use std::collections::BTreeMap;

use datumesh_core::json;
use datumesh_core::{verify, Level};
use datumesh_engine::Answer;
use datumesh_formula::definition::{define_class, define_method, publish, publish_class, Definition};
use pg::{cell_ref, receipt, text, Mesh};

const HOST: &str = "books.example.org";
const CP: &str = "books.example.org/cp";
const T0: &str = "2026-01-01T00:00:00.000000Z";
const TX: &str = "2026-02-01T00:00:00.000000Z";
const ASOF: &str = "2026-06-01T00:00:00.000000Z";
const QUOTED: &str = r#"Fennimore "Quick Cuts" Barbers"#;
const SRC: &str = "count(filter(books.example.org/row_customer(company: company, row: *), c -> c = this))";
const HITS: &str = "calc.example.net/hits";

const HITS_SIG: &str = r#"{"args": {"company": {"type": "string", "valid": false}, "name": {"type": "string", "valid": false}}, "order": ["company", "name"], "returns": {"type": "number", "unit": "count"}}"#;
const ROW_SIG: &str = r#"{"args": {"company": {"type": "string", "valid": false}, "row": {"type": "string", "valid": false}}, "order": ["company", "row"], "returns": {"type": "string", "classes": ["books.example.org/cp"]}}"#;
const CLASS: &str = r#"{"keys": {"company": {"key_normalisation": "none", "type": "string"}, "name": {"key_normalisation": "none", "type": "string"}}, "methods": {}, "order": ["company", "name"], "steward": {"namespace": "books.example.org", "process": "https://books.example.org/classes/change"}}"#;

fn enc(name: &str) -> String {
    format!(r#"{CP}(company:"acme",name:"{}")"#, name.replace('"', "\"\""))
}

/// A mesh with the stored link `row_customer` and its rows: r1 and r2 name the quoted customer, r3 another.
fn mesh(with_class: bool) -> Mesh {
    let m = Mesh::new(&["calc.example.net", HOST]);
    m.stored("books.example.org/row_customer", ROW_SIG, T0);
    for (row, name) in [("r1", QUOTED), ("r2", QUOTED), ("r3", "Other")] {
        m.record(
            "books.example.org/row_customer",
            &[("company", text("acme")), ("row", text(row))],
            text(&enc(name)),
            TX,
            TX,
        );
    }
    if with_class {
        let store = &*m.store;
        let def = define_class(CP, CLASS.as_bytes(), HOST, store, T0).unwrap_or_else(|e| panic!("{e}"));
        publish_class(store, &def, T0).unwrap();
    }
    m
}

fn define_hits(m: &Mesh) -> Definition {
    let sig = json::parse(HITS_SIG.as_bytes()).unwrap();
    let d = define_method(CP, HITS, SRC, &sig, &BTreeMap::new(), &*m.store, T0)
        .unwrap_or_else(|e| panic!("define the method: {e}"));
    publish(&*m.store, &d, T0).unwrap();
    d
}

fn hits_cell(name: &str) -> datumesh_core::CellRef {
    cell_ref(HITS, &[("company", text("acme")), ("name", text(name))])
}

fn recomputes(m: &Mesh, bytes: &[u8]) {
    let (fresh, _rt) = m.engine();
    let r = verify(bytes, &m.keys, Some(&fresh), None);
    assert_eq!(r.level, Some(Level::Recomputed), "{:?}", r.error());
    assert_eq!(r.code, None);
}

#[test]
fn a_name_with_quotation_marks_is_found_and_the_receipt_recomputes() {
    let m = mesh(true);
    define_hits(&m);
    let (engine, _rt) = m.engine();
    let (bytes, r) = receipt(engine.get(&hits_cell(QUOTED), Some(ASOF)));
    assert_eq!(r.value().lexical(), "2");
    // The slice of the links is read: one input entry.
    assert_eq!(r.inputs().len(), 1, "{:?}", r.inputs());
    recomputes(&m, &bytes);
    // Another object: the one row that names it.
    let (bytes, r) = receipt(engine.get(&hits_cell("Other"), Some(ASOF)));
    assert_eq!(r.value().lexical(), "1");
    recomputes(&m, &bytes);
    // An object nothing names: 0, a real answer.
    let (_, r) = receipt(engine.get(&hits_cell("Nobody"), Some(ASOF)));
    assert_eq!(r.value().lexical(), "0");
}

#[test]
fn where_the_class_is_not_bound_at_evaluation_the_answer_is_an_error_not_0() {
    let defined = mesh(true);
    let d = define_hits(&defined);
    // The same function bound in a store that has the rows and no class `cp`.
    let m = mesh(false);
    m.bind(HITS, &d.bytes, T0);
    let (engine, _rt) = m.engine();
    match engine.get(&hits_cell(QUOTED), Some(ASOF)) {
        Ok(Answer::Receipt(bytes)) => {
            let r = datumesh_core::Receipt::from_json(&bytes).unwrap();
            panic!("answered {} with the class not bound", r.value().lexical());
        }
        Ok(_) | Err(_) => {}
    }
}
