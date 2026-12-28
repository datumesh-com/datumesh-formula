//! Late binding and `super` in classes (16.3, the class layer): an override reaches the parent's
//! formulas. When a subclass `S` is defined, each formula it inherits that reads, on its own object, a
//! method `S` overrides is defined again as `S`'s own, with the read replaced; and `super.a()` reads
//! `S/super_a`, the parent's `a` with the same replacements, when the parent's `a` has such a read. A read
//! that a method makes of itself is a read of a method by its name as any other: rebuilt as `S/a` or copied as
//! `S/super_a`, it reads `S/a`.
//!
//! The rewriting renames reads in the parse tree of a stored body, which is the print of its canonical
//! AST (15.6): every read is written out, with every argument labelled, so `this.b()`, the object
//! written out and the plain read are one form there.

use std::collections::{BTreeMap, BTreeSet};

use datumesh_core::json::{self, Value};
use datumesh_core::{is_reserved_method, ClassDescriptor, ErrorCode, Type};

use crate::definition::{
    define_class_generated, define_method_in_draft, define_rebuilt_in_draft, stand_in_steward, Callee, Callees,
    ClassCallee, ClassDraft, Definition,
};
use crate::parse::{PArg, PNode, PVal, Tree};
use crate::DefineError;

/// One class to define with [`define_subclasses`]: its name, its draft and its formula methods.
#[derive(Clone, Copy, Debug)]
pub struct SubclassSpec<'a> {
    /// The class's full name.
    pub class: &'a str,
    /// Its draft: `parent` the parent's class hash, `keys` and `order` flattened, `methods` a function
    /// hash for a method already known and a signature for each method of `formulas`.
    pub draft: &'a ClassDraft,
    /// The formula methods the class writes: (method name, source, signature).
    pub formulas: &'a [(String, String, Value)],
}

/// A function define made for a class: one its author wrote, a rebuilt one, or a `super_` one (16.3).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Built {
    /// The method's name (`a`, `super_a`).
    pub method: String,
    /// The function's name (`<class>/<method>`).
    pub name: String,
    /// The function.
    pub definition: Definition,
    /// The parent's method it was rebuilt from (`P/a`); `None` for one the author wrote.
    pub from: Option<String>,
}

/// A class defined with [`define_subclasses`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SubclassDefinition {
    /// The class's name.
    pub class: String,
    /// The functions to publish and bind with the class, each after those it reads. A formula method
    /// that comes to the parent's function hash is the parent's, and is not here.
    pub functions: Vec<Built>,
    /// The flattened descriptor, whose `methods` hold every hash. Its steward is the draft's, or a
    /// stand-in when the draft gives none.
    pub descriptor: ClassDescriptor,
    /// Each method whose body is the parent's as this class sees it, to that parent's method (16.8, see
    /// [`from_parent`]).
    pub from_parent: BTreeMap<String, String>,
}

fn class_error(code: ErrorCode, method: &str, detail: String) -> DefineError {
    DefineError::Descriptor(datumesh_core::Error::new(code, format!("$.methods.{method}"), detail))
}

/// The method `m` of a class with no name cannot be followed (16.3).
fn unnamed(class: &str, m: &str) -> DefineError {
    let detail =
        format!("no class name is bound to the class that defines the method {m}, which {class} rebuilds or overrides");
    DefineError::Descriptor(datumesh_core::Error::new(ErrorCode::ClassParent, "$.parent", detail))
}

/// The error of a method's definition, naming the method.
fn in_method(name: &str, e: DefineError) -> DefineError {
    match e {
        DefineError::Formula(mut e) => {
            e.detail = format!("{name}: {}", e.detail);
            DefineError::Formula(e)
        }
        DefineError::Descriptor(e) => {
            DefineError::Descriptor(datumesh_core::Error::new(e.code(), e.path(), format!("{name}: {}", e.detail())))
        }
        DefineError::Callees(m) => DefineError::Callees(format!("{name}: {m}")),
    }
}

/// `super_super_a` as (2, `a`); `None` for a name that is not reserved.
fn split_reserved(method: &str) -> Option<(usize, &str)> {
    let (mut n, mut base) = (0, method);
    while let Some(rest) = base.strip_prefix("super_") {
        (n, base) = (n + 1, rest);
    }
    (n > 0).then_some((n, base))
}

/// The name of the method by which a class sees the method `m` of its `n`th ancestor (0 its parent).
fn reserved(n: usize, m: &str) -> String {
    format!("{}{m}", "super_".repeat(n + 1))
}

/// A read of the method's own object, by what it reads.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    /// A method by name: `this.m()`, the method itself too. An override of `m` reaches it.
    This(String),
    /// As `This`, when no class name is bound to the hash of the class that defines `m`, so that the
    /// read cannot be told by its name.
    Unnamed(String),
    /// The method of the `n`th ancestor (0 the parent): `super.m()`, or a `super_` method.
    Super(usize, String),
}

