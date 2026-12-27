//! Shared by `for_each.rs` and `for_each_fill.rs` (included with `#[path]`; a directory, so not a test target): the books world
//! of DESIGN-object-lists-and-slices.md section 13 ("rows R1 to R3 with net 100, 200, 300; documents dated 2025-01-01,
//! 02-01, 03-01"), built on `links_world`. Names are the tests' own; `extent.objects_from` and `for_each` are provisional.
//!
//! * class `row` (key `row`), `extent.objects_from: ["net"]`: stored `net`, `doc_date`, computed `total` = net * 2, computed
//!   `total_at(row, as_at)` with the view-marked `as_at`, computed `doc_of` (a link to a document, a plain string).
//!   R4 has a document date and no net: it is not an object.
//! * class `line`, key `row` typed to class `row` (a link), `objects_from: ["amount"]`, computed `adj` = amount + 1.
//! * class `entry`, keys `company` (string) and `number` (number), `objects_from: ["name"]`, computed `balance(company, number,
//!   as_at)`.
//! * class `flagged` (key `k`), `objects_from: ["ok"]` with a boolean stored method: a false counts as an object.
//! * plain functions (no class): `plain_net(row)`, `line_net(region, row)`, `line_total(region, row)`, `dtotal(day, row)`.

#![allow(dead_code)]

use crate::links_world::*;
use datumesh_core::json::Value;

pub const ROW: &str = "books.example.org/row";
pub const LINE: &str = "books.example.org/line";
pub const ENTRY: &str = "books.example.org/entry";
pub const FLAGGED: &str = "books.example.org/flagged";
pub const OTHER: &str = "books.example.org/other";

pub const TOTAL: &str = "books.example.org/row/total(row: *)";
pub const LIST_NET: &str = "books.example.org/row/net(row: *)";
pub const LIST_DOC_DATE: &str = "books.example.org/row/doc_date(row: *)";

