//! Loading the vendored spec vectors (`spec-vectors/`: every vector of datumesh-spec at `39d6849`, the
//! spec-0.6.2 branch, 1870 of them; later revisions as the counts in `classes_methods.rs` say, and since the units round
//! the 307 vectors of spec-0.7.3's units, integer, year and month round, without the X round's decimal samples).
#![allow(dead_code)]

pub mod check;
pub mod classes;
pub mod generate;
pub mod round;
pub mod union;

use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};

/// The vendored vector directory.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("spec-vectors")
}

/// Every vector file under `spec-vectors/` whose `kind` is `kind`, sorted by path.
pub fn vectors_of_kind(kind: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let mut stack = vec![root()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "json") {
                let bytes = std::fs::read(&path).unwrap();
                let v = json::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
                if v.get("kind").and_then(|k| k.as_str()) == Some(kind) {
                    let rel = path.strip_prefix(root()).unwrap().display().to_string();
                    out.push((rel, v));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The elements of a JSON array.
pub fn array(v: &Value) -> &[Value] {
    match v {
        Value::Array(a) => a,
        _ => panic!("not an array: {v:?}"),
    }
}

/// A JSON integer.
pub fn integer(v: &Value) -> u64 {
    v.as_number_text().and_then(|t| t.parse().ok()).unwrap_or_else(|| panic!("not an integer: {v:?}"))
}

/// A JSON string member.
pub fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// A JSON boolean member.
pub fn boolean(v: &Value, key: &str) -> Option<bool> {
    match v.get(key) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// A vector by its path under `spec-vectors/`.
pub fn vector(rel: &str) -> Value {
    json::parse(&std::fs::read(root().join(rel)).unwrap()).unwrap()
}

/// The environment of the formula vectors (`formula/add`): the function `calc.example.net/f`
/// with the shared signature, and no other functions.
pub fn formula_env() -> datumesh_formula::Env {
    datumesh_formula::Env::from_value(vector("formula/add.json").get("env").unwrap()).unwrap()
}

/// Whether a vector (by its path under `spec-vectors/`) is one of the class vectors of spec-0.5.0:
/// `formula/class-*`, `formula-eval/class-*`, `call/class-*` and the `invalid/` vectors named
/// `formula-class-*`, `formula-eval-class-*` and `call-class-*`. Every other `formula`,
/// `formula-eval` and `call` vector is one of spec-0.4.2's and keeps its result.
pub fn is_class_vector(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with("class-")
        || name.starts_with("formula-class-")
        || name.starts_with("formula-eval-class-")
        || name.starts_with("call-class-")
}

/// The vectors of `kind` that are not class vectors (the vectors of spec-0.4.2), nor the units round's (spec-0.7.3,
/// `units_round.rs`'s).
pub fn old_vectors_of_kind(kind: &str) -> Vec<(String, Value)> {
    vectors_of_kind(kind).into_iter().filter(|(p, v)| !is_class_vector(p) && !is_units_round_vector(v)).collect()
}

/// A vector of the units, integer, year and month round (spec-0.7.3; CONTRACT-units-year-integer.md).
pub fn is_units_round_vector(v: &Value) -> bool {
    v.get("description").and_then(|d| d.as_str()).is_some_and(|d| d.starts_with("spec-0.7.3: "))
}

/// The units round's vectors of `kind`.
pub fn units_round_vectors(kind: &str) -> Vec<(String, Value)> {
    vectors_of_kind(kind).into_iter().filter(|(_, v)| is_units_round_vector(v)).collect()
}

/// The local vectors (`tests/vectors-local/`, written by `tools/gen_class_vectors.py`): `formula-eval`
/// vectors of the shape of the spec's, whose expected results are the reference tool's.
pub fn local_vectors() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-local");
    let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| {
            let v = json::parse(&std::fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
            (format!("tests/vectors-local/{}", p.file_name().unwrap().to_string_lossy()), v)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The cell id and `tx` of a stored receipt, a value or (since spec-0.7.0) a withdrawal.
pub fn cell_id_and_tx(r: &Value) -> (String, String) {
    if r.get("withdrawn").is_some() {
        let w = datumesh_core::Withdrawal::from_json(&r.to_jcs()).unwrap();
        (w.cell().id(), w.tx().to_string())
    } else {
        let p = datumesh_core::Receipt::from_json(&r.to_jcs()).unwrap();
        (p.cell().id(), p.tx().to_string())
    }
}
