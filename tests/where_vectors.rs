//! The rows whose value is this, `where(read, value)`, in the formula dialect (provisional; SPEC 15.7, 15.12, 15.13 "The rows
//! whose value is this"), through the in-memory world. Written from the text and its reference before the source.
//!
//! * the vectors of the word (`tests/vectors-where/`, a copy of the `formula` and `formula-eval` vectors `*where-*` of the
//!   specification at 700c214; those of the kinds `slice`, `receipt` and `entitlement` are core's);
//! * what a vector does not say: the canonical print, the refusals and their codes, links as values, and the word as a name (every
//!   case run through the reference, tools/formula.py at 700c214);
//! * `where` against `filter` over the same rows, as of every instant at which something changed.
//!
//! The same vectors through the engine are `where_engine.rs`.

mod common;
#[path = "links_world/mod.rs"]
mod links_world;

use std::path::{Path, PathBuf};

use datumesh_core::json::{self, Value};
use datumesh_formula::{canonical_ast, define, Env, Signature};
use links_world::{cents, jstr, sig, value_text, COUNT, DATE, EUR, KEY_D, KEY_N, KEY_S, ONE, TEXT, W};

fn where_vectors(kind: &str) -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors-where");
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                let v = json::parse(&std::fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
                if common::string(&v, "kind") == Some(kind) {
                    out.push((p.strip_prefix(&root).unwrap().display().to_string(), v));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn valid(v: &Value) -> bool {
    common::boolean(v, "valid") == Some(true)
}

// ---- the vectors ----------------------------------------------------------------------------------------------------------

#[test]
fn a_vector_count() {
    let counts = |kind: &str| {
        let all = where_vectors(kind);
        (all.iter().filter(|(_, v)| valid(v)).count(), all.iter().filter(|(_, v)| !valid(v)).count())
    };
    assert_eq!(counts("formula"), (3, 10));
    assert_eq!(counts("formula-eval"), (37, 4));
    let ids: std::collections::BTreeSet<String> = ["formula", "formula-eval"]
        .iter()
        .flat_map(|k| where_vectors(k))
        .map(|(_, v)| common::string(&v, "id").unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 54, "no id twice");
}

#[test]
fn the_where_formula_vectors() {
    let t = common::check::tally(where_vectors("formula"), common::check::formula_vector);
    t.report("where formula vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}

#[test]
fn the_where_formula_eval_vectors() {
    let t =
        common::check::tally(where_vectors("formula-eval"), |p, v| common::check::eval_vector("formula-eval", p, v));
    t.report("where formula-eval vectors");
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}

// ---- the canonical print, and what is refused ---------------------------------------------------------------------------------

/// What `define` gives: the printed body without its line feed, or the code.
fn defined(env: &Env, src: &str) -> Result<String, String> {
    match define(src, env) {
        Ok(c) => Ok(c.body.trim_end_matches('\n').to_string()),
        Err(e) => Err(e.code.as_str().to_string()),
    }
}

/// `@name` is a name of data.example.org.
fn full(src: &str) -> String {
    src.replace('@', "data.example.org/")
}

const DAY: (&str, &str) = ("d", KEY_D);

/// The rows of the vectors: a date, an amount, an account, the lines of a document, and prices in several currencies.
fn rows() -> W {
    let mut w = W::new();
    w.stored("data.example.org/date", &[("id", KEY_S)], DATE);
    w.stored("data.example.org/amount", &[("id", KEY_S)], EUR);
    w.stored("data.example.org/account", &[("id", KEY_S)], TEXT);
    w.stored("data.example.org/line", &[("doc", KEY_S), ("no", KEY_S)], TEXT);
    w.stored("data.example.org/price", &[("id", KEY_S), ("ccy", KEY_S)], r#"{"type":"number","unit":{"arg":"ccy"}}"#);
    w.formula("data.example.org/twice", "data.example.org/amount(id: id) * 2", &[("id", KEY_S)], EUR);
    w
}

/// Each case: the source, and the canonical body or the code the reference gives. The body is defined again from itself.
fn check_cases(w: &W, args: &[(&str, &str)], returns: &str, cases: &[(&str, Result<&str, &str>)]) {
    let env = w.env("calc.example.net/q", &sig(args, returns));
    let mut problems = Vec::new();
    for (src, want) in cases {
        let got = defined(&env, &full(src));
        let want = want.map(full).map_err(String::from);
        if got != want {
            problems.push(format!("{src}: got {got:?}, the reference gives {want:?}"));
        }
        if let Ok(body) = &got {
            if defined(&env, body).as_ref() != Ok(body) {
                problems.push(format!("{body}: defined from itself gives {:?}", defined(&env, body)));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_canonical_print() {
    let w = rows();
    let plain = "count(where(@date(id: *), d))";
    check_cases(
        &w,
        &[DAY],
        COUNT,
        &[
            (plain, Ok(plain)),
            ("count(WHERE(@date(id: *), d))", Ok(plain)),
            ("count(Where( @date( id : * ) ,d ))", Ok(plain)),
            ("count(where((@date(id: *)), (d)))", Ok(plain)),
            // The labels are the parameters' names, and are not printed.
            ("count(where(@date(id: *), value: d))", Ok(plain)),
            ("count(where(value: d, read: @date(id: *)))", Ok(plain)),
            // The arguments of the read in name order, as in every read.
            (
                r#"count(where(@price(id: *, ccy: "EUR"), 5 EUR))"#,
                Ok(r#"count(where(@price(ccy: "EUR", id: *), 5 EUR))"#),
            ),
        ],
    );
}

#[test]
fn what_may_stand_as_the_read_and_as_the_value() {
    let w = rows();
    let same = [
        "count(where(@date(id: *), 2026-03-01))",
        r#"count(where(@date(id: ["a".."b"]), d))"#,
        "count(where(@amount(id: *), 5 EUR))",
        // As beside `=`: a plain number takes the unit.
        "count(where(@amount(id: *), 5))",
        "count(where(@amount(id: *), 10 EUR / 2))",
        r#"count(where(@account(id: *), "x" & "y"))"#,
        r#"count(where(@line(doc: "x", no: *), "t"))"#,
        r#"count(where(@line(doc: *, no: *), "t"))"#,
        r#"count(where(@date(id: *), @date(id: "a")))"#,
        "count(where(@date(id: *), if d = 2026-01-01 then d else 2026-03-01))",
        r#"count(where(@date(id: *), otherwise(@date(id: "a"), d)))"#,
        "count(filter(where(@date(id: *), d), x -> x = d))",
        "let w = where(@date(id: *), d) in count(w)",
        "otherwise(count(where(@date(id: *), d)), 0)",
        "count(where(@date(id: *), d)) + count(where(@date(id: *), d))",
    ];
    check_cases(&w, &[DAY], COUNT, &same.map(|s| (s, Ok(s))));
    let sums = [
        "sum(where(@amount(id: *), 5 EUR))",
        "sum(map(where(@amount(id: *), 5 EUR), x -> x * 2))",
        r#"sum(for_each(@amount(id: *), where(@date(id: *), d), where(@account(id: *), "x")))"#,
        "sum(for_each(@amount(id: *), where(@amount(id: *), 5 EUR)))",
        // A computed function at the rows of a day: its own cells, one by one.
        "sum(for_each(@twice(id: *), where(@date(id: *), d)))",
    ];
    check_cases(&w, &[DAY], EUR, &sums.map(|s| (s, Ok(s))));
    check_cases(&w, &[DAY], DATE, &[("first(where(@date(id: *), d))", Ok("first(where(@date(id: *), d))"))]);
}

#[test]
fn what_is_refused_at_definition() {
    let w = rows();
    check_cases(
        &w,
        &[DAY],
        COUNT,
        &[
            // The first argument is a read of a stored function with an open argument, written out.
            (r#"count(where(@date(id: "a"), d))"#, Err("E_FORMULA_PLACEMENT")),
            ("count(where(d, @date(id: *)))", Err("E_FORMULA_PLACEMENT")),
            ("count(where(where(@date(id: *), d), d))", Err("E_FORMULA_PLACEMENT")),
            ("count(where(filter(@date(id: *), x -> true), d))", Err("E_FORMULA_PLACEMENT")),
            ("let s = @date(id: *) in count(where(s, d))", Err("E_FORMULA_PLACEMENT")),
            ("count(where(@twice(id: *), 10 EUR))", Err("E_FORMULA_UNBOUNDED")),
            ("count(where(@nosuch(id: *), d))", Err("E_FORMULA_UNRESOLVED")),
            // The value is one value, of the function's type and unit.
            ("count(where(@date(id: *), @date(id: *)))", Err("E_FORMULA_SLICE_VALUE")),
            (r#"count(where(@date(id: *), "2026-03-01"))"#, Err("E_FORMULA_TYPE")),
            ("count(where(@date(id: *), true))", Err("E_FORMULA_TYPE")),
            ("count(where(@amount(id: *), 5 GBP))", Err("E_FORMULA_UNIT_MISMATCH")),
            ("count(where(@amount(id: *), 5 kg))", Err("E_FORMULA_UNIT_MISMATCH")),
            ("count(where(@price(id: *, ccy: *), 5))", Err("E_FORMULA_UNIT_UNKNOWN")),
            (r#"count(where(@date(id: *), stop("x")))"#, Err("E_FORMULA_PLACEMENT")),
            ("count(filter(@date(id: *), x -> count(where(@date(id: *), x)) > 1))", Err("E_FORMULA_LAMBDA_READ")),
            // How many arguments, and which.
            ("count(where())", Err("E_FORMULA_ARITY")),
            ("count(where(@date(id: *)))", Err("E_FORMULA_ARITY")),
            ("count(where(@date(id: *), d, d))", Err("E_FORMULA_ARITY")),
            ("count(where(@date(id: *), day: d))", Err("E_FORMULA_ARG_UNKNOWN")),
            // It is a slice, not a value, and a list like another in `for_each`, whose own read it cannot be.
            ("where(@date(id: *), d)", Err("E_FORMULA_SLICE_VALUE")),
            (r#"count(for_each(@amount(id: *), where(@line(doc: *, no: "1"), "t")))"#, Err("E_FORMULA_JOIN")),
            ("count(for_each(where(@amount(id: *), 5 EUR), where(@date(id: *), d)))", Err("E_FORMULA_PLACEMENT")),
        ],
    );
}

/// The environment of `formula/class-alias`: `named(label)` holds links to currency pairs.
#[test]
fn a_link_as_the_value_is_the_object_written_out_or_a_link_of_the_same_class() {
    const PAIR: &str = "rates.example.org/fx_pair";
    let v = common::vector("formula/class-alias.json");
    let mut env = Env::from_value(v.get("env").unwrap()).unwrap();
    let named = format!("{PAIR}/named(label: *)");
    let mut check = |args: &str, order: &str, value: &str, want: Result<&str, &str>| {
        let s = format!(r#"{{"args":{{{args}}},"order":[{order}],"returns":{COUNT}}}"#);
        env.signature = Signature::from_value(&json::parse(s.as_bytes()).unwrap()).unwrap();
        let want = want.map(|b| format!("count(where({named}, {b}))")).map_err(String::from);
        assert_eq!(defined(&env, &format!("count(where({named}, {value}))")), want, "{value}");
    };
    let written = format!(r#"{PAIR}(base: "EUR", quote: "USD")"#);
    check("", "", &format!(r#"{PAIR}("EUR", "USD")"#), Ok(&written));
    check("", "", &written, Ok(&written));
    let read = format!(r#"{PAIR}/named(label: "euro")"#);
    check("", "", &read, Ok(&read));
    let arg = |class: &str| format!(r#""p":{{"classes":["{class}"],"type":"string","valid":false}}"#);
    check(&arg(PAIR), r#""p""#, "p", Ok("p"));
    check(&arg("iso.example.org/currency"), r#""p""#, "p", Err("E_FORMULA_JOIN"));
}

// ---- the word as a name -------------------------------------------------------------------------------------------------------

/// `where` is a built-in only before `(`: as the name of an argument, a `let` or a lambda's it is a name, as `filter` is.
#[test]
fn the_word_as_a_name_is_taken_as_the_name_of_another_built_in_is() {
    let w = rows();
    for word in ["where", "filter"] {
        let s = |t: &str| t.replace("WORD", word);
        let one = |args: &[(&str, &str)], returns: &str, src: &str, want: Result<&str, &str>| {
            let (src, want) = (s(src), want.map(s));
            check_cases(&w, args, returns, &[(src.as_str(), want.as_deref().map_err(|e| *e))]);
        };
        one(&[(word, KEY_N)], ONE, "WORD + 1", Ok("WORD + 1"));
        one(&[], ONE, "let WORD = 1 in WORD", Ok("let WORD = 1 in WORD"));
        one(&[], EUR, "sum(map(@amount(id: *), WORD -> WORD))", Ok("sum(map(@amount(id: *), WORD -> WORD))"));
        one(&[(word, KEY_S)], TEXT, r#"@line(doc: WORD, no: "1")"#, Ok(r#"@line(doc: WORD, no: "1")"#));
        // The name and the call beside each other.
        one(&[(word, KEY_D)], COUNT, "count(where(@date(id: *), WORD))", Ok("count(where(@date(id: *), WORD))"));
        // Not the name of anything here; and before `(` it is always the built-in.
        one(&[], ONE, "WORD + 1", Err("E_FORMULA_UNKNOWN_NAME"));
        one(&[(word, KEY_N)], ONE, "WORD (1)", Err("E_FORMULA_ARITY"));
    }
}

/// A recorded function whose own name, or whose key, is the word.
#[test]
fn a_function_or_a_key_with_that_name_is_read_as_before() {
    let mut w = rows();
    w.stored("data.example.org/where", &[("id", KEY_S)], EUR);
    w.stored("data.example.org/kept", &[("where", KEY_S)], DATE);
    let e = [r#"@where(id: "a")"#, "sum(@where(id: *))", "sum(where(@where(id: *), 5 EUR))"];
    check_cases(&w, &[], EUR, &e.map(|s| (s, Ok(s))));
    check_cases(&w, &[], DATE, &[(r#"@kept(where: "a")"#, Ok(r#"@kept(where: "a")"#))]);
    let c = "count(where(@kept(where: *), 2026-03-01))";
    check_cases(&w, &[], COUNT, &[(c, Ok(c))]);
    w.put_s("data.example.org/where", &[("id", "a")], "number", "5");
    w.put_s("data.example.org/where", &[("id", "b")], "number", "7");
    assert_eq!(value_text(&w.eval(&full(e[1]), EUR).unwrap()), "12");
    assert_eq!(value_text(&w.eval(&full(e[2]), EUR).unwrap()), "5");
}

/// Bodies as an older program stored them, taken as they are (no definition here): the same syntax tree, the same print, the
/// same value.
#[test]
fn a_stored_body_in_which_the_word_is_a_name_keeps_working() {
    let mut w = rows();
    w.put_s("data.example.org/amount", &[("id", "a")], "number", "5");
    w.put_s("data.example.org/amount", &[("id", "b")], "number", "7");
    let amount = "data.example.org/amount";
    // (body, inputs, the arguments' declarations, the cell's arguments, the value)
    type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)], &'a [(&'a str, &'a str, &'a str)], &'a str);
    let cases: [Case; 4] = [
        ("where + 1", &[], &[("where", KEY_N)], &[("where", "number", "4")], "5"),
        ("let where = 2 in where * 3", &[], &[], &[], "6"),
        ("sum(map(@amount(id: *), where -> where / 1 EUR))", &[amount], &[], &[], "12"),
        ("if where > 1 then where else -where", &[], &[("where", KEY_N)], &[("where", "number", "-3")], "3"),
    ];
    for (i, (body, inputs, decls, args, want)) in cases.iter().enumerate() {
        let body = format!("{}\n", full(body));
        let ast = canonical_ast(&body, None).unwrap_or_else(|e| panic!("{body}: {}", e.code.as_str()));
        assert_eq!(ast.body(), body, "printed as it was stored");
        assert!(
            !String::from_utf8(ast.to_jcs()).unwrap().contains(r#""fn":"where""#),
            "{body}: no call of the built-in"
        );
        let name = format!("calc.example.net/old{i}");
        let inputs: Vec<String> = inputs.iter().map(|x| jstr(x)).collect();
        let d = format!(
            r#"{{"code":{{"body":{},"lang":"formula"}},"inputs":[{}],"signature":{}}}"#,
            jstr(&body),
            inputs.join(","),
            sig(decls, ONE)
        );
        w.funcs.insert(name.clone(), json::parse(d.as_bytes()).unwrap());
        let r = w.run(&name, args, links_world::ASOF, None).unwrap_or_else(|c| panic!("{body}: {c}"));
        assert_eq!(value_text(&r), *want, "{body}");
    }
}

// ---- `where` against `filter` ------------------------------------------------------------------------------------------------

fn at(k: usize) -> String {
    format!("2026-02-{:02}T00:00:00.000000Z", k + 1)
}

/// Twenty moves of six rows over four days: as of each of them the figure by `where` is the one by `filter`, for one column and
/// for the other column of the same rows, and the plain sum worked out here.
#[test]
fn where_gives_what_filter_gives_as_of_every_move() {
    let mut w = rows();
    let day = |d: usize| format!("2026-03-0{}", d + 1);
    let mut moves: Vec<(usize, usize)> = (0..6).map(|i| (i, i % 4)).collect();
    // A small generator, so that the moves are the same at every run.
    let mut x: u64 = 20_261_228;
    for _ in 0..14 {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        moves.push((((x >> 33) % 6) as usize, ((x >> 40) % 4) as usize));
    }
    for i in 0..6 {
        let id = format!("r{i}");
        let v = cents(100 * (1 << i));
        w.put("data.example.org/amount", &[("id", "string", id.as_str())], "number", &v, &at(0));
    }
    for (k, (i, d)) in moves.iter().enumerate() {
        w.put("data.example.org/date", &[("id", "string", format!("r{i}").as_str())], "date", &day(*d), &at(k));
    }
    let by_where = full("sum(for_each(@amount(id: *), where(@date(id: *), d)))");
    let by_filter = full("sum(for_each(@amount(id: *), filter(@date(id: *), x -> x = d)))");
    let n_where = full("count(where(@date(id: *), d))");
    let n_filter = full("count(filter(@date(id: *), x -> x = d))");
    for k in 0..moves.len() {
        for d in 0..4 {
            let mut on: [Option<usize>; 6] = [None; 6];
            for (i, to) in &moves[..=k] {
                on[*i] = Some(*to);
            }
            let here: Vec<usize> = (0..6).filter(|i| on[*i] == Some(d)).collect();
            let sum: i64 = here.iter().map(|i| 1i64 << *i).sum();
            let ask = |src: &str, ret: &str| {
                let r = w.eval_with(src, &[DAY], &[("d", "date", day(d).as_str())], ret, &at(k), None);
                value_text(&r.unwrap_or_else(|c| panic!("{src} on {} as of {}: {c}", day(d), at(k))))
            };
            let what = format!("day {d} after move {k}");
            assert_eq!(ask(&by_where, EUR), sum.to_string(), "{what}");
            assert_eq!(ask(&by_filter, EUR), sum.to_string(), "{what}");
            assert_eq!(ask(&n_where, COUNT), here.len().to_string(), "{what}");
            assert_eq!(ask(&n_filter, COUNT), here.len().to_string(), "{what}");
        }
    }
}
