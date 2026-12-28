//! The checker (SPEC 15.8, 15.10, 15.13): types, units, scope, lambdas, extents, joins,
//! lookups and transaction-time reads, depth first and left to right, first failure reported.
//! It also derives the inputs, asof-dependence and the unit of every number node for the
//! evaluator.

use std::collections::BTreeSet;

use datumesh_core::{ClassKey, Type};

use crate::ast::{Ast, Node, NodeId, Op, ReadArg};
use crate::builtins::{AGGREGATES, BY_SLICE, LOOKUPS, METHODS, ROLLS, WEEKENDS};
use crate::calendar::{self, CONVENTIONS};
use crate::classes::Classes;
use crate::decimal::Decimal;
use crate::env::{ArgDecl, Env, Extent, Signature, UnitDecl, UnitSide};
use crate::units::{self, Unit};
use crate::{Code, Error};

/// A bare literal as a node of the body (spec-0.7.3): a whole number (`Whole`), or a whole number from 1000 to
/// 9999 that a year is expected for (`Year`); the node's id is what the checker annotates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lit {
    /// Not a literal (arithmetic on literals, a let name, a number with a point).
    No,
    /// A whole literal.
    Whole(NodeId),
    /// A whole literal from 1000 to 9999.
    Year(NodeId),
}

/// The unit of a number in the checker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NumUnit {
    /// A unit (`1` is the empty unit).
    Known(Unit),
    /// A literal without a suffix (or arithmetic on such literals): dimensionless in `*`, `/`
    /// and `^`, its context's unit elsewhere. `zero` when it is the literal 0.
    Bare {
        /// Whether it is the literal 0.
        zero: bool,
        /// What the literal is, if it is a node of the body as written (spec-0.7.3).
        lit: Lit,
    },
    /// Varies by slice member (a unit referring to an open argument).
    Varies,
}

impl NumUnit {
    fn known(u: Unit) -> NumUnit {
        NumUnit::Known(u)
    }

    fn atom(a: &str) -> NumUnit {
        NumUnit::Known(Unit::atom(a))
    }

    /// The text of the vectors' `returns.unit`.
    pub fn text(&self) -> String {
        match self {
            NumUnit::Known(u) => u.text(),
            NumUnit::Bare { .. } => "a bare number".to_string(),
            NumUnit::Varies => "a varying unit".to_string(),
        }
    }

    fn is_bare(&self) -> bool {
        matches!(self, NumUnit::Bare { .. })
    }

    fn single(&self) -> Option<&str> {
        match self {
            NumUnit::Known(u) => u.single(),
            _ => None,
        }
    }

    fn is_degc(&self) -> bool {
        self.single() == Some("degC")
    }
}

/// A key of a slice: an open argument's name, type, unit (numbers), valid-time flag and what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyTy {
    /// The argument name.
    pub name: String,
    /// Its type.
    pub ty: Type,
    /// Its unit, for numbers.
    pub unit: Option<NumUnit>,
    /// Whether it is a valid-time argument.
    pub valid: bool,
    /// What a string key holds (15.13, "Keys that can never be equal"): the classes its argument declares, or
    /// one empty name for a plain string. Empty when it is not known, which joins with anything: a key of
    /// another type, and every key of a stored body.
    pub holds: Vec<String>,
}

/// Two joined keys of one name (15.13, "Keys that can never be equal"): `E_FORMULA_JOIN` when both are known and
/// have nothing in common, an object's key against a plain string or against the key of another class.
fn joinable(name: &str, a: &[String], b: &[String], what: &str) -> Result<(), Error> {
    if a.is_empty() || b.is_empty() || a.iter().any(|c| b.contains(c)) {
        return Ok(());
    }
    let text = |h: &[String]| match h {
        [plain] if plain.is_empty() => "a plain string".to_string(),
        classes => format!("the key of {}", classes.join(" or ")),
    };
    Err(e(
        Code::Join,
        format!(
            "{what}: {name} holds {} on one side and {} on the other, so no two are ever equal: declare the class on both, or use follow",
            text(a),
            text(b)
        ),
    ))
}

/// A type of the checker: the six scalars, and slices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    /// A number and its unit.
    Num(NumUnit),
    /// A string.
    Str,
    /// A boolean.
    Bool,
    /// A date.
    Date,
    /// An instant.
    Instant,
    /// A blob.
    Blob,
    /// An integer: a number in `1` with the integer flag (spec-0.7.3, 15.8).
    Int,
    /// A year, `YYYY` (spec-0.7.3).
    Year,
    /// A month, `YYYY-MM` (spec-0.7.3).
    Month,
    /// A slice: member type and keys (ascending by name).
    Slice(Box<Ty>, Vec<KeyTy>),
    /// A `stop`, which has no value: of the type and unit its place asks for (15.7). Provisional.
    Stop,
}

impl Ty {
    fn name(&self) -> &'static str {
        match self {
            Ty::Num(_) => "number",
            Ty::Int => "integer",
            Ty::Year => "year",
            Ty::Month => "month",
            Ty::Str => "string",
            Ty::Bool => "boolean",
            Ty::Date => "date",
            Ty::Instant => "instant",
            Ty::Blob => "blob",
            Ty::Slice(..) => "slice",
            Ty::Stop => "stop",
        }
    }

    fn scalar_type(&self) -> Option<Type> {
        Some(match self {
            Ty::Num(_) => Type::Number,
            Ty::Int => Type::Integer,
            Ty::Year => Type::Year,
            Ty::Month => Type::Month,
            Ty::Str => Type::String,
            Ty::Bool => Type::Boolean,
            Ty::Date => Type::Date,
            Ty::Instant => Type::Instant,
            Ty::Blob => Type::Blob,
            Ty::Slice(..) | Ty::Stop => return None,
        })
    }

    fn is_slice(&self) -> bool {
        matches!(self, Ty::Slice(..))
    }
}

/// The checked body: its type, the derived inputs, asof-dependence, and every node's type.
#[derive(Clone, Debug)]
pub(crate) struct Checked {
    pub(crate) ty: Ty,
    pub(crate) inputs: Vec<String>,
    pub(crate) asof_dependent: bool,
    pub(crate) types: Vec<Option<Ty>>,
    /// The classes of the link of each `follow` whose values are object keys (15.13), by node.
    pub(crate) via_classes: std::collections::BTreeMap<NodeId, Vec<String>>,
    /// The classes of the objects written as values, and of their class-typed keys (16.3).
    pub(crate) object_classes: Classes,
}

fn e(code: Code, detail: impl Into<String>) -> Error {
    Error::new(code, detail)
}

/// Map a declared unit side to a checker unit with argument references replaced by `subst`.
fn side_unit(side: &UnitSide, subst: &dyn Fn(&str) -> Result<NumUnit, Error>) -> Result<NumUnit, Error> {
    match side {
        UnitSide::Literal(l) => Ok(NumUnit::atom(l)),
        UnitSide::Arg(a) => subst(a),
    }
}

/// A declared unit (7.1) with argument references replaced by `subst`.
pub(crate) fn decl_unit(d: &UnitDecl, subst: &dyn Fn(&str) -> Result<NumUnit, Error>) -> Result<NumUnit, Error> {
    match d {
        UnitDecl::Simple(s) => side_unit(s, subst),
        UnitDecl::Rate(of, per) => {
            let a = side_unit(of, subst)?;
            let b = side_unit(per, subst)?;
            match (a, b) {
                (NumUnit::Known(x), NumUnit::Known(y)) => Ok(NumUnit::Known(x.mul(&y, -1))),
                _ => Ok(NumUnit::Varies),
            }
        }
    }
}

/// A declared unit with references to the defining function's own arguments as `arg:<name>`.
pub(crate) fn own_unit(d: &UnitDecl) -> NumUnit {
    decl_unit(d, &|a| Ok(NumUnit::atom(&format!("arg:{a}")))).unwrap_or(NumUnit::Varies)
}

fn ratio_like(u: &NumUnit) -> bool {
    matches!(u.single(), Some("percent") | Some("permille") | Some("bp"))
}

/// Unify a bare literal with a unit in a context that needs equal units (15.10): the unit, or
/// `E_FORMULA_UNIT_MISMATCH` when only 0 is accepted.
fn adopt(bare_zero: bool, u: &NumUnit) -> Result<NumUnit, Error> {
    if ratio_like(u) && !bare_zero {
        return Err(e(
            Code::UnitMismatch,
            format!("a bare number cannot be {}; write the unit (e.g. 1 {})", u.text(), u.text()),
        ));
    }
    Ok(u.clone())
}

/// Equal units, a bare literal adopting the other side's.
fn same_unit(a: &NumUnit, b: &NumUnit, what: &str) -> Result<NumUnit, Error> {
    match (a, b) {
        (NumUnit::Varies, _) | (_, NumUnit::Varies) => {
            Err(e(Code::UnitUnknown, format!("{what}: the unit varies by member")))
        }
        (NumUnit::Bare { zero: z1, .. }, NumUnit::Bare { zero: z2, .. }) => {
            Ok(NumUnit::Bare { zero: *z1 && *z2, lit: Lit::No })
        }
        (NumUnit::Bare { zero, .. }, u) | (u, NumUnit::Bare { zero, .. }) => adopt(*zero, u),
        (NumUnit::Known(x), NumUnit::Known(y)) => {
            if x == y {
                Ok(a.clone())
            } else {
                Err(e(Code::UnitMismatch, format!("{what}: {} and {}", a.text(), b.text())))
            }
        }
    }
}

/// The scope: names and their types, innermost last.
struct Scope {
    names: Vec<(String, Ty, Option<UnitSource>)>,
}

/// What a string name can stand for in a unit substitution (15.10).
#[derive(Clone, Debug, PartialEq, Eq)]
enum UnitSource {
    /// A string argument of the function being defined.
    Arg(String),
    /// A listed unit literal.
    Literal(String),
}

impl Scope {
    fn get(&self, n: &str) -> Option<&(String, Ty, Option<UnitSource>)> {
        self.names.iter().rev().find(|(m, _, _)| m == n)
    }
    fn has(&self, n: &str) -> bool {
        self.get(n).is_some()
    }
}

struct Checker<'a> {
    ast: &'a Ast,
    env: &'a Env,
    scope: Scope,
    inputs: BTreeSet<String>,
    asof_dependent: bool,
    in_lambda: usize,
    types: Vec<Option<Ty>>,
    via_classes: std::collections::BTreeMap<NodeId, Vec<String>>,
    /// The values of the names `let` binds, innermost last (to find the classes of a link bound by `let`).
    lets: Vec<(String, NodeId)>,
    object_classes: Classes,
    /// Lambda parameters that hold object keys, with the classes they may be of.
    linked: Vec<(String, Vec<String>)>,
    /// The nodes where a `stop` may stand (15.7), as they are met: where a formula's result can stand.
    may_stop: BTreeSet<NodeId>,
}

/// Check a resolved body against its environment.
pub(crate) fn check(ast: &Ast, env: &Env) -> Result<Checked, Error> {
    // The function's own arguments: none may be a keyword or reserved word (15.2.1).
    for name in env.signature.args.keys() {
        if crate::lex::is_keyword(name) || name == "this" || name == "super" {
            return Err(e(Code::Reserved, format!("{name} cannot be an argument name of a formula function")));
        }
        if name == "asof" {
            return Err(e(Code::Reserved, "asof cannot be an argument name"));
        }
    }
    let mut names = Vec::new();
    for (name, d) in &env.signature.args {
        let ty = arg_ty(d, &|a| Ok(NumUnit::atom(&format!("arg:{a}"))))?;
        let src = if d.ty == Type::String { Some(UnitSource::Arg(name.clone())) } else { None };
        names.push((name.clone(), ty, src));
    }
    let mut c = Checker {
        ast,
        env,
        scope: Scope { names },
        inputs: BTreeSet::new(),
        asof_dependent: false,
        in_lambda: 0,
        types: vec![None; ast.nodes.len()],
        via_classes: Default::default(),
        lets: Vec::new(),
        object_classes: Classes::new(),
        linked: Vec::new(),
        may_stop: BTreeSet::from([ast.root]),
    };
    let ty = c.node(ast.root)?;
    let ty = c.returns(&ty, &env.signature)?;
    Ok(Checked {
        ty,
        inputs: c.inputs.into_iter().collect(),
        asof_dependent: c.asof_dependent,
        types: c.types,
        via_classes: c.via_classes,
        object_classes: c.object_classes,
    })
}

/// The checker type of an argument declaration.
fn arg_ty(d: &ArgDecl, subst: &dyn Fn(&str) -> Result<NumUnit, Error>) -> Result<Ty, Error> {
    Ok(match d.ty {
        Type::Number => Ty::Num(match &d.unit {
            Some(u) => decl_unit(u, subst)?,
            None => NumUnit::Known(Unit::one()),
        }),
        t => scalar(t),
    })
}