/// A stored body with the reads of its own object, by node.
struct Parsed {
    tree: Tree,
    signature: Value,
    reads: Vec<(usize, Target)>,
}

struct Ancestor {
    name: Option<String>,
    desc: ClassDescriptor,
}

/// The ancestors of a class, its parent first.
struct Ancestors(Vec<Ancestor>);

impl Ancestors {
    /// Found by their hashes. A parent that is not known is `E_CLASS_PARENT`; an ancestor above it that
    /// is not known ends the list.
    fn load(parent: Option<&str>, callees: &dyn Callees) -> Result<Ancestors, DefineError> {
        let mut out = Vec::new();
        let mut next = parent.map(str::to_string);
        while let Some(h) = next {
            let Some(desc) = callees.class_descriptor(&h).map_err(DefineError::Callees)? else {
                if out.is_empty() {
                    let e = datumesh_core::Error::new(
                        ErrorCode::ClassParent,
                        "$.parent",
                        format!("the parent class {h} is not known here"),
                    );
                    return Err(DefineError::Descriptor(e));
                }
                break;
            };
            next = desc.parent.clone();
            out.push(Ancestor { name: callees.class_name(&h).map_err(DefineError::Callees)?, desc });
        }
        Ok(Ancestors(out))
    }

    fn method(&self, n: usize, m: &str) -> Option<&String> {
        self.0.get(n)?.desc.methods.get(m)
    }

    /// The ancestor that defines the `n`th one's method `m` (16.3, K5): the last of the run that carries
    /// it by the same hash; `false` with it when the run ends at an ancestor that is not known.
    fn definer(&self, n: usize, m: &str) -> (usize, bool) {
        let mut d = n;
        while self.method(d + 1, m).is_some_and(|h| Some(h) == self.method(n, m)) {
            d += 1;
        }
        (d, d + 1 < self.0.len() || self.0[d].desc.parent.is_none())
    }

    /// The function the `n`th ancestor's method `m` is read as; `None` when its definer has no name.
    fn read_as(&self, n: usize, m: &str) -> Option<String> {
        self.method(n, m)?;
        let (d, known) = self.definer(n, m);
        self.0[d].name.as_ref().filter(|_| known).map(|c| format!("{c}/{m}"))
    }

    /// The keys the `n`th ancestor's method `m` takes: those of the topmost class that has the method
    /// (16.2 step 6). `None` for a lookup method, which has no object.
    fn keys(&self, n: usize, m: &str) -> Option<&[String]> {
        let mut top = n;
        while self.method(top + 1, m).is_some() {
            top += 1;
        }
        let lookup = (n..=top).any(|i| self.0[i].desc.lookup.as_deref() == Some(m));
        (!lookup).then(|| &self.0[top].desc.order[..])
    }

    /// The body of the `n`th ancestor's method `m` as the parent sees it, when it is a formula: the
    /// parent's (or the nearest ancestor's) own `super_` method for it where it has one, else the method
    /// itself.
    fn body(&self, n: usize, m: &str, callees: &dyn Callees) -> Result<Option<Parsed>, DefineError> {
        let made = (0..n).find_map(|i| self.method(i, &reserved(n - i - 1, m)).map(|h| (i, h)));
        let (at, hash) = match (made, self.method(n, m)) {
            (Some((i, h)), _) => (i, h),
            (None, Some(h)) => (self.definer(n, m).0, h),
            (None, None) => return Ok(None),
        };
        let own_keys = self.keys(n, m).unwrap_or_default();
        let missing = || {
            let why = "is not known here, so the overrides of this class cannot reach it (16.3)";
            class_error(ErrorCode::ClassMethod, m, format!("the function {hash} of the inherited method {m} {why}"))
        };
        let f = callees.function_descriptor(hash).map_err(DefineError::Callees)?.ok_or_else(missing)?;
        Parsed::of(&f, |tree, name, pin, args| self.target(at, own_keys, tree, name, pin, args))
            .map_err(|e| in_method(m, e.into()))
    }

    /// What a read in a formula of the ancestor `at` is of, when it is of the method's own object: the
    /// method's own key arguments (`own_keys`), unchanged, in the key positions.
    fn target(
        &self,
        at: usize,
        own_keys: &[String],
        tree: &Tree,
        name: &str,
        pin: Option<&str>,
        args: &[PArg],
    ) -> Option<Target> {
        let (class, m) = name.rsplit_once('/')?;
        let (t, keys) = match (pin, split_reserved(m)) {
            (Some(h), _) => self.pinned(at + 1, m, h)?,
            (None, Some((k, base))) => {
                if self.0[at].name.as_deref() != Some(class) || self.method(at, m).is_none() {
                    return None;
                }
                self.method(at + k, base)?;
                (Target::Super(at + k, base.to_string()), self.keys(at + k, base)?)
            }
            (None, None) => {
                self.method(at, m)?;
                let t = match self.read_as(at, m) {
                    Some(n) if n == name => Target::This(m.to_string()),
                    Some(_) => return None,
                    None => Target::Unnamed(m.to_string()),
                };
                (t, self.keys(at, m)?)
            }
        };
        reads_own_object(tree, own_keys, keys, args).then_some(t)
    }

