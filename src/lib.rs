//! The Datumesh formula dialect (SPEC section 15, spec-0.4.0): an Excel-compatible expression
//! language over cells.
//!
//! - [`define`] lexes, parses, resolves and checks a body against an [`Env`], giving the
//!   canonical AST, its hash, the printed `code.body`, the derived `inputs`, the return type and
//!   unit, and whether the function is asof-dependent. [`canonical_ast`] parses without an
//!   environment: for every canonical AST, `parse(print(ast)) = ast`.
//! - [`decimal`] is the exact decimal arithmetic of 15.9 with the 40-digit algorithms, on
//!   integers only.
//! - `stop(text)` (15.12, provisional) gives a cell no value, and nothing above it has one: the
//!   evaluation ends with [`Code::Stop`], which no `otherwise` catches, and the world is told the
//!   text ([`eval::World::stopped`]).
//! - `where(read, value)` (15.13, provisional) is the rows of a stored function whose value is this, and rests on them alone
//!   ([`eval::World::members_where`]); a `for_each` whose every list is written so reads only the cells at their keys
//!   ([`eval::World::members_at_keys`]).
//! - [`eval`] evaluates a defined function over a [`eval::World`] with fuel, faults and lineage;
//!   [`memory::MemoryWorld`] is a world in memory (the vectors' world).
//!
//! ```
//! use datumesh_core::json;
//! use datumesh_formula::{define, Env, Signature};
//!
//! let signature = json::parse(br#"{"args": {"a": {"type": "number", "unit": "EUR", "valid": false}},
//!     "order": ["a"], "returns": {"type": "number", "unit": "EUR"}}"#).unwrap();
//! let env = Env::new("calc.example.net/f", Signature::from_value(&signature).unwrap());
//! let c = define("ROUND(a * 1.2, 2)", &env).unwrap();
//! assert_eq!(c.body, "round(a * 1.2, digits: 2)\n");
//! assert!(c.inputs.is_empty());
//! assert_eq!(define("a + 1 USD", &env).unwrap_err().code.as_str(), "E_FORMULA_UNIT_MISMATCH");
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod ast;
mod bigint;
mod builtins;
pub mod calendar;
pub mod call;
mod casing_table;
mod check;
pub mod classes;
pub mod coverage;
pub mod decimal;
pub mod definition;
mod env;
mod error;
pub mod eval;
mod lex;
pub mod memory;
pub mod names;
mod parse;
mod resolve;
#[cfg(feature = "engine")]
pub mod runtime;
mod subclass;
pub mod text;
pub mod units;

use datumesh_core::json::Value;
use datumesh_core::Type;

pub use ast::{Ast, Node, NodeId, Op, ReadArg};
pub use check::{KeyTy, NumUnit, Ty};
pub use classes::Classes;
pub use env::{ArgDecl, Env, EnvError, Extent, Function, ObjectList, Signature, UnitDecl, UnitSide};
pub use error::{Code, DefineError, Error};
pub use parse::{BUILTINS as BUILTIN_NAMES, FORBIDDEN as FORBIDDEN_NAMES, MAX_NESTING};
pub use resolve::MAX_NODES;

/// The type and unit of a body (the vectors' `returns`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Returns {
    /// The type.
    pub ty: Type,
    /// For numbers, the unit's text: atoms ascending with exponents (`arg:base^-1 arg:quote`),
    /// `1`, or `a bare number` for an unsuffixed literal.
    pub unit: Option<String>,
}

impl Returns {
    /// `{"type": ..., "unit"?: ...}`.
    pub fn to_value(&self) -> Value {
        let mut m = vec![("type".to_string(), Value::String(self.ty.as_str().to_string()))];
        if let Some(u) = &self.unit {
            m.push(("unit".to_string(), Value::String(u.clone())));
        }
        Value::Object(m)
    }
}