fn scalar(t: Type) -> Ty {
    match t {
        Type::Number => Ty::Num(NumUnit::Known(Unit::one())),
        Type::String => Ty::Str,
        Type::Boolean => Ty::Bool,
        Type::Date => Ty::Date,
        Type::Instant => Ty::Instant,
        Type::Blob => Ty::Blob,
        Type::Integer => Ty::Int,
        Type::Year => Ty::Year,
        Type::Month => Ty::Month,
        _ => Ty::Blob,
    }
}

/// A number's view for unit arithmetic: an integer is a number in `1` (spec-0.7.3).
fn num_view(t: &Ty) -> Option<NumUnit> {
    match t {
        Ty::Num(u) => Some(u.clone()),
        Ty::Int => Some(NumUnit::Known(Unit::one())),
        _ => None,
    }
}

/// An integer, or a whole bare literal (15.8, spec-0.7.3).
fn int_like(t: &Ty) -> bool {
    matches!(t, Ty::Int | Ty::Num(NumUnit::Bare { lit: Lit::Whole(_) | Lit::Year(_), .. }))
}

/// The integer flag of a result of two operands: both integer-like, one of them an integer (15.8).
fn int_result(a: &Ty, b: &Ty) -> bool {
    int_like(a) && int_like(b) && (matches!(a, Ty::Int) || matches!(b, Ty::Int))
}

/// A period step's count: an integer, or a number in the period's unit (`a` for a year, `mo` for a month).
fn period_count(t: &Ty, unit: &str) -> bool {
    matches!(t, Ty::Int) || matches!(num_view(t), Some(NumUnit::Known(u)) if u == Unit::atom(unit))
}

/// Whether a literal's text is a whole number from 1000 to 9999.
fn year_in_range(value: &str) -> bool {
    value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<u32>().is_ok_and(|n| (1000..=9999).contains(&n))
}

/// The hint of a calendar step (spec-0.7.3, D140).
const STEP_HINT: &str =
    "use add_months(date, n) for a calendar step (the step function step(date, \"1M\") is planned for spec-0.8)";
/// SPEC 15.8 (D138): a bare number next to a year in `+` or `-`.
const YEAR_AMBIGUOUS: &str = "a bare number next to a year is ambiguous (a step, or a year?): write y - 1 a for a step of years (or y + n with n an integer), or y - to_year(2000) for the years between two years";
/// SPEC 15.8 (D139): a bare number next to a month in `+` or `-`.
const MONTH_AMBIGUOUS: &str = "a bare number next to a month is ambiguous: write m - 1 mo for a step of months (or m + n with n an integer); a fixed month is month_of(2024-03-01), since 2024-11 in a body is 2024 - 11";

/// The literal value of a numeric node, if it is a number literal or a minus applied to one.
pub(crate) fn literal_number(ast: &Ast, id: NodeId) -> Option<Decimal> {
    match ast.node(id) {
        Node::Num { value, .. } => Decimal::parse(value),
        Node::Op { op: Op::Neg, args } => literal_number(ast, args[0]).map(|d| d.neg()),
        _ => None,
    }
}

/// Item 34: a quoted date where a date is expected names the date literal, unquoted.
fn quoted_date_hint(ast: &Ast, id: NodeId) -> Option<String> {
    let s = str_literal(ast, id)?;
    calendar::Date::parse(s)?;
    Some(format!("; write the date {s} unquoted"))
}

fn str_literal(ast: &Ast, id: NodeId) -> Option<&str> {
    match ast.node(id) {
        Node::Str(s) => Some(s),
        _ => None,
    }
}

