//! The evaluator (SPEC 15.12, 15.13): strict, left to right, with normative fuel, faults and
//! lineage, over an abstract [`World`].
//!
//! The world answers what a mesh knows: which function a name is bound to (and since when),
//! the version of a cell answering as of the evaluation asof or an explicit transaction time,
//! the members of a slice, and the versions of a stored cell; and it meters the request's
//! fuel. A computed cell, or a slice over a computed function, is evaluated by the world
//! (memoised, with cycle and depth limits): the evaluator only asks for versions. The evaluator
//! derives the lineage (receipt hashes and slice entries with their manifests), the latest
//! input `tx` and the receipt `asof` of 8.2 rule 2.
//!
//! The world's own errors (a store failure, an input not evaluated yet) pass through the
//! evaluator unchanged as [`Stop::World`].

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use datumesh_core::json::Value;
use datumesh_core::{ClassDescriptor, ClassKey, KeyValue, Scalar, Type};

use crate::ast::{Node, NodeId, Op, ReadArg};
use crate::builtins::{AGGREGATES, BY_SLICE};
use crate::calendar::{self, BusinessDays, Date, Micros, Roll, Weekend, DAY_MICROS};
use crate::check::{self, ConvertKind, KeyTy, NumUnit, Ty};
use crate::coverage::{EvalObserver, NoObserver};
use crate::decimal::{self, Decimal, Mode, RoundMode};
use crate::env::{Extent, Function};
use crate::{text, Code, Compiled};

/// Arguments of a cell: name to typed scalar.
pub type Args = BTreeMap<String, Scalar>;

/// The binding of a function name: the function and the start of the binding (an instant).
#[derive(Clone, Debug)]
pub struct Binding {
    /// The function the name resolves to.
    pub function: Arc<Function>,
    /// When the binding began.
    pub start: String,
}

/// The binding of a class name: the flattened class descriptor and the start of the binding
/// (an instant). Since spec-0.5.0 (16.3, 9.7): binding a class name binds each method `N/m` to
/// the method's function hash from the same instant.
#[derive(Clone, Debug)]
pub struct ClassBinding {
    /// The flattened descriptor the name resolves to.
    pub class: Arc<datumesh_core::ClassDescriptor>,
    /// Its class hash.
    pub class_hash: String,
    /// When the binding began.
    pub start: String,
}

/// A version of a cell: its value and the receipt that states it.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    /// The value.
    pub value: Scalar,
    /// The receipt hash (8.3).
    pub receipt_hash: String,
    /// The receipt's `tx`.
    pub tx: String,
    /// The receipt's `asof`.
    pub asof: String,
}

/// One cell: a function name and a complete argument map.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellKey {
    /// The fully qualified function name.
    pub name: String,
    /// The arguments.
    pub args: Args,
}

/// One argument of a slice pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternArg {
    /// Bound to a value.
    Value(Scalar),
    /// Open (`*`).
    Open,
    /// Bounded, both ends inclusive.
    Range(Scalar, Scalar),
}

/// A slice of a function: its name and the pattern of its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SliceKey {
    /// The fully qualified function name.
    pub name: String,
    /// The pattern, by argument name.
    pub args: BTreeMap<String, PatternArg>,
}

impl SliceKey {
    /// Whether a cell's arguments match the pattern (bound arguments equal, ranges containing).
    pub fn matches(&self, args: &Args) -> bool {
        if args.len() != self.args.len() {
            return false;
        }
        for (k, p) in &self.args {
            let Some(v) = args.get(k) else { return false };
            match p {
                PatternArg::Open => {}
                PatternArg::Value(x) => {
                    if x != v {
                        return false;
                    }
                }
                PatternArg::Range(lo, hi) => {
                    if v.ty() != lo.ty()
                        || cmp_scalar(v, lo) == std::cmp::Ordering::Less
                        || cmp_scalar(v, hi) == std::cmp::Ordering::Greater
                    {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Compare two scalars of one type in the type's order (15.13): numbers numerically, dates and
/// instants chronologically, strings by code point, `false` before `true`.
pub fn cmp_scalar(a: &Scalar, b: &Scalar) -> std::cmp::Ordering {
    match (a, b) {
        (Scalar::Number(x), Scalar::Number(y)) => match (Decimal::parse(x), Decimal::parse(y)) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => x.cmp(y),
        },
        (Scalar::Integer(x), Scalar::Integer(y)) => match (Decimal::parse(x), Decimal::parse(y)) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => x.cmp(y),
        },
        (Scalar::Boolean(x), Scalar::Boolean(y)) => x.cmp(y),
        // Two types are never equal (8.1): the types' own order.
        _ if a.ty() != b.ty() => a.ty().cmp(&b.ty()),
        _ => a.lexical().cmp(b.lexical()),
    }
}

/// The budget of a request (15.12): fuel used and its limit, shared by the computed inputs a
/// request evaluates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fuel {
    /// The limit.
    pub limit: u64,
    /// Fuel used so far.
    pub used: u64,
}

impl Fuel {
    /// A budget of `limit`.
    pub fn new(limit: u64) -> Fuel {
        Fuel { limit, used: 0 }
    }

    /// Charge `n`; `E_FORMULA_BUDGET` when the limit is exceeded.
    pub fn charge(&mut self, n: u64) -> Result<(), Code> {
        self.used = self.used.saturating_add(n);
        if self.used > self.limit {
            return Err(Code::Budget);
        }
        Ok(())
    }
}

/// Why an evaluation stopped: a formula code (a fault, an absence or a mesh failure of 15.11),
/// or the world's own error, passed through unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop<E> {
    /// A formula code.
    Code(Code),
    /// The world's error.
    World(E),
}

impl<E> From<Code> for Stop<E> {
    fn from(c: Code) -> Stop<E> {
        Stop::Code(c)
    }
}

impl<E> Stop<E> {
    /// The formula code, if it is one.
    pub fn code(&self) -> Option<Code> {
        match self {
            Stop::Code(c) => Some(*c),
            Stop::World(_) => None,
        }
    }
}

/// What the evaluator needs from the mesh. Phase B implements it over the engine.
///
/// Fuel (15.12) is the world's: the evaluator charges every node and built-in through
/// [`World::charge`], and the world charges reads as the table says (a single-cell read 1, a
/// slice read 1 + members, after the members are obtained) together with whatever evaluating
/// computed inputs costs.
pub trait World {
    /// The world's own error.
    type Error;

    /// The function `name` is bound to as of the evaluation asof, or as of the transaction time
    /// `at` when given (the `T` of `asof(cell, T)`), and when that binding began; `None` when it
    /// is not bound then.
    fn function(&mut self, name: &str, at: Option<&str>) -> Result<Option<Binding>, Self::Error>;

    /// The version of `cell` answering as of the evaluation asof, or as of the transaction time
    /// `at` when given (`asof(cell, T)`); `None` when the cell has no value. A computed cell is
    /// evaluated by the world, and its faults are returned. Costs 1.
    fn read(&mut self, cell: &CellKey, at: Option<&str>) -> Result<Option<Version>, Stop<Self::Error>>;

    /// The members of a slice as of the evaluation asof (15.13): for a stored function, its cells
    /// matching the pattern with a version answering as of the asof; for any other, the cells of
    /// the declared extent within the pattern ([`extent_cells`]), every one evaluated, and
    /// `E_FORMULA_ABSENT` when one has no value. Provisional (15.12): a member that stopped makes it
    /// `E_FORMULA_STOP`, the first in key order, and where the function can stop a member without a value does
    /// not end the read. Costs 1 + members.
    fn members(&mut self, slice: &SliceKey) -> Result<Vec<(Args, Version)>, Stop<Self::Error>>;

    /// The members of a slice of a computed function at `cells` (15.13, `for_each`), as of the evaluation asof: the
    /// cells the lists of a `for_each` give, each within the pattern, in key order and once. Every one is evaluated,
    /// in that order, and the first without a value is `E_FORMULA_ABSENT`; those after it are neither evaluated
    /// nor charged. Costs 1 + members, after they are obtained. Provided: a world that cannot read so,
    /// `E_FORMULA_UNSUPPORTED`.
    fn members_at(&mut self, slice: &SliceKey, cells: &[Args]) -> Result<Vec<(Args, Version)>, Stop<Self::Error>> {
        let _ = (slice, cells);
        Err(Stop::Code(Code::Unsupported))
    }

    /// The members of a slice of a stored function whose value is `value`, of the function's type (15.13, `where`), as of
    /// the evaluation asof: the same type and the same canonical text. One recorded with a value of another type is
    /// passed over. Costs 1 + the members found, after they are obtained, and nothing for the cells that do not have the
    /// value. Provided: a world that cannot read so, `E_FORMULA_UNSUPPORTED`. Provisional.
    fn members_where(&mut self, slice: &SliceKey, value: &Scalar) -> Result<Vec<(Args, Version)>, Stop<Self::Error>> {
        let _ = (slice, value);
        Err(Stop::Code(Code::Unsupported))
    }

    /// The members of a slice of a stored function at `keys` of its open or ranged arguments `names` (15.13, a `for_each`
    /// whose every list is a `where`), as of the evaluation asof. Both are ascending and without a repeat, each key has a
    /// value for each name and is within the pattern. A key without a member is `E_FORMULA_ABSENT`. Costs 1 + members,
    /// after they are obtained. Provided: a world that cannot read so, `E_FORMULA_UNSUPPORTED`. Provisional.
    fn members_at_keys(
        &mut self,
        slice: &SliceKey,
        names: &[String],
        keys: &[Vec<Scalar>],
    ) -> Result<Vec<(Args, Version)>, Stop<Self::Error>> {
        let _ = (slice, names, keys);
        Err(Stop::Code(Code::Unsupported))
    }

    /// The `(tx, asof)` of the departure of each cell of the slice that does not have `value` as of the evaluation asof
    /// and had it as of an earlier time (15.13, 8.2): the version or withdrawal that first answered after the last one with
    /// the value. It counts for the receipt's time as an input does. Free. Provided: none, for a world that keeps the
    /// time of a receipt itself or has no older versions. Provisional.
    fn departed(&mut self, slice: &SliceKey, value: &Scalar) -> Result<Vec<(String, String)>, Stop<Self::Error>> {
        let _ = (slice, value);
        Ok(Vec::new())
    }

    /// [`World::withdrawn_in_slice`], only of the cells at `keys` of the arguments `names`, as
    /// [`World::members_at_keys`] takes them. Free. Provided: none. Provisional.
    fn withdrawn_at_keys(
        &mut self,
        slice: &SliceKey,
        names: &[String],
        keys: &[Vec<Scalar>],
    ) -> Result<Vec<(String, String)>, Stop<Self::Error>> {
        let _ = (slice, names, keys);
        Ok(Vec::new())
    }

    /// The `(tx, asof)` of each stored cell matching the slice whose latest version as of the
    /// evaluation asof is a withdrawal (SPEC 8.2, since `spec-0.7.0`, D123): such a withdrawal left a
    /// member out of the read, so it counts for the receipt's time as an input does, though it is no
    /// input. A withdrawal outside the slice's range is not given. Free (no fuel). Provided: none, for
    /// a world with no withdrawals.
    fn withdrawn_in_slice(&mut self, slice: &SliceKey) -> Result<Vec<(String, String)>, Stop<Self::Error>> {
        let _ = slice;
        Ok(Vec::new())
    }

    /// The versions of a stored cell with `tx` in `[from, to]`, as known as of the evaluation
    /// asof, ascending by `tx`. Costs 1 + versions.
    fn versions(&mut self, cell: &CellKey, from: &str, to: &str) -> Result<Vec<Version>, Stop<Self::Error>>;

    /// Told that a stored value of the function `name` is of type `given`, not of the `declared` one (8.1), before the
    /// evaluation fails with `E_RETURN_TYPE`: for the world's message. Provided: nothing.
    fn wrong_type(&mut self, name: &str, declared: Type, given: Type) {
        let _ = (name, declared, given);
    }

    /// Told the text of the evaluated body's own `stop` (15.12), before the evaluation ends with
    /// [`Code::Stop`]: a stop that a read gave ends it with that code and without this. Provided: nothing.
    /// Provisional.
    fn stopped(&mut self, text: &str) {
        let _ = text;
    }

    /// Charge `n` units of fuel; `E_FORMULA_BUDGET` when the request's budget is exceeded.
    fn charge(&mut self, n: u64) -> Result<(), Code>;

    /// The evaluation asof, for [`evaluate_value`], which asks only when the body needs it:
    /// `asof()`, a bounded `latest`, and the order of `E_FORMULA_FUTURE` before a failure of the
    /// cell's arguments in `asof(c, T)` and `versions(c, from, to)` (15.13). [`evaluate`] is
    /// given the asof and never asks.
    fn asof(&mut self) -> Result<String, Stop<Self::Error>>;

    /// Whether the world's error says that a read cell has no value, so that the evaluation
    /// has none either (the order of `E_FORMULA_FUTURE` applies to it as to a code). Provided:
    /// `false`.
    fn no_value(error: &Self::Error) -> bool {
        let _ = error;
        false
    }

    /// The content of the blob whose SHA-256 is `sha256` and length `length`, from the world's
    /// resolver (a mesh's store, a verifier's offered content), for `text_of` (15.7,
    /// spec-0.4.2); `None` when it has none. The evaluator accepts it only when its length and hash are the blob's, and
    /// otherwise reports `E_FORMULA_BLOB_UNAVAILABLE`, as for `None`. Free (`text_of` charges
    /// for the content). Provided: `None`.
    fn blob(&mut self, sha256: &str, length: u64) -> Result<Option<Vec<u8>>, Stop<Self::Error>> {
        let _ = (sha256, length);
        Ok(None)
    }

    /// A read's name resolved to `binding` (as of the evaluation asof, or as of `T` in
    /// `asof(c, T)`): when the body was compiled against another function for that name, the
    /// world checks the body again (15.8: "a callee name rebound since define time is checked
    /// again, with the same codes") and gives the compiled body to continue with, or the code.
    /// Provided: no check (a world whose bindings are those the body was compiled against).
    fn rebound(&mut self, name: &str, binding: &Binding) -> Result<Option<Arc<Compiled>>, Stop<Self::Error>> {
        let _ = (name, binding);
        Ok(None)
    }

    /// The class `name` is bound to as of the evaluation asof, or as of the transaction time `at`
    /// when given, and when that binding began; `None` when it is not bound then. A dispatch
    /// (16.6) asks for the classes of its set, to decode the key it dispatches on and to check
    /// that `<class>/m` is bound to the class's method hash. Free. Since spec-0.5.0. Provided:
    /// `None` (a world without classes).
    fn class(&mut self, name: &str, at: Option<&str>) -> Result<Option<ClassBinding>, Self::Error> {
        let _ = (name, at);
        Ok(None)
    }

    /// The name a class hash is bound to, as of the evaluation asof (`None`) or the transaction time `at`,
    /// when the world knows it: a dispatch on an inherited method finds the class that defines it through
    /// the parent hashes, each named by this (16.3, K5). Free. Since the classes round. Provided: `None`.
    fn class_name(&mut self, class_hash: &str, at: Option<&str>) -> Result<Option<String>, Self::Error> {
        let _ = (class_hash, at);
        Ok(None)
    }

    /// The flattened class descriptor with this class hash, bound to a name or not, as of `at` (`None`:
    /// the evaluation asof). Whether an inherited method is an override is decided from it (K5). Free.
    /// Since the classes round. Provided: `None`.
    fn class_descriptor(&mut self, class_hash: &str, at: Option<&str>) -> Result<Option<ClassDescriptor>, Self::Error> {
        let _ = (class_hash, at);
        Ok(None)
    }

    /// The function with this function hash, for a read pinned to it (`super`, 16.3): a pinned read
    /// relies on no binding, so the function is found by its hash and not through a name (the
    /// binding of `P/m` may be another function, or none, at the asof). Free. Since spec-0.5.0.
    /// Provided: `None`.
    fn function_by_hash(&mut self, fn_hash: &str) -> Result<Option<Arc<Function>>, Self::Error> {
        let _ = fn_hash;
        Ok(None)
    }

    /// The version of `cell` as a cell of the function with hash `fn_hash`, as of the evaluation
    /// asof: a read pinned to that function (16.3), costing 1 as a read does, whose binding start is
    /// not an `asof` candidate (8.2 rule 2: no binding was relied on). Since spec-0.5.0. Provided: a
    /// world that cannot read by hash, `E_FORMULA_UNSUPPORTED` (the engine 0.4 `Inputs` read by name
    /// only).
    fn read_pinned(&mut self, fn_hash: &str, cell: &CellKey) -> Result<Option<Version>, Stop<Self::Error>> {
        let _ = (fn_hash, cell);
        Err(Stop::Code(Code::Unsupported))
    }
}

/// A slice manifest (15.13): the slice object and its members' receipt hashes, ascending.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// The `inputs` entry `slice:<slice id>:<members hash>`.
    pub entry: String,
    /// The slice object (4.4).
    pub slice: Value,
    /// The member receipt hashes, ascending.
    pub members: Vec<String>,
}

impl Manifest {
    /// `{"members": [...], "slice": {...}}`.
    pub fn to_value(&self) -> Value {
        Value::Object(vec![
            ("members".to_string(), Value::Array(self.members.iter().map(|m| Value::String(m.clone())).collect())),
            ("slice".to_string(), self.slice.clone()),
        ])
    }
}

/// The result of evaluating a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// The value.
    pub value: Scalar,
    /// The receipt's `inputs`: the receipt hashes and slice entries read, ascending.
    pub lineage: Vec<String>,
    /// The manifest of every slice entry.
    pub manifests: Vec<Manifest>,
    /// The latest `tx` among the input receipts (slice members included), if any.
    pub tx: Option<String>,
    /// The receipt `asof` of 8.2 rule 2.
    pub receipt_asof: String,
}

