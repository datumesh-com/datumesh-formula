//! `group` and `follow` through the engine with the formula runtime on PostgreSQL (feature `engine`), as
//! `brief.rs` runs the older built-ins: the same worlds as `group.rs` and `follow.rs` (`links_world`) recorded as
//! signed receipts of a store, the answers and their receipts (value, the slice entries of `inputs`, the
//! manifests), a receipt checked from scratch by a fresh engine (`verify` at `recomputed`), a document's date
//! corrected between two reads, a member without a partner answered `not_covered` with `E_FORMULA_ABSENT`, and
//! what-if on one date.
//!
//! Needs PostgreSQL (`DATABASE_URL`; the wrapper starts one unless `NOPG=1`).
#![cfg(feature = "engine")]

mod common;
#[path = "links_world/mod.rs"]
mod links_world;
#[path = "common/pg.rs"]
mod pg;

use std::collections::{BTreeSet, HashMap};

use datumesh_core::json::Value;
use datumesh_core::{verify, ErrorCode, Fault, Level, Manifest, Receipt, Resolver, Scalar, Type};
use datumesh_engine::{Answer, Engine, Overrides};
use datumesh_formula::definition::{define_class, publish_class};
use datumesh_formula::memory::receipt_hash;
use datumesh_store::Store;
use links_world::*;
use pg::{cell_ref, date, num, receipt, text, Mesh};

/// A mesh holding a world: its functions and classes bound from `T0`, its receipts recorded and signed by the
/// host of each function (`TX` and later), and the memory receipts' hashes mapped to the signed ones.
struct Loaded {
    m: Mesh,
    hashes: HashMap<String, String>,
}

fn scalar(ty: &str, v: &Value) -> Scalar {
    if ty == "boolean" {
        return Scalar::Boolean(matches!(v, Value::Bool(true)));
    }
    Scalar::from_lexical(Type::from_name(ty).unwrap(), v.as_str().unwrap()).unwrap()
}

fn load(w: &W) -> Loaded {
    let m = Mesh::new(&["calc.example.net", HOST]);
    let store = &*m.store;
    let methods: BTreeSet<String> = w.classes.keys().map(|c| format!("{c}/label")).collect();
    for (name, d) in &w.funcs {
        if methods.contains(name) {
            store.put_descriptor(&d.to_jcs()).unwrap();
        } else {
            m.bind(name, &d.to_jcs(), T0);
        }
    }
    for (name, d) in &w.classes {
        let def = define_class(name, &d.to_jcs(), HOST, store, T0).unwrap_or_else(|e| panic!("{name}: {e}"));
        publish_class(store, &def, T0).unwrap();
    }
    let mut hashes = HashMap::new();
    for r in &w.receipts {
        let c = r.get("cell").unwrap();
        let name = format!(
            "{}/{}",
            c.get("ns").and_then(Value::as_str).unwrap(),
            c.get("fn").and_then(Value::as_str).unwrap()
        );
        let args: Vec<(String, Scalar)> = c
            .get("args")
            .unwrap()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, a)| (k.clone(), scalar(a.get("type").and_then(Value::as_str).unwrap(), a.get("value").unwrap())))
            .collect();
        let args: Vec<(&str, Scalar)> = args.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let ty = r.get("type").and_then(Value::as_str).unwrap();
        let tx = r.get("tx").and_then(Value::as_str).unwrap();
        let h = m.record(&name, &args, scalar(ty, r.get("value").unwrap()), tx, tx);
        hashes.insert(receipt_hash(r), h);
    }
    Loaded { m, hashes }
}

impl Loaded {
    fn entry(&self, w: &W, name: &str, pattern: &[(&str, Option<(&str, &str)>)], asof: &str) -> String {
        w.slice_entry_with(name, pattern, asof, &|h| self.hashes[h].clone())
    }
}

/// The receipt verifies at recomputed with a fresh engine as the resolver (no memo, nothing evaluated before).
fn recomputes(l: &Loaded, bytes: &[u8]) {
    let (fresh, _rt) = l.m.engine();
    let r = verify(bytes, &l.m.keys, Some(&fresh), None);
    assert_eq!(r.level, Some(Level::Recomputed), "{:?}", r.error());
    assert_eq!(r.code, None);
}

fn manifest_sizes(l: &Loaded, r: &Receipt) -> Vec<usize> {
    r.inputs()
        .iter()
        .map(|entry| {
            assert!(entry.starts_with("slice:"), "{entry}");
            let bytes = l.m.store.manifest(entry).expect("the manifest of a slice entry is stored");
            let man = Manifest::from_json(&bytes).unwrap();
            assert_eq!(&man.entry(), entry);
            man.members().len()
        })
        .collect()
}