impl Checker<'_> {
    fn node(&mut self, id: NodeId) -> Result<Ty, Error> {
        // Binary operator spines are checked iteratively (a chain of 65,536 nodes is legal).
        if let Node::Op { op, args } = self.ast.node(id) {
            if args.len() == 2 && *op != Op::Pow {
                let mut spine = Vec::new();
                let mut cur = id;
                while let Node::Op { op, args } = self.ast.node(cur) {
                    if args.len() != 2 || *op == Op::Pow {
                        break;
                    }
                    spine.push((cur, *op, args[0], args[1]));
                    cur = args[0];
                }
                let mut acc = self.node(cur)?;
                for (nid, op, l, r) in spine.into_iter().rev() {
                    if matches!(op, Op::And | Op::Or) {
                        if acc.is_slice() {
                            return Err(e(Code::SliceValue, "a slice where a scalar is required"));
                        }
                        if acc != Ty::Bool {
                            return Err(e(
                                Code::Type,
                                format!("{} {} ...: and and or take booleans", acc.name(), op.text()),
                            ));
                        }
                    }
                    let rt = self.node(r)?;
                    let lt = acc.clone();
                    if matches!(op, Op::Eq | Op::Ne) {
                        self.object_operands([l, r], [&lt, &rt])?;
                    }
                    acc = self.binary(op, &lt, &rt).map_err(|err| self.operand_hint(err, [l, r], [&lt, &rt]))?;
                    self.types[nid as usize] = Some(acc.clone());
                }
                return Ok(acc);
            }
        }
        let t = self.node_inner(id)?;
        if t == Ty::Stop && !self.may_stop.contains(&id) {
            return Err(e(
                Code::Placement,
                "stop() is a whole body, a branch of if, the body of a let or the fallback of otherwise()",
            ));
        }
        self.types[id as usize] = Some(t.clone());
        Ok(t)
    }

    fn scalar_of(&mut self, id: NodeId) -> Result<Ty, Error> {
        let t = self.node(id)?;
        if t.is_slice() {
            return Err(e(Code::SliceValue, "a slice where a scalar is required"));
        }
        Ok(t)
    }

    fn node_inner(&mut self, id: NodeId) -> Result<Ty, Error> {
        let ast = self.ast;
        match ast.node(id) {
            Node::Num { value, unit } => Ok(Ty::Num(match unit {
                Some(u) => NumUnit::atom(u),
                None => {
                    let lit = if value.contains('.') {
                        Lit::No
                    } else if year_in_range(value) {
                        Lit::Year(id)
                    } else {
                        Lit::Whole(id)
                    };
                    NumUnit::Bare { zero: value == "0", lit }
                }
            })),
            Node::Str(_) => Ok(Ty::Str),
            Node::Bool(_) => Ok(Ty::Bool),
            Node::Date(_) => Ok(Ty::Date),
            Node::Instant(_) => Ok(Ty::Instant),
            Node::Var(n) => match self.scope.get(n) {
                Some((_, t, _)) => Ok(t.clone()),
                None => Err(e(Code::UnknownName, format!("{n} is not an argument, let or lambda name"))),
            },
            Node::Op { op, args } => match op {
                Op::Neg => {
                    // A chain of minus signs, iteratively.
                    let mut chain = vec![id];
                    let mut cur = args[0];
                    while let Node::Op { op: Op::Neg, args } = ast.node(cur) {
                        chain.push(cur);
                        cur = args[0];
                    }
                    let t = self.node(cur)?;
                    match t {
                        Ty::Num(_) => {}
                        Ty::Slice(ref elem, _) if matches!(**elem, Ty::Num(_)) => {}
                        _ => return Err(e(Code::Type, format!("-{}", t.name()))),
                    }
                    let t = match t {
                        Ty::Num(NumUnit::Bare { zero, lit }) => Ty::Num(NumUnit::Bare {
                            zero,
                            lit: match lit {
                                Lit::No => Lit::No,
                                Lit::Whole(i) | Lit::Year(i) => Lit::Whole(i),
                            },
                        }),
                        other => other,
                    };
                    for n in chain {
                        self.types[n as usize] = Some(t.clone());
                    }
                    Ok(t)
                }
                Op::Not => {
                    let t = self.scalar_of(args[0])?;
                    if t != Ty::Bool {
                        return Err(e(Code::Type, format!("not {}", t.name())));
                    }
                    Ok(Ty::Bool)
                }
                Op::Pow => {
                    let b = self.node(args[0])?;
                    let x = self.node(args[1])?;
                    self.power(&b, &x, args[1])
                }
                _ => {
                    let l = self.node(args[0])?;
                    let r = self.node(args[1])?;
                    self.binary(*op, &l, &r)
                }
            },
            Node::If { cond, then, els } => {
                let c = self.scalar_of(*cond)?;
                if c != Ty::Bool {
                    return Err(e(Code::Type, format!("the condition of if is {}, not boolean", c.name())));
                }
                self.may_stop.extend([*then, *els]);
                let a = self.scalar_of(*then)?;
                let b = self.scalar_of(*els)?;
                self.unify(&a, &b, "the branches of if")
            }
            Node::Let { name, value, body } => {
                if self.scope.has(name) {
                    return Err(e(Code::Shadow, format!("{name} is already a name here")));
                }
                let v = self.node(*value)?;
                let v = match v {
                    Ty::Num(NumUnit::Bare { zero, .. }) => Ty::Num(NumUnit::Bare { zero, lit: Lit::No }),
                    other => other,
                };
                let src = match ast.node(*value) {
                    Node::Str(s) if units::is_unit(s) => Some(UnitSource::Literal(s.clone())),
                    Node::Var(n) => self.scope.get(n).and_then(|(_, _, s)| s.clone()),
                    _ => None,
                };
                self.scope.names.push((name.clone(), v, src));
                self.lets.push((name.clone(), *value));
                if self.may_stop.contains(&id) {
                    self.may_stop.insert(*body);
                }
                let r = self.node(*body);
                self.lets.pop();
                self.scope.names.pop();
                r
            }
            Node::Object { class, keys } => self.object(class, keys),
            Node::Lambda { .. } => Err(e(Code::Placement, "a lambda is only an argument of map or filter")),
            Node::Agg(n) => Err(e(Code::Enum, format!("{n} is an aggregate of scan or window only"))),
            Node::Key(n) => Err(e(Code::Along, format!("{n} names a dimension only in along"))),
            Node::Read { .. } => self.read(id),
            Node::Dispatch { on, method, classes, args } => self.dispatch(*on, method, classes, args),
            Node::Call { fn_name, args, named } => self.call(id, fn_name, args, named),
        }
    }

    fn unify(&mut self, a: &Ty, b: &Ty, what: &str) -> Result<Ty, Error> {
        // A stop is of the type and unit of the other branch (15.7).
        if *a == Ty::Stop || *b == Ty::Stop {
            let other = if *a == Ty::Stop { b } else { a };
            return Ok(match other {
                Ty::Num(NumUnit::Bare { zero, .. }) => Ty::Num(NumUnit::Bare { zero: *zero, lit: Lit::No }),
                _ => other.clone(),
            });
        }
        // spec-0.7.3: a bare literal where a year is expected is a year (merged with a year, it is one).
        if matches!(a, Ty::Year) && num_view(b).is_some() {
            self.as_year(b, what)?;
            return Ok(Ty::Year);
        }
        if matches!(b, Ty::Year) && num_view(a).is_some() {
            self.as_year(a, what)?;
            return Ok(Ty::Year);
        }
        if let (Some(x), Some(y)) = (num_view(a), num_view(b)) {
            let u = same_unit(&x, &y, what)?;
            return Ok(if int_result(a, b) { Ty::Int } else { Ty::Num(u) });
        }
        if a == b {
            return Ok(a.clone());
        }
        Err(e(Code::Type, format!("{what}: {} and {}", a.name(), b.name())))
    }

    /// spec-0.7.3 (15.8): a year, or a bare literal from 1000 to 9999 where a year is expected, annotated a year.
    fn as_year(&mut self, t: &Ty, what: &str) -> Result<(), Error> {
        match t {
            Ty::Year => Ok(()),
            Ty::Num(NumUnit::Bare { lit: Lit::Year(id), .. }) => {
                self.types[*id as usize] = Some(Ty::Year);
                Ok(())
            }
            _ => Err(e(Code::Type, format!("{what} is a year: a bare literal from 1000 to 9999, or to_year(n)"))),
        }
    }

    /// An argument's type against its declared type (spec-0.7.3): an integer takes an integer or a whole literal, a
    /// year a year or a year literal (annotated), a number a number.
    fn fit(&mut self, t: &Ty, want: Type, what: &str) -> Result<Ty, Error> {
        match want {
            Type::Integer => {
                if int_like(t) {
                    return Ok(Ty::Int);
                }
                Err(e(Code::Type, format!("{what} is an integer, not a {} (use integer(x))", t.name())))
            }
            Type::Year => match t {
                Ty::Year => Ok(Ty::Year),
                Ty::Num(_) | Ty::Int => {
                    self.as_year(t, what)?;
                    Ok(Ty::Year)
                }
                _ => Err(e(Code::Type, format!("{what} is a year, not a {}", t.name()))),
            },
            Type::Number => match num_view(t) {
                Some(_) => Ok(t.clone()),
                None => Err(e(Code::Type, format!("{what} is a number, not a {}", t.name()))),
            },
            other => match t.scalar_type() {
                Some(got) if got == other => Ok(t.clone()),
                _ => Err(e(Code::Type, format!("{what} is a {}, not a {}", other.as_str(), t.name()))),
            },
        }
    }

    fn compare(&mut self, op: Op, l: &Ty, r: &Ty) -> Result<Ty, Error> {
        let ordered = !matches!(op, Op::Eq | Op::Ne);
        // spec-0.7.3: a bare literal compared with a year is a year.
        if (matches!(l, Ty::Year) && num_view(r).is_some()) || (matches!(r, Ty::Year) && num_view(l).is_some()) {
            let other = if matches!(l, Ty::Year) { r } else { l };
            self.as_year(other, &format!("comparison {}", op.text()))?;
            return Ok(Ty::Bool);
        }
        if let (Some(a), Some(b)) = (num_view(l), num_view(r)) {
            same_unit(&a, &b, &format!("comparison {}", op.text()))?;
            return Ok(Ty::Bool);
        }
        match (l, r) {
            (Ty::Bool, Ty::Bool) | (Ty::Blob, Ty::Blob) if !ordered => Ok(Ty::Bool),
            (Ty::Str, Ty::Str)
            | (Ty::Date, Ty::Date)
            | (Ty::Instant, Ty::Instant)
            | (Ty::Year, Ty::Year)
            | (Ty::Month, Ty::Month) => Ok(Ty::Bool),
            _ => Err(e(Code::Type, format!("{} {} {}", l.name(), op.text(), r.name()))),
        }
    }

    /// spec-0.7.3 (15.8, D138, D139): year and month arithmetic, or `None` when neither operand is a year or month.
    /// A step is an integer or a number in the period's unit (`a`, `mo`); a bare number next to a year or month in
    /// `+` or `-` is `E_FORMULA_AMBIGUOUS`.
    fn period_step(&mut self, op: Op, l: &Ty, r: &Ty) -> Result<Option<Ty>, Error> {
        for (kind, unit, ambiguous) in [(Ty::Year, "a", YEAR_AMBIGUOUS), (Ty::Month, "mo", MONTH_AMBIGUOUS)] {
            let is_kind = |t: &Ty| *t == kind;
            if is_kind(l) && is_kind(r) && op == Op::Sub {
                return Ok(Some(Ty::Int));
            }
            if (is_kind(l) || is_kind(r)) && matches!(op, Op::Add | Op::Sub) {
                let other = if is_kind(l) { r } else { l };
                if matches!(other, Ty::Num(NumUnit::Bare { .. })) {
                    return Err(e(Code::Ambiguous, ambiguous));
                }
            }
            if is_kind(l) && num_view(r).is_some() && matches!(op, Op::Add | Op::Sub) && period_count(r, unit) {
                return Ok(Some(kind.clone()));
            }
            if is_kind(r) && num_view(l).is_some() && op == Op::Add && period_count(l, unit) {
                return Ok(Some(kind.clone()));
            }
            if is_kind(l) || is_kind(r) {
                return Err(e(
                    Code::Type,
                    format!(
                        "{} {} {}: a {} takes only {} plus or minus an integer or a number in {unit}, and {} minus {}",
                        l.name(),
                        op.text(),
                        r.name(),
                        kind.name(),
                        kind.name(),
                        kind.name(),
                        kind.name()
                    ),
                ));
            }
        }
        Ok(None)
    }

    fn arith(&mut self, op: Op, l: &Ty, r: &Ty) -> Result<Ty, Error> {
        if let Some(t) = self.period_step(op, l, r)? {
            return Ok(t);
        }
        let what = format!("{} {} {}", l.name(), op.text(), r.name());
        if let (Some(a), Some(b)) = (num_view(l), num_view(r)) {
            return match op {
                Op::Add | Op::Sub => {
                    let u = add_units(op, &a, &b)?;
                    Ok(if int_result(l, r) { Ty::Int } else { Ty::Num(u) })
                }
                Op::Mul | Op::Div => {
                    let u = mul_units(op, &a, &b)?;
                    Ok(if op == Op::Mul && int_result(l, r) { Ty::Int } else { Ty::Num(u) })
                }
                _ => Err(e(Code::Type, what)),
            };
        }
        match (op, l, r) {
            (Op::Sub, Ty::Instant, Ty::Instant) => return Ok(Ty::Num(NumUnit::atom("s"))),
            (Op::Sub, Ty::Date, Ty::Date) => return Ok(Ty::Num(NumUnit::atom("d"))),
            _ => {}
        }
        if let Some(n) = num_view(r) {
            if matches!(op, Op::Add | Op::Sub) && matches!(l, Ty::Date | Ty::Instant) {
                duration(l, &n)?;
                return Ok(l.clone());
            }
        }
        if let Some(n) = num_view(l) {
            if op == Op::Add && matches!(r, Ty::Date | Ty::Instant) {
                duration(r, &n)?;
                return Ok(r.clone());
            }
        }
        Err(e(Code::Type, what))
    }

    /// The body's type against the function's return (15.2): the checked type of the body, which is the
    /// return's type for an integer and a year (a whole literal or a year literal is annotated so).
    fn returns(&mut self, ty: &Ty, sig: &Signature) -> Result<Ty, Error> {
        if ty.is_slice() {
            return Err(e(Code::SliceValue, "a function returns a scalar, not a slice"));
        }
        if *ty == Ty::Stop {
            // A function that always stops is of the type it declares.
            return Ok(match (sig.returns, &sig.returns_unit) {
                (Type::Number, Some(u)) => Ty::Num(own_unit(u)),
                (t, _) => scalar(t),
            });
        }
        match sig.returns {
            Type::Integer => {
                if !int_like(ty) {
                    return Err(e(
                        Code::ReturnType,
                        format!("the body is {}; the function returns integer (use integer(x))", ty.name()),
                    ));
                }
                if let Ty::Num(NumUnit::Bare { lit: Lit::Whole(id) | Lit::Year(id), .. }) = ty {
                    self.types[*id as usize] = Some(Ty::Int);
                }
                return Ok(Ty::Int);
            }
            Type::Year => {
                if matches!(ty, Ty::Num(_) | Ty::Int) {
                    self.as_year(ty, "the function's year")?;
                    return Ok(Ty::Year);
                }
            }
            Type::Number if num_view(ty).is_none() => {
                return Err(e(Code::ReturnType, format!("the body is {}; the function returns number", ty.name())));
            }
            _ => {}
        }
        if sig.returns != Type::Number && ty.scalar_type() != Some(sig.returns) {
            return Err(e(
                Code::ReturnType,
                format!("the body is {}; the function returns {}", ty.name(), sig.returns.as_str()),
            ));
        }
        if let (Some(got), Some(u)) = (num_view(ty), &sig.returns_unit) {
            let want = own_unit(u);
            let ok = match &got {
                NumUnit::Bare { zero, .. } => adopt(*zero, &want).is_ok(),
                g => *g == want,
            };
            if !ok {
                return Err(e(
                    Code::ReturnUnit,
                    format!("the body is in {}; the function returns {}", got.text(), want.text()),
                ));
            }
        }
        Ok(ty.clone())
    }

    // ------------------------------------------------------------------------------------
    // Operators.

    /// Item 34: a usage error between two operands names the form to write. A bare number against
    /// a ratio unit names the literal with its unit; a quoted date against a date names the date.
    fn operand_hint(&self, mut err: Error, ids: [NodeId; 2], tys: [&Ty; 2]) -> Error {
        let ast = self.ast;
        for i in 0..2 {
            let (bare, other) = (ids[i], tys[1 - i]);
            if err.code == Code::UnitMismatch && err.detail.starts_with("a bare number cannot be") {
                if let (Node::Num { value, unit: None }, Ty::Num(k @ NumUnit::Known(_))) = (ast.node(bare), other) {
                    if ratio_like(k) {
                        err.detail = format!("a bare number cannot be {}; write {value} {}", k.text(), k.text());
                    }
                }
            }
            if err.code == Code::Type && *other == Ty::Date {
                if let Some(h) = quoted_date_hint(ast, bare) {
                    err.detail.push_str(&h);
                }
            }
        }
        err
    }

    fn binary(&mut self, op: Op, l: &Ty, r: &Ty) -> Result<Ty, Error> {
        match op {
            Op::And | Op::Or => {
                if l.is_slice() || r.is_slice() {
                    return Err(e(Code::SliceValue, "a slice where a scalar is required"));
                }
                if *l != Ty::Bool || *r != Ty::Bool {
                    return Err(e(Code::Type, format!("{} {} {}", l.name(), op.text(), r.name())));
                }
                Ok(Ty::Bool)
            }
            Op::Cat => {
                if l.is_slice() || r.is_slice() {
                    return Err(e(Code::SliceValue, "a slice where a scalar is required"));
                }
                if *l != Ty::Str || *r != Ty::Str {
                    return Err(e(Code::Type, format!("{} & {}: & joins strings", l.name(), r.name())));
                }
                Ok(Ty::Str)
            }
            o if o.is_comparison() => {
                if l.is_slice() || r.is_slice() {
                    return Err(e(Code::SliceValue, "a slice where a scalar is required"));
                }
                self.compare(o, l, r)
            }
            _ => {
                // + - * / : joins over slices.
                match (l, r) {
                    (Ty::Slice(le, lk), Ty::Slice(re, rk)) => {
                        let same =
                            lk.len() == rk.len() && lk.iter().zip(rk).all(|(a, b)| a.name == b.name && a.ty == b.ty);
                        if !same {
                            return Err(e(Code::Join, "an operator over two slices with different keys"));
                        }
                        for (a, b) in lk.iter().zip(rk) {
                            joinable(&a.name, &a.holds, &b.holds, &format!("a slice {} a slice", op.text()))?;
                        }
                        let t = self.arith(op, le, re)?;
                        Ok(Ty::Slice(Box::new(t), lk.clone()))
                    }
                    (Ty::Slice(le, lk), s) => {
                        let t = self.arith(op, le, s)?;
                        Ok(Ty::Slice(Box::new(t), lk.clone()))
                    }
                    (s, Ty::Slice(re, rk)) => {
                        let t = self.arith(op, s, re)?;
                        Ok(Ty::Slice(Box::new(t), rk.clone()))
                    }
                    _ => self.arith(op, l, r),
                }
            }
        }
    }

    fn power(&self, b: &Ty, x: &Ty, exp_id: NodeId) -> Result<Ty, Error> {
        let (Ty::Num(bu), Ty::Num(xu)) = (b, x) else {
            if b.is_slice() || x.is_slice() {
                return Err(e(Code::SliceValue, "a slice where a scalar is required"));
            }
            return Err(e(Code::Type, format!("{} ^ {}", b.name(), x.name())));
        };
        match xu {
            NumUnit::Bare { .. } => {}
            NumUnit::Known(u) if u.is_one() => {}
            _ => return Err(e(Code::Exponent, "an exponent is dimensionless")),
        }
        if bu.is_degc() {
            return Err(e(Code::UnitOffset, "degC is a temperature"));
        }
        match bu {
            NumUnit::Bare { .. } => Ok(Ty::Num(NumUnit::Bare { zero: false, lit: Lit::No })),
            NumUnit::Varies => Err(e(Code::UnitUnknown, "the unit varies by member")),
            NumUnit::Known(u) if u.is_one() => Ok(Ty::Num(bu.clone())),
            NumUnit::Known(u) => match literal_number(self.ast, exp_id) {
                Some(n) if n.is_integer() => match n.to_i64() {
                    Some(k) => Ok(Ty::Num(NumUnit::known(u.pow(k)))),
                    None => Err(e(Code::Exponent, "a number with a unit takes an integer literal exponent")),
                },
                _ => Err(e(Code::Exponent, "a number with a unit takes an integer literal exponent")),
            },
        }
    }

    // ------------------------------------------------------------------------------------
    // Reads.

    /// What an open argument holds (15.13), when a formula is being defined; a stored body joins as it did.
    fn holds(&self, decl: &ArgDecl) -> Vec<String> {
        if self.env.stored_body || self.env.evaluating || decl.ty != Type::String {
            return Vec::new();
        }
        decl.extras.classes.clone().unwrap_or_else(|| vec![String::new()])
    }

    /// The classes a scalar's expression says its object key is of: an argument or a read's return that
    /// declares them. Empty when it does not say.
    fn key_classes(&self, id: NodeId) -> Vec<String> {
        let env = self.env;
        let classes = match self.ast.node(id) {
            Node::Var(n) => env.signature.args.get(n).and_then(|d| d.extras.classes.clone()),
            Node::Read { fn_name, fn_hash, .. } => {
                let sig = match fn_hash {
                    Some(h) => crate::resolve::signature_by_hash(env, h),
                    None => env.signature_of(fn_name),
                };
                sig.and_then(|s| s.returns_classes.clone())
            }
            Node::Dispatch { classes, method, .. } => classes
                .first()
                .and_then(|c| crate::resolve::method_name(env, c, method).ok())
                .and_then(|fq| env.signature_of(&fq))
                .and_then(|s| s.returns_classes.clone()),
            _ => None,
        };
        classes.unwrap_or_default()
    }

    /// An object as a value (16.3): its keys have the types and units the class declares; its value is a string.
    fn object(&mut self, class: &str, keys: &[(String, NodeId)]) -> Result<Ty, Error> {
        let env = self.env;
        let desc = env.classes.get(class).ok_or_else(|| e(Code::Unresolved, format!("{class} is not bound")))?;
        for (name, x) in keys {
            let what = format!("the key {name} of {class}");
            let t = self.scalar_of(*x)?;
            match desc.keys.get(name) {
                Some(ClassKey::Scalar { ty, unit, .. }) => {
                    let t = self.fit(&t, *ty, &what)?;
                    if let (Some(got), Some(datumesh_core::Unit::Literal(u))) = (num_view(&t), unit) {
                        same_unit(&got, &NumUnit::atom(u), &what)?;
                    }
                }
                _ => {
                    self.fit(&t, Type::String, &what)?;
                }
            }
        }
        // The rules its keys are checked by when it is evaluated: its class's, and those of class-typed keys.
        let mut todo = vec![class.to_string()];
        while let Some(c) = todo.pop() {
            let Some(d) = env.classes.get(&c).filter(|_| self.object_classes.get(&c).is_none()) else { continue };
            todo.extend(d.keys.values().filter_map(|k| match k {
                ClassKey::Class(n) => Some(n.clone()),
                _ => None,
            }));
            self.object_classes.insert(&c, d.clone());
        }
        Ok(Ty::Str)
    }

    /// Whether an expression is an object written as a value: itself, a name bound to one, or a branch.
    fn is_object(&self, id: NodeId) -> bool {
        match self.ast.node(id) {
            Node::Object { .. } => true,
            Node::Var(n) => self.lets.iter().rev().find(|(m, _)| m == n).is_some_and(|(_, v)| self.is_object(*v)),
            Node::If { then, els, .. } => self.is_object(*then) || self.is_object(*els),
            _ => false,
        }
    }

    /// The classes a scalar names an object of, as `key_classes` and through names and branches. Empty when it
    /// does not say.
    fn named_classes(&self, id: NodeId) -> Vec<String> {
        match self.ast.node(id) {
            Node::Object { class, .. } => vec![class.clone()],
            Node::Var(n) => {
                if let Some((_, classes)) = self.linked.iter().rev().find(|(m, _)| m == n) {
                    return classes.clone();
                }
                match self.lets.iter().rev().find(|(m, _)| m == n) {
                    Some((_, v)) => self.named_classes(*v),
                    None => self.key_classes(id),
                }
            }
            Node::If { then, els, .. } => {
                let (mut a, b) = (self.named_classes(*then), self.named_classes(*els));
                if a.is_empty() || b.is_empty() {
                    return Vec::new();
                }
                a.extend(b);
                a
            }
            _ => self.key_classes(id),
        }
    }

    /// An object compared by `=` or `<>` (16.3): with a string, else it is no value (`E_FORMULA_METHOD`); and, when
    /// a formula is defined, not with a link to other classes only (`E_FORMULA_JOIN`).
    fn object_operands(&self, ids: [NodeId; 2], tys: [&Ty; 2]) -> Result<(), Error> {
        for i in 0..2 {
            let written = matches!(self.ast.node(ids[i]), Node::Object { .. });
            if written && !tys[1 - i].is_slice() && *tys[1 - i] != Ty::Str {
                return Err(e(
                    Code::Method,
                    format!("an object is compared with a string, not a {}", tys[1 - i].name()),
                ));
            }
        }
        if self.env.stored_body || self.env.evaluating || !ids.iter().any(|id| self.is_object(*id)) {
            return Ok(());
        }
        let (a, b) = (self.named_classes(ids[0]), self.named_classes(ids[1]));
        if a.is_empty() || b.is_empty() || a.iter().any(|c| b.contains(c)) {
            return Ok(());
        }
        Err(e(
            Code::Join,
            format!("a comparison of the key of {} with the key of {} is never true", a.join(" or "), b.join(" or ")),
        ))
    }

    fn read(&mut self, id: NodeId) -> Result<Ty, Error> {
        self.read_with(id, true)
    }

    /// A read; `bounded` when its open arguments need an extent (15.13), which those of a `for_each` have from its
    /// lists.
    fn read_with(&mut self, id: NodeId, bounded: bool) -> Result<Ty, Error> {
        let ast = self.ast;
        let Node::Read { fn_name, fn_hash, args } = ast.node(id) else { unreachable!("read") };
        if self.in_lambda > 0 {
            return Err(e(Code::LambdaRead, "no cell reads inside a lambda: join instead"));
        }
        self.inputs.insert(fn_name.clone());
        let env = self.env;
        // A pinned read (16.3) is of the function with that hash, whatever the name is bound to.
        let sig = match fn_hash {
            Some(h) => crate::resolve::signature_by_hash(env, h),
            None => env.signature_of(fn_name),
        }
        .ok_or_else(|| e(Code::Unresolved, format!("{fn_name} has no binding")))?;
        let lang = env.lang_of(fn_name).unwrap_or("stored").to_string();
        // Argument expressions, ascending by label.
        let mut bound: Vec<(String, Option<Ty>)> = Vec::new();
        for (name, a) in args {
            let decl =
                sig.args.get(name).ok_or_else(|| e(Code::ArgUnknown, format!("{fn_name} has no argument {name}")))?;
            match a {
                ReadArg::Open => bound.push((name.clone(), None)),
                ReadArg::Expr(x) => {
                    if let Node::Call { fn_name: f, .. } = ast.node(*x) {
                        if f == "within" {
                            return Err(e(
                                Code::Unsupported,
                                "a key-set argument (a read over the keys of a slice) is 1.3b",
                            ));
                        }
                    }
                    if let Some(h) = quoted_date_hint(self.ast, *x).filter(|_| decl.ty == Type::Date) {
                        return Err(e(Code::Type, format!("{fn_name}({name}) is a date, not a string{h}")));
                    }
                    let t = self.node(*x)?;
                    if t.is_slice() {
                        return Err(e(Code::SliceValue, format!("{fn_name}({name}) takes a scalar, not a slice")));
                    }
                    let t = self.fit(&t, decl.ty, &format!("{fn_name}({name})"))?;
                    bound.push((name.clone(), Some(t)));
                }
                ReadArg::Range(lo, hi) => {
                    if matches!(decl.ty, Type::Boolean | Type::Blob) {
                        return Err(e(
                            Code::SliceBound,
                            format!("a range over the {} argument {name}", decl.ty.as_str()),
                        ));
                    }
                    let a = self.scalar_of(*lo)?;
                    let a = self.fit(&a, decl.ty, &format!("{fn_name}({name}: [..])"))?;
                    let b = self.scalar_of(*hi)?;
                    let b = self.fit(&b, decl.ty, &format!("{fn_name}({name}: [..])"))?;
                    let t = self.unify(&a, &b, "the ends of a range")?;
                    bound.push((name.clone(), Some(t)));
                }
            }
        }
        // Substitution of the callee's unit references by the units of the bound expressions.
        let subst = |a: &str| -> Result<NumUnit, Error> {
            let Some(pos) = args.iter().position(|(n, _)| n == a) else {
                return Err(e(Code::UnitUnknown, format!("{fn_name}: the unit argument {a} is not bound")));
            };
            match &args[pos].1 {
                ReadArg::Open | ReadArg::Range(..) => Ok(NumUnit::Varies),
                ReadArg::Expr(x) => match ast.node(*x) {
                    Node::Str(s) if units::is_unit(s) => Ok(NumUnit::atom(s)),
                    Node::Var(n) => match self.scope.get(n).and_then(|(_, _, s)| s.clone()) {
                        Some(UnitSource::Arg(q)) => Ok(NumUnit::atom(&format!("arg:{q}"))),
                        Some(UnitSource::Literal(l)) => Ok(NumUnit::atom(&l)),
                        None => {
                            Err(e(Code::UnitUnknown, format!("the unit of {fn_name} cannot be determined statically")))
                        }
                    },
                    _ => Err(e(Code::UnitUnknown, format!("the unit of {fn_name} cannot be determined statically"))),
                },
            }
        };
        // Types and units of bound arguments against the callee's signature.
        let mut keys = Vec::new();
        for (name, t) in &bound {
            let decl = &sig.args[name];
            match t {
                None => {
                    let unit = match decl.ty {
                        Type::Number | Type::Integer => Some(match &decl.unit {
                            Some(u) => decl_unit(u, &subst).unwrap_or(NumUnit::Varies),
                            None => NumUnit::Known(Unit::one()),
                        }),
                        _ => None,
                    };
                    keys.push(KeyTy {
                        name: name.clone(),
                        ty: decl.ty,
                        unit,
                        valid: decl.valid,
                        holds: self.holds(decl),
                    });
                }
                Some(t) => {
                    if let (Some(got), Some(u)) = (num_view(t), &decl.unit) {
                        let want = decl_unit(u, &subst)?;
                        if want != NumUnit::Varies {
                            same_unit(&got, &want, &format!("{fn_name}({name})"))?;
                        }
                    }
                    let is_range =
                        matches!(args.iter().find(|(n, _)| n == name).map(|(_, a)| a), Some(ReadArg::Range(..)));
                    if is_range {
                        let unit = match decl.ty {
                            Type::Number | Type::Integer => Some(match &decl.unit {
                                Some(u) => decl_unit(u, &subst).unwrap_or(NumUnit::Varies),
                                None => NumUnit::Known(Unit::one()),
                            }),
                            _ => None,
                        };
                        keys.push(KeyTy {
                            name: name.clone(),
                            ty: decl.ty,
                            unit,
                            valid: decl.valid,
                            holds: self.holds(decl),
                        });
                    }
                }
            }
        }
        // Extents (15.13).
        if bounded && !keys.is_empty() && lang != "stored" {
            self.extents(fn_name, sig, args, &[])?;
        }
        let elem = match sig.returns {
            Type::Number => Ty::Num(match &sig.returns_unit {
                Some(u) => decl_unit(u, &subst)?,
                None => NumUnit::Known(Unit::one()),
            }),
            t => scalar(t),
        };
        if keys.is_empty() {
            Ok(elem)
        } else {
            Ok(Ty::Slice(Box::new(elem), keys))
        }
    }

    /// A dispatched method call (16.6): the key is a string, the classes' methods are inputs, and the
    /// arguments are checked against the method's own signature (the first class's; the resolver
    /// checked that they agree).
    fn dispatch(
        &mut self,
        on: NodeId,
        method: &str,
        classes: &[String],
        args: &[(String, NodeId)],
    ) -> Result<Ty, Error> {
        let t = self.scalar_of(on)?;
        if t != Ty::Str {
            return Err(e(Code::Type, format!("a dispatch on a {}, not an object key", t.name())));
        }
        let env = self.env;
        for c in classes {
            let fq = crate::resolve::method_name(env, c, method)?;
            self.inputs.insert(fq);
        }
        let first = crate::resolve::method_name(env, &classes[0], method)?;
        let sig = env.signature_of(&first).ok_or_else(|| e(Code::Unresolved, format!("{first} has no binding")))?;
        let varies = |_: &str| -> Result<NumUnit, Error> { Ok(NumUnit::Varies) };
        for (name, x) in args {
            let decl =
                sig.args.get(name).ok_or_else(|| e(Code::ArgUnknown, format!("{first} has no argument {name}")))?;
            if let Some(h) = quoted_date_hint(self.ast, *x).filter(|_| decl.ty == Type::Date) {
                return Err(e(Code::Type, format!("{first}({name}) is a date, not a string{h}")));
            }
            let got = self.scalar_of(*x)?;
            let got = self.fit(&got, decl.ty, &format!("{first}({name})"))?;
            if let (Some(g), Some(u)) = (num_view(&got), &decl.unit) {
                let want = decl_unit(u, &varies)?;
                if want != NumUnit::Varies {
                    same_unit(&g, &want, &format!("{first}({name})"))?;
                }
            }
        }
        Ok(match sig.returns {
            Type::Number => Ty::Num(match &sig.returns_unit {
                Some(u) => decl_unit(u, &varies)?,
                None => NumUnit::Known(Unit::one()),
            }),
            t => scalar(t),
        })
    }

    /// Open and ranged arguments over a function that is not `stored` (15.13), but those in `listed`, whose
    /// values a list gives.
    fn extents(
        &self,
        fn_name: &str,
        sig: &Signature,
        args: &[(String, ReadArg)],
        listed: &[KeyTy],
    ) -> Result<(), Error> {
        let mut cells: u128 = 1;
        for (name, a) in args.iter().filter(|(n, _)| !listed.iter().any(|k| k.name == *n)) {
            let decl = &sig.args[name];
            let count: u128 = match a {
                ReadArg::Expr(_) => continue,
                ReadArg::Open => match &decl.extent {
                    Some(x) => extent_size(decl.ty, x),
                    None => {
                        return Err(e(
                            Code::Unbounded,
                            format!("{fn_name}({name}: *) has no extent: name the class's list of objects in its extent.objects_from, or write for_each({fn_name}({name}: *), <list>({name}: *))"),
                        ));
                    }
                },
                ReadArg::Range(lo, hi) => match &decl.extent {
                    Some(x) => extent_size(decl.ty, x),
                    None => {
                        if !enumerable(decl.ty) {
                            return Err(e(
                                Code::Unbounded,
                                format!("a range over {fn_name}({name}) cannot be enumerated"),
                            ));
                        }
                        match range_size(self.ast, decl.ty, *lo, *hi) {
                            Some(n) => n,
                            None => {
                                if decl.ty == Type::Number && !self.integer_valued(*lo, *hi) {
                                    return Err(e(
                                        Code::Unbounded,
                                        format!("a range over {fn_name}({name}) cannot be enumerated"),
                                    ));
                                }
                                1
                            }
                        }
                    }
                },
            };
            cells = cells.saturating_mul(count);
        }
        if cells > 1_048_576 {
            return Err(e(Code::Unbounded, format!("a slice of {fn_name} of more than 1,048,576 cells")));
        }
        Ok(())
    }

    fn integer_valued(&self, lo: NodeId, hi: NodeId) -> bool {
        let ok = |id: NodeId| match literal_number(self.ast, id) {
            Some(d) => d.is_integer(),
            None => true,
        };
        ok(lo) && ok(hi)
    }

    // ------------------------------------------------------------------------------------
    // Built-ins.

    fn call(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        if AGGREGATES.contains(&f) {
            return self.aggregate(f, args);
        }
        if LOOKUPS.contains(&f) {
            return self.lookup(id, f, args, named);
        }
        if BY_SLICE.contains(&f) {
            return self.t_by(f, args);
        }
        match f {
            "group" => self.t_group(f, args),
            "follow" | "has_value" => self.t_via(id, f, args),
            "for_each" => self.t_over(f, args),
            "where" => self.t_where(f, args),
            "map" | "filter" => self.map_filter(f, args),
            "scan" | "window" => self.t_scan(id, f, args, named),
            "otherwise" => self.t_otherwise(id, f, args, named),
            "stop" => match str_literal(self.ast, args[0]) {
                Some(text) if !text.is_empty() => {
                    self.types[args[0] as usize] = Some(Ty::Str);
                    Ok(Ty::Stop)
                }
                _ => Err(e(Code::Enum, "the text of stop() is a string literal, and not empty")),
            },
            "asof" => self.t_asof(id, f, args, named),
            "versions" => self.t_versions(id, f, args, named),
            "abs" => {
                let t = self.num_term(args[0], f)?;
                Ok(match t {
                    Ty::Num(NumUnit::Bare { .. }) => Ty::Num(NumUnit::Bare { zero: false, lit: Lit::No }),
                    other => other,
                })
            }
            "floor" | "ceiling" => {
                let x = self.number(args[0], f)?;
                Ok(Ty::Num(x))
            }
            "integer" => {
                let t = self.num_term(args[0], f)?;
                self.dimensionless(&t, "integer()")?;
                Ok(Ty::Int)
            }
            "to_year" => {
                let t = self.num_term(args[0], f)?;
                self.dimensionless(&t, "to_year()")?;
                Ok(Ty::Year)
            }
            "year_of" => {
                let t = self.scalar_of(args[0])?;
                if !matches!(t, Ty::Date | Ty::Month) {
                    return Err(e(Code::Type, "year_of() takes a date or a month"));
                }
                Ok(Ty::Year)
            }
            "year_start" | "year_end" => {
                let t = self.scalar_of(args[0])?;
                self.as_year(&t, &format!("the argument of {f}()"))?;
                Ok(Ty::Date)
            }
            "month_of" => {
                self.expect(args[0], &Ty::Date, f)?;
                Ok(Ty::Month)
            }
            "month_start" | "month_end" => {
                self.expect(args[0], &Ty::Month, f)?;
                Ok(Ty::Date)
            }
            "round" | "round_up" | "round_down" => self.t_round(id, f, args, named),
            "mod" => self.t_mod(id, f, args, named),
            "sqrt" => self.t_sqrt(id, f, args, named),
            "exp" | "ln" => self.t_exp(id, f, args, named),
            "sin" | "cos" => self.t_sin(id, f, args, named),
            "atan2" => self.t_atan2(id, f, args, named),
            "pi" => Ok(Ty::Num(NumUnit::Known(Unit::one()))),
            "haversine" => self.t_haversine(id, f, args, named),
            "convert" => self.t_convert(id, f, args, named),
            "date" => self.t_date(id, f, args, named),
            "year" | "month" | "day" | "weekday" => self.t_year(id, f, args, named),
            "end_of_month" => {
                self.expect(args[0], &Ty::Date, f)?;
                Ok(Ty::Date)
            }
            "add_days" | "add_months" => self.t_add_days(id, f, args, named),
            "business_days" => self.t_business_days(id, f, args, named),
            "year_fraction" => self.t_year_fraction(id, f, args, named),
            "is_holiday" => self.t_is_holiday(id, f, args, named),
            "date_of" => self.t_date_of(id, f, args, named),
            "instant" => self.t_instant(id, f, args, named),
            "len" => self.t_len(id, f, args, named),
            "upper" | "lower" | "trim" => {
                self.expect(args[0], &Ty::Str, f)?;
                Ok(Ty::Str)
            }
            "concat" => self.t_concat(id, f, args, named),
            "text_of" => {
                self.expect(args[0], &Ty::Blob, f)?;
                Ok(Ty::Str)
            }
            "remove_chars" => {
                self.expect(args[0], &Ty::Str, f)?;
                self.expect(args[1], &Ty::Str, f)?;
                Ok(Ty::Str)
            }
            "substr" => self.t_substr(id, f, args, named),
            "find" => self.t_find(id, f, args, named),
            "text" => {
                self.scalar_of(args[0])?;
                Ok(Ty::Str)
            }
            "fixed" => self.t_fixed(id, f, args, named),
            _ => Err(e(Code::UnknownFunction, format!("{f} is not a built-in"))),
        }
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_scan(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let named_of = |n: &str| named.iter().find(|(k, _)| k == n).map(|(_, v)| *v);
        let s = self.node(args[0])?;
        let Ty::Slice(elem, keys) = &s else {
            return Err(e(Code::Type, format!("{f}() takes a slice")));
        };
        let agg_pos = if f == "scan" { 1 } else { 2 };
        if f == "window" {
            let n = self.scalar_of(args[1])?;
            self.dimensionless(&n, "the width of window()")?;
        }
        let Node::Agg(agg) = self.ast.node(args[agg_pos]) else {
            return Err(e(Code::Enum, format!("the aggregate of {f}() is an aggregate name")));
        };
        let along = match named_of("along") {
            Some(a) => Some(self.along_key(a)?),
            None => None,
        };
        self.dimension(keys, along.as_deref())?;
        let t = self.aggregate_type(agg, elem)?;
        Ok(Ty::Slice(Box::new(t), keys.clone()))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_otherwise(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.may_stop.insert(args[1]);
        let a = self.node(args[0])?;
        let b = self.node(args[1])?;
        if a.is_slice() || b.is_slice() {
            return Err(e(Code::SliceValue, "otherwise() takes scalars"));
        }
        self.unify(&a, &b, "otherwise()")
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_asof(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        if args.is_empty() {
            self.asof_dependent = true;
            return Ok(Ty::Instant);
        }
        let t = self.tx_cell(args[0], "asof(cell, T)")?;
        let at = self.scalar_of(args[1])?;
        if at != Ty::Instant {
            return Err(e(Code::Type, format!("T of asof(cell, T) is an instant, not {}", at.name())));
        }
        Ok(t)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_versions(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let t = self.tx_cell(args[0], "versions(cell, from, to)")?;
        for a in &args[1..] {
            let x = self.scalar_of(*a)?;
            if x != Ty::Instant {
                return Err(e(Code::Type, format!("versions() takes instants, not {}", x.name())));
            }
        }
        let key = KeyTy { name: "tx".to_string(), ty: Type::Instant, unit: None, valid: true, holds: Vec::new() };
        Ok(Ty::Slice(Box::new(t), vec![key]))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_round(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let named_of = |n: &str| named.iter().find(|(k, _)| k == n).map(|(_, v)| *v);
        let x = self.number(args[0], f)?;
        if let Some(d) = named_of("digits") {
            let t = self.scalar_of(d)?;
            self.dimensionless(&t, "digits")?;
        }
        Ok(Ty::Num(x))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_mod(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let _ = (id, named);
        let a = self.num_term(args[0], f)?;
        let b = self.num_term(args[1], f)?;
        let (ua, ub) = (num_view(&a).unwrap_or(NumUnit::Varies), num_view(&b).unwrap_or(NumUnit::Varies));
        if ua.is_degc() || ub.is_degc() {
            return Err(e(Code::UnitOffset, "mod() of degC"));
        }
        let u = same_unit(&ua, &ub, "mod()")?;
        Ok(if int_result(&a, &b) { Ty::Int } else { Ty::Num(u) })
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_sqrt(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let x = self.number(args[0], f)?;
        if x.is_degc() {
            return Err(e(Code::UnitOffset, "sqrt() of degC"));
        }
        match &x {
            NumUnit::Bare { .. } => Ok(Ty::Num(NumUnit::Bare { zero: false, lit: Lit::No })),
            NumUnit::Varies => Err(e(Code::UnitUnknown, "the unit varies by member")),
            NumUnit::Known(u) => match u.sqrt() {
                Some(r) => Ok(Ty::Num(NumUnit::Known(r))),
                None => Err(e(Code::Exponent, format!("sqrt() of {} has no unit", x.text()))),
            },
        }
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_exp(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let x = self.number(args[0], f)?;
        if !(x.is_bare() || x == NumUnit::Known(Unit::one())) {
            return Err(e(Code::UnitMismatch, format!("the argument of {f}() is dimensionless")));
        }
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_sin(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let x = self.number(args[0], f)?;
        if !(x.is_bare() || x == NumUnit::Known(Unit::one()) || x.single() == Some("deg")) {
            return Err(e(Code::UnitMismatch, format!("{f}() takes radians (1) or deg, not {}", x.text())));
        }
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_atan2(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let y = self.number(args[0], f)?;
        let x = self.number(args[1], f)?;
        if y.is_degc() || x.is_degc() {
            return Err(e(Code::UnitOffset, "atan2() of degC"));
        }
        same_unit(&y, &x, "atan2()")?;
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_haversine(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        for a in args {
            let x = self.number(*a, f)?;
            if !(x.is_bare() || x.single() == Some("deg")) {
                return Err(e(Code::UnitMismatch, format!("haversine() takes degrees, not {}", x.text())));
            }
        }
        Ok(Ty::Num(NumUnit::atom("m")))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_convert(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let x = self.number(args[0], f)?;
        let Some(target) = str_literal(self.ast, args[1]) else {
            return Err(e(Code::Enum, "the unit of convert() is a string literal"));
        };
        if !units::is_unit(target) {
            return Err(e(Code::Unit, format!("not a listed unit: {target}")));
        }
        if convert_factor(&x, target).is_none() {
            return Err(e(Code::UnitMismatch, format!("convert() cannot convert {} to {target}", x.text())));
        }
        Ok(Ty::Num(NumUnit::atom(target)))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_date(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        for a in args {
            let t = self.scalar_of(*a)?;
            self.dimensionless(&t, "date()")?;
        }
        Ok(Ty::Date)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_year(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Date, f)?;
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_add_days(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let _ = (id, named);
        self.expect(args[0], &Ty::Date, f)?;
        let n = self.scalar_of(args[1])?;
        match &n {
            Ty::Num(_) | Ty::Int if f == "add_days" => {
                let u = num_view(&n).unwrap_or(NumUnit::Varies);
                if !(u.is_bare() || u.single() == Some("d")) {
                    return Err(e(Code::UnitMismatch, format!("add_days() counts days, not {}", u.text())));
                }
            }
            Ty::Num(_) | Ty::Int => self.dimensionless(&n, "the months of add_months()")?,
            _ => return Err(e(Code::Type, format!("{f}() counts with a number, not {}", n.name()))),
        }
        self.business_options(named, f == "add_months")?;
        Ok(Ty::Date)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_business_days(
        &mut self,
        id: NodeId,
        f: &str,
        args: &[NodeId],
        named: &[(String, NodeId)],
    ) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Date, f)?;
        self.expect(args[1], &Ty::Date, f)?;
        self.business_options(named, false)?;
        Ok(Ty::Num(NumUnit::atom("d")))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_year_fraction(
        &mut self,
        id: NodeId,
        f: &str,
        args: &[NodeId],
        named: &[(String, NodeId)],
    ) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Date, f)?;
        self.expect(args[1], &Ty::Date, f)?;
        match str_literal(self.ast, args[2]) {
            Some(c) if CONVENTIONS.contains(&c) => {}
            _ => return Err(e(
                Code::Enum,
                "convention is a string literal, one of act/360, act/365f, act/act_isda, 30/360, 30e/360, 30/360_us",
            )),
        }
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_is_holiday(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Date, f)?;
        self.calendar(args[1])?;
        Ok(Ty::Bool)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_date_of(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Instant, f)?;
        Ok(Ty::Date)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_instant(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Date, f)?;
        Ok(Ty::Instant)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_len(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Str, f)?;
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_concat(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        for a in args {
            self.expect(*a, &Ty::Str, f)?;
        }
        Ok(Ty::Str)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_substr(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.expect(args[0], &Ty::Str, f)?;
        for a in &args[1..] {
            let t = self.scalar_of(*a)?;
            self.dimensionless(&t, "substr()")?;
        }
        Ok(Ty::Str)
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_find(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let named_of = |n: &str| named.iter().find(|(k, _)| k == n).map(|(_, v)| *v);
        self.expect(args[0], &Ty::Str, f)?;
        self.expect(args[1], &Ty::Str, f)?;
        if let Some(s) = named_of("start") {
            let t = self.scalar_of(s)?;
            self.dimensionless(&t, "start")?;
        }
        Ok(Ty::Num(NumUnit::Known(Unit::one())))
    }

    #[inline(never)]
    #[allow(unused_variables)]
    fn t_fixed(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        self.number(args[0], f)?;
        let t = self.scalar_of(args[1])?;
        self.dimensionless(&t, "digits")?;
        Ok(Ty::Str)
    }

    fn expect(&mut self, id: NodeId, want: &Ty, f: &str) -> Result<(), Error> {
        let t = self.scalar_of(id)?;
        if std::mem::discriminant(&t) != std::mem::discriminant(want) {
            return Err(e(Code::Type, format!("{f}() takes a {}, not a {}", want.name(), t.name())));
        }
        Ok(())
    }

    /// A number (an integer included) of any unit.
    fn num_term(&mut self, id: NodeId, f: &str) -> Result<Ty, Error> {
        match self.scalar_of(id)? {
            t @ (Ty::Num(_) | Ty::Int) => Ok(t),
            t => Err(e(Code::Type, format!("{f}() takes a number, not a {}", t.name()))),
        }
    }

    fn number(&mut self, id: NodeId, f: &str) -> Result<NumUnit, Error> {
        let t = self.num_term(id, f)?;
        Ok(num_view(&t).unwrap_or(NumUnit::Varies))
    }

    fn dimensionless(&self, t: &Ty, what: &str) -> Result<(), Error> {
        match t {
            Ty::Int => Ok(()),
            Ty::Num(NumUnit::Bare { .. }) => Ok(()),
            Ty::Num(NumUnit::Known(u)) if u.is_one() => Ok(()),
            Ty::Num(_) => Err(e(Code::UnitMismatch, format!("{what} is dimensionless"))),
            other => Err(e(Code::Type, format!("{what} is a number, not a {}", other.name()))),
        }
    }

    fn business_options(&mut self, named: &[(String, NodeId)], rolls: bool) -> Result<(), Error> {
        for (k, v) in named {
            match k.as_str() {
                "calendar" => self.calendar(*v)?,
                "weekend" => match str_literal(self.ast, *v) {
                    Some(w) if WEEKENDS.contains(&w) => {}
                    _ => return Err(e(Code::Enum, "weekend is a string literal, one of sat-sun, fri-sat, sun, none")),
                },
                "roll" if rolls => match str_literal(self.ast, *v) {
                    Some(r) if ROLLS.contains(&r) => {}
                    _ => {
                        return Err(e(
                            Code::Enum,
                            "roll is a string literal, one of following, modified_following, preceding",
                        ))
                    }
                },
                _ => {}
            }
        }
        Ok(())
    }

    /// A calendar: a slice with one open date argument.
    fn calendar(&mut self, id: NodeId) -> Result<(), Error> {
        let t = self.node(id)?;
        match &t {
            Ty::Slice(_, keys) if keys.len() == 1 && keys[0].ty == Type::Date => Ok(()),
            _ => Err(e(Code::Type, "a calendar is a slice with one open date argument")),
        }
    }

    fn tx_cell(&mut self, id: NodeId, what: &str) -> Result<Ty, Error> {
        if !matches!(self.ast.node(id), Node::Read { .. }) {
            return Err(e(Code::TxArg, format!("the first argument of {what} is a single-cell read")));
        }
        let t = self.node(id)?;
        if t.is_slice() {
            return Err(e(Code::TxArg, format!("the first argument of {what} is a single-cell read, not a slice")));
        }
        Ok(t)
    }

    fn aggregate(&mut self, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let mut tys = Vec::new();
        for a in args {
            tys.push(self.node(*a)?);
        }
        let elem = if tys.len() == 1 && tys[0].is_slice() {
            let Ty::Slice(elem, _) = &tys[0] else { unreachable!("slice") };
            (**elem).clone()
        } else {
            if tys.iter().any(Ty::is_slice) {
                return Err(e(Code::Type, format!("{f}() takes one slice or scalars")));
            }
            let mut acc = tys[0].clone();
            for t in &tys[1..] {
                acc = if f == "count" && num_view(&acc).is_some() && num_view(t).is_some() {
                    acc
                } else {
                    self.unify(&acc, t, &format!("{f}()"))?
                };
            }
            acc
        };
        self.aggregate_type(f, &elem)
    }

    fn aggregate_type(&self, f: &str, elem: &Ty) -> Result<Ty, Error> {
        if f == "count" {
            return Ok(Ty::Num(NumUnit::atom("count")));
        }
        match elem {
            // An integer keeps its flag through sum, min, max, first and last (spec-0.7.3).
            Ty::Int => match f {
                "sum" | "min" | "max" | "first" | "last" => Ok(Ty::Int),
                _ => Ok(Ty::Num(NumUnit::Known(Unit::one()))),
            },
            Ty::Num(u) => {
                if *u == NumUnit::Varies {
                    return Err(e(Code::UnitUnknown, format!("{f}(): the unit varies by member")));
                }
                match f {
                    "sum" if u.is_degc() => Err(e(Code::UnitOffset, "sum() of degC: go through kelvin")),
                    "stdev" | "stdev_p" if u.is_degc() => Ok(Ty::Num(NumUnit::atom("K"))),
                    _ => Ok(Ty::Num(u.clone())),
                }
            }
            Ty::Str | Ty::Date | Ty::Instant | Ty::Year | Ty::Month
                if matches!(f, "min" | "max" | "first" | "last") =>
            {
                Ok(elem.clone())
            }
            Ty::Bool | Ty::Blob if matches!(f, "first" | "last") => Ok(elem.clone()),
            _ => Err(e(Code::Type, format!("{f}() needs numbers"))),
        }
    }

    /// `last_by(slice, by)` and `first_by(slice, by)` (15.13): the `by` open arguments are a
    /// subset of the slice's, with the same types; the rest are the group keys.
    fn t_by(&mut self, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let s = self.node(args[0])?;
        let Ty::Slice(elem, keys) = &s else {
            return Err(e(Code::Type, format!("{f}() takes a slice as its first argument")));
        };
        let b = self.node(args[1])?;
        let Ty::Slice(belem, bkeys) = &b else {
            return Err(e(Code::Type, format!("{f}() takes a slice as its second argument")));
        };
        for bk in bkeys {
            match keys.iter().find(|k| k.name == bk.name) {
                Some(k) if k.ty == bk.ty => joinable(&k.name, &k.holds, &bk.holds, &format!("{f}()"))?,
                _ => {
                    return Err(e(
                        Code::Join,
                        format!("{f}(): {} is not an open argument of the slice with the same type", bk.name),
                    ));
                }
            }
        }
        match &**belem {
            Ty::Bool | Ty::Blob => {
                return Err(e(Code::Type, format!("{f}(): the by values are numbers, dates, instants or strings")));
            }
            Ty::Num(NumUnit::Varies) => {
                return Err(e(Code::UnitUnknown, format!("{f}(): the unit of by varies by member")));
            }
            _ => {}
        }
        if let Ty::Num(NumUnit::Varies) = **elem {
            return Err(e(Code::UnitUnknown, format!("{f}(): the unit varies by member")));
        }
        let rest: Vec<KeyTy> = keys.iter().filter(|k| !bkeys.iter().any(|b| b.name == k.name)).cloned().collect();
        if rest.is_empty() {
            Ok((**elem).clone())
        } else {
            Ok(Ty::Slice(elem.clone(), rest))
        }
    }

    /// `group(slice, by, aggregate)` (15.13): `by`'s open arguments are a subset of the slice's, with the
    /// same types (`E_FORMULA_JOIN`); the other open arguments are the group keys, and the result has them
    /// and the key `by`, of the type and unit of `by`'s values.
    fn t_group(&mut self, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let s = self.node(args[0])?;
        let Ty::Slice(elem, keys) = &s else {
            return Err(e(Code::Type, format!("{f}() takes a slice as its first argument")));
        };
        let b = self.node(args[1])?;
        let Ty::Slice(belem, bkeys) = &b else {
            return Err(e(Code::Type, format!("{f}() takes a slice as its second argument")));
        };
        let Node::Agg(agg) = self.ast.node(args[2]) else {
            return Err(e(Code::Enum, "the aggregate of group() is an aggregate name"));
        };
        for bk in bkeys {
            match keys.iter().find(|k| k.name == bk.name) {
                Some(k) if k.ty == bk.ty => joinable(&k.name, &k.holds, &bk.holds, "group()")?,
                _ => {
                    return Err(e(
                        Code::Join,
                        format!("{f}(): {} is not an open argument of the slice with the same type", bk.name),
                    ));
                }
            }
        }
        if keys.iter().any(|k| k.name == "by" && !bkeys.iter().any(|b| b.name == "by")) {
            return Err(e(Code::Join, "group(): a group key is named by"));
        }
        let by_ty = match &**belem {
            Ty::Blob => return Err(e(Code::Type, "group(): the by values are of any type but blob")),
            Ty::Num(NumUnit::Varies) => {
                return Err(e(Code::UnitUnknown, "group(): the unit of by varies by member"));
            }
            t => t.scalar_type().ok_or_else(|| e(Code::Type, "group(): by is a slice of scalars"))?,
        };
        let by_unit = num_view(belem);
        let t = self.aggregate_type(agg, elem)?;
        let mut out: Vec<KeyTy> = keys.iter().filter(|k| !bkeys.iter().any(|b| b.name == k.name)).cloned().collect();
        // What the key `by` holds (15.13, "Keys that can never be equal"): the classes of its values' links, a plain
        // string, or nothing known where an expression hides a link.
        let holds = if by_ty != Type::String || self.env.stored_body || self.env.evaluating {
            Vec::new()
        } else {
            match self.link_classes(args[1]) {
                Some(classes) => classes,
                None if self.hides_classes(args[1]) => Vec::new(),
                None => vec![String::new()],
            }
        };
        out.push(KeyTy { name: "by".to_string(), ty: by_ty, unit: by_unit, valid: false, holds });
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Ty::Slice(Box::new(t), out))
    }

    /// The classes a slice of object keys may name (16.5), when its expression says: a read whose function
    /// returns `classes`, or the target of a `follow`, or a `filter`, a `where` or an ordering of one.
    fn link_classes(&self, id: NodeId) -> Option<Vec<String>> {
        match self.ast.node(id) {
            Node::Read { fn_name, fn_hash, .. } => {
                let sig = match fn_hash {
                    Some(h) => crate::resolve::signature_by_hash(self.env, h),
                    None => self.env.signature_of(fn_name),
                }?;
                sig.returns_classes.clone()
            }
            Node::Call { fn_name, args, .. } => match fn_name.as_str() {
                "follow" => self.link_classes(args[1]),
                "filter" | "last_by" | "first_by" | "for_each" | "where" => self.link_classes(args[0]),
                _ => None,
            },
            Node::Var(n) => {
                let value = self.lets.iter().rev().find(|(m, _)| m == n).map(|(_, v)| *v)?;
                self.link_classes(value)
            }
            _ => None,
        }
    }

    /// Whether a read beneath `id` returns object keys: a link whose classes `link_classes` cannot tell is then
    /// refused, not taken for a plain string (15.13).
    fn hides_classes(&self, id: NodeId) -> bool {
        match self.ast.node(id) {
            Node::Read { fn_name, fn_hash, .. } => {
                let sig = match fn_hash {
                    Some(h) => crate::resolve::signature_by_hash(self.env, h),
                    None => self.env.signature_of(fn_name),
                };
                sig.is_some_and(|s| s.returns_classes.is_some())
            }
            Node::Object { .. } => true,
            // A `follow` or `has_value` has the target's value, not the link's.
            Node::Call { fn_name, .. } if matches!(fn_name.as_str(), "follow" | "has_value") => false,
            // Nor has a `for_each` its lists' values.
            Node::Call { fn_name, args, .. } if fn_name == "for_each" => self.hides_classes(args[0]),
            Node::Var(n) => self.lets.iter().rev().find(|(m, _)| m == n).is_some_and(|(_, v)| self.hides_classes(*v)),
            _ => self.ast.children(id).into_iter().any(|c| self.hides_classes(c)),
        }
    }

    /// `follow(link, target)` (15.13): `link` is a slice of strings, `target` a read of a stored function with an
    /// open argument. The result has the keys of `link` and the type and unit of `target`.
    fn t_via(&mut self, id: NodeId, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let (ast, env) = (self.ast, self.env);
        let classes_checked = !(env.evaluating || env.stored_body);
        // A link whose classes cannot be told but which has a recorded link beneath it is never taken as plain.
        if classes_checked && self.link_classes(args[0]).is_none() && self.hides_classes(args[0]) {
            return Err(e(
                Code::Join,
                "follow(): the link's expression hides the classes of a recorded link beneath it; use the recorded link itself (a let may bind it)",
            ));
        }
        let l = self.node(args[0])?;
        let Ty::Slice(lelem, lkeys) = &l else {
            return Err(e(Code::Type, "follow() takes a slice of strings as its link"));
        };
        if **lelem != Ty::Str {
            return Err(e(Code::Type, "follow(): the link is a slice of strings"));
        }
        let Node::Read { fn_name, fn_hash, args: rargs } = ast.node(args[1]) else {
            return Err(e(Code::Placement, "the target of follow() is a read of a function"));
        };
        if !rargs.iter().any(|(_, a)| matches!(a, ReadArg::Open | ReadArg::Range(..))) {
            return Err(e(Code::Placement, "the target of follow() has an open argument"));
        }
        let sig = match fn_hash {
            Some(h) => crate::resolve::signature_by_hash(env, h),
            None => env.signature_of(fn_name),
        }
        .ok_or_else(|| e(Code::Unresolved, format!("{fn_name} has no binding")))?;
        if env.lang_of(fn_name).unwrap_or("stored") != "stored" {
            return Err(e(Code::Unbounded, format!("the target of follow(), {fn_name}, is computed")));
        }
        let t = self.node(args[1])?;
        let Ty::Slice(telem, _) = &t else { return Err(e(Code::Placement, "the target of follow() is a slice")) };
        let open: Vec<&String> =
            rargs.iter().filter(|(_, a)| matches!(a, ReadArg::Open | ReadArg::Range(..))).map(|(n, _)| n).collect();
        match self.link_classes(args[0]) {
            Some(classes) => {
                // The class rules are checked when a formula is defined; a stored body checked again, or evaluated,
                // looks up no class (the receipt would rest on a binding it does not name): the key encoding says it.
                for c in classes.iter().filter(|_| classes_checked) {
                    let desc = env
                        .classes
                        .get(c)
                        .ok_or_else(|| e(Code::Unresolved, format!("the class {c} of the link is not bound")))?;
                    // Exactly: every key of the class is an argument of the target, or two things that differ in
                    // it would fall together.
                    if let Some(k) = desc.keys.keys().find(|k| !rargs.iter().any(|(n, _)| n == *k)) {
                        return Err(e(
                            Code::Join,
                            format!("follow(): the key {k} of {c} is not an argument of {fn_name}"),
                        ));
                    }
                    for (name, _) in rargs {
                        let decl = &sig.args[name];
                        let fits = match desc.keys.get(name) {
                            Some(datumesh_core::ClassKey::Scalar { ty, .. }) => *ty == decl.ty,
                            Some(datumesh_core::ClassKey::Class(_)) => decl.ty == Type::String,
                            _ => false,
                        };
                        if !fits {
                            return Err(e(
                                Code::Join,
                                format!("follow(): {name} of {fn_name} is not a key of {c} with the same type"),
                            ));
                        }
                    }
                }
                self.via_classes.insert(id, classes);
            }
            None => {
                if open.len() != 1 || sig.args[open[0]].ty != Type::String {
                    return Err(e(Code::Join, "follow(): a plain link needs a target with one open string argument"));
                }
                if classes_checked && sig.args[open[0]].extras.classes.is_some() {
                    return Err(e(
                        Code::Join,
                        "follow(): a plain link never equals the key of an object the target's argument names",
                    ));
                }
            }
        }
        // `has_value` (15.13): the same rules, a boolean for each member of the link.
        let elem = if f == "has_value" { Box::new(Ty::Bool) } else { telem.clone() };
        Ok(Ty::Slice(elem, lkeys.clone()))
    }

    /// `for_each(read, list, ...)` (15.13): the slice `read` at the keys of the lists. Each list is a slice whose
    /// open arguments are open or ranged arguments of the read, the same ones in every list; the read's other
    /// open arguments follow the extents. The result has the type and the keys of the read.
    fn t_over(&mut self, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let (ast, env) = (self.ast, self.env);
        let Node::Read { fn_name, fn_hash: None, args: rargs } = ast.node(args[0]) else {
            return Err(e(Code::Placement, format!("the first argument of {f}() is a read of a function")));
        };
        let open = |a: &ReadArg| matches!(a, ReadArg::Open | ReadArg::Range(..));
        if !rargs.iter().any(|(_, a)| open(a)) {
            // The keys the first list leaves open are the ones to open in the read.
            let keys: Vec<String> = match args.get(1).map(|l| ast.node(*l)) {
                Some(Node::Read { args: listed, .. }) => listed
                    .iter()
                    .filter(|(n, a)| open(a) && rargs.iter().any(|(r, _)| r == n))
                    .map(|(n, _)| format!("{n}: *"))
                    .collect(),
                _ => Vec::new(),
            };
            let how = if keys.is_empty() { "<argument>: *".to_string() } else { keys.join(", ") };
            return Err(e(
                Code::Placement,
                format!("the read of {f}() has an open argument: write {how} in {fn_name}(...), as in its list"),
            ));
        }
        let t = self.read_with(args[0], false)?;
        self.types[args[0] as usize] = Some(t.clone());
        let Ty::Slice(_, keys) = &t else { return Err(e(Code::Placement, format!("the read of {f}() is a slice"))) };
        let mut listed: Option<Vec<KeyTy>> = None;
        for a in &args[1..] {
            let l = self.node(*a)?;
            let Ty::Slice(_, lkeys) = l else {
                return Err(e(Code::Type, format!("{f}() takes slices as its lists")));
            };
            for lk in &lkeys {
                let Some(k) = keys.iter().find(|k| k.name == lk.name && k.ty == lk.ty) else {
                    return Err(e(
                        Code::Join,
                        format!("{f}(): {} of a list is not an open argument of the read with the same type", lk.name),
                    ));
                };
                if k.unit != lk.unit {
                    return Err(e(
                        Code::Join,
                        format!("{f}(): {} has another unit in a list than in the read", lk.name),
                    ));
                }
                joinable(&k.name, &k.holds, &lk.holds, &format!("{f}()"))?;
            }
            match &listed {
                Some(first) if !first.iter().map(|k| &k.name).eq(lkeys.iter().map(|k| &k.name)) => {
                    return Err(e(Code::Join, format!("{f}(): the lists have different open arguments")));
                }
                Some(_) => {}
                None => listed = Some(lkeys),
            }
        }
        if env.lang_of(fn_name).unwrap_or("stored") != "stored" {
            let sig =
                env.signature_of(fn_name).ok_or_else(|| e(Code::Unresolved, format!("{fn_name} has no binding")))?;
            self.extents(fn_name, sig, rargs, &listed.unwrap_or_default())?;
        }
        Ok(t)
    }

    /// `where(read, value)` (15.13, provisional): the members of `read`, a read of a stored function with an open
    /// argument, whose value is `value`, which is of the function's type and unit as `=` takes it. The result has
    /// the type and the keys of the read.
    fn t_where(&mut self, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let (ast, env) = (self.ast, self.env);
        let open = |a: &ReadArg| matches!(a, ReadArg::Open | ReadArg::Range(..));
        let fn_name = match ast.node(args[0]) {
            Node::Read { fn_name, fn_hash: None, args: rargs } if rargs.iter().any(|(_, a)| open(a)) => fn_name,
            _ => {
                return Err(e(Code::Placement, format!("the first argument of {f}() is a read with an open argument")))
            }
        };
        let sig = env.signature_of(fn_name).ok_or_else(|| e(Code::Unresolved, format!("{fn_name} has no binding")))?;
        if env.lang_of(fn_name).unwrap_or("stored") != "stored" {
            return Err(e(
                Code::Unbounded,
                format!("the read of {f}(), {fn_name}, is computed, and its values are not recorded: use filter()"),
            ));
        }
        let t = self.node(args[0])?;
        let Ty::Slice(elem, _) = &t else { return Err(e(Code::Placement, format!("the read of {f}() is a slice"))) };
        let what = format!("the value of {f}()");
        let v = self.scalar_of(args[1])?;
        match &**elem {
            Ty::Blob => return Err(e(Code::Type, format!("{f}() takes no blob"))),
            Ty::Num(NumUnit::Varies) => {
                return Err(e(Code::UnitUnknown, format!("{f}(): the unit of the values varies by member")));
            }
            Ty::Num(unit) => {
                let Some(got) = num_view(&v) else {
                    return Err(e(Code::Type, format!("{what} is a number, not a {}", v.name())));
                };
                same_unit(&got, unit, &what)?;
            }
            _ => {
                let hint = quoted_date_hint(ast, args[1]).filter(|_| sig.returns == Type::Date).unwrap_or_default();
                self.fit(&v, sig.returns, &what).map_err(|mut err| {
                    err.detail.push_str(&hint);
                    err
                })?;
            }
        }
        // A recorded link and the key of an object of another class are never equal; a plain string written out is
        // taken as it is.
        if let Some(classes) = &sig.returns_classes {
            if !matches!(ast.node(args[1]), Node::Str(_)) {
                joinable("the value", classes, &self.key_classes(args[1]), &format!("{f}()"))?;
            }
        }
        Ok(t)
    }

    fn along_key(&mut self, id: NodeId) -> Result<String, Error> {
        match self.ast.node(id) {
            Node::Key(k) => Ok(k.clone()),
            _ => Err(e(Code::Along, "along names an open argument of the slice")),
        }
    }

    /// The dimension of a lookup or scan (15.13): `along`, else the only key, else the only
    /// valid-time key.
    fn dimension(&self, keys: &[KeyTy], along: Option<&str>) -> Result<usize, Error> {
        dimension(keys, along)
    }

    fn lookup(&mut self, id: NodeId, f: &str, args: &[NodeId], named: &[(String, NodeId)]) -> Result<Ty, Error> {
        let _ = id;
        let s = self.node(args[0])?;
        let Ty::Slice(elem, keys) = &s else {
            return Err(e(Code::Type, format!("{f}() takes a slice")));
        };
        let x = if args.len() > 1 { Some(self.scalar_of(args[1])?) } else { None };
        let mut along = None;
        let mut bound = None;
        let mut method_id = None;
        for (k, v) in named {
            match k.as_str() {
                "along" => along = Some(self.along_key(*v)?),
                "bound" => bound = Some(self.scalar_of(*v)?),
                "method" => method_id = Some(*v),
                _ => {}
            }
        }
        if f == "within" {
            bound = Some(self.scalar_of(args[2])?);
        }
        let d = self.dimension(keys, along.as_deref())?;
        let key = keys[d].clone();
        // The key (Python's key_value): a year takes a year or a year literal; a number or an integer its unit.
        if let Some(x) = &x {
            match key.ty {
                Type::Year => self.as_year(x, &format!("{f}(): the key"))?,
                Type::Number | Type::Integer => {
                    let Some(xu) = num_view(x) else {
                        return Err(e(
                            Code::Type,
                            format!("{f}(): the key is a {}, not a {}", key.ty.as_str(), x.name()),
                        ));
                    };
                    if let Some(ku) = &key.unit {
                        same_unit(&xu, ku, &format!("{f}()"))?;
                    }
                }
                // A link looked up in a plain dimension, or in one of other classes (15.13).
                _ if x.scalar_type() == Some(key.ty) => {
                    joinable(&key.name, &key.holds, &self.key_classes(args[1]), &format!("{f}()"))?;
                }
                _ => {
                    return Err(e(Code::Type, format!("{f}(): the key is a {}, not a {}", key.ty.as_str(), x.name())));
                }
            }
        }
        // The metric (15.13): nearest, within, interpolate and every bounded lookup need one; last_before and
        // first_after work along years and months as they are ordered (spec-0.7.3), with no bound.
        let ordered_period = matches!(key.ty, Type::Year | Type::Month) && matches!(f, "last_before" | "first_after");
        let needs_metric = matches!(f, "nearest" | "within" | "interpolate" | "last_before" | "first_after");
        if needs_metric && !ordered_period {
            match key.ty {
                Type::Instant | Type::Date | Type::Number | Type::Integer => {}
                _ => return Err(e(Code::Metric, format!("{f}(): {} keys have no metric", key.ty.as_str()))),
            }
            if let Some(NumUnit::Varies) = key.unit {
                return Err(e(Code::UnitUnknown, format!("{f}(): the key's unit cannot be determined statically")));
            }
        }
        if f == "latest" && bound.is_some() && key.ty != Type::Instant {
            return Err(e(Code::Metric, "latest() with a bound needs an instant dimension"));
        }
        if let Some(b) = &bound {
            if matches!(key.ty, Type::Year | Type::Month) {
                return Err(e(
                    Code::Metric,
                    format!("{f}() takes no bound along {}s: they are ordered but have no metric", key.ty.as_str()),
                ));
            }
            let is_bare = matches!(b, Ty::Num(NumUnit::Bare { .. }));
            let ok = match key.ty {
                Type::Instant => {
                    is_bare
                        || matches!(
                            num_view(b).and_then(|u| u.single().map(str::to_string)).as_deref(),
                            Some("s" | "min" | "h" | "d" | "wk")
                        )
                }
                Type::Date => {
                    is_bare
                        || matches!(
                            num_view(b).and_then(|u| u.single().map(str::to_string)).as_deref(),
                            Some("d" | "wk")
                        )
                }
                Type::Number | Type::Integer => match (num_view(b), &key.unit) {
                    (Some(bu), Some(ku)) => is_bare || bu == *ku,
                    (Some(_), None) => true,
                    _ => false,
                },
                _ => false,
            };
            if !ok {
                return Err(e(Code::Metric, format!("{f}(): a bound in the wrong unit")));
            }
            if f == "latest" {
                self.asof_dependent = true;
            }
        }
        if f == "interpolate" {
            if let Some(m) = method_id {
                match str_literal(self.ast, m) {
                    Some("spline") => return Err(e(Code::Unsupported, "spline interpolation is not in this revision")),
                    Some(s) if METHODS.contains(&s) => {}
                    _ => return Err(e(Code::Enum, "method is a string literal, one of linear, step")),
                }
            }
            if num_view(elem).is_none() {
                return Err(e(Code::Type, "interpolate() needs numbers"));
            }
        }
        if let Ty::Num(NumUnit::Varies) = **elem {
            return Err(e(Code::UnitUnknown, format!("{f}(): the unit varies by member")));
        }
        if f == "within" {
            return Ok(s.clone());
        }
        if keys.len() == 1 {
            Ok((**elem).clone())
        } else {
            let mut rest = keys.clone();
            rest.remove(d);
            Ok(Ty::Slice(elem.clone(), rest))
        }
    }

    fn map_filter(&mut self, f: &str, args: &[NodeId]) -> Result<Ty, Error> {
        let s = self.node(args[0])?;
        let Ty::Slice(elem, keys) = &s else {
            return Err(e(Code::Type, format!("{f}() takes a slice")));
        };
        let Node::Lambda { params, body } = self.ast.node(args[1]) else {
            return Err(e(Code::Type, format!("the second argument of {f}() is a lambda")));
        };
        let mut pushed = 0;
        let linked = self.linked.len();
        let mut result = Ok(());
        for (i, param) in params.iter().enumerate() {
            let (key, p) = crate::ast::lambda_key(param);
            if self.scope.has(p) {
                result = Err(e(Code::Shadow, format!("{p} is already a name here")));
                break;
            }
            let t = if i == 0 {
                (**elem).clone()
            } else if params[1..i].iter().any(|q| crate::ast::lambda_key(q).0 == key) {
                result = Err(e(Code::LambdaParam, format!("the open argument {key} is named twice")));
                break;
            } else {
                match keys.iter().find(|k| k.name == key) {
                    Some(k) => match k.ty {
                        Type::Number => Ty::Num(k.unit.clone().unwrap_or(NumUnit::Known(Unit::one()))),
                        t => scalar(t),
                    },
                    None => {
                        result = Err(e(Code::LambdaParam, format!("{key} is not an open argument of the slice")));
                        break;
                    }
                }
            };
            let classes: Vec<String> = match keys.iter().find(|k| i > 0 && k.name == key) {
                Some(k) => k.holds.iter().filter(|c| !c.is_empty()).cloned().collect(),
                None => self.link_classes(args[0]).unwrap_or_default(),
            };
            if !classes.is_empty() {
                self.linked.push((p.to_string(), classes));
            }
            self.scope.names.push((p.to_string(), t, None));
            pushed += 1;
        }
        let r = result.and_then(|_| {
            self.in_lambda += 1;
            let r = self.node(*body);
            self.in_lambda -= 1;
            r
        });
        for _ in 0..pushed {
            self.scope.names.pop();
        }
        self.linked.truncate(linked);
        let bt = r?;
        if bt.is_slice() {
            return Err(e(Code::SliceValue, "a lambda returns a scalar"));
        }
        if f == "filter" {
            if bt != Ty::Bool {
                return Err(e(Code::Type, format!("the predicate of filter() is {}, not boolean", bt.name())));
            }
            return Ok(s.clone());
        }
        Ok(Ty::Slice(Box::new(bt), keys.clone()))
    }
}

/// Whether a range over an argument of this type is enumerated without an extent (15.13).
pub(crate) fn enumerable(ty: Type) -> bool {
    matches!(ty, Type::Date | Type::Number | Type::Integer | Type::Year | Type::Month)
}

/// The dimension of a lookup or scan over `keys` (15.13).
pub(crate) fn dimension(keys: &[KeyTy], along: Option<&str>) -> Result<usize, Error> {
    if let Some(a) = along {
        return keys
            .iter()
            .position(|k| k.name == a)
            .ok_or_else(|| e(Code::Along, format!("{a} is not an open argument of the slice")));
    }
    if keys.len() == 1 {
        return Ok(0);
    }
    let valid: Vec<usize> = (0..keys.len()).filter(|&i| keys[i].valid).collect();
    if valid.len() == 1 {
        return Ok(valid[0]);
    }
    Err(e(Code::Along, "the dimension cannot be chosen: name it with along"))
}

fn add_units(op: Op, a: &NumUnit, b: &NumUnit) -> Result<NumUnit, Error> {
    let what = format!("{}: {} and {}", op.text(), a.text(), b.text());
    let k = NumUnit::atom("K");
    let degc = NumUnit::atom("degC");
    // Offset units (15.10): degC - degC is K; degC +- K and degC +- a bare literal are degC;
    // K + degC and a bare literal + degC are degC; anything else with degC is an offset error.
    if a.is_degc() || b.is_degc() {
        return match (op, a, b) {
            (Op::Sub, x, y) if x.is_degc() && y.is_degc() => Ok(k),
            (_, x, y) if x.is_degc() && (*y == k || y.is_bare()) => Ok(degc),
            (Op::Add, x, y) if (*x == k || x.is_bare()) && y.is_degc() => Ok(degc),
            _ => Err(e(Code::UnitOffset, format!("{what}: add a difference (K) to a temperature"))),
        };
    }
    same_unit(a, b, op.text())
}

fn mul_units(op: Op, a: &NumUnit, b: &NumUnit) -> Result<NumUnit, Error> {
    if a.is_degc() || b.is_degc() {
        return Err(e(Code::UnitOffset, format!("degC {} x: go through kelvin", op.text())));
    }
    let sign = if op == Op::Mul { 1 } else { -1 };
    match (a, b) {
        (NumUnit::Varies, _) | (_, NumUnit::Varies) => Err(e(Code::UnitUnknown, "the unit varies by member")),
        (NumUnit::Bare { .. }, NumUnit::Bare { .. }) => Ok(NumUnit::Bare { zero: false, lit: Lit::No }),
        (NumUnit::Bare { .. }, NumUnit::Known(u)) => Ok(NumUnit::Known(Unit::one().mul(u, sign))),
        (NumUnit::Known(u), NumUnit::Bare { .. }) => Ok(NumUnit::Known(u.clone())),
        (NumUnit::Known(x), NumUnit::Known(y)) => Ok(NumUnit::Known(x.mul(y, sign))),
    }
}

/// A length of time added to a date or an instant (15.10, spec-0.7.3): `wk` for dates, the durations for
/// instants; `mo` and `a` never step either (D140: add_months, or the step function).
fn duration(kind: &Ty, n: &NumUnit) -> Result<(), Error> {
    let (word, an) = if matches!(kind, Ty::Instant) { ("instant", "an") } else { ("date", "a") };
    if let Some(s) = n.single() {
        if s == "mo" || s == "a" {
            return Err(e(
                Code::UnitMismatch,
                format!(
                    "{s} is a length of time, not a calendar step: {an} {word} never moves by mo or a; {STEP_HINT}"
                ),
            ));
        }
    }
    if matches!(kind, Ty::Instant) {
        time_unit(
            n,
            &["s", "min", "h", "d", "wk"],
            &format!("an instant moves by a duration (s, min, h, d, wk), not {}", n.text()),
        )
    } else {
        time_unit(n, &["d", "wk"], &format!("a date moves by days (d) or weeks (wk), not {}", n.text()))
    }
}

fn time_unit(u: &NumUnit, allowed: &[&str], msg: &str) -> Result<(), Error> {
    match u {
        NumUnit::Bare { .. } => Ok(()),
        NumUnit::Known(_) if u.single().is_some_and(|s| allowed.contains(&s)) => Ok(()),
        _ => Err(e(Code::UnitMismatch, msg.to_string())),
    }
}

/// The groups of `convert` (15.10) and each unit's factor to the group's base, as a rational
/// `(numerator, denominator)`; degrees are special-cased by the evaluator.
pub(crate) fn convert_factor(from: &NumUnit, to: &str) -> Option<ConvertKind> {
    let groups: [&[(&str, i64)]; 3] = [
        &[("1", 10000), ("percent", 100), ("permille", 10), ("bp", 1)],
        &[("mm", 1), ("cm", 10), ("m", 1000), ("km", 1_000_000)],
        &[("s", 1), ("min", 60), ("h", 3600), ("d", 86400), ("wk", 604800)],
    ];
    let f = match from {
        NumUnit::Bare { .. } => "1",
        NumUnit::Known(u) if u.is_one() => "1",
        NumUnit::Known(_) => from.single()?,
        NumUnit::Varies => return None,
    };
    for g in groups {
        let a = g.iter().find(|(n, _)| *n == f);
        let b = g.iter().find(|(n, _)| *n == to);
        if let (Some(a), Some(b)) = (a, b) {
            return Some(ConvertKind::Ratio(a.1, b.1));
        }
    }
    match (f, to) {
        ("degC", "K") => Some(ConvertKind::CelsiusToKelvin),
        ("K", "degC") => Some(ConvertKind::KelvinToCelsius),
        ("degC", "degC") | ("K", "K") | ("deg", "deg") => Some(ConvertKind::Ratio(1, 1)),
        ("deg", "1") => Some(ConvertKind::DegToRad),
        ("1", "deg") => Some(ConvertKind::RadToDeg),
        _ => None,
    }
}

/// How `convert` maps a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConvertKind {
    /// Multiply by `from / to` (both factors to the group's smallest unit).
    Ratio(i64, i64),
    /// `+ 273.15`.
    CelsiusToKelvin,
    /// `- 273.15`.
    KelvinToCelsius,
    /// `* RAD_PER_DEG` at 40 digits, then 34.
    DegToRad,
    /// `/ RAD_PER_DEG` at 40 digits, then 34.
    RadToDeg,
}

/// The number of values in an extent (7).
pub(crate) fn extent_size(ty: Type, x: &Extent) -> u128 {
    match x {
        Extent::Values(v) => v.len() as u128,
        Extent::Range(lo, hi) => match ty {
            Type::Date => match (calendar::Date::parse(lo), calendar::Date::parse(hi)) {
                (Some(a), Some(b)) => (b.ordinal() - a.ordinal() + 1).max(0) as u128,
                _ => 0,
            },
            Type::Month => match (month_ordinal(lo), month_ordinal(hi)) {
                (Some(a), Some(b)) => (b - a + 1).max(0) as u128,
                _ => 0,
            },
            _ => match (Decimal::parse(lo).and_then(|d| d.to_i64()), Decimal::parse(hi).and_then(|d| d.to_i64())) {
                (Some(a), Some(b)) => (i128::from(b) - i128::from(a) + 1).max(0) as u128,
                _ => 0,
            },
        },
    }
}

/// A month `YYYY-MM` as a whole number: 12 * year + month - 1 (spec-0.7.3, 15.8).
fn month_ordinal(text: &str) -> Option<i64> {
    let (y, m) = text.split_once('-')?;
    let (y, m): (i64, i64) = (y.parse().ok()?, m.parse().ok()?);
    Some(y * 12 + m - 1)
}

/// The size of a written range with literal ends, if both ends are literals.
fn range_size(ast: &Ast, ty: Type, lo: NodeId, hi: NodeId) -> Option<u128> {
    match ty {
        Type::Date => match (ast.node(lo), ast.node(hi)) {
            (Node::Date(a), Node::Date(b)) => {
                let (a, b) = (calendar::Date::parse(a)?, calendar::Date::parse(b)?);
                Some((b.ordinal() - a.ordinal() + 1).max(0) as u128)
            }
            _ => None,
        },
        _ => {
            let a = literal_number(ast, lo)?;
            let b = literal_number(ast, hi)?;
            let (a, b) = (a.floor().to_i64()?, b.floor().to_i64()?);
            Some((i128::from(b) - i128::from(a) + 1).max(0) as u128)
        }
    }
}