/// The evaluator's memory per member of a slice value with `keys` key arguments: the key tuple
/// and the value, inline (the text of strings and blobs, and slices' own vectors, besides).
pub fn member_bytes(keys: usize) -> usize {
    std::mem::size_of::<(Vec<V>, V)>() + keys * std::mem::size_of::<V>()
}

/// The smallest instant, the `tx` and `asof` of a receipt that read nothing.
pub const ZERO_INSTANT: &str = "0001-01-01T00:00:00.000000Z";

/// Evaluate a defined function at `args` as of `asof`, over `world`.
pub fn evaluate<W: World + ?Sized>(
    compiled: &Compiled,
    function: &Function,
    args: &Args,
    asof: &str,
    world: &mut W,
) -> Result<Outcome, Stop<W::Error>> {
    evaluate_observed(compiled, function, args, asof, world, &mut NoObserver)
}

/// [`evaluate`] with an observer, told each branch arm of the function's own body as it is
/// taken (the arms of the callees are not reported). The result is the same as [`evaluate`]'s.
pub fn evaluate_observed<W: World + ?Sized>(
    compiled: &Compiled,
    function: &Function,
    args: &Args,
    asof: &str,
    world: &mut W,
    observer: &mut dyn EvalObserver,
) -> Result<Outcome, Stop<W::Error>> {
    let a = calendar::parse_instant(asof).ok_or(Stop::Code(Code::Domain))?;
    let mut ev = Eval::new(compiled, function, args, Some(a), true, world, observer)?;
    let v = ev.node(compiled.ast.root)?;
    let value = typed(&v, function.signature.returns)?;
    let mut receipt_asof = ev.max_asof.clone();
    for start in ev.bindings.values() {
        if receipt_asof.as_deref().is_none_or(|r| start.as_str() > r) {
            receipt_asof = Some(start.clone());
        }
    }
    let receipt_asof = if compiled.asof_dependent {
        asof.to_string()
    } else {
        receipt_asof.unwrap_or_else(|| ZERO_INSTANT.to_string())
    };
    Ok(Outcome {
        value,
        lineage: ev.lineage.into_iter().collect(),
        manifests: ev.manifests.into_values().collect(),
        tx: ev.max_tx,
        receipt_asof,
    })
}

/// Evaluate a defined function at `args` over `world`, giving only the value: the world (the
/// engine) keeps the lineage, `tx` and `asof` of what it answered, and gives the evaluation
/// asof only when the body needs it ([`World::asof`]). Faults, fuel and every read are as in
/// [`evaluate`].
pub fn evaluate_value<W: World + ?Sized>(
    compiled: &Compiled,
    function: &Function,
    args: &Args,
    world: &mut W,
) -> Result<Scalar, Stop<W::Error>> {
    let mut none = NoObserver;
    let mut ev = Eval::new(compiled, function, args, None, false, world, &mut none)?;
    let v = ev.node(compiled.ast.root)?;
    Ok(typed(&v, function.signature.returns)?)
}

impl<'a, W: World + ?Sized> Eval<'a, W> {
    fn new(
        compiled: &'a Compiled,
        function: &Function,
        args: &Args,
        asof: Option<Micros>,
        track: bool,
        world: &'a mut W,
        obs: &'a mut dyn EvalObserver,
    ) -> Result<Eval<'a, W>, Stop<W::Error>> {
        let mut scope = Vec::new();
        for (name, decl) in &function.signature.args {
            let s = args.get(name).ok_or(Stop::Code(Code::Domain))?;
            if s.ty() != decl.ty {
                return Err(Code::Type.into());
            }
            key_checked(decl.extras.key_normalisation, s)?;
            scope.push((name.clone(), from_scalar(s)?));
        }
        Ok(Eval {
            c: compiled,
            over: None,
            world,
            asof,
            track,
            scope,
            lineage: BTreeSet::new(),
            manifests: BTreeMap::new(),
            max_tx: None,
            max_asof: None,
            bindings: BTreeMap::new(),
            obs,
        })
    }
}

// -------------------------------------------------------------------------------------------
// Values.

/// A value inside a body: a scalar or a slice.
#[derive(Clone, Debug)]
enum V {
    Num(Decimal),
    Str(String),
    Bool(bool),
    Date(Date),
    Instant(Micros),
    Blob(String),
    /// A year, `YYYY` (spec-0.7.3).
    Year(String),
    /// A month, `YYYY-MM` (spec-0.7.3).
    Month(String),
    Slice(Rc<SliceV>),
}

/// A group of a slice's members: the other keys' values and the group's members.
type Group<T> = (Vec<V>, Vec<T>);

/// A read's value and the values of the arguments it binds, by name.
type ReadAndBound = (V, Vec<(String, Scalar)>);

/// A slice value: its keys and its members, ascending by key tuple.
#[derive(Debug)]
struct SliceV {
    keys: Vec<KeyTy>,
    members: Vec<(Vec<V>, V)>,
}

/// A string argument's value under its `key_normalisation` (7, 16.4): a value that is not
/// canonical is the fault `E_FORMULA_KEY` (15.12), which the cell memoizes like any fault.
fn key_checked(rule: Option<datumesh_core::KeyNormalisation>, v: &impl KeyValueText) -> Result<(), Code> {
    match (rule, v.text()) {
        (Some(rule), Some(text)) if rule.check(text).is_err() => Err(Code::Key),
        _ => Ok(()),
    }
}

/// A scalar's string value, when it is one (for [`key_checked`]).
trait KeyValueText {
    fn text(&self) -> Option<&str>;
}

impl KeyValueText for Scalar {
    fn text(&self) -> Option<&str> {
        match self {
            Scalar::String(s) => Some(s),
            _ => None,
        }
    }
}

impl KeyValueText for V {
    fn text(&self) -> Option<&str> {
        match self {
            V::Str(s) => Some(s),
            _ => None,
        }
    }
}

fn from_scalar(s: &Scalar) -> Result<V, Code> {
    Ok(match s {
        Scalar::Number(n) => V::Num(Decimal::parse(n).ok_or(Code::Domain)?),
        Scalar::String(t) => V::Str(t.clone()),
        Scalar::Boolean(b) => V::Bool(*b),
        Scalar::Date(d) => V::Date(Date::parse(d).ok_or(Code::Domain)?),
        Scalar::Instant(i) => V::Instant(calendar::parse_instant(i).ok_or(Code::Domain)?),
        Scalar::Blob(b) => V::Blob(b.clone()),
        Scalar::Integer(n) => V::Num(Decimal::parse(n).ok_or(Code::Domain)?),
        Scalar::Year(y) => V::Year(y.clone()),
        Scalar::Month(m) => V::Month(m.clone()),
        _ => return Err(Code::Domain),
    })
}

fn to_scalar(v: &V) -> Result<Scalar, Code> {
    let (t, s) = match v {
        V::Num(d) => (Type::Number, d.to_canonical()),
        V::Str(s) => (Type::String, s.clone()),
        V::Bool(b) => return Ok(Scalar::Boolean(*b)),
        V::Date(d) => (Type::Date, d.text()),
        V::Instant(i) => (Type::Instant, calendar::instant_text(*i).ok_or(Code::Range)?),
        V::Blob(b) => (Type::Blob, b.clone()),
        V::Year(y) => (Type::Year, y.clone()),
        V::Month(m) => (Type::Month, m.clone()),
        V::Slice(_) => return Err(Code::Type),
    };
    Scalar::from_lexical(t, &s).map_err(|_| Code::Range)
}

/// The order of two values of one type. The checker gives both sides one type and every value read is held to its
/// function's (8.1), so two kinds do not meet here; if they did they would be ordered by kind and never equal, and a
/// comparison written in a body refuses them ([`scalar_op`]).
fn cmp_v(a: &V, b: &V) -> std::cmp::Ordering {
    match (a, b) {
        (V::Num(x), V::Num(y)) => x.cmp(y),
        (V::Str(x), V::Str(y)) => x.cmp(y),
        (V::Bool(x), V::Bool(y)) => x.cmp(y),
        (V::Date(x), V::Date(y)) => x.cmp(y),
        (V::Instant(x), V::Instant(y)) => x.cmp(y),
        (V::Blob(x), V::Blob(y)) => x.cmp(y),
        // Years and months are fixed-width text, ordered as their text (spec-0.7.3, 15.13).
        (V::Year(x), V::Year(y)) | (V::Month(x), V::Month(y)) => x.cmp(y),
        _ => kind(a).cmp(&kind(b)),
    }
}

/// The kind of a value: two of different kinds have no order between them.
fn kind(v: &V) -> u8 {
    match v {
        V::Num(_) => 0,
        V::Str(_) => 1,
        V::Bool(_) => 2,
        V::Date(_) => 3,
        V::Instant(_) => 4,
        V::Blob(_) => 5,
        V::Year(_) => 6,
        V::Month(_) => 7,
        V::Slice(_) => 8,
    }
}

fn eq_v(a: &V, b: &V) -> bool {
    !matches!(a, V::Slice(_)) && cmp_v(a, b) == std::cmp::Ordering::Equal
}

fn cmp_keys(a: &[V], b: &[V]) -> std::cmp::Ordering {
    for (x, y) in a.iter().zip(b) {
        match cmp_v(x, y) {
            std::cmp::Ordering::Equal => {}
            o => return o,
        }
    }
    a.len().cmp(&b.len())
}

fn num(v: &V) -> Result<&Decimal, Code> {
    match v {
        V::Num(d) => Ok(d),
        _ => Err(Code::Type),
    }
}

fn int_of(v: &V) -> Result<i64, Code> {
    let d = num(v)?;
    if !d.is_integer() {
        return Err(Code::Domain);
    }
    d.to_i64().ok_or(Code::Domain)
}

fn int(n: i64) -> Decimal {
    Decimal::from_i64(n)
}

/// Microseconds per unit of a time unit (bare: seconds); `wk` is seven days (spec-0.7.3).
fn micros_per(u: Option<&NumUnit>) -> i64 {
    match u.and_then(|u| match u {
        NumUnit::Known(x) => x.single().map(str::to_string),
        _ => None,
    }) {
        Some(s) if s == "min" => 60_000_000,
        Some(s) if s == "h" => 3_600_000_000,
        Some(s) if s == "d" => DAY_MICROS,
        Some(s) if s == "wk" => 7 * DAY_MICROS,
        _ => 1_000_000,
    }
}

/// Days per unit of a date's step: a week is seven days (spec-0.7.3, D140), a day one.
fn date_days_factor(u: Option<&NumUnit>) -> i64 {
    match u {
        Some(NumUnit::Known(x)) if x.single() == Some("wk") => 7,
        _ => 1,
    }
}

fn num_unit(t: Option<&Ty>) -> Option<&NumUnit> {
    match t {
        Some(Ty::Num(u)) => Some(u),
        Some(Ty::Slice(e, _)) => match &**e {
            Ty::Num(u) => Some(u),
            _ => None,
        },
        _ => None,
    }
}

/// A duration in microseconds, exact, from a number in `u`.
fn duration_micros(d: &Decimal, u: Option<&NumUnit>) -> Decimal {
    decimal::mul_exact(d, &int(micros_per(u)))
}

fn date_of_days(d: Date, n: i64) -> Result<Date, Code> {
    Date::from_ordinal(d.ordinal().checked_add(n).ok_or(Code::Range)?).ok_or(Code::Range)
}

fn instant_ok(us: i128) -> Result<Micros, Code> {
    if us < i128::from(calendar::min_instant()) || us > i128::from(calendar::max_instant()) {
        return Err(Code::Range);
    }
    Ok(us as Micros)
}

/// Seconds between two instants, exact.
fn seconds(a: Micros, b: Micros) -> Decimal {
    let diff = Decimal::from_i128(i128::from(a) - i128::from(b));
    diff.scale10(-6)
}

// -------------------------------------------------------------------------------------------
// The evaluator.

struct Eval<'a, W: World + ?Sized> {
    c: &'a Compiled,
    /// The body checked again after a callee was rebound ([`World::rebound`]): its types.
    over: Option<Arc<Compiled>>,
    world: &'a mut W,
    /// The evaluation asof, once known.
    asof: Option<Micros>,
    /// Whether lineage and manifests are derived ([`evaluate`]) or left to the world.
    track: bool,
    scope: Vec<(String, V)>,
    lineage: BTreeSet<String>,
    manifests: BTreeMap<String, Manifest>,
    max_tx: Option<String>,
    max_asof: Option<String>,
    bindings: BTreeMap<String, String>,
    /// Told of each branch arm of this body that is taken.
    obs: &'a mut dyn EvalObserver,
}

/// A narrowing of a lookup's slice read along its dimension (15.13).
struct Narrow {
    key: String,
    lo: V,
    hi: V,
}

/// The result of an evaluation step.
type R<T, E> = Result<T, Stop<E>>;