/// A defined formula: the canonical AST and what define derives from it.
#[derive(Clone, Debug)]
pub struct Compiled {
    /// The canonical AST.
    pub ast: Ast,
    /// `code.body`: the printed AST and one LF.
    pub body: String,
    /// The derived `inputs`: every fully qualified name the body reads, ascending.
    pub inputs: Vec<String>,
    /// The body's type and unit.
    pub returns: Returns,
    /// Whether the body reads `asof()` or uses `latest` with a bound (15.12).
    pub asof_dependent: bool,
    /// The checker's type of every node (indexed by node id), for the evaluator.
    pub(crate) types: Vec<Option<Ty>>,
    /// The classes of the link of each `follow` whose values are object keys (15.13), by node.
    pub(crate) via_classes: std::collections::BTreeMap<NodeId, Vec<String>>,
    /// The classes of the objects written as values (16.3), for the evaluator.
    pub(crate) object_classes: Classes,
}

impl Compiled {
    /// Whether two compilations of one body give every node the same type and unit.
    pub fn types_eq(&self, other: &Compiled) -> bool {
        self.types == other.types
    }

    /// The checker's type of a node, when it has one.
    pub fn type_of(&self, id: NodeId) -> Option<&Ty> {
        self.types.get(id as usize).and_then(Option::as_ref)
    }
}

/// Parse and resolve `source` to its canonical AST. With an environment, aliases resolve and
/// positional read arguments bind by `signature.order`; without one, every read must be
/// labelled, which a printed body always is (`parse(print(ast)) = ast`, 15.6).
pub fn canonical_ast(source: &str, env: Option<&Env>) -> Result<Ast, Error> {
    let tokens = lex::lex(source)?;
    let ast = deep(tokens.len(), || {
        let tree = parse::parse(&tokens)?;
        resolve::resolve(&tree, env)
    });
    match env {
        Some(env) => ast.map_err(|e| env_name_hint(e, env)),
        None => ast,
    }
}

/// Item 34: an unqualified user function name gets the qualified name or `@alias` that `env`
/// knows, in place of the generic forms the parser gives. Other errors are unchanged.
fn env_name_hint(err: Error, env: &Env) -> Error {
    let qualified: Vec<&str> = env.functions.keys().map(String::as_str).collect();
    name_hint(err, &qualified, &env.aliases)
}

/// The name hint over the qualified function names and the aliases a caller knows (item 34). An
/// unknown name with no known form keeps the parser's generic hint.
pub(crate) fn name_hint(
    mut err: Error,
    qualified: &[&str],
    aliases: &std::collections::BTreeMap<String, String>,
) -> Error {
    if err.code != Code::UnknownFunction {
        return err;
    }
    let Some((name, _)) = err.detail.split_once(" is not a built-in") else {
        return err;
    };
    let mut forms: Vec<String> =
        qualified.iter().filter(|q| q.rsplit('/').next() == Some(name)).map(|q| q.to_string()).collect();
    forms.extend(aliases.iter().filter(|(_, t)| t.rsplit('/').next() == Some(name)).map(|(a, _)| format!("@{a}")));
    if !forms.is_empty() {
        err.detail = format!(
            "{name} is not a built-in; user functions are written qualified or as @alias; write {}",
            forms.join(" or ")
        );
    }
    err
}

/// The pinned reads (16.3, `super`) a body makes, as (function name, function hash), after lexing
/// and parsing it: what an environment needs by hash ([`Env::add_pinned`]) to check a stored body.
pub fn pinned_reads(source: &str) -> Result<Vec<(String, String)>, Error> {
    Ok(tree_pins(&parse_tree(source)?))
}

/// The parse tree of a body.
pub(crate) fn parse_tree(source: &str) -> Result<parse::Tree, Error> {
    let tokens = lex::lex(source)?;
    deep(tokens.len(), || parse::parse(&tokens))
}

/// The pinned reads (16.3, `super`) of a parse tree, as (function name, function hash).
pub(crate) fn tree_pins(tree: &parse::Tree) -> Vec<(String, String)> {
    tree.nodes
        .iter()
        .filter_map(|node| match node {
            parse::PNode::Read { name, pin: Some(pin), .. } => Some((name.clone(), pin.clone())),
            _ => None,
        })
        .collect()
}