    /// The method of an ancestor from the `from`th on that a pinned read is of (`super`), by its hash.
    fn pinned(&self, from: usize, m: &str, hash: &str) -> Option<(Target, &[String])> {
        let n = (from..self.0.len()).find(|n| self.method(*n, m).is_some_and(|h| h == hash))?;
        Some((Target::Super(n, m.to_string()), self.keys(n, m)?))
    }
}

/// Whether a read's key arguments are the enclosing method's own. A name is never shadowed (15.4), so
/// the variable named as a key is the key.
fn reads_own_object(tree: &Tree, own: &[String], keys: &[String], args: &[PArg]) -> bool {
    let given = |k: &String| {
        args.iter().find(|a| a.label.as_ref() == Some(k)).is_some_and(|a| match a.value {
            PVal::Expr(id) => matches!(tree.get(id), PNode::Var(v) if v == k),
            _ => false,
        })
    };
    keys.iter().all(|k| own.contains(k) && given(k))
}

impl Parsed {
    /// The body of a function descriptor; `None` when it is not a formula (a stored or a Python method
    /// has no body to rebuild).
    fn of(
        function: &Value,
        target: impl Fn(&Tree, &str, Option<&str>, &[PArg]) -> Option<Target>,
    ) -> Result<Option<Parsed>, crate::Error> {
        let code = |k: &str| function.get("code").and_then(|c| c.get(k)).and_then(Value::as_str);
        let (Some("formula"), Some(body), Some(signature)) = (code("lang"), code("body"), function.get("signature"))
        else {
            return Ok(None);
        };
        let tree = crate::parse_tree(body)?;
        let mut reads = Vec::new();
        for (i, node) in tree.nodes.iter().enumerate() {
            if let PNode::Read { name, alias: false, pin, args } = node {
                if let Some(t) = target(&tree, name, pin.as_deref(), args) {
                    reads.push((i, t));
                }
            }
        }
        Ok(Some(Parsed { tree, signature: signature.clone(), reads }))
    }

    /// The body as the class `class` sees it: each read that is `replaced` is of the class's own method.
    fn as_seen_by(&self, class: &str, replaced: impl Fn(&Target) -> bool) -> Tree {
        let mut tree = self.tree.clone();
        for (i, t) in self.reads.iter().filter(|(_, t)| replaced(t)) {
            if let PNode::Read { name, pin, .. } = &mut tree.nodes[*i] {
                *name = match t {
                    Target::This(m) | Target::Unnamed(m) => format!("{class}/{m}"),
                    Target::Super(n, m) => format!("{class}/{}", reserved(*n, m)),
                };
                *pin = None;
            }
        }
        tree
    }
}

/// What the overrides of a class reach among its ancestors' methods.
struct Reach {
    /// The formulas, by ancestor and method: the parent's, and those they read through `super`.
    bodies: BTreeMap<(usize, String), Parsed>,
    /// The methods the class writes itself (another hash than the parent's).
    own: BTreeSet<String>,
    /// The formulas with a read that is replaced, directly or in turn.
    reached: BTreeSet<(usize, String)>,
}

impl Reach {
    fn load(ancestors: &Ancestors, callees: &dyn Callees) -> Result<Reach, DefineError> {
        let mut bodies = BTreeMap::new();
        let mut seen: BTreeSet<(usize, String)> = BTreeSet::new();
        let parents = ancestors.0.first().into_iter().flat_map(|p| p.desc.methods.keys());
        let mut todo: Vec<(usize, String)> =
            parents.filter(|m| !is_reserved_method(m)).map(|m| (0, m.clone())).collect();
        while let Some(at) = todo.pop() {
            if !seen.insert(at.clone()) {
                continue;
            }
            if let Some(b) = ancestors.body(at.0, &at.1, callees)? {
                todo.extend(b.reads.iter().filter_map(|(_, t)| match t {
                    Target::Super(n, m) => Some((*n, m.clone())),
                    _ => None,
                }));
                bodies.insert(at, b);
            }
        }
        Ok(Reach { bodies, own: BTreeSet::new(), reached: BTreeSet::new() })
    }

    /// Follows the overrides `own` through the formulas, in turn, until nothing more changes.
    fn follow(&mut self, own: BTreeSet<String>) {
        (self.own, self.reached) = (own, BTreeSet::new());
        loop {
            let more: Vec<(usize, String)> = self
                .bodies
                .iter()
                .filter(|(at, b)| !self.reached.contains(*at) && b.reads.iter().any(|(_, t)| self.replaced(t)))
                .map(|(at, _)| at.clone())
                .collect();
            if more.is_empty() {
                return;
            }
            self.reached.extend(more);
        }
    }