impl<W: World + ?Sized> Eval<'_, W> {
    fn charge(&mut self, n: u64) -> Result<(), Code> {
        self.world.charge(n)
    }

    /// Reports the arm `arm` of the branch point `id` of this body.
    fn observe(&mut self, id: NodeId, arm: usize) {
        self.obs.branch_taken(id, arm);
    }

    /// The classes of the link of the `follow` at `id`, when its values are object keys (15.13).
    fn via_classes(&self, id: NodeId) -> Option<&Vec<String>> {
        match &self.over {
            Some(c) => c.via_classes.get(&id),
            None => self.c.via_classes.get(&id),
        }
    }

    fn ty(&self, id: NodeId) -> Option<&Ty> {
        match &self.over {
            Some(c) => c.type_of(id),
            None => self.c.type_of(id),
        }
    }

    /// The evaluation asof, asked of the world the first time it is needed.
    fn now(&mut self) -> R<Micros, W::Error> {
        if let Some(a) = self.asof {
            return Ok(a);
        }
        let text = self.world.asof()?;
        let a = calendar::parse_instant(&text).ok_or(Stop::Code(Code::Domain))?;
        self.asof = Some(a);
        Ok(a)
    }

    /// The asof once loaded (`now` was called before).
    fn known_asof(&self) -> Result<Micros, Code> {
        self.asof.ok_or(Code::Domain)
    }

    /// `E_FORMULA_FUTURE` is reported before anything after the times (15.13): when the asof
    /// is not known yet and a later step failed with a code, `T` after the asof is the failure.
    fn future_first(&mut self, t: Micros, e: Stop<W::Error>) -> Stop<W::Error> {
        let reportable = match &e {
            Stop::Code(_) => true,
            Stop::World(w) => W::no_value(w),
        };
        if !reportable {
            return e;
        }
        match self.now() {
            Ok(a) if t > a => Stop::Code(Code::Future),
            Ok(_) => e,
            Err(x) => x,
        }
    }

    /// A node's value (spec-0.7.3): a value of an integer type is checked as one.
    fn node(&mut self, id: NodeId) -> R<V, W::Error> {
        let v = self.node_raw(id)?;
        self.checked_int(id, v)
    }

    fn checked_int(&self, id: NodeId, v: V) -> R<V, W::Error> {
        if let (V::Num(d), Some(Ty::Int)) = (&v, self.ty(id)) {
            integer_checked(d)?;
        }
        Ok(v)
    }

    fn node_raw(&mut self, id: NodeId) -> R<V, W::Error> {
        let ast = &self.c.ast;
        // Binary spines, iteratively: charge every node of the spine top-down, then evaluate the
        // bottom operand and each right operand in turn (left to right).
        if let Node::Op { op, args } = ast.node(id) {
            if args.len() == 2 && *op != Op::Pow {
                let mut spine = Vec::new();
                let mut cur = id;
                while let Node::Op { op, args } = ast.node(cur) {
                    if args.len() != 2 || *op == Op::Pow {
                        break;
                    }
                    self.charge(1)?;
                    spine.push((cur, *op, args[0], args[1]));
                    cur = args[0];
                }
                let mut acc = self.node(cur)?;
                for (nid, op, l, r) in spine.into_iter().rev() {
                    acc = self.binary(nid, op, acc, l, r)?;
                    acc = self.checked_int(nid, acc)?;
                }
                return Ok(acc);
            }
        }
        self.charge(1)?;
        match ast.node(id) {
            Node::Num { value, .. } => {
                // A bare literal where a year is expected is a year (spec-0.7.3).
                if let Some(Ty::Year) = self.ty(id) {
                    let n: i64 = value.parse().map_err(|_| Stop::Code(Code::Domain))?;
                    return Ok(year_text(n)?);
                }
                Ok(V::Num(Decimal::parse(value).ok_or(Stop::Code(Code::Domain))?))
            }
            Node::Str(s) => Ok(V::Str(s.clone())),
            Node::Bool(b) => Ok(V::Bool(*b)),
            Node::Date(s) => Ok(V::Date(Date::parse(s).ok_or(Stop::Code(Code::Domain))?)),
            Node::Instant(s) => Ok(V::Instant(calendar::parse_instant(s).ok_or(Stop::Code(Code::Domain))?)),
            Node::Var(n) => {
                self.scope.iter().rev().find(|(m, _)| m == n).map(|(_, v)| v.clone()).ok_or(Stop::Code(Code::Domain))
            }
            Node::Op { op, args } => match op {
                Op::Neg => {
                    // A chain of minus signs, iteratively.
                    let mut n = 1u64;
                    let mut cur = args[0];
                    while let Node::Op { op: Op::Neg, args } = ast.node(cur) {
                        self.charge(1)?;
                        n += 1;
                        cur = args[0];
                    }
                    let mut v = self.node(cur)?;
                    for _ in 0..n {
                        v = self.neg(v)?;
                    }
                    Ok(v)
                }
                Op::Not => match self.node(args[0])? {
                    V::Bool(b) => Ok(V::Bool(!b)),
                    _ => Err(Code::Type.into()),
                },
                Op::Pow => {
                    let b = self.node(args[0])?;
                    let x = self.node(args[1])?;
                    let (b, x) = (num(&b)?, num(&x)?);
                    if x.is_integer() {
                        let n = x.to_i64().unwrap_or(i64::MAX);
                        if n.unsigned_abs() <= 1024 {
                            self.charge(n.unsigned_abs())?;
                        }
                        Ok(V::Num(decimal::power_int(b, x)?))
                    } else {
                        self.charge(130)?;
                        Ok(V::Num(decimal::pow_expln(b, x)?))
                    }
                }
                _ => unreachable!("binary operators are evaluated as spines"),
            },
            Node::If { cond, then, els } => match self.node(*cond)? {
                V::Bool(true) => {
                    self.observe(id, 0);
                    self.node(*then)
                }
                V::Bool(false) => {
                    self.observe(id, 1);
                    self.node(*els)
                }
                _ => Err(Code::Type.into()),
            },
            Node::Let { name, value, body } => {
                let v = self.node(*value)?;
                self.scope.push((name.clone(), v));
                let r = self.node(*body);
                self.scope.pop();
                r
            }
            Node::Read { .. } => self.read(id, None),
            Node::Dispatch { on, method, classes, args } => self.dispatch(*on, method, classes, args),
            Node::Call { fn_name, args, named } => self.call(id, fn_name, args, named),
            Node::Object { class, keys } => self.object(class, keys),
            Node::Lambda { .. } | Node::Agg(_) | Node::Key(_) => Err(Code::Type.into()),
        }
    }

    /// An object as a value (16.3): its key encoding (16.5), from the values of its keys in ascending order of
    /// name. A key not canonical under its rule, or not a key of its class, is `E_FORMULA_KEY`; an encoding
    /// longer than a string may be is `E_FORMULA_RANGE`.
    fn object(&mut self, class: &str, keys: &[(String, NodeId)]) -> R<V, W::Error> {
        let mut pairs = Vec::with_capacity(keys.len());
        for (name, x) in keys {
            let v = self.node(*x)?;
            let classes = self.object_classes();
            let value = match (classes.get(class).and_then(|d| d.keys.get(name)), &v) {
                (Some(ClassKey::Scalar { ty, .. }), v) => KeyValue::Scalar(typed(v, *ty)?),
                (Some(ClassKey::Class(_)), V::Str(t)) => {
                    let o = datumesh_core::parse_object_key(t).map_err(|_| Stop::Code(Code::Key))?;
                    if datumesh_core::format_object_key(&o) != *t {
                        return Err(Code::Key.into());
                    }
                    KeyValue::Object(o)
                }
                _ => return Err(Code::Type.into()),
            };
            pairs.push((name.clone(), value));
        }
        let obj = datumesh_core::ObjectKey::new(class, pairs).map_err(|_| Stop::Code(Code::Key))?;
        crate::resolve::check_encoding(self.object_classes(), &obj).map_err(|_| Stop::Code(Code::Key))?;
        let text = datumesh_core::format_object_key(&obj);
        if text.len() > text::MAX_STRING_BYTES {
            return Err(Code::Range.into());
        }
        Ok(V::Str(text))
    }

    /// The classes of the objects the body writes as values.
    fn object_classes(&self) -> &crate::Classes {
        match &self.over {
            Some(c) => &c.object_classes,
            None => &self.c.object_classes,
        }
    }

    fn neg(&self, v: V) -> Result<V, Code> {
        match v {
            V::Num(d) => Ok(V::Num(decimal::negate(&d)?)),
            V::Slice(s) => {
                let mut members = Vec::with_capacity(s.members.len());
                for (k, m) in &s.members {
                    members.push((k.clone(), V::Num(decimal::negate(num(m)?)?)));
                }
                Ok(V::Slice(Rc::new(SliceV { keys: s.keys.clone(), members })))
            }
            _ => Err(Code::Type),
        }
    }

    /// A binary operator node `nid` with its left value and its operand nodes.
    fn binary(&mut self, nid: NodeId, op: Op, l: V, lid: NodeId, rid: NodeId) -> R<V, W::Error> {
        match op {
            Op::And | Op::Or => {
                let lb = matches!(l, V::Bool(true));
                if !matches!(l, V::Bool(_)) {
                    return Err(Code::Type.into());
                }
                if (op == Op::And && !lb) || (op == Op::Or && lb) {
                    return Ok(V::Bool(lb));
                }
                match self.node(rid)? {
                    V::Bool(b) => Ok(V::Bool(b)),
                    _ => Err(Code::Type.into()),
                }
            }
            _ => {
                let r = self.node(rid)?;
                let _ = nid;
                let lu = num_unit(self.ty(lid)).cloned();
                let ru = num_unit(self.ty(rid)).cloned();
                Ok(self.apply(op, &l, &r, lu.as_ref(), ru.as_ref())?)
            }
        }
    }

    /// An operator over two values; slices join (15.13).
    fn apply(&self, op: Op, l: &V, r: &V, lu: Option<&NumUnit>, ru: Option<&NumUnit>) -> Result<V, Code> {
        match (l, r) {
            (V::Slice(a), V::Slice(b)) => {
                // An inner join on keys.
                let mut members = Vec::new();
                let mut j = 0;
                for (k, x) in &a.members {
                    while j < b.members.len() && cmp_keys(&b.members[j].0, k) == std::cmp::Ordering::Less {
                        j += 1;
                    }
                    if j < b.members.len() && cmp_keys(&b.members[j].0, k) == std::cmp::Ordering::Equal {
                        members.push((k.clone(), scalar_op(op, x, &b.members[j].1, lu, ru)?));
                    }
                }
                Ok(V::Slice(Rc::new(SliceV { keys: a.keys.clone(), members })))
            }
            (V::Slice(a), s) => {
                let mut members = Vec::with_capacity(a.members.len());
                for (k, x) in &a.members {
                    members.push((k.clone(), scalar_op(op, x, s, lu, ru)?));
                }
                Ok(V::Slice(Rc::new(SliceV { keys: a.keys.clone(), members })))
            }
            (s, V::Slice(b)) => {
                let mut members = Vec::with_capacity(b.members.len());
                for (k, x) in &b.members {
                    members.push((k.clone(), scalar_op(op, s, x, lu, ru)?));
                }
                Ok(V::Slice(Rc::new(SliceV { keys: b.keys.clone(), members })))
            }
            _ => scalar_op(op, l, r, lu, ru),
        }
    }

    // ---------------------------------------------------------------------------------------
    // Reads.

    fn binding(&mut self, name: &str, at: Option<&str>) -> R<Binding, W::Error> {
        let b = self.world.function(name, at).map_err(Stop::World)?.ok_or(Stop::Code(Code::Unresolved))?;
        self.bindings.insert(name.to_string(), b.start.clone());
        if let Some(c) = self.world.rebound(name, &b)? {
            self.over = Some(c);
        }
        Ok(b)
    }

    fn note_version(&mut self, v: &Version) {
        self.note_time(&v.tx, &v.asof);
    }

    /// A read of a version with this `tx` and `asof` (8.2): the receipt's `tx` and asof candidates.
    fn note_time(&mut self, tx: &str, asof: &str) {
        if self.max_tx.as_deref().is_none_or(|t| tx > t) {
            self.max_tx = Some(tx.to_string());
        }
        self.note_asof(asof);
    }

    fn note_asof(&mut self, a: &str) {
        if self.max_asof.as_deref().is_none_or(|t| a > t) {
            self.max_asof = Some(a.to_string());
        }
    }

    /// The arguments of a read node, evaluated in ascending label order.
    fn read_args(&mut self, id: NodeId, f: &Function) -> R<BTreeMap<String, PatternArg>, W::Error> {
        self.read_args_with(id, f, true)
    }

    /// [`Eval::read_args`]; `keyed` when each string is held to its argument's key rule at once.
    fn read_args_with(&mut self, id: NodeId, f: &Function, keyed: bool) -> R<BTreeMap<String, PatternArg>, W::Error> {
        let Node::Read { args, .. } = self.c.ast.node(id) else { return Err(Code::Type.into()) };
        let mut out = BTreeMap::new();
        for (name, a) in args {
            let ty = f.signature.args.get(name).map(|d| d.ty).ok_or(Stop::Code(Code::Unresolved))?;
            let key = f.signature.args.get(name).and_then(|d| d.extras.key_normalisation).filter(|_| keyed);
            let p = match a {
                ReadArg::Open => PatternArg::Open,
                ReadArg::Expr(x) => {
                    let v = typed(&self.node(*x)?, ty)?;
                    key_checked(key, &v)?;
                    PatternArg::Value(v)
                }
                ReadArg::Range(lo, hi) => {
                    let lo = typed(&self.node(*lo)?, ty)?;
                    let hi = typed(&self.node(*hi)?, ty)?;
                    if cmp_scalar(&lo, &hi) == std::cmp::Ordering::Greater {
                        return Err(Code::Domain.into());
                    }
                    PatternArg::Range(lo, hi)
                }
            };
            out.insert(name.clone(), p);
        }
        Ok(out)
    }

    /// A read node: one cell, or a slice (narrowed by a lookup's bound when given). A pinned read
    /// (16.3, `super`) is of the function with its hash, and relies on no binding.
    fn read(&mut self, id: NodeId, narrow: Option<Narrow>) -> R<V, W::Error> {
        let Node::Read { fn_name, fn_hash, .. } = self.c.ast.node(id) else { return Err(Code::Type.into()) };
        let fn_name = fn_name.clone();
        if let Some(h) = fn_hash.clone() {
            let f = self.world.function_by_hash(&h).map_err(Stop::World)?.ok_or(Stop::Code(Code::Unsupported))?;
            let pattern = self.read_args(id, &f)?;
            return self.read_pattern(fn_name, f, pattern, narrow, Some(h));
        }
        let b = self.binding(&fn_name, None)?;
        let pattern = self.read_args(id, &b.function)?;
        self.read_pattern(fn_name, b.function.clone(), pattern, narrow, None)
    }

    /// The function `class/method` reads (16.3, K5): `D/method`, where D is the class that defines an
    /// inherited method, found through the parent hashes; a parent no name is bound to is unresolved.
    /// Also the keys the method takes, in class order: D's (the leading keys of the object's class),
    /// or the object's own when the method is its own.
    fn method_fn_name(
        &mut self,
        class: &str,
        desc: &ClassDescriptor,
        method: &str,
    ) -> R<(String, Vec<String>), W::Error> {
        let Some(h) = desc.methods.get(method).cloned() else {
            return Ok((format!("{class}/{method}"), desc.order.clone()));
        };
        let mut cur = desc.clone();
        let mut defining: Option<String> = None;
        while let Some(ph) = cur.parent.clone() {
            let Some(pdesc) = self.world.class_descriptor(&ph, None).map_err(Stop::World)? else {
                return Err(Stop::Code(Code::Unresolved));
            };
            if pdesc.methods.get(method) != Some(&h) {
                break;
            }
            defining = Some(ph);
            cur = pdesc;
        }
        let Some(dh) = defining else { return Ok((format!("{class}/{method}"), desc.order.clone())) };
        let Some(dname) = self.world.class_name(&dh, None).map_err(Stop::World)? else {
            return Err(Stop::Code(Code::Unresolved));
        };
        // `cur` is the defining class's descriptor: the loop moves to it only while it gives `h`.
        Ok((format!("{dname}/{method}"), cur.order.clone()))
    }

    /// A dispatched method call (16.6): the key is decoded, and it must be the key of an object of
    /// one of the classes, with exactly the class's keys, else the fault `E_FORMULA_DISPATCH_KEY`
    /// (15.12). Then `<class>/m` must be the function bound to the class's method hash, else the
    /// mesh's failure `E_FORMULA_DISPATCH`; the read is of that function with the key's values as its
    /// keys and the call's arguments, so lineage holds the receipt of the function actually called.
    fn dispatch(&mut self, on: NodeId, method: &str, classes: &[String], args: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Str(key) = self.node(on)? else { return Err(Code::Type.into()) };
        let obj = datumesh_core::parse_object_key(&key).map_err(|_| Stop::Code(Code::DispatchKey))?;
        if datumesh_core::format_object_key(&obj) != key || !classes.contains(&obj.class) {
            return Err(Code::DispatchKey.into());
        }
        // The method's function as bound now, and the class (16.3: a class's methods are bound in its
        // transaction): a method, or a class, not bound is unresolved, and a method no longer bound
        // to the class's hash is the mesh's failure (15.8, 15.12).
        // The class is read as of the evaluation asof, not as of the method's binding: its start is
        // no `asof` candidate (16.6, 8.2), the method's binding is the only one relied on.
        let class = self.world.class(&obj.class, None).map_err(Stop::World)?.ok_or(Stop::Code(Code::Unresolved))?;
        let (fq, takes) = self.method_fn_name(&obj.class, &class.class, method)?;
        let bound = self.world.function(&fq, None).map_err(Stop::World)?.ok_or(Stop::Code(Code::Unresolved))?;
        if class.class.methods.get(method) != Some(&bound.function.hash) {
            return Err(Code::Dispatch.into());
        }
        // The key's values are the class's, by kind: a scalar of its type, or an object of its class.
        if !obj.keys.keys().eq(class.class.keys.keys()) {
            return Err(Code::DispatchKey.into());
        }
        for (k, v) in &obj.keys {
            let shape_ok = match (class.class.keys.get(k), v) {
                (Some(datumesh_core::ClassKey::Scalar { ty, .. }), datumesh_core::KeyValue::Scalar(sc)) => {
                    sc.ty() == *ty
                }
                (Some(datumesh_core::ClassKey::Class(c)), datumesh_core::KeyValue::Object(o)) => o.class == *c,
                _ => false,
            };
            if !shape_ok {
                return Err(Code::DispatchKey.into());
            }
        }
        let b = self.binding(&fq, None)?;
        let mut pattern = BTreeMap::new();
        // K5: the method takes the keys of the class that defines it (the leading keys); the object's
        // other keys are not its arguments, as the request path does not pass them.
        for (k, v) in obj.keys.iter().filter(|(k, _)| takes.contains(k)) {
            let value = match v {
                datumesh_core::KeyValue::Scalar(sc) => from_scalar(sc)?,
                datumesh_core::KeyValue::Object(o) => V::Str(datumesh_core::format_object_key(o)),
                _ => return Err(Code::DispatchKey.into()),
            };
            let decl = b.function.signature.args.get(k).ok_or(Stop::Code(Code::Dispatch))?;
            let p = typed(&value, decl.ty)?;
            key_checked(decl.extras.key_normalisation, &p)?;
            pattern.insert(k.clone(), PatternArg::Value(p));
        }
        for (name, x) in args {
            let decl = b.function.signature.args.get(name).ok_or(Stop::Code(Code::Unresolved))?;
            let p = typed(&self.node(*x)?, decl.ty)?;
            key_checked(decl.extras.key_normalisation, &p)?;
            pattern.insert(name.clone(), PatternArg::Value(p));
        }
        self.read_pattern(fq, b.function.clone(), pattern, None, None)
    }

    /// The value of a version of a cell of `name` (the function `f`), held to its declared type (8.1): one of another type
    /// fails the evaluation, and is never compared, ordered or added. Asked once for each version read.
    fn value_of(&mut self, name: &str, f: &Function, v: &Version) -> R<V, W::Error> {
        let (declared, given) = (f.signature.returns, v.value.ty());
        if given != declared {
            self.world.wrong_type(name, declared, given);
            return Err(Code::ValueType.into());
        }
        Ok(from_scalar(&v.value)?)
    }

    /// The value of a read of `fn_name` (function `f`) at the arguments `pattern`: one cell, read
    /// through the world (pinned to `pin` when given), or a slice.
    fn read_pattern(
        &mut self,
        fn_name: String,
        f: Arc<Function>,
        mut pattern: BTreeMap<String, PatternArg>,
        narrow: Option<Narrow>,
        pin: Option<String>,
    ) -> R<V, W::Error> {
        if let Some(n) = narrow {
            let ty = f.signature.args.get(&n.key).map(|d| d.ty).ok_or(Stop::Code(Code::Along))?;
            let (lo, hi) = (typed(&n.lo, ty)?, typed(&n.hi, ty)?);
            let (lo, hi) = match pattern.get(&n.key) {
                Some(PatternArg::Range(a, z)) => (
                    if cmp_scalar(a, &lo) == std::cmp::Ordering::Greater { a.clone() } else { lo },
                    if cmp_scalar(z, &hi) == std::cmp::Ordering::Less { z.clone() } else { hi },
                ),
                _ => (lo, hi),
            };
            pattern.insert(n.key.clone(), PatternArg::Range(lo, hi));
        }
        let open = pattern.values().any(|p| !matches!(p, PatternArg::Value(_)));
        if !open {
            let args: Args = pattern
                .into_iter()
                .map(|(k, p)| match p {
                    PatternArg::Value(v) => (k, v),
                    _ => unreachable!("closed pattern"),
                })
                .collect();
            let cell = CellKey { name: fn_name, args };
            let got = match &pin {
                None => self.world.read(&cell, None)?,
                Some(h) => self.world.read_pinned(h, &cell)?,
            };
            return match got {
                Some(v) => {
                    self.lineage.insert(v.receipt_hash.clone());
                    self.note_version(&v);
                    self.value_of(&cell.name, &f, &v)
                }
                None => Err(Code::NotCovered.into()),
            };
        }
        if pin.is_some() {
            return Err(Code::Unsupported.into());
        }
        let slice = SliceKey { name: fn_name.clone(), args: pattern };
        let members = self.world.members(&slice)?;
        // SPEC 8.2 (D123): a withdrawal that left a member out counts for time.
        let left = self.world.withdrawn_in_slice(&slice)?;
        self.slice_value(&f, &slice, None, members, left)
    }

    /// The value of a slice with these members, which are its lineage and count for the receipt's time, as do the
    /// `(tx, asof)` of what `left` it without a member. `value` is that of a value slice (4.4).
    fn slice_value(
        &mut self,
        f: &Function,
        slice: &SliceKey,
        value: Option<&Scalar>,
        members: Vec<(Args, Version)>,
        left: Vec<(String, String)>,
    ) -> R<V, W::Error> {
        // Lineage: one entry for the slice.
        if self.track {
            let cells = slice_object(f, slice);
            let obj = match value {
                Some(v) => Value::Object(vec![("cell".to_string(), cells), ("value".to_string(), v.to_value())]),
                None => cells,
            };
            let mut hashes: Vec<String> = members.iter().map(|(_, v)| v.receipt_hash.clone()).collect();
            hashes.sort();
            hashes.dedup();
            let entry = slice_entry(&obj, &hashes);
            self.manifests.insert(entry.clone(), Manifest { entry: entry.clone(), slice: obj, members: hashes });
            self.lineage.insert(entry);
        }
        for (_, v) in &members {
            self.note_version(v);
        }
        for (tx, asof) in &left {
            self.note_time(tx, asof);
        }
        // The slice value: keys are the open and ranged arguments, ascending.
        let mut keys = Vec::new();
        for (k, p) in &slice.args {
            if !matches!(p, PatternArg::Value(_)) {
                let d = &f.signature.args[k];
                keys.push(KeyTy { name: k.clone(), ty: d.ty, unit: None, valid: d.valid, holds: Vec::new() });
            }
        }
        let mut ms = Vec::with_capacity(members.len());
        for (args, v) in &members {
            let mut key = Vec::with_capacity(keys.len());
            for k in &keys {
                key.push(from_scalar(args.get(&k.name).ok_or(Stop::Code(Code::Absent))?)?);
            }
            ms.push((key, self.value_of(&slice.name, f, v)?));
        }
        ms.sort_by(|a, b| cmp_keys(&a.0, &b.0));
        Ok(V::Slice(Rc::new(SliceV { keys, members: ms })))
    }

    // ---------------------------------------------------------------------------------------
    // Built-ins.

    fn call(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        if AGGREGATES.contains(&f) {
            return self.aggregate_call(f, args);
        }
        if BY_SLICE.contains(&f) {
            return self.by_slice(id, f, args);
        }
        match f {
            "group" => self.group(id, args),
            "follow" => self.via(id, args, false),
            "has_value" => self.via(id, args, true),
            "for_each" => self.over_lists(args),
            "where" => self.rows_where(args),
            "at" | "latest" | "last_before" | "first_after" | "nearest" | "within" | "interpolate" => {
                self.lookup(id, f, args, named)
            }
            "map" | "filter" => self.map_filter(f, args),
            "scan" | "window" => self.scan_window(f, args, named),
            "otherwise" => self.b_otherwise(id, f, args, named),
            "stop" => {
                // The text is not an evaluated node: it costs nothing.
                let Node::Str(text) = self.c.ast.node(args[0]) else { return Err(Code::Enum.into()) };
                self.world.stopped(text);
                Err(Code::Stop.into())
            }
            "asof" => self.b_asof(id, f, args, named),
            "versions" => self.versions(args),
            "abs" => self.b_abs(id, f, args, named),
            "floor" => self.b_floor(id, f, args, named),
            "ceiling" => self.b_ceiling(id, f, args, named),
            "round" | "round_up" | "round_down" => self.b_round(id, f, args, named),
            "mod" => self.b_mod(id, f, args, named),
            "sqrt" => self.b_sqrt(id, f, args, named),
            "exp" => self.b_exp(id, f, args, named),
            "ln" => self.b_ln(id, f, args, named),
            "sin" | "cos" => self.b_sin(id, f, args, named),
            "atan2" => self.b_atan2(id, f, args, named),
            "pi" => Ok(V::Num(decimal::pi())),
            "integer" => self.b_integer(args),
            "to_year" => self.b_to_year(args),
            "year_of" => self.b_year_of(args),
            "year_start" | "year_end" => self.b_year_bounds(f, args),
            "month_of" => self.b_month_of(args),
            "month_start" | "month_end" => self.b_month_bounds(f, args),
            "haversine" => self.b_haversine(id, f, args, named),
            "convert" => self.b_convert(id, f, args, named),
            "date" => self.b_date(id, f, args, named),
            "year" | "month" | "day" | "weekday" | "end_of_month" => self.b_year(id, f, args, named),
            "add_days" | "add_months" | "business_days" => self.business(f, args, named),
            "year_fraction" => self.b_year_fraction(id, f, args, named),
            "is_holiday" => self.b_is_holiday(id, f, args, named),
            "date_of" => self.b_date_of(id, f, args, named),
            "instant" => self.b_instant(id, f, args, named),
            "len" => self.b_len(id, f, args, named),
            "upper" | "lower" | "trim" => self.b_upper(id, f, args, named),
            "concat" => self.b_concat(id, f, args, named),
            "text_of" => self.b_text_of(args),
            "remove_chars" => self.b_remove_chars(args),
            "substr" => self.b_substr(id, f, args, named),
            "find" => self.b_find(id, f, args, named),
            "text" => self.b_text(id, f, args, named),
            "fixed" => self.b_fixed(id, f, args, named),
            _ => Err(Code::UnknownFunction.into()),
        }
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_otherwise(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        match self.node(args[0]) {
            Ok(v) => {
                self.observe(id, 0);
                Ok(v)
            }
            Err(Stop::Code(c)) if c.is_catchable() => {
                self.observe(id, 1);
                self.node(args[1])
            }
            r => r,
        }
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_asof(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        if args.is_empty() {
            return Ok(V::Instant(self.now()?));
        }
        self.asof_read(args[0], args[1])
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_abs(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        Ok(V::Num(num(&self.node(args[0])?)?.abs().check_range()?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_floor(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        Ok(V::Num(num(&self.node(args[0])?)?.floor().check_range()?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_ceiling(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        Ok(V::Num(num(&self.node(args[0])?)?.ceiling().check_range()?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_round(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let named_of = |n: &str| named.iter().find(|(k, _)| k == n).map(|(_, v)| *v);
        let x = self.node(args[0])?;
        let digits = match named_of("digits") {
            Some(d) => self.node(d)?,
            None => V::Num(Decimal::zero()),
        };
        let mode = match f {
            "round" => RoundMode::Nearest,
            "round_up" => RoundMode::Up,
            _ => RoundMode::Down,
        };
        Ok(V::Num(decimal::round_digits(num(&x)?, num(&digits)?, mode)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_mod(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let x = self.node(args[0])?;
        let d = self.node(args[1])?;
        Ok(V::Num(decimal::modulo(num(&x)?, num(&d)?)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_sqrt(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        self.charge(10)?; // charged at the call, before the argument
        let x = self.node(args[0])?;
        Ok(V::Num(decimal::sqrt(num(&x)?)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_exp(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        self.charge(50)?; // charged at the call, before the argument
        let x = self.node(args[0])?;
        Ok(V::Num(decimal::exp(num(&x)?)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_ln(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        self.charge(80)?; // charged at the call, before the argument
        let x = self.node(args[0])?;
        Ok(V::Num(decimal::ln(num(&x)?)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_sin(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        self.charge(50)?; // charged at the call, before the argument
        let x = self.node(args[0])?;
        let mut r = num(&x)?.clone();
        if num_unit(self.ty(args[0])).and_then(|u| u.text().into()).as_deref() == Some("deg") {
            r = decimal::radians40(&r);
        }
        let (s, c) = decimal::sincos40(&r)?;
        let v = if f == "sin" { s } else { c };
        Ok(V::Num(decimal::rnd(v, decimal::PRECISION).check_range()?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_atan2(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        self.charge(60)?; // charged at the call, before the arguments
        let y = self.node(args[0])?;
        let x = self.node(args[1])?;
        Ok(V::Num(decimal::atan2(num(&y)?, num(&x)?)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_haversine(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        self.charge(400)?; // charged at the call, before the arguments
        let mut v = Vec::with_capacity(4);
        for a in args {
            v.push(num(&self.node(*a)?)?.clone());
        }
        Ok(V::Num(decimal::haversine(&v[0], &v[1], &v[2], &v[3])?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_convert(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let x = self.node(args[0])?;
        let x = num(&x)?;
        let target = match self.c.ast.node(args[1]) {
            Node::Str(s) => s.clone(),
            _ => return Err(Code::Enum.into()),
        };
        let from = num_unit(self.ty(args[0])).cloned().unwrap_or(NumUnit::Known(crate::units::Unit::one()));
        let kind = check::convert_factor(&from, &target).ok_or(Stop::Code(Code::UnitMismatch))?;
        Ok(V::Num(convert(x, kind)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_date(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let y = int_of(&self.node(args[0])?)?;
        let m = int_of(&self.node(args[1])?)?;
        let d = int_of(&self.node(args[2])?)?;
        Ok(V::Date(Date::new(y, m, d).ok_or(Stop::Code(Code::Domain))?))
    }

    /// integer(x): the whole number of x (15.7); `E_FORMULA_DOMAIN` when x is not whole.
    fn b_integer(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let d = num(&self.node(args[0])?)?.clone();
        integer_checked(&d)?;
        Ok(V::Num(d))
    }

    /// to_year(n): the year n, `0001` to `9999`.
    fn b_to_year(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let d = num(&self.node(args[0])?)?.clone();
        if !d.is_integer() {
            return Err(Code::Domain.into());
        }
        let n = d.to_i64().ok_or(Code::Range)?;
        Ok(year_text(n)?)
    }

    /// year_of(date or month): its year.
    fn b_year_of(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        Ok(match self.node(args[0])? {
            V::Date(d) => V::Year(format!("{:04}", d.year)),
            V::Month(m) => V::Year(m[..4].to_string()),
            _ => return Err(Code::Type.into()),
        })
    }

    /// year_start(y) and year_end(y): the first and last day of the year.
    fn b_year_bounds(&mut self, f: &str, args: &[NodeId]) -> R<V, W::Error> {
        let V::Year(y) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let text = if f == "year_start" { format!("{y}-01-01") } else { format!("{y}-12-31") };
        Ok(V::Date(Date::parse(&text).ok_or(Code::Domain)?))
    }

    /// month_of(date): the month of the date.
    fn b_month_of(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let V::Date(d) = self.node(args[0])? else { return Err(Code::Type.into()) };
        Ok(V::Month(format!("{:04}-{:02}", d.year, d.month)))
    }

    /// month_start(m) and month_end(m): the first and last day of the month.
    fn b_month_bounds(&mut self, f: &str, args: &[NodeId]) -> R<V, W::Error> {
        let V::Month(m) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let first = Date::parse(&format!("{m}-01")).ok_or(Code::Domain)?;
        Ok(V::Date(if f == "month_start" { first } else { first.end_of_month() }))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_year(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Date(d) = self.node(args[0])? else { return Err(Code::Type.into()) };
        Ok(match f {
            "year" => V::Num(int(i64::from(d.year))),
            "month" => V::Num(int(i64::from(d.month))),
            "day" => V::Num(int(i64::from(d.day))),
            "weekday" => V::Num(int(i64::from(d.weekday()))),
            _ => V::Date(d.end_of_month()),
        })
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_year_fraction(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Date(a) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let V::Date(b) = self.node(args[1])? else { return Err(Code::Type.into()) };
        let Node::Str(conv) = self.c.ast.node(args[2]) else { return Err(Code::Enum.into()) };
        Ok(V::Num(calendar::year_fraction(a, b, conv)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_is_holiday(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Date(d) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let hol = self.holidays(args[1])?;
        Ok(V::Bool(hol.binary_search(&d).is_ok()))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_date_of(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Instant(i) = self.node(args[0])? else { return Err(Code::Type.into()) };
        Ok(V::Date(calendar::date_of(i).ok_or(Stop::Code(Code::Range))?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_instant(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Date(d) = self.node(args[0])? else { return Err(Code::Type.into()) };
        Ok(V::Instant(instant_ok(i128::from(d.ordinal()) * i128::from(DAY_MICROS))?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_len(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Str(s) = self.node(args[0])? else { return Err(Code::Type.into()) };
        Ok(V::Num(int(text::len(&s) as i64)))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_upper(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Str(s) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let r = match f {
            "upper" => text::upper(&s),
            "lower" => text::lower(&s),
            _ => text::trim(&s),
        };
        let r = text::finish(r)?;
        self.charge(1 + r.len() as u64 / 64)?;
        Ok(V::Str(r))
    }

    /// `text_of(blob)` (spec-0.4.2): the media type first (`text/plain`, else
    /// `E_FORMULA_DOMAIN`), then the content from the world by SHA-256, accepted only with the
    /// blob's length and hash (`E_FORMULA_BLOB_UNAVAILABLE`), charged 1 + bytes / 64, then
    /// decoded as UTF-8 and normalised to NFC, a string of 3.5 (`E_FORMULA_DOMAIN`) of at most
    /// 1024 bytes (`E_FORMULA_RANGE`).
    #[inline(never)]
    fn b_text_of(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let V::Blob(b) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let mut parts = b.splitn(3, ':');
        let (Some(sha), Some(len), Some(media)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(Code::Domain.into());
        };
        if media != "text/plain" {
            return Err(Code::Domain.into());
        }
        let len: u64 = len.parse().map_err(|_| Stop::Code(Code::Domain))?;
        let content = self.world.blob(sha, len)?.ok_or(Stop::Code(Code::BlobUnavailable))?;
        if content.len() as u64 != len || datumesh_core::sha256_hex(&content) != sha {
            return Err(Code::BlobUnavailable.into());
        }
        self.charge(1 + len / 64)?;
        let s = String::from_utf8(content).map_err(|_| Stop::Code(Code::Domain))?;
        let n: String = if unicode_normalization::is_nfc(&s) {
            s
        } else {
            unicode_normalization::UnicodeNormalization::nfc(s.as_str()).collect()
        };
        match datumesh_core::lexical::check_string(&n, "text_of") {
            Ok(()) => Ok(V::Str(n)),
            Err(e) if e.code() == datumesh_core::ErrorCode::CanonLimit => Err(Code::Range.into()),
            Err(_) => Err(Code::Domain.into()),
        }
    }

    /// `remove_chars(text, chars)` (spec-0.4.2): `text` without every code point of `chars`,
    /// then NFC; charged 1 + bytes of the result / 64.
    #[inline(never)]
    fn b_remove_chars(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let V::Str(s) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let V::Str(chars) = self.node(args[1])? else { return Err(Code::Type.into()) };
        let set: BTreeSet<char> = chars.chars().collect();
        let r = text::finish(s.chars().filter(|c| !set.contains(c)).collect())?;
        self.charge(1 + r.len() as u64 / 64)?;
        Ok(V::Str(r))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_concat(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let mut out = String::new();
        for a in args {
            let V::Str(s) = self.node(*a)? else { return Err(Code::Type.into()) };
            out.push_str(&s);
            if out.len() > 4 * text::MAX_STRING_BYTES {
                return Err(Code::Range.into());
            }
        }
        let r = text::finish(out)?;
        self.charge(1 + r.len() as u64 / 64)?;
        Ok(V::Str(r))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_substr(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Str(s) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let start = int_of(&self.node(args[1])?)?;
        let length = int_of(&self.node(args[2])?)?;
        Ok(V::Str(text::finish(text::substr(&s, start, length)?)?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_find(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let named_of = |n: &str| named.iter().find(|(k, _)| k == n).map(|(_, v)| *v);
        let V::Str(needle) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let V::Str(hay) = self.node(args[1])? else { return Err(Code::Type.into()) };
        let start = match named_of("start") {
            Some(s) => int_of(&self.node(s)?)?,
            None => 1,
        };
        Ok(V::Num(int(text::find(&needle, &hay, start)?)))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_text(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let v = self.node(args[0])?;
        let s = to_scalar(&v)?;
        Ok(V::Str(text::finish(s.lexical().to_string())?))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn b_fixed(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let x = self.node(args[0])?;
        let d = self.node(args[1])?;
        Ok(V::Str(text::finish(fixed(num(&x)?, num(&d)?)?)?))
    }

    fn aggregate_call(&mut self, f: &str, args: &[NodeId]) -> R<V, W::Error> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.node(*a)?);
        }
        let over_slice = vals.len() == 1 && matches!(vals[0], V::Slice(_));
        let values: Vec<V> = match (over_slice, vals.first()) {
            (true, Some(V::Slice(s))) => s.members.iter().map(|(_, v)| v.clone()).collect(),
            _ => vals,
        };
        // An aggregate over a slice of n members costs n (median: n times the bit length of n);
        // over scalars, only its nodes.
        if over_slice {
            let n = values.len() as u64;
            self.charge(if f == "median" { n * (64 - n.leading_zeros() as u64) } else { n })?;
        }
        let elem_unit = num_unit(self.ty(args[0])).cloned();
        Ok(aggregate(f, &values, elem_unit.as_ref())?)
    }

    /// `last_by(slice, by)` and `first_by(slice, by)` (15.7, 15.13). Both slices are read, each
    /// charged as a slice read (15.12, by the world, after the members are obtained). Each member of `slice`
    /// joins the member of `by` with the same values for `by`'s open arguments (an inner join); per
    /// group of the other keys, the candidate with the greatest (`last_by`) or least (`first_by`)
    /// `by` value wins, a tie going to the later or earlier member in key order.
    fn by_slice(&mut self, id: NodeId, f: &str, args: &[NodeId]) -> R<V, W::Error> {
        let s = match self.node(args[0])? {
            V::Slice(s) => s,
            _ => return Err(Code::Type.into()),
        };
        let b = match self.node(args[1])? {
            V::Slice(b) => b,
            _ => return Err(Code::Type.into()),
        };
        // The positions of `by`'s open arguments in `slice` (both ascending by name), and the
        // positions of the group keys.
        let mut join_pos = Vec::with_capacity(b.keys.len());
        for bk in &b.keys {
            let p = s.keys.iter().position(|k| k.name == bk.name).ok_or(Stop::Code(Code::Join))?;
            join_pos.push(p);
        }
        let group_pos: Vec<usize> = (0..s.keys.len()).filter(|i| !join_pos.contains(i)).collect();
        // `by`'s members by their key tuples, for the lookup of each member of `slice`.
        let mut index: Vec<(Vec<V>, V)> = b.members.clone();
        index.sort_by(|x, y| cmp_keys(&x.0, &y.0));
        // The candidates, in key order of `slice`: the group key, the `by` value and the value.
        let mut cands: Vec<(Vec<V>, V, V)> = Vec::new();
        for (key, val) in &s.members {
            let join: Vec<V> = join_pos.iter().map(|&p| key[p].clone()).collect();
            let Ok(at) = index.binary_search_by(|(k, _)| cmp_keys(k, &join)) else { continue };
            let group: Vec<V> = group_pos.iter().map(|&p| key[p].clone()).collect();
            cands.push((group, index[at].1.clone(), val.clone()));
        }
        // Groups in key order; within a group, the candidates stay in key order.
        cands.sort_by(|x, y| cmp_keys(&x.0, &y.0));
        let last = f == "last_by";
        let mut results: Vec<(Vec<V>, V)> = Vec::new();
        let mut i = 0;
        while i < cands.len() {
            let mut j = i;
            while j < cands.len() && cmp_keys(&cands[j].0, &cands[i].0) == std::cmp::Ordering::Equal {
                j += 1;
            }
            let mut best = i;
            for k in i + 1..j {
                let o = cmp_v(&cands[k].1, &cands[best].1);
                let replace = if last { o != std::cmp::Ordering::Less } else { o == std::cmp::Ordering::Less };
                if replace {
                    best = k;
                }
            }
            results.push((cands[best].0.clone(), cands[best].2.clone()));
            i = j;
        }
        if group_pos.is_empty() {
            return match results.into_iter().next() {
                Some((_, v)) => Ok(v),
                None => Err(Code::Absent.into()),
            };
        }
        let keys = self.keys_of(id);
        Ok(V::Slice(Rc::new(SliceV { keys, members: results })))
    }

    /// `group(slice, by, aggregate)` (15.7, 15.13). Each member of `slice` joins the member of `by` with the same
    /// values for `by`'s open arguments; one without is `E_FORMULA_ABSENT`. The members with one value of `by`
    /// and of each other key form a group, whose value is the aggregate of its members' values in key order.
    /// Charged: n for the n members of `slice` (`median`: n times the bit length of n), besides both reads.
    fn group(&mut self, id: NodeId, args: &[NodeId]) -> R<V, W::Error> {
        let s = self.slice_of(args[0])?;
        let b = self.slice_of(args[1])?;
        let Node::Agg(agg) = self.c.ast.node(args[2]) else { return Err(Code::Enum.into()) };
        let agg = agg.clone();
        let n = s.members.len() as u64;
        self.charge(if agg == "median" { n * (64 - n.leading_zeros() as u64) } else { n })?;
        let mut join_pos = Vec::with_capacity(b.keys.len());
        for bk in &b.keys {
            join_pos.push(s.keys.iter().position(|k| k.name == bk.name).ok_or(Stop::Code(Code::Join))?);
        }
        // The result's keys, ascending by name: `by`, and the slice's keys that `by` does not have.
        let keys = self.keys_of(id);
        let from: Vec<Option<usize>> = keys
            .iter()
            .map(|k| if k.name == "by" { None } else { s.keys.iter().position(|x| x.name == k.name) })
            .collect();
        if from.iter().zip(&keys).any(|(f, k)| f.is_none() && k.name != "by") {
            return Err(Code::Join.into());
        }
        let mut index: Vec<&(Vec<V>, V)> = b.members.iter().collect();
        index.sort_by(|x, y| cmp_keys(&x.0, &y.0));
        let mut rows: Vec<(Vec<V>, V)> = Vec::with_capacity(s.members.len());
        for (key, val) in &s.members {
            let join: Vec<V> = join_pos.iter().map(|&p| key[p].clone()).collect();
            let Ok(at) = index.binary_search_by(|(k, _)| cmp_keys(k, &join)) else {
                return Err(Code::Absent.into());
            };
            let by = &index[at].1;
            let gk: Vec<V> = from.iter().map(|f| f.map_or_else(|| by.clone(), |p| key[p].clone())).collect();
            rows.push((gk, val.clone()));
        }
        // Stable: the members of a group stay in the key order of `slice`.
        rows.sort_by(|x, y| cmp_keys(&x.0, &y.0));
        let unit = num_unit(self.ty(args[0])).cloned();
        let mut members = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            let mut j = i;
            while j < rows.len() && cmp_keys(&rows[j].0, &rows[i].0) == std::cmp::Ordering::Equal {
                j += 1;
            }
            let vals: Vec<V> = rows[i..j].iter().map(|(_, v)| v.clone()).collect();
            members.push((rows[i].0.clone(), aggregate(&agg, &vals, unit.as_ref())?));
            i = j;
        }
        Ok(V::Slice(Rc::new(SliceV { keys, members })))
    }

    /// `follow(link, target)` (15.13): each member of `link` takes the value of `target` at the thing it names. The
    /// target is read once, as a whole, and looked up by its sorted keys; each distinct link value is decoded
    /// once. A member with no member of `target` is `E_FORMULA_ABSENT`; for `has_value` (15.13) each member is instead
    /// whether `target` has one. Charged: one for each member of `link`.
    fn via(&mut self, id: NodeId, args: &[NodeId], recorded: bool) -> R<V, W::Error> {
        let link = self.slice_of(args[0])?;
        self.charge(1)?; // the read node of the target
        let (t, bound) = self.read_keeping_bound(args[1])?;
        let V::Slice(t) = t else { return Err(Code::Type.into()) };
        self.charge(link.members.len() as u64)?;
        let classes = self.via_classes(id).cloned();
        let mut seen: BTreeMap<String, Option<V>> = BTreeMap::new();
        let mut members = Vec::with_capacity(link.members.len());
        for (key, v) in &link.members {
            let V::Str(text) = v else { return Err(Code::Type.into()) };
            if !seen.contains_key(text) {
                let found = self.via_find(&t, &bound, classes.as_deref(), text)?;
                seen.insert(text.clone(), found);
            }
            let found = seen[text].clone();
            members.push((
                key.clone(),
                if recorded { V::Bool(found.is_some()) } else { found.ok_or(Stop::Code(Code::Absent))? },
            ));
        }
        Ok(V::Slice(Rc::new(SliceV { keys: link.keys.clone(), members })))
    }

    /// `for_each(read, list, ...)` (15.13): the slice `read` at the keys of the lists. The lists are evaluated first,
    /// and only their keys are used, each once; then the read's own arguments; then its cells at those keys, times
    /// the values of its other open arguments, in key order. A key outside a range of the read is left out. Of a
    /// stored function the whole slice is read, and the members at the keys are taken from it, unless every list is
    /// written as a `where`: then only the cells at the keys are read. A key without a member is `E_FORMULA_ABSENT`.
    /// Charged: the lists as they are, and the read as a slice.
    fn over_lists(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let mut lists = Vec::with_capacity(args.len());
        for l in &args[1..] {
            lists.push(self.slice_of(*l)?);
        }
        self.charge(1)?; // the read node
        let Node::Read { fn_name, .. } = self.c.ast.node(args[0]) else { return Err(Code::Placement.into()) };
        let fn_name = fn_name.clone();
        let f = self.binding(&fn_name, None)?.function.clone();
        let pattern = self.read_args(args[0], &f)?;
        // The lists' keys, ascending by name in every list, as the read's types.
        let names: Vec<String> = lists[0].keys.iter().map(|k| k.name.clone()).collect();
        let mut at: Vec<Vec<Scalar>> = Vec::new();
        for l in &lists {
            if !l.keys.iter().map(|k| &k.name).eq(&names) {
                return Err(Code::Join.into());
            }
            for (key, _) in &l.members {
                let mut tuple = Vec::with_capacity(names.len());
                for (name, v) in names.iter().zip(key) {
                    let d = f.signature.args.get(name).ok_or(Stop::Code(Code::Join))?;
                    tuple.push(typed(v, d.ty)?);
                }
                at.push(tuple);
            }
        }
        let mut inside = Vec::with_capacity(names.len());
        for name in &names {
            inside.push(match pattern.get(name) {
                Some(PatternArg::Range(lo, hi)) => Some((lo.clone(), hi.clone())),
                Some(PatternArg::Open) => None,
                _ => return Err(Code::Join.into()),
            });
        }
        at.retain(|t| {
            t.iter().zip(&inside).all(|(v, r)| {
                r.as_ref().is_none_or(|(lo, hi)| {
                    cmp_scalar(v, lo) != std::cmp::Ordering::Less && cmp_scalar(v, hi) != std::cmp::Ordering::Greater
                })
            })
        });
        at.sort_by(|a, b| cmp_scalars(a, b));
        at.dedup();
        let by_value = |l: &NodeId| matches!(self.c.ast.node(*l), Node::Call { fn_name, .. } if fn_name == "where");
        if f.lang == "stored" && !args[1..].iter().all(by_value) {
            return self.members_of_stored(fn_name, f, pattern, &names, &at);
        }
        let slice = SliceKey { name: fn_name, args: pattern };
        if f.lang == "stored" {
            let left = self.world.withdrawn_at_keys(&slice, &names, &at)?;
            // Also when a key has no member and a fallback stands in for the read: before the withdrawal it had one.
            for (tx, asof) in &left {
                self.note_time(tx, asof);
            }
            let members = self.world.members_at_keys(&slice, &names, &at)?;
            return self.slice_value(&f, &slice, None, members, Vec::new());
        }
        let cells = listed_cells(&f, &slice, &names, &at)?;
        let members = self.world.members_at(&slice, &cells)?;
        let left = self.world.withdrawn_in_slice(&slice)?;
        self.slice_value(&f, &slice, None, members, left)
    }

    /// `where(read, value)` (15.13, provisional): the members of `read` whose value is `value`. The read's arguments are
    /// evaluated first, then the value, then the read, whose entry is the value slice. Charged as a slice read of the
    /// members found.
    fn rows_where(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        self.charge(1)?; // the read node
        let Node::Read { fn_name, .. } = self.c.ast.node(args[0]) else { return Err(Code::Placement.into()) };
        let fn_name = fn_name.clone();
        let f = self.binding(&fn_name, None)?.function.clone();
        // A key that is not canonical is a fault of the read, so after the value's.
        let pattern = self.read_args_with(args[0], &f, false)?;
        let value = typed(&self.node(args[1])?, f.signature.returns)?;
        if f.lang != "stored" {
            return Err(Code::Unbounded.into());
        }
        for (name, p) in &pattern {
            if let PatternArg::Value(v) = p {
                key_checked(f.signature.args.get(name).and_then(|d| d.extras.key_normalisation), v)?;
            }
        }
        let slice = SliceKey { name: fn_name, args: pattern };
        let members = self.world.members_where(&slice, &value)?;
        let left = self.world.departed(&slice, &value)?;
        self.slice_value(&f, &slice, Some(&value), members, left)
    }

    /// The members of a stored slice, read whole, at the keys `at` of its open arguments `names`.
    fn members_of_stored(
        &mut self,
        fn_name: String,
        f: Arc<Function>,
        pattern: BTreeMap<String, PatternArg>,
        names: &[String],
        at: &[Vec<Scalar>],
    ) -> R<V, W::Error> {
        let V::Slice(whole) = self.read_pattern(fn_name, f, pattern, None, None)? else {
            return Err(Code::Type.into());
        };
        let mut wanted = Vec::with_capacity(at.len());
        for t in at {
            wanted.push(t.iter().map(from_scalar).collect::<Result<Vec<V>, Code>>()?);
        }
        let mut pos = Vec::with_capacity(names.len());
        for n in names {
            pos.push(whole.keys.iter().position(|k| k.name == *n).ok_or(Stop::Code(Code::Join))?);
        }
        let mut found = vec![false; wanted.len()];
        let mut members = Vec::with_capacity(wanted.len());
        for (key, v) in &whole.members {
            let tuple: Vec<V> = pos.iter().map(|&p| key[p].clone()).collect();
            if let Ok(i) = wanted.binary_search_by(|w| cmp_keys(w, &tuple)) {
                found[i] = true;
                members.push((key.clone(), v.clone()));
            }
        }
        if found.contains(&false) {
            return Err(Code::Absent.into());
        }
        Ok(V::Slice(Rc::new(SliceV { keys: whole.keys.clone(), members })))
    }

    /// The member of the target slice `t` at the thing the link value `text` names (15.13), if any.
    fn via_find(
        &self,
        t: &SliceV,
        bound: &[(String, Scalar)],
        classes: Option<&[String]>,
        text: &str,
    ) -> R<Option<V>, W::Error> {
        let join: Vec<V> = match classes {
            None => vec![V::Str(text.to_string())],
            Some(classes) => {
                let obj = datumesh_core::parse_object_key(text).map_err(|_| Stop::Code(Code::DispatchKey))?;
                if datumesh_core::format_object_key(&obj) != text || !classes.contains(&obj.class) {
                    return Err(Code::DispatchKey.into());
                }
                let value = |name: &str| -> Result<Scalar, Code> {
                    match obj.keys.get(name) {
                        Some(datumesh_core::KeyValue::Scalar(sc)) => Ok(sc.clone()),
                        Some(datumesh_core::KeyValue::Object(o)) => {
                            Ok(Scalar::String(datumesh_core::format_object_key(o)))
                        }
                        _ => Err(Code::DispatchKey),
                    }
                };
                // A key the target binds to another value than the object's: no member of the target.
                let mut other = false;
                for (name, want) in bound {
                    other |= value(name)? != *want;
                }
                let mut join = Vec::with_capacity(t.keys.len());
                for k in &t.keys {
                    join.push(from_scalar(&value(&k.name)?)?);
                }
                if other {
                    return Ok(None);
                }
                join
            }
        };
        Ok(t.members.binary_search_by(|(k, _)| cmp_keys(k, &join)).ok().map(|at| t.members[at].1.clone()))
    }

    /// A read node of a slice (its node already charged), with the values of the arguments it binds.
    fn read_keeping_bound(&mut self, id: NodeId) -> R<ReadAndBound, W::Error> {
        let Node::Read { fn_name, fn_hash, .. } = self.c.ast.node(id) else { return Err(Code::Type.into()) };
        let (fn_name, pin) = (fn_name.clone(), fn_hash.clone());
        let f = match &pin {
            Some(h) => self.world.function_by_hash(h).map_err(Stop::World)?.ok_or(Stop::Code(Code::Unsupported))?,
            None => self.binding(&fn_name, None)?.function.clone(),
        };
        let pattern = self.read_args(id, &f)?;
        let bound = pattern
            .iter()
            .filter_map(|(k, p)| match p {
                PatternArg::Value(v) => Some((k.clone(), v.clone())),
                _ => None,
            })
            .collect();
        let v = self.read_pattern(fn_name, f, pattern, None, None)?;
        Ok((v, bound))
    }

    fn slice_of(&mut self, id: NodeId) -> R<Rc<SliceV>, W::Error> {
        match self.node(id)? {
            V::Slice(s) => Ok(s),
            _ => Err(Code::Type.into()),
        }
    }

    fn keys_of(&self, id: NodeId) -> Vec<KeyTy> {
        match self.ty(id) {
            Some(Ty::Slice(_, k)) => k.clone(),
            _ => Vec::new(),
        }
    }

    fn along(&self, named: &[(String, NodeId)]) -> Option<String> {
        named.iter().find(|(k, _)| k == "along").and_then(|(_, v)| match self.c.ast.node(*v) {
            Node::Key(k) => Some(k.clone()),
            _ => None,
        })
    }

    fn lookup(&mut self, _id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let keys = self.keys_of(args[0]);
        let along = self.along(named);
        let d = check::dimension(&keys, along.as_deref()).map_err(|e| e.code)?;
        let dim = keys[d].clone();
        let bound_id =
            if f == "within" { Some(args[2]) } else { named.iter().find(|(k, _)| k == "bound").map(|(_, v)| *v) };
        if f == "latest" && bound_id.is_some() {
            self.now()?;
        }
        let method = named.iter().find(|(k, _)| k == "method").and_then(|(_, v)| match self.c.ast.node(*v) {
            Node::Str(s) => Some(s.clone()),
            _ => None,
        });
        let is_read = matches!(self.c.ast.node(args[0]), Node::Read { .. });
        // Evaluation: with a bound over a read, the bound narrows the read (15.13).
        let (s, x, bound) = if is_read && bound_id.is_some() {
            let x = if f == "latest" { None } else { Some(self.node(args[1])?) };
            let bv = self.node(bound_id.unwrap_or(0))?;
            let bu = num_unit(self.ty(bound_id.unwrap_or(0))).cloned();
            let narrow = self.narrow(f, &dim, x.as_ref(), &bv, bu.as_ref())?;
            self.charge(1)?; // the read node
            let s = match self.read(args[0], Some(narrow))? {
                V::Slice(s) => s,
                _ => return Err(Code::Type.into()),
            };
            (s, x, Some((bv, bu)))
        } else {
            let s = self.slice_of(args[0])?;
            let x = if f == "latest" { None } else { Some(self.node(args[1])?) };
            let bound = match bound_id {
                Some(b) if f == "within" => {
                    let bv = self.node(b)?;
                    Some((bv, num_unit(self.ty(b)).cloned()))
                }
                Some(b) => {
                    let bv = self.node(b)?;
                    Some((bv, num_unit(self.ty(b)).cloned()))
                }
                None => None,
            };
            (s, x, bound)
        };
        self.charge(s.members.len() as u64)?;
        // The dimension among the keys the slice has now (a binding may have changed since
        // define time).
        let keys = s.keys.clone();
        let d = check::dimension(&keys, along.as_deref()).map_err(|e| e.code)?;
        let dim = KeyTy { unit: dim.unit.clone(), ..keys[d].clone() };
        // The bound as an exact distance along the dimension.
        let reach = match &bound {
            Some((bv, bu)) => Some(distance_of(&dim, num(bv)?, bu.as_ref())),
            None => None,
        };
        // Groups: the members by the other keys, in key order.
        let mut groups: Vec<Group<(V, V)>> = Vec::new();
        for (key, val) in &s.members {
            let g: Vec<V> = key.iter().enumerate().filter(|(i, _)| *i != d).map(|(_, v)| v.clone()).collect();
            let kv = key[d].clone();
            match groups.iter_mut().find(|(gk, _)| cmp_keys(gk, &g) == std::cmp::Ordering::Equal) {
                Some((_, ms)) => ms.push((kv, val.clone())),
                None => groups.push((g, vec![(kv, val.clone())])),
            }
        }
        groups.sort_by(|a, b| cmp_keys(&a.0, &b.0));
        for (_, ms) in &mut groups {
            ms.sort_by(|a, b| cmp_v(&a.0, &b.0));
        }
        if f == "within" {
            let x = x.ok_or(Stop::Code(Code::Type))?;
            let reach = reach.ok_or(Stop::Code(Code::Type))?;
            let mut members = Vec::new();
            for (key, val) in &s.members {
                if distance(&key[d], &x)?.is_some_and(|dist| dist <= reach) {
                    members.push((key.clone(), val.clone()));
                }
            }
            return Ok(V::Slice(Rc::new(SliceV { keys: s.keys.clone(), members })));
        }
        let mut results: Vec<(Vec<V>, V)> = Vec::new();
        for (g, ms) in &groups {
            if let Some(v) = self.lookup_one(f, ms, x.as_ref(), reach.as_ref(), method.as_deref(), &dim)? {
                results.push((g.clone(), v));
            }
        }
        if keys.len() == 1 {
            return match results.into_iter().next() {
                Some((_, v)) => Ok(v),
                None => Err(Code::Absent.into()),
            };
        }
        let mut rest = s.keys.clone();
        rest.remove(d);
        Ok(V::Slice(Rc::new(SliceV { keys: rest, members: results })))
    }

    /// The range a bound narrows a lookup's read to, ends rounded inward and clamped.
    fn narrow(&self, f: &str, dim: &KeyTy, x: Option<&V>, b: &V, bu: Option<&NumUnit>) -> Result<Narrow, Code> {
        let b = num(b)?;
        let (lo, hi) = match dim.ty {
            Type::Instant => {
                let reach = duration_micros(b, bu);
                let down = reach.floor().to_i64().unwrap_or(i64::MAX);
                let (lo, hi): (i128, i128) = match (f, x) {
                    ("latest", _) => {
                        (i128::from(self.known_asof()?) - i128::from(down), i128::from(calendar::max_instant()))
                    }
                    (_, Some(V::Instant(x))) => {
                        let x = i128::from(*x);
                        match f {
                            "last_before" => (x - i128::from(down), x),
                            "first_after" => (x, x + i128::from(down)),
                            _ => (x - i128::from(down), x + i128::from(down)),
                        }
                    }
                    _ => return Err(Code::Type),
                };
                let clamp =
                    |v: i128| v.clamp(i128::from(calendar::min_instant()), i128::from(calendar::max_instant())) as i64;
                (V::Instant(clamp(lo)), V::Instant(clamp(hi)))
            }
            Type::Date => {
                let Some(V::Date(x)) = x else { return Err(Code::Metric) };
                let days = b.floor().to_i64().unwrap_or(i64::MAX / 4).min(4_000_000);
                let o = x.ordinal();
                let (lo, hi) = match f {
                    "last_before" => (o - days, o),
                    "first_after" => (o, o + days),
                    _ => (o - days, o + days),
                };
                let min = Date { year: 1, month: 1, day: 1 }.ordinal();
                let max = Date { year: 9999, month: 12, day: 31 }.ordinal();
                (
                    V::Date(Date::from_ordinal(lo.clamp(min, max)).ok_or(Code::Range)?),
                    V::Date(Date::from_ordinal(hi.clamp(min, max)).ok_or(Code::Range)?),
                )
            }
            Type::Number => {
                let Some(V::Num(x)) = x else { return Err(Code::Metric) };
                let lo = decimal::sub_exact(x, b);
                let hi = decimal::add_exact(x, b);
                match f {
                    "last_before" => (V::Num(lo), V::Num(x.clone())),
                    "first_after" => (V::Num(x.clone()), V::Num(hi)),
                    _ => (V::Num(lo), V::Num(hi)),
                }
            }
            _ => return Err(Code::Metric),
        };
        Ok(Narrow { key: dim.name.clone(), lo, hi })
    }

    /// One group's lookup over members ascending along the dimension.
    fn lookup_one(
        &mut self,
        f: &str,
        ms: &[(V, V)],
        x: Option<&V>,
        reach: Option<&Decimal>,
        method: Option<&str>,
        dim: &KeyTy,
    ) -> Result<Option<V>, Code> {
        let within = |k: &V| -> Result<bool, Code> {
            match (reach, x) {
                (Some(r), Some(x)) => Ok(distance(k, x)?.is_some_and(|d| d <= *r)),
                _ => Ok(true),
            }
        };
        match f {
            "at" => {
                let x = x.ok_or(Code::Type)?;
                Ok(ms.iter().find(|(k, _)| eq_v(k, x)).map(|(_, v)| v.clone()))
            }
            "latest" => {
                let Some((k, v)) = ms.last() else { return Ok(None) };
                if let Some(r) = reach {
                    // Older than asof() - bound: none.
                    let V::Instant(k) = k else { return Err(Code::Metric) };
                    let age = Decimal::from_i128(i128::from(self.known_asof()?) - i128::from(*k));
                    if age > *r {
                        return Ok(None);
                    }
                }
                Ok(Some(v.clone()))
            }
            "last_before" => {
                let x = x.ok_or(Code::Type)?;
                for (k, v) in ms.iter().rev() {
                    if cmp_v(k, x) != std::cmp::Ordering::Greater {
                        return Ok(if within(k)? { Some(v.clone()) } else { None });
                    }
                }
                Ok(None)
            }
            "first_after" => {
                let x = x.ok_or(Code::Type)?;
                for (k, v) in ms {
                    if cmp_v(k, x) != std::cmp::Ordering::Less {
                        return Ok(if within(k)? { Some(v.clone()) } else { None });
                    }
                }
                Ok(None)
            }
            "nearest" => {
                let x = x.ok_or(Code::Type)?;
                let mut best: Option<(Decimal, &V)> = None;
                for (k, v) in ms {
                    let Some(d) = distance(k, x)? else { return Err(Code::Metric) };
                    if reach.is_some_and(|r| d > *r) {
                        continue;
                    }
                    if best.as_ref().is_none_or(|(b, _)| d < *b) {
                        best = Some((d, v));
                    }
                }
                Ok(best.map(|(_, v)| v.clone()))
            }
            "interpolate" => {
                let x = x.ok_or(Code::Type)?;
                if let Some((_, v)) = ms.iter().find(|(k, _)| eq_v(k, x)) {
                    return Ok(Some(v.clone()));
                }
                let before = ms.iter().rev().find(|(k, _)| cmp_v(k, x) == std::cmp::Ordering::Less);
                if method == Some("step") {
                    // The value of the member at or before x.
                    return match before {
                        Some((k0, v0)) if within(k0)? => Ok(Some(v0.clone())),
                        _ => Ok(None),
                    };
                }
                let after = ms.iter().find(|(k, _)| cmp_v(k, x) == std::cmp::Ordering::Greater);
                let (Some((k0, v0)), Some((k1, v1))) = (before, after) else { return Ok(None) };
                if !within(k0)? || !within(k1)? {
                    return Ok(None);
                }
                let (v0, v1) = (num(v0)?, num(v1)?);
                let pos = |a: &V, b: &V| -> Result<Decimal, Code> {
                    Ok(match (a, b) {
                        (V::Instant(a), V::Instant(b)) => seconds(*a, *b),
                        (V::Date(a), V::Date(b)) => int(a.ordinal() - b.ordinal()),
                        (V::Num(a), V::Num(b)) => decimal::sub(a, b)?,
                        _ => return Err(Code::Metric),
                    })
                };
                let _ = dim;
                let dv = decimal::sub(v1, v0)?;
                let dx = pos(x, k0)?;
                let span = pos(k1, k0)?;
                let r = decimal::add(v0, &decimal::div(&decimal::mul(&dv, &dx)?, &span)?)?;
                Ok(Some(V::Num(r)))
            }
            _ => Err(Code::Type),
        }
    }

    fn map_filter(&mut self, f: &str, args: &[NodeId]) -> R<V, W::Error> {
        let s = self.slice_of(args[0])?;
        let Node::Lambda { params, body } = self.c.ast.node(args[1]) else { return Err(Code::Type.into()) };
        let (params, body) = (params.clone(), *body);
        let mut members = Vec::with_capacity(s.members.len());
        for (key, val) in &s.members {
            let base = self.scope.len();
            self.scope.push((params[0].clone(), val.clone()));
            for p in &params[1..] {
                let (k, name) = crate::ast::lambda_key(p);
                let i = s.keys.iter().position(|x| x.name == k).ok_or(Stop::Code(Code::LambdaParam))?;
                self.scope.push((name.to_string(), key[i].clone()));
            }
            let r = self.node(body);
            self.scope.truncate(base);
            let r = r?;
            if f == "filter" {
                if matches!(r, V::Bool(true)) {
                    members.push((key.clone(), val.clone()));
                }
            } else {
                members.push((key.clone(), r));
            }
        }
        Ok(V::Slice(Rc::new(SliceV { keys: s.keys.clone(), members })))
    }

    fn scan_window(&mut self, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let s = self.slice_of(args[0])?;
        let keys = s.keys.clone();
        let width = if f == "window" {
            let w = int_of(&self.node(args[1])?)?;
            if w < 1 {
                return Err(Code::Domain.into());
            }
            Some(w as usize)
        } else {
            None
        };
        let agg_id = if f == "scan" { args[1] } else { args[2] };
        let Node::Agg(agg) = self.c.ast.node(agg_id) else { return Err(Code::Enum.into()) };
        let agg = agg.clone();
        let along = self.along(named);
        let d = check::dimension(&keys, along.as_deref()).map_err(|e| e.code)?;
        let n = s.members.len() as u64;
        // scan over n: n; window over n, width w: w for each member with w - 1 predecessors.
        self.charge(match width {
            Some(w) => n.saturating_sub(w as u64 - 1).saturating_mul(w as u64),
            None => n,
        })?;
        let unit = num_unit(self.ty(args[0])).cloned();
        // Groups by the other keys; each group in dimension order.
        let mut groups: Vec<Group<(Vec<V>, V)>> = Vec::new();
        for (key, val) in &s.members {
            let g: Vec<V> = key.iter().enumerate().filter(|(i, _)| *i != d).map(|(_, v)| v.clone()).collect();
            match groups.iter_mut().find(|(gk, _)| cmp_keys(gk, &g) == std::cmp::Ordering::Equal) {
                Some((_, ms)) => ms.push((key.clone(), val.clone())),
                None => groups.push((g, vec![(key.clone(), val.clone())])),
            }
        }
        let mut members = Vec::with_capacity(s.members.len());
        for (_, mut ms) in groups {
            ms.sort_by(|a, b| cmp_v(&a.0[d], &b.0[d]));
            let vals: Vec<V> = ms.iter().map(|(_, v)| v.clone()).collect();
            // A running aggregate in one pass where it has one: the same values as the
            // aggregate of every prefix (exact sums, rounded once each).
            if width.is_none() && matches!(agg.as_str(), "sum" | "mean" | "count" | "min" | "max" | "first" | "last") {
                let mut acc = Decimal::zero();
                let mut best: Option<V> = None;
                for i in 0..ms.len() {
                    let r = match agg.as_str() {
                        "sum" | "mean" => {
                            acc = decimal::add_exact(&acc, num(&vals[i])?);
                            if agg == "sum" {
                                V::Num(decimal::sum_of_exact(&acc)?)
                            } else {
                                V::Num(decimal::mean_of_exact(&acc, i + 1)?)
                            }
                        }
                        "count" => V::Num(int(i as i64 + 1)),
                        "first" => vals[0].clone(),
                        "last" => vals[i].clone(),
                        _ => {
                            let v = &vals[i];
                            let better = match &best {
                                None => true,
                                Some(b) => {
                                    let o = cmp_v(v, b);
                                    if agg == "min" {
                                        o == std::cmp::Ordering::Less
                                    } else {
                                        o == std::cmp::Ordering::Greater
                                    }
                                }
                            };
                            if better {
                                best = Some(v.clone());
                            }
                            best.clone().ok_or(Code::Empty)?
                        }
                    };
                    members.push((ms[i].0.clone(), r));
                }
                continue;
            }
            for i in 0..ms.len() {
                let from = match width {
                    Some(w) => {
                        if i + 1 < w {
                            continue;
                        }
                        i + 1 - w
                    }
                    None => 0,
                };
                let r = aggregate(&agg, &vals[from..=i], unit.as_ref())?;
                members.push((ms[i].0.clone(), r));
            }
        }
        members.sort_by(|a, b| cmp_keys(&a.0, &b.0));
        Ok(V::Slice(Rc::new(SliceV { keys: s.keys.clone(), members })))
    }

    fn asof_read(&mut self, cell_id: NodeId, t_id: NodeId) -> R<V, W::Error> {
        let Node::Read { fn_name, .. } = self.c.ast.node(cell_id) else { return Err(Code::TxArg.into()) };
        let fn_name = fn_name.clone();
        // T first: a read in the future is refused before the cell is read.
        let V::Instant(t) = self.node(t_id)? else { return Err(Code::Type.into()) };
        match self.asof {
            Some(a) if t > a => Err(Code::Future.into()),
            Some(_) => self.asof_read_at(cell_id, fn_name, t),
            // The asof is not known (the engine's: asking makes the evaluation asof-dependent): the
            // world refuses a read after it, and a failure before the read is checked against it.
            None => self.asof_read_at(cell_id, fn_name, t).map_err(|e| self.future_first(t, e)),
        }
    }

    /// `asof(c, T)` after `T`: the cell's arguments, then its name resolved as of `T` (as the
    /// reference orders them), then the read.
    fn asof_read_at(&mut self, cell_id: NodeId, fn_name: String, t: Micros) -> R<V, W::Error> {
        let Node::Read { args: rargs, .. } = self.c.ast.node(cell_id) else { return Err(Code::TxArg.into()) };
        let rargs = rargs.clone();
        let mut args = Args::new();
        for (name, a) in &rargs {
            let ReadArg::Expr(x) = a else { return Err(Code::TxArg.into()) };
            let v = self.node(*x)?;
            args.insert(name.clone(), to_scalar(&v)?);
        }
        let tt = calendar::instant_text(t).ok_or(Code::Range)?;
        let b = self.binding(&fn_name, Some(&tt))?;
        for (name, v) in &args {
            match b.function.signature.args.get(name) {
                Some(d) if d.ty == v.ty() => {}
                Some(_) => return Err(Code::Type.into()),
                None => return Err(Code::Unresolved.into()),
            }
        }
        let cell = CellKey { name: fn_name, args };
        let v = self.world.read(&cell, Some(&tt))?.ok_or(Stop::Code(Code::NotCovered))?;
        self.lineage.insert(v.receipt_hash.clone());
        self.note_version(&v);
        self.note_asof(&tt);
        self.value_of(&cell.name, &b.function, &v)
    }

    fn versions(&mut self, args: &[NodeId]) -> R<V, W::Error> {
        let Node::Read { fn_name, .. } = self.c.ast.node(args[0]) else { return Err(Code::TxArg.into()) };
        let fn_name = fn_name.clone();
        let V::Instant(from) = self.node(args[1])? else { return Err(Code::Type.into()) };
        let V::Instant(to) = self.node(args[2])? else { return Err(Code::Type.into()) };
        match self.asof {
            Some(a) if to > a => Err(Code::Future.into()),
            Some(_) => self.versions_read(args[0], fn_name, from, to),
            None => self.versions_read(args[0], fn_name, from, to).map_err(|e| self.future_first(to, e)),
        }
    }

    /// `versions(c, from, to)` after the times.
    fn versions_read(&mut self, cell_id: NodeId, fn_name: String, from: Micros, to: Micros) -> R<V, W::Error> {
        let b = self.binding(&fn_name, None)?;
        let pattern = self.read_args(cell_id, &b.function)?;
        let cargs: Args = pattern
            .into_iter()
            .filter_map(|(k, p)| match p {
                PatternArg::Value(v) => Some((k, v)),
                _ => None,
            })
            .collect();
        let (ft, tt) = (
            calendar::instant_text(from).ok_or(Stop::Code(Code::Range))?,
            calendar::instant_text(to).ok_or(Stop::Code(Code::Range))?,
        );
        let cell = CellKey { name: fn_name, args: cargs };
        let vs = self.world.versions(&cell, &ft, &tt)?;
        if self.track {
            let cell_obj = cell_object(&b.function, &cell);
            let obj = Value::Object(vec![
                ("cell".to_string(), cell_obj),
                ("from".to_string(), Value::String(ft)),
                ("to".to_string(), Value::String(tt.clone())),
            ]);
            let mut hashes: Vec<String> = vs.iter().map(|v| v.receipt_hash.clone()).collect();
            hashes.sort();
            hashes.dedup();
            let entry = slice_entry(&obj, &hashes);
            self.manifests.insert(entry.clone(), Manifest { entry: entry.clone(), slice: obj, members: hashes });
            self.lineage.insert(entry);
        }
        for v in &vs {
            self.note_version(v);
        }
        self.note_asof(&tt);
        let mut members = Vec::with_capacity(vs.len());
        for v in &vs {
            members.push((
                vec![V::Instant(calendar::parse_instant(&v.tx).ok_or(Stop::Code(Code::Domain))?)],
                self.value_of(&cell.name, &b.function, v)?,
            ));
        }
        members.sort_by(|a, b| cmp_keys(&a.0, &b.0));
        let key = KeyTy { name: "tx".to_string(), ty: Type::Instant, unit: None, valid: true, holds: Vec::new() };
        Ok(V::Slice(Rc::new(SliceV { keys: vec![key], members })))
    }

    /// The dates of a calendar slice (one open date argument), ascending.
    fn holidays(&mut self, id: NodeId) -> R<Vec<Date>, W::Error> {
        let s = self.slice_of(id)?;
        let mut out = Vec::with_capacity(s.members.len());
        for (k, _) in &s.members {
            if let Some(V::Date(d)) = k.first() {
                out.push(*d);
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }

    fn business(&mut self, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> R<V, W::Error> {
        let V::Date(d) = self.node(args[0])? else { return Err(Code::Type.into()) };
        let second = self.node(args[1])?;
        let mut holidays = Vec::new();
        let mut weekend = None;
        let mut roll = None;
        for (k, v) in named {
            match k.as_str() {
                "calendar" => holidays = self.holidays(*v)?,
                "weekend" => {
                    let Node::Str(w) = self.c.ast.node(*v) else { return Err(Code::Enum.into()) };
                    weekend = Some(Weekend::from_name(w).ok_or(Stop::Code(Code::Enum))?);
                }
                "roll" => {
                    let Node::Str(r) = self.c.ast.node(*v) else { return Err(Code::Enum.into()) };
                    roll = Some(Roll::from_name(r).ok_or(Stop::Code(Code::Enum))?);
                }
                _ => {}
            }
        }
        let business = named.iter().any(|(k, _)| k == "calendar" || k == "weekend" || k == "roll");
        let rules = BusinessDays { weekend: weekend.unwrap_or(Weekend::SatSun), holidays: &holidays };
        let world = &mut *self.world;
        let mut step = |n: u64| world.charge(n);
        match f {
            "add_days" => {
                let n = int_of(&second)?;
                if business {
                    Ok(V::Date(rules.add(d, n, &mut step)?))
                } else {
                    Ok(V::Date(date_of_days(d, n)?))
                }
            }
            "add_months" => {
                let n = int_of(&second)?;
                let m = d.add_months(n).ok_or(Stop::Code(Code::Range))?;
                if business {
                    Ok(V::Date(rules.roll(m, roll.unwrap_or(Roll::Following), &mut step)?))
                } else {
                    Ok(V::Date(m))
                }
            }
            _ => {
                let V::Date(to) = second else { return Err(Code::Type.into()) };
                Ok(V::Num(int(rules.between(d, to, &mut step)?)))
            }
        }
    }
}

/// The distance between two keys of one type: instants in microseconds, dates in days,
/// numbers as the absolute difference; `None` for types without a metric.
fn distance(a: &V, b: &V) -> Result<Option<Decimal>, Code> {
    Ok(match (a, b) {
        (V::Instant(a), V::Instant(b)) => Some(Decimal::from_i128((i128::from(*a) - i128::from(*b)).abs())),
        (V::Date(a), V::Date(b)) => Some(int((a.ordinal() - b.ordinal()).abs())),
        (V::Num(a), V::Num(b)) => Some(decimal::sub_exact(a, b).abs()),
        _ => None,
    })
}

/// A bound as a distance along the dimension: instants in microseconds, dates in days.
fn distance_of(dim: &KeyTy, b: &Decimal, bu: Option<&NumUnit>) -> Decimal {
    match dim.ty {
        Type::Instant => duration_micros(b, bu),
        _ => b.clone(),
    }
}

/// A value as a typed scalar of type `ty` (a read argument).
fn typed(v: &V, ty: Type) -> Result<Scalar, Code> {
    let s = match (v, ty) {
        (V::Num(d), Type::Integer) => {
            integer_checked(d)?;
            Scalar::from_lexical(Type::Integer, &d.to_canonical()).map_err(|_| Code::Range)?
        }
        (V::Year(y), Type::Year) => Scalar::from_lexical(Type::Year, y).map_err(|_| Code::Range)?,
        (V::Month(m), Type::Month) => Scalar::from_lexical(Type::Month, m).map_err(|_| Code::Range)?,
        _ => to_scalar(v)?,
    };
    if s.ty() != ty {
        return Err(Code::Type);
    }
    Ok(s)
}

/// spec-0.7.3 (15.8): an integer is a whole number, below 10^34 in magnitude.
fn integer_checked(d: &Decimal) -> Result<(), Code> {
    if !d.is_integer() {
        return Err(Code::Domain);
    }
    let limit = Decimal::parse("10000000000000000000000000000000000").ok_or(Code::Range)?;
    if d.abs() >= limit {
        return Err(Code::Range);
    }
    Ok(())
}

/// A year from its number, `0001` to `9999` (spec-0.7.3).
fn year_text(n: i64) -> Result<V, Code> {
    if !(1..=9999).contains(&n) {
        return Err(Code::Range);
    }
    Ok(V::Year(format!("{n:04}")))
}

/// A month from its ordinal, `12 * year + month - 1` (spec-0.7.3).
fn month_text(n: i64) -> Result<V, Code> {
    if !(12..=9999 * 12 + 11).contains(&n) {
        return Err(Code::Range);
    }
    Ok(V::Month(format!("{:04}-{:02}", n / 12, n % 12 + 1)))
}

fn year_ordinal(y: &str) -> Result<i64, Code> {
    y.parse::<i64>().map_err(|_| Code::Domain)
}

fn month_ordinal(m: &str) -> Result<i64, Code> {
    let (y, mo) = m.split_once('-').ok_or(Code::Domain)?;
    Ok(year_ordinal(y)? * 12 + year_ordinal(mo)? - 1)
}

/// A step of `n` years or months: a whole number (spec-0.7.3, 15.8: `E_FORMULA_DOMAIN` otherwise).
fn period_steps(n: &Decimal) -> Result<i64, Code> {
    if !n.is_integer() {
        return Err(Code::Domain);
    }
    n.to_i64().ok_or(Code::Range)
}
/// An operator over two scalar values.
fn scalar_op(op: Op, l: &V, r: &V, lu: Option<&NumUnit>, ru: Option<&NumUnit>) -> Result<V, Code> {
    use std::cmp::Ordering;
    if op.is_comparison() {
        if kind(l) != kind(r) || matches!(l, V::Slice(_)) {
            return Err(Code::Type);
        }
        let o = cmp_v(l, r);
        return Ok(V::Bool(match op {
            Op::Eq => o == Ordering::Equal,
            Op::Ne => o != Ordering::Equal,
            Op::Lt => o == Ordering::Less,
            Op::Le => o != Ordering::Greater,
            Op::Gt => o == Ordering::Greater,
            _ => o != Ordering::Less,
        }));
    }
    match (op, l, r) {
        (Op::Cat, V::Str(a), V::Str(b)) => {
            if a.len() + b.len() > 4 * text::MAX_STRING_BYTES {
                return Err(Code::Range);
            }
            Ok(V::Str(text::finish(format!("{a}{b}"))?))
        }
        (Op::Add, V::Num(a), V::Num(b)) => Ok(V::Num(decimal::add(a, b)?)),
        (Op::Sub, V::Num(a), V::Num(b)) => Ok(V::Num(decimal::sub(a, b)?)),
        (Op::Mul, V::Num(a), V::Num(b)) => Ok(V::Num(decimal::mul(a, b)?)),
        (Op::Div, V::Num(a), V::Num(b)) => Ok(V::Num(decimal::div(a, b)?)),
        (Op::Add | Op::Sub, V::Instant(t), V::Num(n)) | (Op::Add, V::Num(n), V::Instant(t)) => {
            let u = if matches!(l, V::Num(_)) { lu } else { ru };
            let us = duration_micros(n, u);
            if !us.is_integer() {
                return Err(Code::Domain);
            }
            let us = us.to_i64().ok_or(Code::Range)?;
            let sign: i128 = if op == Op::Sub { -1 } else { 1 };
            Ok(V::Instant(instant_ok(i128::from(*t) + sign * i128::from(us))?))
        }
        (Op::Sub, V::Instant(a), V::Instant(b)) => {
            Ok(V::Num(decimal::rnd(seconds(*a, *b), decimal::PRECISION).check_range()?))
        }
        (Op::Add | Op::Sub, V::Date(d), V::Num(n)) | (Op::Add, V::Num(n), V::Date(d)) => {
            // A week is seven days (spec-0.7.3, D140).
            let u = if matches!(l, V::Num(_)) { lu } else { ru };
            let days = decimal::mul_exact(n, &int(date_days_factor(u)));
            if !days.is_integer() {
                return Err(Code::Domain);
            }
            let k = days.to_i64().ok_or(Code::Range)?;
            let k = if op == Op::Sub { -k } else { k };
            Ok(V::Date(date_of_days(*d, k)?))
        }
        (Op::Sub, V::Date(a), V::Date(b)) => Ok(V::Num(int(a.ordinal() - b.ordinal()))),
        // spec-0.7.3 (15.8): year and month arithmetic.
        (Op::Sub, V::Year(a), V::Year(b)) => Ok(V::Num(int(year_ordinal(a)? - year_ordinal(b)?))),
        (Op::Sub, V::Month(a), V::Month(b)) => Ok(V::Num(int(month_ordinal(a)? - month_ordinal(b)?))),
        (Op::Add | Op::Sub, V::Year(y), V::Num(n)) => {
            let k = period_steps(n)?;
            year_text(year_ordinal(y)? + if op == Op::Sub { -k } else { k })
        }
        (Op::Add, V::Num(n), V::Year(y)) => year_text(year_ordinal(y)? + period_steps(n)?),
        (Op::Add | Op::Sub, V::Month(m), V::Num(n)) => {
            let k = period_steps(n)?;
            month_text(month_ordinal(m)? + if op == Op::Sub { -k } else { k })
        }
        (Op::Add, V::Num(n), V::Month(m)) => month_text(month_ordinal(m)? + period_steps(n)?),
        _ => Err(Code::Type),
    }
}

/// An aggregate over values (15.7, 15.9.2).
fn aggregate(f: &str, values: &[V], unit: Option<&NumUnit>) -> Result<V, Code> {
    let _ = unit;
    if f == "count" {
        return Ok(V::Num(int(values.len() as i64)));
    }
    if f == "first" || f == "last" {
        let v = if f == "first" { values.first() } else { values.last() };
        return v.cloned().ok_or(Code::Empty);
    }
    if f == "min" || f == "max" {
        let mut best: Option<&V> = None;
        for v in values {
            let better = match best {
                None => true,
                Some(b) => {
                    let o = cmp_v(v, b);
                    if f == "min" {
                        o == std::cmp::Ordering::Less
                    } else {
                        o == std::cmp::Ordering::Greater
                    }
                }
            };
            if better {
                best = Some(v);
            }
        }
        return best.cloned().ok_or(Code::Empty);
    }
    let nums: Vec<Decimal> = values.iter().map(|v| num(v).cloned()).collect::<Result<_, _>>()?;
    Ok(V::Num(match f {
        "sum" => decimal::sum(&nums)?,
        "mean" => decimal::mean(&nums)?,
        "median" => decimal::median(&nums)?,
        "stdev" => decimal::stdev(&nums)?,
        "stdev_p" => decimal::stdev_p(&nums)?,
        _ => return Err(Code::Enum),
    }))
}

fn convert(x: &Decimal, kind: ConvertKind) -> Result<Decimal, Code> {
    match kind {
        ConvertKind::Ratio(a, b) => {
            Ok(decimal::div_round(&decimal::mul_exact(x, &int(a)), &int(b), decimal::PRECISION, Mode::HalfEven)
                .check_range()?)
        }
        ConvertKind::CelsiusToKelvin => decimal::add(x, &Decimal::parse("273.15").ok_or(Code::Domain)?),
        ConvertKind::KelvinToCelsius => decimal::sub(x, &Decimal::parse("273.15").ok_or(Code::Domain)?),
        ConvertKind::DegToRad => decimal::rnd(decimal::radians40(x), decimal::PRECISION).check_range(),
        ConvertKind::RadToDeg => {
            let r = decimal::div_p(x, &decimal::constants().rad_per_deg, decimal::WORKING);
            decimal::rnd(r, decimal::PRECISION).check_range()
        }
    }
}

/// Excel's FIXED without separators: rounded half away from zero to `digits` decimals and
/// written with exactly that many.
fn fixed(x: &Decimal, digits: &Decimal) -> Result<String, Code> {
    let d = decimal::digits_of(digits)?;
    if d > text::MAX_STRING_BYTES as i64 {
        return Err(Code::Range);
    }
    let r = decimal::round_digits(x, digits, RoundMode::Nearest)?;
    let mut s = r.to_canonical();
    if d > 0 {
        let have = s.find('.').map(|p| s.len() - p - 1).unwrap_or_else(|| {
            s.push('.');
            0
        });
        for _ in have..d as usize {
            s.push('0');
        }
    }
    Ok(s)
}

/// The cells of a slice over a function that is not `stored`: the declared extent within the
/// pattern (15.13), ranges over arguments without an extent enumerated daily or by 1, in key
/// order; `E_FORMULA_UNBOUNDED` beyond 1,048,576 cells.
pub fn extent_cells(f: &Function, slice: &SliceKey) -> Result<Vec<Args>, Code> {
    let mut lists: Vec<(String, Vec<Scalar>)> = Vec::new();
    for (name, p) in &slice.args {
        lists.push((name.clone(), argument_values(f, name, p)?));
    }
    let total: u128 = lists.iter().map(|(_, v)| v.len() as u128).product();
    if total > 1_048_576 {
        return Err(Code::Unbounded);
    }
    let mut out: Vec<Args> = vec![Args::new()];
    for (name, values) in &lists {
        let mut next = Vec::with_capacity(out.len() * values.len());
        for a in &out {
            for v in values {
                let mut b = a.clone();
                b.insert(name.clone(), v.clone());
                next.push(b);
            }
        }
        out = next;
    }
    Ok(out)
}

/// The values of one argument of a slice over a function that is not `stored` (15.13), ascending.
fn argument_values(f: &Function, name: &str, p: &PatternArg) -> Result<Vec<Scalar>, Code> {
    let decl = f.signature.args.get(name).ok_or(Code::Absent)?;
    if let PatternArg::Value(v) = p {
        return Ok(vec![v.clone()]);
    }
    let mut vals = match (&decl.extent, p) {
        (Some(x), _) => extent_values(decl.ty, x)?,
        (None, PatternArg::Range(lo, hi)) => range_values(decl.ty, lo, hi)?,
        (None, _) => return Err(Code::Unbounded),
    };
    if let PatternArg::Range(lo, hi) = p {
        vals.retain(|v| {
            cmp_scalar(v, lo) != std::cmp::Ordering::Less && cmp_scalar(v, hi) != std::cmp::Ordering::Greater
        });
    }
    vals.sort_by(cmp_scalar);
    Ok(vals)
}

/// The cells of a `for_each` (15.13): each of the key tuples `at` of the arguments `names`, times the values of the
/// slice's other arguments, in key order; `E_FORMULA_UNBOUNDED` beyond 1,048,576 cells.
fn listed_cells(f: &Function, slice: &SliceKey, names: &[String], at: &[Vec<Scalar>]) -> Result<Vec<Args>, Code> {
    let mut others: Vec<(&String, Vec<Scalar>)> = Vec::new();
    for (name, p) in slice.args.iter().filter(|(n, _)| !names.contains(n)) {
        others.push((name, argument_values(f, name, p)?));
    }
    let total: u128 = others.iter().map(|(_, v)| v.len() as u128).product::<u128>() * at.len() as u128;
    if total > 1_048_576 {
        return Err(Code::Unbounded);
    }
    let mut out: Vec<Args> = at.iter().map(|t| names.iter().cloned().zip(t.iter().cloned()).collect()).collect();
    for (name, values) in others {
        let with = |a: &Args, v: &Scalar| {
            let mut b = a.clone();
            b.insert(name.clone(), v.clone());
            b
        };
        out = out.iter().flat_map(|a| values.iter().map(move |v| with(a, v))).collect();
    }
    out.sort_by(cmp_args);
    Ok(out)
}

/// The key order of two cells of one slice (15.13): by the arguments, ascending by name.
pub(crate) fn cmp_args(a: &Args, b: &Args) -> std::cmp::Ordering {
    a.values().zip(b.values()).map(|(x, y)| cmp_scalar(x, y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}

fn cmp_scalars(a: &[Scalar], b: &[Scalar]) -> std::cmp::Ordering {
    a.iter().zip(b).map(|(x, y)| cmp_scalar(x, y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}

fn extent_values(ty: Type, x: &Extent) -> Result<Vec<Scalar>, Code> {
    match x {
        Extent::Values(v) => v.iter().map(|s| Scalar::from_lexical(ty, s).map_err(|_| Code::Domain)).collect(),
        Extent::Range(lo, hi) => {
            let lo = Scalar::from_lexical(ty, lo).map_err(|_| Code::Domain)?;
            let hi = Scalar::from_lexical(ty, hi).map_err(|_| Code::Domain)?;
            range_values(ty, &lo, &hi)
        }
    }
}

/// The values of a range over a date (daily) or integer-valued number (by 1) argument.
fn range_values(ty: Type, lo: &Scalar, hi: &Scalar) -> Result<Vec<Scalar>, Code> {
    match ty {
        Type::Date => {
            let a = Date::parse(lo.lexical()).ok_or(Code::Domain)?.ordinal();
            let b = Date::parse(hi.lexical()).ok_or(Code::Domain)?.ordinal();
            if b - a > 1_048_576 {
                return Err(Code::Unbounded);
            }
            (a..=b)
                .map(|o| {
                    let d = Date::from_ordinal(o).ok_or(Code::Range)?;
                    Scalar::from_lexical(Type::Date, &d.text()).map_err(|_| Code::Range)
                })
                .collect()
        }
        Type::Number | Type::Integer => {
            let a = Decimal::parse(lo.lexical()).ok_or(Code::Domain)?.ceiling().to_i64().ok_or(Code::Unbounded)?;
            let b = Decimal::parse(hi.lexical()).ok_or(Code::Domain)?.floor().to_i64().ok_or(Code::Unbounded)?;
            if b.saturating_sub(a) > 1_048_576 {
                return Err(Code::Unbounded);
            }
            (a..=b).map(|n| Scalar::from_lexical(ty, &n.to_string()).map_err(|_| Code::Range)).collect()
        }
        Type::Year => {
            let (a, b) = (year_ordinal(lo.lexical())?, year_ordinal(hi.lexical())?);
            if b.saturating_sub(a) > 1_048_576 {
                return Err(Code::Unbounded);
            }
            (a..=b)
                .map(|n| match year_text(n) {
                    Ok(V::Year(y)) => Scalar::from_lexical(Type::Year, &y).map_err(|_| Code::Range),
                    _ => Err(Code::Range),
                })
                .collect()
        }
        Type::Month => {
            let (a, b) = (month_ordinal(lo.lexical())?, month_ordinal(hi.lexical())?);
            if b.saturating_sub(a) > 1_048_576 {
                return Err(Code::Unbounded);
            }
            (a..=b)
                .map(|n| match month_text(n) {
                    Ok(V::Month(m)) => Scalar::from_lexical(Type::Month, &m).map_err(|_| Code::Range),
                    _ => Err(Code::Range),
                })
                .collect()
        }
        _ => Err(Code::Unbounded),
    }
}

fn split_name(fq: &str) -> (&str, &str) {
    match fq.rfind('/') {
        Some(p) => (&fq[..p], &fq[p + 1..]),
        None => ("", fq),
    }
}

/// The cell object (4.4) of a complete cell.
pub fn cell_object(f: &Function, cell: &CellKey) -> Value {
    let (ns, name) = split_name(&cell.name);
    let args = Value::Object(cell.args.iter().map(|(k, v)| (k.clone(), v.to_value())).collect());
    Value::Object(vec![
        ("args".to_string(), args),
        ("fn".to_string(), Value::String(name.to_string())),
        ("fn_hash".to_string(), Value::String(f.hash.clone())),
        ("ns".to_string(), Value::String(ns.to_string())),
    ])
}

/// The slice object (4.4) of a pattern: a cell object with `*` and range objects.
pub fn slice_object(f: &Function, slice: &SliceKey) -> Value {
    let (ns, name) = split_name(&slice.name);
    let args = Value::Object(
        slice
            .args
            .iter()
            .map(|(k, p)| {
                let v = match p {
                    PatternArg::Value(v) => v.to_value(),
                    PatternArg::Open => Value::String("*".to_string()),
                    PatternArg::Range(lo, hi) => Value::Object(vec![
                        ("hi".to_string(), Value::String(hi.lexical().to_string())),
                        ("lo".to_string(), Value::String(lo.lexical().to_string())),
                        ("type".to_string(), Value::String(lo.ty().as_str().to_string())),
                    ]),
                };
                (k.clone(), v)
            })
            .collect(),
    );
    Value::Object(vec![
        ("args".to_string(), args),
        ("fn".to_string(), Value::String(name.to_string())),
        ("fn_hash".to_string(), Value::String(f.hash.clone())),
        ("ns".to_string(), Value::String(ns.to_string())),
    ])
}

/// The `inputs` entry of a slice read: `slice:<slice id>:<members hash>` (15.13).
pub fn slice_entry(slice: &Value, members: &[String]) -> String {
    let id = datumesh_core::sha256_hex(&slice.to_jcs());
    let arr = Value::Array(members.iter().map(|m| Value::String(m.clone())).collect());
    let mh = datumesh_core::sha256_hex(&arr.to_jcs());
    format!("slice:{id}:{mh}")
}