/// What of a body decides whether its function can stop (15.12): whether it calls the built-in `stop`, and the
/// function hashes it reads by pin. A body that does not parse here is taken as one that can.
pub(crate) fn stopping(body: &str) -> (bool, Vec<String>) {
    let Ok(tree) = parse_tree(body) else { return (true, Vec::new()) };
    let own = tree.nodes.iter().any(|n| matches!(n, parse::PNode::Call { name, .. } if name == "stop"));
    (own, tree_pins(&tree).into_iter().map(|(_, hash)| hash).collect())
}

/// Whether a body may catch a fault (15.12): whether it calls the built-in `otherwise`, the one that does. A body that
/// does not parse here is taken as one that may.
#[cfg(feature = "engine")]
pub(crate) fn catches(body: &str) -> bool {
    let Ok(tree) = parse_tree(body) else { return true };
    tree.nodes.iter().any(|n| matches!(n, parse::PNode::Call { name, .. } if name == "otherwise"))
}

/// The names `source` reads, as written, after lexing and parsing it (datumesh-formula 0.6.2,
/// CONTRACT-next-patch item 16). Aliases stay in their `@` form, built-ins and variables are not
/// names, and a name is listed once. A method call `N(...).m(...)` yields the class `N` and the
/// method's function `N/m` (16.3); an aliased receiver yields `@a/N` and `@a/N/m`. A receiver that
/// is not itself a read (a variable, or a method's result) yields no method name, since its class
/// is known only after type checking; the reads inside it are still listed.
pub fn read_names(source: &str) -> Result<std::collections::BTreeSet<String>, Error> {
    Ok(collect_names(&parse_tree(source)?, &|alias: &str| Some(format!("@{alias}")), None))
}

/// The fully qualified names a parsed body reads (aliases resolved through `aliases`; an unknown
/// alias is left for resolution to report). Since spec-0.5.0 a
/// class name an object is written with, and the functions of its methods (`N/m`, 16.3), are
/// names too; `this` is the class `method_of`. Class names are looked up as classes by the
/// caller, functions as functions.
pub(crate) fn read_names_resolved(
    tree: &parse::Tree,
    aliases: &std::collections::BTreeMap<String, String>,
    method_of: Option<&str>,
) -> std::collections::BTreeSet<String> {
    collect_names(tree, &|alias: &str| aliases.get(alias).cloned(), method_of)
}

/// The collector both `read_names` and `read_names_resolved` use: `alias_name` gives an alias's
/// name (`None` leaves it out), `method_of` the class of `this`.
fn collect_names(
    tree: &parse::Tree,
    alias_name: &dyn Fn(&str) -> Option<String>,
    method_of: Option<&str>,
) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    for node in &tree.nodes {
        match node {
            parse::PNode::Read { name, alias, .. } => {
                if !*alias {
                    names.insert(name.clone());
                } else if let Some(n) = alias_name(name) {
                    names.insert(n);
                }
            }
            parse::PNode::Method { recv, name, qualified, .. } => {
                if *qualified {
                    names.insert(name.clone());
                    continue;
                }
                let class = match tree.get(*recv) {
                    parse::PNode::Read { name: c, alias, .. } => {
                        if *alias {
                            alias_name(c)
                        } else {
                            Some(c.clone())
                        }
                    }
                    parse::PNode::This => method_of.map(str::to_string),
                    _ => None,
                };
                if let Some(c) = class {
                    names.insert(format!("{c}/{name}"));
                    names.insert(c);
                }
            }
            _ => {}
        }
    }
    names
}

/// The classes the walk of a parsed body needs next and `env` does not have (16.3, "Links in a row").
pub(crate) fn unbound_classes(tree: &parse::Tree, env: &Env) -> Vec<String> {
    deep(tree.nodes.len(), || resolve::unbound_classes(tree, env))
}