    fn replaced(&self, t: &Target) -> bool {
        match t {
            Target::This(m) | Target::Unnamed(m) => self.own.contains(m) || self.reached.contains(&(0, m.clone())),
            Target::Super(n, m) => self.reached.contains(&(*n, m.clone())),
        }
    }

    /// The inherited methods the class must make its own.
    fn rebuilt(&self) -> Vec<String> {
        self.reached.iter().filter(|(n, m)| *n == 0 && !self.own.contains(m)).map(|(_, m)| m.clone()).collect()
    }

    /// The replaced methods a formula reads through `super`.
    fn supers(&self, body: &Parsed) -> Vec<(usize, String)> {
        let replaced = body.reads.iter().filter(|(_, t)| self.replaced(t));
        replaced
            .filter_map(|(_, t)| match t {
                Target::Super(n, m) => Some((*n, m.clone())),
                _ => None,
            })
            .collect()
    }

    /// `wanted` and the `super_` methods their bodies read in turn.
    fn copies(&self, wanted: Vec<(usize, String)>) -> BTreeSet<(usize, String)> {
        let (mut out, mut todo) = (BTreeSet::new(), wanted);
        while let Some(at) = todo.pop() {
            if let Some(b) = self.bodies.get(&at) {
                if out.insert(at) {
                    todo.extend(self.supers(b));
                }
            }
        }
        out
    }

    /// The body of an ancestor's method as the class sees it. A replaced read whose method's class has no
    /// name is refused: what the method reads cannot be told, and it is not left static.
    fn body(&self, class: &str, at: &(usize, String)) -> Result<(Tree, &Value), DefineError> {
        let b = &self.bodies[at];
        if let Some((_, Target::Unnamed(m))) =
            b.reads.iter().find(|(_, t)| matches!(t, Target::Unnamed(_)) && self.replaced(t))
        {
            return Err(unnamed(class, m));
        }
        Ok((b.as_seen_by(class, |t| self.replaced(t)), &b.signature))
    }
}

/// Define a list of classes, each with the formula methods it writes and, when it has a parent, the
/// parent's formulas that its overrides reach (16.3): the methods it inherits that read an overridden
/// method are defined again as its own, and those its `super` calls read as `super_` methods. `at` is
/// the transaction time the callees are read as of, as in [`define_function`](crate::definition::define_function).
///
/// `callees` knows the parent classes by hash and name and their functions by hash and name; a class of
/// the list is a parent of a later one only when `callees` knows it. The results are in the order of
/// `specs`. Nothing is stored: the caller stores each result's functions, stores the class and binds it
/// (which binds its methods), in one step.
///
/// The draft's `checked_by` (16.10, provisional) joins the parent's: a method overridden or rebuilt keeps the checks of
/// the parent's method of that name, and a `super_` method has none.
///
/// The codes of 16.3 come as [`DefineError::Descriptor`]: `E_CLASS_MEMBER` for a written name that is
/// reserved, `E_CLASS_FINAL` for a rebuilt method that a final parent does not open, `E_CLASS_METHOD` for
/// methods that read each other in a circle with their arguments unchanged.
pub fn define_subclasses(
    specs: &[SubclassSpec],
    callees: &dyn Callees,
    at: &str,
) -> Result<Vec<SubclassDefinition>, DefineError> {
    specs.iter().map(|s| define_one(s, callees, at)).collect()
}