fn engine_of(l: &Loaded) -> Engine {
    l.m.engine().0
}

// ---------------------------------------------------------------------------------------------
// group

#[test]
fn a_sum_by_day_through_the_engine() {
    let w = rows_world();
    let l = load(&w);
    let src = "at(group(books.example.org/amount(row: *), books.example.org/day(row: *), sum), day)";
    l.m.define("calc.example.net/day_total", src, &sig(&[("day", KEY_D)], EUR), T0);
    let engine = engine_of(&l);
    let want = sorted(vec![
        l.entry(&w, "books.example.org/amount", &[("row", None)], ASOF),
        l.entry(&w, "books.example.org/day", &[("row", None)], ASOF),
    ]);
    for (d, v) in [("2025-01-01", "60"), ("2025-01-02", "40"), ("2025-01-03", "12")] {
        let (bytes, r) = receipt(engine.get(&cell_ref("calc.example.net/day_total", &[("day", date(d))]), Some(ASOF)));
        assert_eq!(r.value().lexical(), v, "{d}");
        // Exactly the two slices read, as entries in ascending order.
        assert_eq!(r.inputs(), &want[..], "{d}");
        assert_eq!(manifest_sizes(&l, &r), vec![6, 6]);
        recomputes(&l, &bytes);
    }
    // A day with no row has no group: not covered, with the fault.
    let a = engine.get(&cell_ref("calc.example.net/day_total", &[("day", date("2025-01-04"))]), Some(ASOF)).unwrap();
    assert_eq!(a, Answer::NotCovered { fault: Some(Fault::Absent) });
}

#[test]
fn a_member_without_a_partner_is_not_covered_with_absent_and_otherwise_catches_it() {
    let w = rows_world();
    let l = load(&w);
    let g = "group(books.example.org/amount(row: *), books.example.org/day_partial(row: *), sum)";
    l.m.define("calc.example.net/bad", &format!("sum({g})"), &sig(&[], EUR), T0);
    l.m.define("calc.example.net/caught", &format!("otherwise(sum({g}), 0 EUR)"), &sig(&[], EUR), T0);
    let engine = engine_of(&l);
    assert_eq!(
        engine.get(&cell_ref("calc.example.net/bad", &[]), Some(ASOF)).unwrap(),
        Answer::NotCovered { fault: Some(Fault::Absent) }
    );
    let (bytes, r) = receipt(engine.get(&cell_ref("calc.example.net/caught", &[]), Some(ASOF)));
    assert_eq!(r.value().lexical(), "0");
    // Both slices were read before the join failed: both are entries.
    assert_eq!(r.inputs().len(), 2);
    recomputes(&l, &bytes);
}