/// Run `f`, on a thread with a large stack when the body is long enough to nest deeply: the
/// recursive descent at 256 levels needs more than the 2 MiB of a default thread in a debug
/// build. Where threads cannot be spawned, `f` runs on the caller's stack.
fn deep<T: Send>(tokens: usize, f: impl FnOnce() -> T + Send) -> T {
    const LONG: usize = 128;
    const STACK: usize = 64 << 20;
    if tokens <= LONG {
        return f();
    }
    let mut f = Some(f);
    let spawned = std::thread::scope(|s| {
        let run = || f.take().map(|f| f());
        match std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, run) {
            Ok(h) => Some(h.join()),
            Err(_) => None,
        }
    });
    match spawned {
        Some(Ok(Some(v))) => v,
        // A panic on the deep thread is the caller's panic.
        Some(Err(payload)) => std::panic::resume_unwind(payload),
        // No thread (a platform without them): the caller's stack.
        _ => match f.take() {
            Some(f) => f(),
            None => unreachable!("the closure ran on the deep thread"),
        },
    }
}

/// Check a formula descriptor (15.6), in this order: its canonical form of section 7
/// ([`DefineError::Descriptor`], with the core's code), `signature.order` (`E_FORMULA_ORDER`),
/// its body defined against `env`'s functions and aliases with the descriptor's own signature
/// (the body's codes), the body the print of its canonical AST followed by one LF
/// (`E_FORMULA_NOT_CANONICAL`), and exactly the derived inputs (`E_FORMULA_INPUTS`). A
/// descriptor of another language is `E_FORMULA_SYNTAX`.
pub fn check_descriptor(name: &str, descriptor: &Value, env: &Env) -> Result<Compiled, DefineError> {
    datumesh_core::FunctionDescriptor::from_value(descriptor).map_err(DefineError::Descriptor)?;
    let f = Function::from_value(descriptor).map_err(|e| Error::new(Code::Syntax, e.0))?;
    if f.lang != "formula" {
        return Err(Error::new(Code::Syntax, format!("code.lang is {}, not formula", f.lang)).into());
    }
    if f.signature.order.is_none() {
        return Err(Error::new(Code::Order, "a formula descriptor declares signature.order").into());
    }
    let mut env = env.clone();
    env.name = name.to_string();
    env.signature = f.signature.clone();
    env.stored_body = true;
    let c = define(&f.body, &env)?;
    if c.body != f.body {
        return Err(
            Error::new(Code::NotCanonical, format!("the body is not the print of its AST: {:?}", c.body)).into()
        );
    }
    if c.inputs != f.inputs {
        return Err(Error::new(Code::Inputs, format!("inputs are {:?}, derived {:?}", f.inputs, c.inputs)).into());
    }
    Ok(c)
}

/// Define a formula: lex, parse, resolve and check `source` against `env` (15.2-15.10), reporting
/// the first failure with its code (15.11).
pub fn define(source: &str, env: &Env) -> Result<Compiled, Error> {
    define_tree(&parse_tree(source).map_err(|e| env_name_hint(e, env))?, env)
}

/// As [`define`], for a parsed body.
pub(crate) fn define_tree(tree: &parse::Tree, env: &Env) -> Result<Compiled, Error> {
    let (ast, checked) = deep(tree.nodes.len(), || -> Result<(Ast, check::Checked), Error> {
        let ast = resolve::resolve(tree, Some(env))?;
        let checked = check::check(&ast, env)?;
        Ok((ast, checked))
    })
    .map_err(|e| env_name_hint(e, env))?;
    let returns = Returns {
        ty: match &checked.ty {
            Ty::Num(_) => Type::Number,
            Ty::Int => Type::Integer,
            Ty::Year => Type::Year,
            Ty::Month => Type::Month,
            Ty::Str => Type::String,
            Ty::Bool => Type::Boolean,
            Ty::Date => Type::Date,
            Ty::Instant => Type::Instant,
            // Neither a slice nor a stop is a checked body's type.
            Ty::Blob | Ty::Slice(..) | Ty::Stop => Type::Blob,
        },
        unit: match &checked.ty {
            Ty::Num(u) => Some(u.text()),
            _ => None,
        },
    };
    Ok(Compiled {
        body: ast.body(),
        ast,
        inputs: checked.inputs,
        returns,
        asof_dependent: checked.asof_dependent,
        types: checked.types,
        via_classes: checked.via_classes,
        object_classes: checked.object_classes,
    })
}