fn define_one(spec: &SubclassSpec, callees: &dyn Callees, at: &str) -> Result<SubclassDefinition, DefineError> {
    let class = spec.class;
    let mut written = spec.draft.methods.clone();
    written.extend(spec.formulas.iter().map(|(m, _, sig)| (m.clone(), sig.clone())));
    if let Some(m) = written.keys().find(|m| is_reserved_method(m)) {
        let why = "names beginning with super_ are reserved for the methods define makes (16.3)";
        return Err(class_error(ErrorCode::ClassMember, m, format!("{m}: {why}")));
    }
    let formula = |m: &String| spec.formulas.iter().any(|(f, _, _)| f == m);
    if let Some((m, _)) = written.iter().find(|(m, v)| v.as_str().is_none() && !formula(m)) {
        return Err(class_error(
            ErrorCode::ClassMethod,
            m,
            format!("{m} has a signature and neither a hash nor a formula"),
        ));
    }
    let ancestors = Ancestors::load(spec.draft.parent.as_deref(), callees)?;
    // A method with the parent's function hash is the parent's (16.3): given so, or found so below.
    let mut inherited: BTreeSet<String> =
        written.iter().filter(|(m, v)| given_as(v, ancestors.method(0, m))).map(|(m, _)| m.clone()).collect();
    let overrides = written.keys().any(|m| ancestors.method(0, m).is_some() && !inherited.contains(m));
    let mut reach =
        if overrides { Reach::load(&ancestors, callees)? } else { Reach::load(&Ancestors(Vec::new()), callees)? };
    let mut draft = spec.draft.clone();
    // The author's formulas, compiled with the class's methods as they stand. One that comes to the
    // parent's hash is inherited, so it overrides nothing: compile again without it (at most once for
    // each formula).
    let mut own = loop {
        reach.follow(written.keys().filter(|m| !inherited.contains(*m)).cloned().collect());
        draft.methods =
            written.iter().filter(|(m, _)| !inherited.contains(*m)).map(|(m, v)| (m.clone(), v.clone())).collect();
        for m in reach.rebuilt() {
            let sig = reach.bodies[&(0, m.clone())].signature.clone();
            draft.methods.insert(m, sig);
        }
        let mut own = Vec::new();
        for (m, source, sig) in spec.formulas.iter().filter(|(m, _, _)| !inherited.contains(m)) {
            let name = format!("{class}/{m}");
            let d = define_method_in_draft(class, &draft, &name, source, sig, callees, at)
                .map_err(|e| in_method(&name, e))?;
            own.push((m.clone(), sig, d));
        }
        let same: Vec<String> = own
            .iter()
            .filter(|(m, _, d)| ancestors.method(0, m) == Some(&d.fn_hash))
            .map(|(m, _, _)| m.clone())
            .collect();
        if same.is_empty() {
            break own;
        }
        inherited.extend(same);
    };
    let rebuilt = reach.rebuilt();
    check_final(class, &ancestors, &reach, &rebuilt)?;

    // What the class's own methods read through `super`, and the `super_` methods that makes.
    let keys = &spec.draft.order[..];
    let own_target = |tree: &Tree, name: &str, pin: Option<&str>, args: &[PArg]| {
        let (c, m) = name.rsplit_once('/')?;
        let (t, method_keys) = match (pin, split_reserved(m)) {
            (Some(h), _) => ancestors.pinned(0, m, h)?,
            (None, Some((k, base))) if c == class => (
                Target::Super(k - 1, base.to_string()),
                ancestors.0.get(k - 1).and_then(|_| ancestors.keys(k - 1, base))?,
            ),
            _ => return None,
        };
        reads_own_object(tree, keys, method_keys, args).then_some(t)
    };
    let mut wanted = Vec::new();
    let mut to_rewrite = BTreeMap::new();
    for (m, _, d) in &own {
        let f = json::parse(&d.bytes).map_err(DefineError::Descriptor)?;
        let Some(b) = Parsed::of(&f, own_target)? else { continue };
        let supers = reach.supers(&b);
        if !supers.is_empty() {
            wanted.extend(supers);
            to_rewrite.insert(m.clone(), b.as_seen_by(class, |t| reach.replaced(t)));
        }
    }
    // The methods given by hash are as they were defined: one that reads the parent's method, which this
    // class sees otherwise, is not kept static.
    let mut given = BTreeMap::new();
    for (m, h) in written.iter().filter(|(m, _)| reach.own.contains(*m)).filter_map(|(m, v)| Some((m, v.as_str()?))) {
        let Some(f) = callees.function_descriptor(h).map_err(DefineError::Callees)? else { continue };
        let Some(b) = Parsed::of(&f, own_target).map_err(|e| in_method(m, e.into()))? else { continue };
        for (i, t) in b.reads.iter().filter(|(_, t)| reach.replaced(t)) {
            if let (PNode::Read { pin: Some(_), .. }, Target::Super(_, p)) = (&b.tree.nodes[*i], t) {
                let why =
                    "as the parent has it, and this class overrides what that reads: give the method as a formula";
                return Err(class_error(
                    ErrorCode::ClassMethod,
                    m,
                    format!("{m}, given by its hash, reads super.{p} {why} (16.3)"),
                ));
            }
        }
        wanted.extend(reach.supers(&b));
        given.insert(format!("{class}/{m}"), f);
    }
    // A rebuilt method that the parent itself wrote with `super` reads one too.
    wanted.extend(rebuilt.iter().flat_map(|m| reach.supers(&reach.bodies[&(0, m.clone())])));
    let copies = reach.copies(wanted);
    for at in &copies {
        draft.methods.insert(reserved(at.0, &at.1), reach.bodies[at].signature.clone());
    }

    // Every function, compiled with the class complete.
    let mut functions: Vec<Built> = Vec::new();
    let define = |m: &str, tree: &Tree, sig: &Value| {
        let name = format!("{class}/{m}");
        define_rebuilt_in_draft(class, &draft, &name, tree, sig, callees, at).map_err(|e| in_method(&name, e))
    };
    for (m, sig, d) in own.drain(..) {
        let definition = match to_rewrite.get(&m) {
            Some(tree) => define(&m, tree, sig)?,
            None => d,
        };
        functions.push(Built { name: format!("{class}/{m}"), method: m, definition, from: None });
    }
    let made = rebuilt.iter().map(|m| (m.clone(), (0, m.clone())));
    for (m, at) in made.chain(copies.iter().map(|at| (reserved(at.0, &at.1), at.clone()))) {
        let (tree, sig) = reach.body(class, &at)?;
        let definition = define(&m, &tree, sig)?;
        let from = ancestors.read_as(at.0, &at.1).ok_or_else(|| unnamed(class, &at.1))?;
        functions.push(Built { name: format!("{class}/{m}"), method: m, definition, from: Some(from) });
    }
    let mut functions = in_reading_order(class, functions, given)?;
    // The callees a definition names are the class's functions, not the draft's stubs.
    let hashes: BTreeMap<String, String> =
        functions.iter().map(|f| (f.name.clone(), f.definition.fn_hash.clone())).collect();
    for f in &mut functions {
        for (name, h) in f.definition.callees.iter_mut() {
            if let Some(real) = hashes.get(name) {
                h.clone_from(real);
            }
        }
    }
    let descriptor = class_of(spec, &ancestors, &written, &functions, callees, at)?;
    let made = Made { functions: &functions, inner: callees };
    let from_parent = from_parent(class, &descriptor, &made)?;
    Ok(SubclassDefinition { class: class.to_string(), functions, descriptor, from_parent })
}