#[test]
fn the_lowest_balance_of_the_year_through_the_engine() {
    let rows = made_up_rows(0x5eed_0011);
    let w = books_world(&rows);
    let l = load(&w);
    l.m.define("calc.example.net/low", LOW_BODY, &sig(&LOW_ARGS, EUR), T0);
    let engine = engine_of(&l);
    let mut checked = 0;
    for account in ["A", "B", "C"] {
        for (from, to) in [("2025-01-01", "2025-12-31"), ("2025-04-01", "2025-08-31"), ("2024-01-01", "2024-12-31")] {
            let (want, _) = lowest(&rows, account, from, to);
            let c =
                cell_ref("calc.example.net/low", &[("account", text(account)), ("from", date(from)), ("to", date(to))]);
            let (bytes, r) = receipt(engine.get(&c, Some(ASOF)));
            assert_eq!(r.value().lexical(), cents(want), "{account} {from}..{to}");
            if checked == 0 {
                // The five slices of rows, each with its 40 members.
                assert_eq!(r.inputs().len(), 5);
                assert_eq!(manifest_sizes(&l, &r), vec![NROWS; 5]);
            }
            if checked % 4 == 0 {
                recomputes(&l, &bytes);
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 9);
}

// ---------------------------------------------------------------------------------------------
// follow

fn define_composite(l: &Loaded) {
    l.m.define("calc.example.net/net_by", COMPOSITE, &sig(&COMPOSITE_ARGS, EUR), T0);
}

fn composite_cell(as_at: &str) -> datumesh_core::CellRef {
    cell_ref("calc.example.net/net_by", &[("company", text(COMPANY)), ("as_at", date(as_at))])
}

fn composite_entries(l: &Loaded, w: &W, asof: &str) -> Vec<String> {
    let c = ("company", Some(("string", COMPANY)));
    sorted(vec![
        l.entry(w, "books.example.org/row_net", &[c, ("row", None)], asof),
        l.entry(w, "books.example.org/row_doc", &[c, ("row", None)], asof),
        l.entry(w, "books.example.org/doc_date", &[c, ("document", None)], asof),
    ])
}

#[test]
fn the_net_by_the_date_of_the_document_through_the_engine() {
    let w = docs_world();
    let l = load(&w);
    define_composite(&l);
    let engine = engine_of(&l);
    for (as_at, want) in [("2025-01-15", "600"), ("2025-02-20", "1100"), ("2025-03-15", "1500")] {
        let (bytes, r) = receipt(engine.get(&composite_cell(as_at), Some(ASOF)));
        assert_eq!(r.value().lexical(), want, "{as_at}");
        // The three slices read: the nets, the links and the dates of the documents of acme; in this order.
        assert_eq!(r.inputs(), &composite_entries(&l, &w, ASOF)[..], "{as_at}");
        assert_eq!(manifest_sizes(&l, &r).iter().sum::<usize>(), 5 + 5 + 4);
        recomputes(&l, &bytes);
    }
}

#[test]
fn absent_for_a_member_with_no_target_and_two_links_in_a_row() {
    let w = docs_world();
    let l = load(&w);
    let t = r#"books.example.org/doc_date(company: "acme", document: *)"#;
    // r7 names another company's document; r8 a document without a date.
    for (f, name) in [("row_doc_x", "x"), ("row_doc_miss", "miss")] {
        let src = format!(r#"count(follow(books.example.org/{f}(company: "acme", row: *), {t}))"#);
        l.m.define(&format!("calc.example.net/via_{name}"), &src, &sig(&[], COUNT), T0);
        let a = engine_of(&l).get(&cell_ref(&format!("calc.example.net/via_{name}"), &[]), Some(ASOF)).unwrap();
        assert_eq!(a, Answer::NotCovered { fault: Some(Fault::Absent) }, "{f}");
    }
    // Two links in a row, and a plain link, through the engine.
    let first = r#"follow(books.example.org/row_doc(company: "acme", row: *), books.example.org/doc_vendor_plain(company: "acme", document: *))"#;
    let src = format!(r#"at(follow({first}, books.example.org/vendor_country(vendor: *)), row)"#);
    l.m.define("calc.example.net/country", &src, &sig(&[("row", KEY_S)], TEXT), T0);
    let engine = engine_of(&l);
    let (bytes, r) = receipt(engine.get(&cell_ref("calc.example.net/country", &[("row", text("r2"))]), Some(ASOF)));
    assert_eq!(r.value().lexical(), "DE");
    assert_eq!(r.inputs().len(), 3);
    recomputes(&l, &bytes);
}

/// d2 is dated 2025-03-20 after all: a version of its date with `tx` and `asof` as given; the engine is told, as the
/// writer's path does.
fn correct_d2(l: &Loaded, engine: &Engine, tx: &str, asof: &str) {
    l.m.record(
        "books.example.org/doc_date",
        &[("company", text(COMPANY)), ("document", text("d2"))],
        date("2025-03-20"),
        tx,
        asof,
    );
    let h = l.m.store.resolve_name("books.example.org/doc_date", T0).unwrap().unwrap();
    let id = datumesh_core::Cell {
        ns: HOST.into(),
        fn_name: "doc_date".into(),
        fn_hash: h,
        args: pg::args(&[("company", text(COMPANY)), ("document", text("d2"))]),
    }
    .id();
    engine.stored_version_added(&id);
}

#[test]
fn a_documents_date_corrected_between_two_reads_gives_the_new_figure() {
    let w = docs_world();
    let l = load(&w);
    define_composite(&l);
    let engine = engine_of(&l);
    let (old, r_old) = receipt(engine.get(&composite_cell("2025-02-20"), Some(ASOF)));
    assert_eq!(r_old.value().lexical(), "1100");
    // The correction's `tx` and `asof` are after the old receipt's `asof` (2026-02-01).
    correct_d2(&l, &engine, "2026-04-01T00:00:00.000000Z", "2026-04-01T00:00:00.000000Z");
    let (new, r_new) = receipt(engine.get(&composite_cell("2025-02-20"), Some(ASOF)));
    assert_eq!(r_new.value().lexical(), "600", "r1 and r5 only");
    assert_ne!(new, old);
    // The nets and the links are the same slices; the dates' entry is not.
    let shared = r_old.inputs().iter().filter(|e| r_new.inputs().contains(e)).count();
    assert_eq!(shared, 2);
    recomputes(&l, &new);
    // The old receipt still verifies as signed. Recomputed as of its own `asof`, it does not see a version recorded
    // after it (SPEC 10.1 step 7.6, 8.2): it is not superseded, and recomputes.
    let signed = verify(&old, &l.m.keys, None, None);
    assert!(signed.ok);
    assert_eq!(signed.level, Some(Level::Signed));
    recomputes(&l, &old);
    // Read as of before the correction, the old figure.
    let (_, early) = receipt(engine.get(&composite_cell("2025-02-20"), Some("2026-03-01T00:00:00.000000Z")));
    assert_eq!(early.value().lexical(), "1100");
}

#[test]
fn a_backdated_correction_supersedes_the_old_receipt() {
    let w = docs_world();
    let l = load(&w);
    define_composite(&l);
    let engine = engine_of(&l);
    // A later version of one net (the same value) makes the old receipt's `asof` 2026-03-01.
    l.m.record(
        "books.example.org/row_net",
        &[("company", text(COMPANY)), ("row", text("r1"))],
        num("100"),
        "2026-03-01T00:00:00.000000Z",
        "2026-03-01T00:00:00.000000Z",
    );
    let (old, r_old) = receipt(engine.get(&composite_cell("2025-02-20"), Some(ASOF)));
    assert_eq!(r_old.value().lexical(), "1100");
    // `tx <= asof`, and both before the old receipt's `asof` (2026-03-01), after d2's first version: backdated, as in brief.rs.
    correct_d2(&l, &engine, "2026-02-15T00:00:00.000000Z", "2026-02-15T00:00:00.000000Z");
    let (new, r_new) = receipt(engine.get(&composite_cell("2025-02-20"), Some(ASOF)));
    assert_eq!(r_new.value().lexical(), "600");
    recomputes(&l, &new);
    let (fresh, _) = l.m.engine();
    let re = verify(&old, &l.m.keys, Some(&fresh), None);
    assert!(re.ok, "{:?}", re.error());
    assert_eq!(re.level, Some(Level::Signed));
    assert_eq!(re.code, Some(ErrorCode::InputSuperseded));
}

// ---------------------------------------------------------------------------------------------
// what-if

#[test]
fn what_if_on_one_documents_date_moves_its_rows_and_stores_nothing() {
    let w = docs_world();
    let l = load(&w);
    define_composite(&l);
    let engine = engine_of(&l);
    let c = composite_cell("2025-02-20");
    let (before, r) = receipt(engine.get(&c, Some(ASOF)));
    assert_eq!(r.value().lexical(), "1100");
    let doc = |d: &str| cell_ref("books.example.org/doc_date", &[("company", text(COMPANY)), ("document", text(d))]);
    // d3 (the row r4, 400) moved to before the 20th: it counts.
    let s = engine.whatif(&c, Some(ASOF), &Overrides::new().value(doc("d3"), date("2025-01-01")), None).unwrap();
    assert_eq!(s.value, num("1500"));
    // d2 (the rows r2 and r3, 500) moved to after it: they fall out.
    let s = engine.whatif(&c, Some(ASOF), &Overrides::new().value(doc("d2"), date("2025-03-20")), None).unwrap();
    assert_eq!(s.value, num("600"));
    // Nothing is stored: the real answer is the same receipt.
    let (after, _) = receipt(engine.get(&c, Some(ASOF)));
    assert_eq!(after, before);
}

#[test]
fn what_if_on_one_rows_day_moves_it_between_the_groups() {
    let w = rows_world();
    let l = load(&w);
    l.m.define(
        "calc.example.net/day_total",
        "at(group(books.example.org/amount(row: *), books.example.org/day(row: *), sum), day)",
        &sig(&[("day", KEY_D)], EUR),
        T0,
    );
    let engine = engine_of(&l);
    let c = cell_ref("calc.example.net/day_total", &[("day", date("2025-01-01"))]);
    let day = |r: &str| cell_ref("books.example.org/day", &[("row", text(r))]);
    // r5 (40) moved from 2025-01-01 to 2025-01-02: 20 is left of the first day, and the second day has 80.
    let o = Overrides::new().value(day("r5"), date("2025-01-02"));
    assert_eq!(engine.whatif(&c, Some(ASOF), &o, None).unwrap().value, num("20"));
    let c2 = cell_ref("calc.example.net/day_total", &[("day", date("2025-01-02"))]);
    assert_eq!(engine.whatif(&c2, Some(ASOF), &o, None).unwrap().value, num("80"));
    assert!(engine.get(&c, Some(ASOF)).map(|a| matches!(a, Answer::Receipt(_))).unwrap());
}