pub fn link(class: &str) -> String {
    format!(r#"{{"type":"string","classes":[{}],"valid":false}}"#, jstr(class))
}

/// The key encoding of the object `row` of class `row` (16.5).
pub fn okey(class: &str, key: &str, v: &str) -> String {
    format!(r#"{class}({key}:"{v}")"#)
}

fn class_json(keys: &str, order: &str, methods: &[(&str, &str)], from: &[&str]) -> Value {
    let ms: Vec<String> = methods.iter().map(|(m, h)| format!("{}:{}", jstr(m), jstr(h))).collect();
    let from: Vec<String> = from.iter().map(|f| jstr(f)).collect();
    parse(&format!(
        r#"{{"extent":{{"objects_from":[{}]}},"keys":{{{keys}}},"methods":{{{}}},"order":[{order}],"steward":{{"namespace":"{HOST}","process":"https://{HOST}/classes/change"}}}}"#,
        from.join(","),
        ms.join(",")
    ))
}

pub fn books() -> W {
    let mut w = W::new();
    // class row
    w.stored("books.example.org/row/net", &[("row", KEY_S)], ONE);
    w.stored("books.example.org/row/doc_date", &[("row", KEY_S)], DATE);
    w.stored("books.example.org/row_doc", &[("row", KEY_S)], TEXT);
    w.formula("books.example.org/row/total", "books.example.org/row/net(row: row) * 2", &[("row", KEY_S)], ONE);
    let view_date = r#"{"type":"date","valid":false,"view":true}"#;
    w.formula(
        "books.example.org/row/total_at",
        "books.example.org/row/net(row: row) * 2",
        &[("row", KEY_S), ("as_at", view_date)],
        ONE,
    );
    w.formula("books.example.org/row/doc_of", "books.example.org/row_doc(row: row)", &[("row", KEY_S)], TEXT);
    let h = |w: &W, n: &str| w.fn_hash(n);
    let row_methods = [
        ("doc_date", h(&w, "books.example.org/row/doc_date")),
        ("doc_of", h(&w, "books.example.org/row/doc_of")),
        ("net", h(&w, "books.example.org/row/net")),
        ("total", h(&w, "books.example.org/row/total")),
        ("total_at", h(&w, "books.example.org/row/total_at")),
    ];
    let ms: Vec<(&str, &str)> = row_methods.iter().map(|(m, x)| (*m, x.as_str())).collect();
    w.classes.insert(
        ROW.to_string(),
        class_json(r#""row":{"key_normalisation":"none","type":"string"}"#, r#""row""#, &ms, &["net"]),
    );
    for (r, net, date) in [("R1", "100", "2025-01-01"), ("R2", "200", "2025-02-01"), ("R3", "300", "2025-03-01")] {
        w.put_s("books.example.org/row/net", &[("row", r)], "number", net);
        w.put_s("books.example.org/row/doc_date", &[("row", r)], "date", date);
    }
    w.put_s("books.example.org/row/doc_date", &[("row", "R4")], "date", "2025-04-01");
    // documents of the rows, for `follow`
    w.stored("books.example.org/doc_date", &[("document", KEY_S)], DATE);
    for (r, d) in [("R1", "d1"), ("R2", "d2"), ("R3", "d2")] {
        w.put_s("books.example.org/row_doc", &[("row", r)], "string", d);
    }
    for (d, date) in [("d1", "2025-01-15"), ("d2", "2025-02-15")] {
        w.put_s("books.example.org/doc_date", &[("document", d)], "date", date);
    }
    // class line: its key is a link to a row
    let lk = link(ROW);
    w.stored("books.example.org/line/amount", &[("row", &lk)], ONE);
    w.formula("books.example.org/line/adj", "books.example.org/line/amount(row: row) + 1", &[("row", &lk)], ONE);
    let (a, j) = (h(&w, "books.example.org/line/amount"), h(&w, "books.example.org/line/adj"));
    w.classes.insert(
        LINE.to_string(),
        class_json(
            &format!(r#""row":{{"class":{}}}"#, jstr(ROW)),
            r#""row""#,
            &[("adj", &j), ("amount", &a)],
            &["amount"],
        ),
    );
    for (r, v) in [("R1", "10"), ("R2", "20")] {
        w.put_s("books.example.org/line/amount", &[("row", &okey(ROW, "row", r))], "number", v);
    }
    // a link-keyed function of another class
    let ok = link(OTHER);
    w.stored("books.example.org/other_amt", &[("row", &ok)], ONE);
    w.put_s("books.example.org/other_amt", &[("row", &okey(OTHER, "code", "x"))], "number", "1");
    // class entry (company, number)
    let kn = r#"{"type":"number","unit":"1","valid":false}"#;
    w.stored("books.example.org/entry/name", &[("company", KEY_S), ("number", kn)], ONE);
    let view_asat = r#"{"type":"date","valid":false,"view":true}"#;
    w.formula(
        "books.example.org/entry/balance",
        "books.example.org/entry/name(company: company, number: number) * 2",
        &[("company", KEY_S), ("number", kn), ("as_at", view_asat)],
        ONE,
    );
    let (n, b) = (h(&w, "books.example.org/entry/name"), h(&w, "books.example.org/entry/balance"));
    w.classes.insert(
        ENTRY.to_string(),
        class_json(
            r#""company":{"key_normalisation":"none","type":"string"},"number":{"type":"number","unit":"1"}"#,
            r#""company","number""#,
            &[("balance", &b), ("name", &n)],
            &["name"],
        ),
    );
    for (num, name) in [("1", "5"), ("2", "6"), ("3", "7")] {
        w.put(
            "books.example.org/entry/name",
            &[("company", "string", "acme"), ("number", "number", num)],
            "number",
            name,
            TX,
        );
    }
    // class flagged: a yes/no method in objects_from; false counts
    w.stored("books.example.org/flagged/ok", &[("k", KEY_S)], BOOL);
    w.formula("books.example.org/flagged/val", "1", &[("k", KEY_S)], ONE);
    let (o, v) = (h(&w, "books.example.org/flagged/ok"), h(&w, "books.example.org/flagged/val"));
    w.classes.insert(
        FLAGGED.to_string(),
        class_json(
            r#""k":{"key_normalisation":"none","type":"string"}"#,
            r#""k""#,
            &[("ok", &o), ("val", &v)],
            &["ok"],
        ),
    );
    for (k, b) in [("a", "true"), ("b", "false"), ("c", "true")] {
        w.put_s("books.example.org/flagged/ok", &[("k", k)], "boolean", b);
    }
    // plain functions
    w.stored("books.example.org/plain_net", &[("row", KEY_S)], ONE);
    w.stored("books.example.org/line_net", &[("region", KEY_S), ("row", KEY_S)], ONE);
    w.formula(
        "books.example.org/line_total",
        "books.example.org/line_net(region: region, row: row) * 2",
        &[("region", KEY_S), ("row", KEY_S)],
        ONE,
    );
    w.formula(
        "books.example.org/dtotal",
        "books.example.org/plain_net(row: row) * 2",
        &[("day", VALID_D), ("row", KEY_S)],
        ONE,
    );
    for (r, v) in [("R1", "100"), ("R2", "200")] {
        w.put_s("books.example.org/plain_net", &[("row", r)], "number", v);
    }
    for (reg, r, v) in [("a", "R1", "1"), ("b", "R2", "2")] {
        w.put_s("books.example.org/line_net", &[("region", reg), ("row", r)], "number", v);
    }
    w
}