/// Whether a draft's method is given by the function hash `h`.
fn given_as(v: &Value, h: Option<&String>) -> bool {
    h.is_some_and(|h| v.as_str() == Some(h))
}

/// A rebuilt method counts as an override (16.2 step 4): a final parent opens it, or define fails.
fn check_final(class: &str, ancestors: &Ancestors, reach: &Reach, rebuilt: &[String]) -> Result<(), DefineError> {
    let Some(parent) = ancestors.0.first().filter(|p| p.desc.is_final) else { return Ok(()) };
    let closed = |m: &String| parent.desc.methods.contains_key(m) && !parent.desc.open.contains(m);
    // The class's own overrides are `define_class`'s to refuse.
    if reach.own.iter().any(closed) {
        return Ok(());
    }
    let Some(m) = rebuilt.iter().find(|m| closed(m)) else { return Ok(()) };
    let mut reads: Vec<String> = Vec::new();
    for (_, t) in reach.bodies[&(0, m.clone())].reads.iter().filter(|(_, t)| reach.replaced(t)) {
        let r = match t {
            Target::This(r) | Target::Unnamed(r) => r.clone(),
            Target::Super(n, r) => reserved(*n, r),
        };
        if !reads.contains(&r) {
            reads.push(r);
        }
    }
    Err(class_error(
        ErrorCode::ClassFinal,
        m,
        format!(
            "{m} reads {}, which {class} overrides, and the final parent does not open {m} (16.3)",
            reads.join(", ")
        ),
    ))
}

/// The functions, each after those of the class it reads, as far as that can be: methods may read each other with other
/// arguments, as one may read itself. `given` are the class's methods given by hash.
///
/// Methods that read each other in a circle are `E_CLASS_METHOD`, named, when every read along it gives the method
/// read its arguments unchanged ([`unchanged_circles`]).
fn in_reading_order(
    class: &str,
    mut functions: Vec<Built>,
    given: BTreeMap<String, Value>,
) -> Result<Vec<Built>, DefineError> {
    let mut bodies = given;
    for f in &functions {
        bodies.insert(f.name.clone(), json::parse(&f.definition.bytes).map_err(DefineError::Descriptor)?);
    }
    // A circle of methods given by their hashes is not this define's.
    let made = |n: &String| functions.iter().any(|f| f.name == *n);
    if let Some(circle) = unchanged_circles(&bodies)?.into_iter().find(|c| c.iter().any(made)) {
        let methods: Vec<&str> = circle.iter().map(|n| n.rsplit_once('/').map_or(&n[..], |(_, m)| m)).collect();
        let detail = format!(
            "the methods {} of {class} read each other in a circle, with their arguments unchanged (16.3)",
            methods.join(", ")
        );
        return Err(class_error(ErrorCode::ClassMethod, methods[0], detail));
    }
    let mut out: Vec<Built> = Vec::with_capacity(functions.len());
    while !functions.is_empty() {
        let waits = |f: &Built| {
            f.definition.compiled.inputs.iter().any(|i| *i != f.name && functions.iter().any(|l| l.name == *i))
        };
        let next = functions.iter().position(|f| !waits(f)).unwrap_or(0);
        out.push(functions.remove(next));
    }
    Ok(out)
}

/// The source of an override that applies from the day `day` (16.3, provisional): for an earlier day of the books, the
/// parent's method as the class sees it, `super.<method>(...)` with every argument passed on, else `source`. The day is
/// compared with the argument of `signature` marked `view` (7): the method has exactly one that is a `date`, a `month` or a
/// `year`, and `day` is a value of its type; else `E_CLASS_METHOD`. `keys` are the class's keys, which `super` gives.
///
/// The result is an ordinary formula, to be defined as the author's own ([`SubclassSpec::formulas`]).
pub fn applying_from(
    method: &str,
    source: &str,
    signature: &Value,
    keys: &[String],
    day: &str,
) -> Result<String, DefineError> {
    // By itself first, so that its own faults are told of it.
    crate::parse_tree(source).map_err(|e| in_method(method, e.into()))?;
    let err =
        |why: &str| class_error(ErrorCode::ClassMethod, method, format!("{method}, applies_from {day}: {why} (16.3)"));
    let args = signature.get("args").and_then(Value::as_object).unwrap_or_default();
    let type_of = |v: &Value| v.get("type").and_then(Value::as_str).and_then(Type::from_name);
    let days: Vec<(&String, Type)> = args
        .iter()
        .filter(|(_, v)| v.get("view").is_some())
        .filter_map(|(k, v)| Some((k, type_of(v)?)))
        .filter(|(_, t)| matches!(t, Type::Date | Type::Month | Type::Year))
        .collect();
    let [(arg, ty)] = days[..] else {
        return Err(err("the method has not exactly one argument marked view that is a date, a month or a year"));
    };
    if datumesh_core::Scalar::from_lexical(ty, day).is_err() {
        return Err(err(&format!("{arg} is a {}, and this is not one", ty.as_str())));
    }
    let day = match ty {
        Type::Month => format!("month_of({day}-01)"),
        Type::Year => format!("year_of({day}-01-01)"),
        _ => day.to_string(),
    };
    let given: Vec<String> = args.iter().filter(|(k, _)| !keys.contains(k)).map(|(k, _)| format!("{k}: {k}")).collect();
    Ok(format!("if {arg} < {day} then super.{method}({}) else (\n{source}\n)", given.join(", ")))
}

/// The circles among `functions` (descriptors by full name) in which every read gives the function read its arguments
/// unchanged, each the reader's own of the same name: such a circle comes back to the cell it began at (16.3). With an
/// argument changed on the way a circle may end, and one that does not is found when it is evaluated (15.12). A function
/// that reads itself is not looked at.
pub fn unchanged_circles(functions: &BTreeMap<String, Value>) -> Result<Vec<Vec<String>>, DefineError> {
    let mut reads: BTreeMap<&String, Vec<&String>> = BTreeMap::new();
    for (name, function) in functions {
        let mut out = Vec::new();
        if let Some(body) = Parsed::of(function, |_, _, _, _| None).map_err(|e| in_method(name, e.into()))? {
            for node in &body.tree.nodes {
                let PNode::Read { name: read, alias: false, pin: None, args } = node else { continue };
                let same = |a: &PArg| match a.value {
                    PVal::Expr(id) => matches!((body.tree.get(id), &a.label), (PNode::Var(v), Some(l)) if v == l),
                    _ => false,
                };
                let Some((read, _)) = functions.get_key_value(read).filter(|(r, _)| *r != name) else { continue };
                if args.iter().all(same) {
                    out.push(read);
                }
            }
        }
        reads.insert(name, out);
    }
    let mut circles = Vec::new();
    while let Some(first) = reads.keys().next().copied() {
        if let Some(n) = reads.iter().find(|(_, r)| !r.iter().any(|x| reads.contains_key(x))).map(|(n, _)| *n) {
            reads.remove(n);
            continue;
        }
        // Every function left reads one that is left: following them comes round to a circle.
        let mut path = vec![first];
        let at = loop {
            let Some(next) = reads[path[path.len() - 1]].iter().find(|x| reads.contains_key(*x)).copied() else {
                break 0;
            };
            match path.iter().position(|m| *m == next) {
                Some(i) => break i,
                None => path.push(next),
            }
        };
        let circle = path.split_off(at);
        for n in &circle {
            reads.remove(n);
        }
        circles.push(circle.into_iter().cloned().collect());
    }
    Ok(circles)
}

/// The class's flattened descriptor (16.2), by `define_class` over its source with every hash in place.
fn class_of(
    spec: &SubclassSpec,
    ancestors: &Ancestors,
    written: &BTreeMap<String, Value>,
    functions: &[Built],
    callees: &dyn Callees,
    at: &str,
) -> Result<ClassDescriptor, DefineError> {
    let mut methods: BTreeMap<String, Value> =
        written.iter().filter(|(_, v)| v.as_str().is_some()).map(|(m, v)| (m.clone(), v.clone())).collect();
    methods.extend(functions.iter().map(|f| (f.method.clone(), Value::String(f.definition.fn_hash.clone()))));
    // The draft's keys are flattened; a class's source has its own only (16.2 step 3).
    let parent = ancestors.0.first().map(|p| p.desc.to_value());
    let parent_key = |k: &str| parent.as_ref().and_then(|p| p.get("keys")).and_then(|ks| ks.get(k));
    let keys: Vec<(String, Value)> = spec
        .draft
        .keys
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| parent_key(k).is_none_or(|p| p.to_jcs() != v.to_jcs()))
        .cloned()
        .collect();
    let order = spec.draft.order.iter().filter(|k| keys.iter().any(|(n, _)| n == *k) || parent_key(k).is_none());
    let mut members = vec![
        ("order".to_string(), Value::Array(order.map(|k| Value::String(k.clone())).collect())),
        ("keys".to_string(), Value::Object(keys)),
        ("methods".to_string(), Value::Object(methods.into_iter().collect())),
    ];
    if let Some(p) = &spec.draft.parent {
        members.push(("parent".to_string(), Value::String(p.clone())));
    }
    if !spec.draft.others.iter().any(|(k, _)| k == "steward") {
        members.push(("steward".to_string(), stand_in_steward(spec.class)));
    }
    members.extend(spec.draft.others.iter().cloned());
    let generated: Vec<&str> = functions.iter().map(|f| f.method.as_str()).filter(|m| is_reserved_method(m)).collect();
    let definer = spec.class.rsplit_once('/').map_or(spec.class, |(ns, _)| ns);
    let made = Made { functions, inner: callees };
    let source = Value::Object(members).to_jcs();
    Ok(define_class_generated(spec.class, &source, definer, &made, at, &generated)?.descriptor)
}

/// The callees with the functions just defined, by their hashes.
struct Made<'a> {
    functions: &'a [Built],
    inner: &'a dyn Callees,
}

impl Callees for Made<'_> {
    fn callee(&self, name: &str, at: &str) -> Result<Option<Callee>, String> {
        self.inner.callee(name, at)
    }
    fn bound_class(&self, name: &str, at: &str) -> Result<Option<ClassCallee>, String> {
        self.inner.bound_class(name, at)
    }
    fn class_descriptor(&self, class_hash: &str) -> Result<Option<ClassDescriptor>, String> {
        self.inner.class_descriptor(class_hash)
    }
    fn class_name(&self, class_hash: &str) -> Result<Option<String>, String> {
        self.inner.class_name(class_hash)
    }
    fn function_descriptor(&self, fn_hash: &str) -> Result<Option<Value>, String> {
        match self.functions.iter().find(|f| f.definition.fn_hash == fn_hash) {
            Some(f) => json::parse(&f.definition.bytes).map(Some).map_err(|e| e.to_string()),
            None => self.inner.function_descriptor(fn_hash),
        }
    }
}

/// `from_parent` of a class answer (16.8), from the stored descriptors alone: each method of the class
/// `name` (flattened as `descriptor`) whose body is that of its parent's method with the reads of the
/// overridden methods replaced (16.3), to that parent's method (`{"a": "P/a", "super_a": "P/a"}`). So a
/// mesh need not keep what define said. A method its author wrote with exactly that text is the same function,
/// and is named too. A method whose parent, or whose function, `callees` does not know
/// is left out.
pub fn from_parent(
    name: &str,
    descriptor: &ClassDescriptor,
    callees: &dyn Callees,
) -> Result<BTreeMap<String, String>, DefineError> {
    let mut out = BTreeMap::new();
    let ancestors = match Ancestors::load(descriptor.parent.as_deref(), callees) {
        Ok(a) if !a.0.is_empty() => a,
        Err(DefineError::Callees(e)) => return Err(DefineError::Callees(e)),
        _ => return Ok(out),
    };
    let own = |m: &String| descriptor.methods.get(m) != ancestors.method(0, m);
    for (method, hash) in &descriptor.methods {
        let (n, base) = match split_reserved(method) {
            Some((k, base)) => (k - 1, base),
            None if ancestors.method(0, method).is_some_and(|h| h != hash) => (0, method.as_str()),
            None => continue,
        };
        let Some(from) = ancestors.read_as(n, base) else { continue };
        let body = match ancestors.body(n, base, callees) {
            Ok(Some(b)) => b,
            Err(DefineError::Callees(e)) => return Err(DefineError::Callees(e)),
            _ => continue,
        };
        let Some(f) = callees.function_descriptor(hash).map_err(DefineError::Callees)? else { continue };
        let Ok(Some(stored)) = Parsed::of(&f, |_, _, _, _| None) else { continue };
        let seen = body.as_seen_by(name, |t| match t {
            Target::This(m) | Target::Unnamed(m) => own(m),
            Target::Super(n, m) => descriptor.methods.contains_key(&reserved(*n, m)),
        });
        if seen == stored.tree {
            out.insert(method.clone(), from);
        }
    }
    Ok(out)
}
