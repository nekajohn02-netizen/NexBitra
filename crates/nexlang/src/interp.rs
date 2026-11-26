use crate::ast::*;
use crate::lexer::Pos;
use crate::Error;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

// ------------------------------------------------------------------ values

pub struct ClosureVal {
    pub def: Rc<ClosureDef>,
    pub env: Vec<(String, Value)>,
}

#[derive(Clone)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Array(Vec<Value>),
    /// Insertion-ordered map (keys: str, int or bool).
    Map(Vec<(Value, Value)>),
    Struct(String, Vec<(String, Value)>),
    Enum { ty: String, variant: String, payload: Vec<Value> },
    Closure(Rc<ClosureVal>),
    FnRef(String),
}

impl PartialEq for Value {
    fn eq(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Unit, Value::Unit) => true,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => *a as f64 == *b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => a == b,
            (Value::Map(a), Value::Map(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && v == v2)),
            (Value::Struct(n1, f1), Value::Struct(n2, f2)) => n1 == n2 && f1 == f2,
            (Value::Enum { ty: t1, variant: v1, payload: p1 }, Value::Enum { ty: t2, variant: v2, payload: p2 }) => t1 == t2 && v1 == v2 && p1 == p2,
            (Value::Closure(a), Value::Closure(b)) => Rc::ptr_eq(a, b),
            (Value::FnRef(a), Value::FnRef(b)) => a == b,
            _ => false,
        }
    }
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Unit => "()",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Bool(_) => "bool",
            Value::Str(_) => "str",
            Value::Array(_) => "array",
            Value::Map(_) => "map",
            Value::Struct(..) => "struct",
            Value::Enum { .. } => "enum",
            Value::Closure(_) | Value::FnRef(_) => "fn",
        }
    }
    /// Like `type_name` but names user types (`Point`, `Option`, ...).
    pub fn type_display(&self) -> String {
        match self {
            Value::Struct(n, _) => n.clone(),
            Value::Enum { ty, .. } => ty.clone(),
            v => v.type_name().to_string(),
        }
    }
    fn fmt_inner(&self, f: &mut fmt::Formatter<'_>, nested: bool) -> fmt::Result {
        match self {
            Value::Unit => f.write_str("()"),
            Value::Int(v) => write!(f, "{}", v),
            Value::Float(v) => write!(f, "{:?}", v),
            Value::Bool(b) => write!(f, "{}", b),
            Value::Str(s) if nested => write!(f, "\"{}\"", s),
            Value::Str(s) => f.write_str(s),
            Value::Array(items) => {
                f.write_str("[")?;
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    it.fmt_inner(f, true)?;
                }
                f.write_str("]")
            }
            Value::Map(items) => {
                f.write_str("{")?;
                for (i, (k, v)) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    k.fmt_inner(f, true)?;
                    f.write_str(": ")?;
                    v.fmt_inner(f, true)?;
                }
                f.write_str("}")
            }
            Value::Struct(name, fields) => {
                write!(f, "{} {{ ", name)?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{}: ", k)?;
                    v.fmt_inner(f, true)?;
                }
                f.write_str(" }")
            }
            Value::Enum { ty, variant, payload } => {
                if ty != "Option" && ty != "Result" {
                    write!(f, "{}::", ty)?;
                }
                f.write_str(variant)?;
                if !payload.is_empty() {
                    f.write_str("(")?;
                    for (i, p) in payload.iter().enumerate() {
                        if i > 0 {
                            f.write_str(", ")?;
                        }
                        p.fmt_inner(f, true)?;
                    }
                    f.write_str(")")?;
                }
                Ok(())
            }
            Value::Closure(_) => f.write_str("<closure>"),
            Value::FnRef(n) => write!(f, "<fn {}>", n),
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Str(s) => write!(f, "Str({:?})", s),
            v => self.fmt_inner(f, true).and(Ok(())).map(|_| ()).or_else(|e| { let _ = v; Err(e) }),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_inner(f, false)
    }
}

fn some(v: Value) -> Value {
    Value::Enum { ty: "Option".into(), variant: "Some".into(), payload: vec![v] }
}
fn none() -> Value {
    Value::Enum { ty: "Option".into(), variant: "None".into(), payload: Vec::new() }
}
fn ok(v: Value) -> Value {
    Value::Enum { ty: "Result".into(), variant: "Ok".into(), payload: vec![v] }
}
fn errv(v: Value) -> Value {
    Value::Enum { ty: "Result".into(), variant: "Err".into(), payload: vec![v] }
}

// -------------------------------------------------------------------- host

/// Everything the interpreter needs from the outside world.
pub trait Host {
    fn write(&mut self, s: &str);
    /// Polled periodically; return true to abort the program (e.g. Ctrl+C).
    fn should_stop(&mut self) -> bool {
        false
    }
    /// Host-provided functions (time, crypto, network, windows...). `None` = unknown name;
    /// `Some(Err(..))` = denied or failed (e.g. missing capability).
    fn ext_call(&mut self, _name: &str, _args: &[Value]) -> Option<Result<Value, String>> {
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub fuel: u64,
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { fuel: 50_000_000, max_depth: 64 }
    }
}

// ---------------------------------------------------------------- control

pub enum Ctl {
    Err(Error),
    Ret(Value),
    Break,
    Continue,
}
impl From<Error> for Ctl {
    fn from(e: Error) -> Ctl {
        Ctl::Err(e)
    }
}
type R<T> = Result<T, Ctl>;

fn fail<T>(pos: Pos, msg: impl Into<String>) -> R<T> {
    Err(Ctl::Err(Error::new(pos, msg)))
}

struct Slot {
    value: Value,
    mutable: bool,
}

enum Step {
    Field(String),
    Index(Value),
}

const MUTATING: &[&str] = &["push", "pop", "insert", "remove", "clear", "sort", "reverse", "extend"];

pub struct Interpreter<'h> {
    host: &'h mut dyn Host,
    funcs: BTreeMap<String, Rc<FnDef>>,
    structs: BTreeMap<String, Rc<StructDef>>,
    enums: BTreeMap<String, Rc<EnumDef>>,
    methods: BTreeMap<(String, String), Rc<FnDef>>,
    scopes: Vec<BTreeMap<String, Slot>>,
    fuel: u64,
    depth: usize,
    limits: Limits,
}

// ---------------------------------------------------------------- numerics (no libm in no_std)

fn fsqrt(x: f64) -> f64 {
    if x < 0.0 || x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    let mut g = if x > 1.0 { x / 2.0 } else { 1.0 };
    for _ in 0..80 {
        g = 0.5 * (g + x / g);
    }
    g
}
fn ffloor(x: f64) -> f64 {
    if !x.is_finite() || x.abs() > 4.5e15 {
        return x;
    }
    let t = x as i64 as f64;
    if t > x {
        t - 1.0
    } else {
        t
    }
}
const PI: f64 = 3.141592653589793;
fn fsin(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let two_pi = 2.0 * PI;
    let mut r = x - ffloor(x / two_pi) * two_pi;
    if r > PI {
        r -= two_pi;
    }
    let (mut term, mut sum) = (r, r);
    for n in 1..14 {
        term *= -r * r / ((2 * n) as f64 * (2 * n + 1) as f64);
        sum += term;
    }
    sum
}
fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim();
    let (neg, body) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    let v = crate::lexer::parse_decimal(int, frac)?;
    Some(if neg { -v } else { v })
}

fn expr_pos(e: &Expr) -> Pos {
    match e {
        Expr::Var(_, p)
        | Expr::Index(_, _, p)
        | Expr::Field(_, _, p)
        | Expr::Unary(_, _, p)
        | Expr::Binary(_, _, _, p)
        | Expr::Call(_, _, p)
        | Expr::PathCall(_, _, _, p)
        | Expr::Path(_, _, p)
        | Expr::Method(_, _, _, p)
        | Expr::StructLit(_, _, p)
        | Expr::Match(_, _, p)
        | Expr::Try(_, p)
        | Expr::Range(_, _, _, p) => *p,
        _ => Pos::default(),
    }
}

fn collect_vars(e: &Expr, out: &mut BTreeSet<String>) {
    match e {
        Expr::Var(n, _) => {
            out.insert(n.clone());
        }
        Expr::Call(n, args, _) => {
            out.insert(n.clone());
            args.iter().for_each(|a| collect_vars(a, out));
        }
        Expr::Array(v) => v.iter().for_each(|a| collect_vars(a, out)),
        Expr::Map(v) => v.iter().for_each(|(k, x)| {
            collect_vars(k, out);
            collect_vars(x, out);
        }),
        Expr::Index(a, b, _) | Expr::Binary(_, a, b, _) | Expr::Range(a, b, _, _) => {
            collect_vars(a, out);
            collect_vars(b, out);
        }
        Expr::Field(a, _, _) | Expr::Unary(_, a, _) | Expr::Try(a, _) => collect_vars(a, out),
        Expr::PathCall(_, _, args, _) => args.iter().for_each(|a| collect_vars(a, out)),
        Expr::Method(r, _, args, _) => {
            collect_vars(r, out);
            args.iter().for_each(|a| collect_vars(a, out));
        }
        Expr::StructLit(_, fields, _) => fields.iter().for_each(|(_, x)| collect_vars(x, out)),
        Expr::Closure(c) => collect_vars(&c.body, out),
        Expr::If(c, t, el) => {
            collect_vars(c, out);
            t.iter().for_each(|s| collect_stmt(s, out));
            if let Some(el) = el {
                collect_vars(el, out);
            }
        }
        Expr::Match(s, arms, _) => {
            collect_vars(s, out);
            for a in arms {
                if let Some(g) = &a.guard {
                    collect_vars(g, out);
                }
                collect_vars(&a.body, out);
            }
        }
        Expr::Block(b) => b.iter().for_each(|s| collect_stmt(s, out)),
        _ => {}
    }
}
fn collect_stmt(s: &Stmt, out: &mut BTreeSet<String>) {
    match s {
        Stmt::Let { value, .. } => collect_vars(value, out),
        Stmt::Assign { target, value, .. } => {
            collect_vars(target, out);
            collect_vars(value, out);
        }
        Stmt::Expr(e, _) => collect_vars(e, out),
        Stmt::While { cond, body } => {
            collect_vars(cond, out);
            body.iter().for_each(|s| collect_stmt(s, out));
        }
        Stmt::Loop { body } => body.iter().for_each(|s| collect_stmt(s, out)),
        Stmt::For { iter, body, .. } => {
            match iter {
                ForIter::Range(a, b, _) => {
                    collect_vars(a, out);
                    collect_vars(b, out);
                }
                ForIter::Each(a) => collect_vars(a, out),
            }
            body.iter().for_each(|s| collect_stmt(s, out));
        }
        Stmt::Return(Some(e), _) => collect_vars(e, out),
        _ => {}
    }
}

type R2<T> = Result<T, Error>;

impl<'h> Interpreter<'h> {
    pub fn new(host: &'h mut dyn Host, limits: Limits) -> Self {
        Interpreter {
            host,
            funcs: BTreeMap::new(),
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
            methods: BTreeMap::new(),
            scopes: vec![BTreeMap::new()],
            fuel: limits.fuel,
            depth: 0,
            limits,
        }
    }

    fn hoist(&mut self, s: &Stmt) {
        match s {
            Stmt::Fn(f) => {
                self.funcs.insert(f.name.clone(), f.clone());
            }
            Stmt::Struct(d) => {
                self.structs.insert(d.name.clone(), d.clone());
            }
            Stmt::Enum(d) => {
                self.enums.insert(d.name.clone(), d.clone());
            }
            Stmt::Impl { ty, methods } => {
                for m in methods {
                    self.methods.insert((ty.clone(), m.name.clone()), m.clone());
                }
            }
            _ => {}
        }
    }

    /// Runs a program. Top-level statements execute in order; afterwards
    /// `main()` is called automatically if it is defined.
    pub fn run(&mut self, prog: &[Stmt]) -> R2<Value> {
        for s in prog {
            self.hoist(s);
        }
        let mut last = Value::Unit;
        for s in prog {
            match s {
                Stmt::Fn(_) | Stmt::Struct(_) | Stmt::Enum(_) | Stmt::Impl { .. } => {}
                Stmt::Expr(e, semi) => match self.eval(e) {
                    Ok(v) => last = if *semi { Value::Unit } else { v },
                    Err(Ctl::Err(e)) => return Err(e),
                    Err(Ctl::Ret(v)) => return Ok(v),
                    Err(_) => return Err(Error::new(Pos::default(), "`break`/`continue` outside of a loop")),
                },
                _ => {
                    last = Value::Unit;
                    match self.exec(s) {
                        Ok(()) => {}
                        Err(Ctl::Err(e)) => return Err(e),
                        Err(Ctl::Ret(v)) => return Ok(v),
                        Err(_) => return Err(Error::new(Pos::default(), "`break`/`continue` outside of a loop")),
                    }
                }
            }
        }
        if let Some(main) = self.funcs.get("main").cloned() {
            last = match self.call_fn(&main, Vec::new(), main.pos) {
                Ok(v) => v,
                Err(Ctl::Err(e)) => return Err(e),
                Err(_) => Value::Unit,
            };
        }
        Ok(last)
    }

    fn tick(&mut self, pos: Pos) -> R<()> {
        if self.fuel == 0 {
            return fail(pos, "execution limit exceeded (possible infinite loop)");
        }
        self.fuel -= 1;
        if self.fuel & 0x3ff == 0 && self.host.should_stop() {
            return fail(pos, "interrupted");
        }
        Ok(())
    }

    fn lookup(&self, name: &str) -> Option<&Slot> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }
    fn lookup_mut(&mut self, name: &str) -> Option<&mut Slot> {
        self.scopes.iter_mut().rev().find_map(|s| s.get_mut(name))
    }
    fn declare(&mut self, name: &str, value: Value, mutable: bool) {
        self.scopes.last_mut().expect("scope stack is never empty").insert(name.to_string(), Slot { value, mutable });
    }

    // ------------------------------------------------------------ statements

    /// Runs a block in a fresh scope. The value is that of a trailing expression without `;`.
    fn exec_block(&mut self, body: &[Stmt]) -> R<Value> {
        self.scopes.push(BTreeMap::new());
        for s in body {
            self.hoist(s);
        }
        let n = body.len();
        let mut result = Ok(Value::Unit);
        for (i, s) in body.iter().enumerate() {
            if i + 1 == n {
                if let Stmt::Expr(e, false) = s {
                    result = self.eval(e);
                    break;
                }
            }
            if let Err(c) = self.exec(s) {
                result = Err(c);
                break;
            }
        }
        self.scopes.pop();
        result
    }

    fn exec(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Let { name, mutable, ty, value, pos } => {
                self.tick(*pos)?;
                let mut v = self.eval(value)?;
                if let Some(t) = ty {
                    v = self.coerce(t, v, *pos, &format!("variable `{}`", name))?;
                }
                self.declare(name, v, *mutable);
                Ok(())
            }
            Stmt::Assign { target, op, value, pos } => {
                self.tick(*pos)?;
                let rhs = self.eval(value)?;
                self.assign(target, *op, rhs, *pos)
            }
            Stmt::Expr(e, _) => self.eval(e).map(|_| ()),
            Stmt::While { cond, body } => {
                while self.eval_bool(cond)? {
                    match self.exec_block(body) {
                        Ok(_) | Err(Ctl::Continue) => {}
                        Err(Ctl::Break) => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Stmt::Loop { body } => loop {
                self.tick(Pos::default())?;
                match self.exec_block(body) {
                    Ok(_) | Err(Ctl::Continue) => {}
                    Err(Ctl::Break) => return Ok(()),
                    Err(e) => return Err(e),
                }
            },
            Stmt::For { var, iter, body, pos } => {
                let items: Vec<Value> = match iter {
                    ForIter::Range(a, b, incl) => {
                        let (a, b) = (self.eval(a)?, self.eval(b)?);
                        match (a, b) {
                            (Value::Int(a), Value::Int(b)) => {
                                // Lazy: ranges never allocate.
                                let end = if *incl { b.saturating_add(1) } else { b };
                                let mut i = a;
                                while i < end {
                                    self.tick(*pos)?;
                                    match self.loop_body(var, Value::Int(i), body) {
                                        Ok(()) => {}
                                        Err(Ctl::Break) => break,
                                        Err(e) => return Err(e),
                                    }
                                    i += 1;
                                }
                                return Ok(());
                            }
                            _ => return fail(*pos, "range bounds must be int"),
                        }
                    }
                    ForIter::Each(e) => match self.eval(e)? {
                        Value::Array(items) => items,
                        Value::Str(s) => s.chars().map(|c| Value::Str(c.to_string())).collect(),
                        Value::Map(m) => m.into_iter().map(|(k, _)| k).collect(),
                        v => return fail(*pos, format!("`{}` is not iterable", v.type_name())),
                    },
                };
                for it in items {
                    self.tick(*pos)?;
                    match self.loop_body(var, it, body) {
                        Ok(()) => {}
                        Err(Ctl::Break) => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Stmt::Return(e, _) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Unit,
                };
                Err(Ctl::Ret(v))
            }
            Stmt::Break(_) => Err(Ctl::Break),
            Stmt::Continue(_) => Err(Ctl::Continue),
            Stmt::Fn(_) | Stmt::Struct(_) | Stmt::Enum(_) | Stmt::Impl { .. } => {
                self.hoist(s);
                Ok(())
            }
        }
    }

    fn loop_body(&mut self, var: &str, item: Value, body: &[Stmt]) -> R<()> {
        self.scopes.push(BTreeMap::new());
        self.declare(var, item, false);
        let mut r = Ok(());
        for s in body {
            self.hoist(s);
        }
        for s in body {
            if let Err(c) = self.exec(s) {
                r = Err(c);
                break;
            }
        }
        self.scopes.pop();
        match r {
            Err(Ctl::Continue) => Ok(()),
            other => other,
        }
    }

    fn eval_bool(&mut self, e: &Expr) -> R<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            v => fail(expr_pos(e), format!("expected bool in condition, found {}", v.type_name())),
        }
    }

    // ----------------------------------------------------------- assignment

    fn decompose(&mut self, e: &Expr) -> R<(String, Vec<Step>)> {
        match e {
            Expr::Var(n, _) => Ok((n.clone(), Vec::new())),
            Expr::Field(b, f, _) => {
                let (r, mut s) = self.decompose(b)?;
                s.push(Step::Field(f.clone()));
                Ok((r, s))
            }
            Expr::Index(b, i, _) => {
                let idx = self.eval(i)?;
                let (r, mut s) = self.decompose(b)?;
                s.push(Step::Index(idx));
                Ok((r, s))
            }
            _ => fail(expr_pos(e), "cannot assign to this expression"),
        }
    }

    fn is_place(e: &Expr) -> bool {
        match e {
            Expr::Var(..) => true,
            Expr::Field(b, ..) | Expr::Index(b, ..) => Self::is_place(b),
            _ => false,
        }
    }

    fn walk_ref<'a>(mut cur: &'a Value, steps: &[Step], pos: Pos) -> R<&'a Value> {
        for s in steps {
            cur = match (cur, s) {
                (Value::Struct(_, fields), Step::Field(n)) => match fields.iter().find(|f| &f.0 == n) {
                    Some(f) => &f.1,
                    None => return fail(pos, format!("no field `{}`", n)),
                },
                (Value::Array(a), Step::Index(Value::Int(i))) => match usize::try_from(*i).ok().and_then(|u| a.get(u)) {
                    Some(v) => v,
                    None => return fail(pos, format!("index out of bounds: len is {} but index is {}", a.len(), i)),
                },
                (Value::Map(m), Step::Index(k)) => match m.iter().find(|e| &e.0 == k) {
                    Some(e) => &e.1,
                    None => return fail(pos, format!("key {} not found in map", k)),
                },
                (v, _) => return fail(pos, format!("cannot index into a value of type {}", v.type_name())),
            };
        }
        Ok(cur)
    }

    fn walk_mut<'a>(mut cur: &'a mut Value, steps: &[Step], pos: Pos) -> R<&'a mut Value> {
        for s in steps {
            cur = match (cur, s) {
                (Value::Struct(_, fields), Step::Field(n)) => match fields.iter_mut().find(|f| &f.0 == n) {
                    Some(f) => &mut f.1,
                    None => return fail(pos, format!("no field `{}`", n)),
                },
                (Value::Array(a), Step::Index(Value::Int(i))) => {
                    let len = a.len();
                    match usize::try_from(*i).ok().and_then(|u| a.get_mut(u)) {
                        Some(v) => v,
                        None => return fail(pos, format!("index out of bounds: len is {} but index is {}", len, i)),
                    }
                }
                (Value::Map(m), Step::Index(k)) => match m.iter_mut().find(|e| &e.0 == k) {
                    Some(e) => &mut e.1,
                    None => return fail(pos, format!("key {} not found in map", k)),
                },
                (v, _) => return fail(pos, format!("cannot index into a value of type {}", v.type_name())),
            };
        }
        Ok(cur)
    }

    fn mutable_root(&mut self, root: &str, pos: Pos) -> R<&mut Value> {
        match self.lookup_mut(root) {
            None => fail(pos, format!("cannot find value `{}` in this scope", root)),
            Some(slot) if !slot.mutable => fail(
                pos,
                format!("cannot assign twice to immutable variable `{}` (help: declare it with `let mut {}`)", root, root),
            ),
            Some(slot) => Ok(&mut slot.value),
        }
    }

    fn store(&mut self, root: &str, steps: &[Step], v: Value, pos: Pos) -> R<()> {
        let rv = self.mutable_root(root, pos)?;
        let Some((last, init)) = steps.split_last() else {
            *rv = v;
            return Ok(());
        };
        let parent = Self::walk_mut(rv, init, pos)?;
        match (parent, last) {
            (Value::Struct(_, fields), Step::Field(n)) => match fields.iter_mut().find(|f| &f.0 == n) {
                Some(f) => f.1 = v,
                None => return fail(pos, format!("no field `{}`", n)),
            },
            (Value::Array(a), Step::Index(Value::Int(i))) => {
                let len = a.len();
                match usize::try_from(*i).ok().and_then(|u| a.get_mut(u)) {
                    Some(slot) => *slot = v,
                    None => return fail(pos, format!("index out of bounds: len is {} but index is {}", len, i)),
                }
            }
            (Value::Map(m), Step::Index(k)) => match m.iter_mut().find(|e| &e.0 == k) {
                Some(e) => e.1 = v,
                None => m.push((k.clone(), v)),
            },
            (p, _) => return fail(pos, format!("cannot assign into a value of type {}", p.type_name())),
        }
        Ok(())
    }

    fn assign(&mut self, target: &Expr, op: Option<BinOp>, rhs: Value, pos: Pos) -> R<()> {
        let (root, steps) = self.decompose(target)?;
        let newv = match op {
            Some(o) => {
                let rv = self.lookup(&root).map(|s| &s.value);
                let old = match rv {
                    Some(v) => Self::walk_ref(v, &steps, pos)?.clone(),
                    None => return fail(pos, format!("cannot find value `{}` in this scope", root)),
                };
                self.binop(o, old, rhs, pos)?
            }
            None => rhs,
        };
        self.store(&root, &steps, newv, pos)
    }

    // ----------------------------------------------------------- expressions

    pub fn eval(&mut self, e: &Expr) -> R<Value> {
        self.tick(expr_pos(e))?;
        match e {
            Expr::Int(v) => Ok(Value::Int(*v)),
            Expr::Float(v) => Ok(Value::Float(*v)),
            Expr::Str(s) => Ok(Value::Str(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Var(n, pos) => {
                if let Some(s) = self.lookup(n) {
                    return Ok(s.value.clone());
                }
                match n.as_str() {
                    "None" => Ok(none()),
                    "PI" => Ok(Value::Float(PI)),
                    "E" => Ok(Value::Float(2.718281828459045)),
                    _ if self.funcs.contains_key(n) => Ok(Value::FnRef(n.clone())),
                    _ => fail(*pos, format!("cannot find value `{}` in this scope", n)),
                }
            }
            Expr::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.eval(it)?);
                }
                Ok(Value::Array(out))
            }
            Expr::Map(items) => {
                let mut out: Vec<(Value, Value)> = Vec::new();
                for (k, v) in items {
                    let (k, v) = (self.eval(k)?, self.eval(v)?);
                    if !matches!(k, Value::Str(_) | Value::Int(_) | Value::Bool(_)) {
                        return fail(expr_pos(e), "map keys must be str, int or bool");
                    }
                    match out.iter_mut().find(|x| x.0 == k) {
                        Some(x) => x.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(Value::Map(out))
            }
            Expr::Index(base, idx, pos) => {
                let i = self.eval(idx)?;
                // Fast path: index a variable in place without cloning the container.
                if let Expr::Var(n, _) = &**base {
                    if let Some(slot) = self.lookup(n) {
                        match (&slot.value, &i) {
                            (Value::Array(a), Value::Int(iv)) => {
                                return match usize::try_from(*iv).ok().and_then(|u| a.get(u)) {
                                    Some(v) => Ok(v.clone()),
                                    None => fail(*pos, format!("index out of bounds: len is {} but index is {}", a.len(), iv)),
                                };
                            }
                            (Value::Map(m), k) => {
                                return match m.iter().find(|e| &e.0 == k) {
                                    Some(e) => Ok(e.1.clone()),
                                    None => fail(*pos, format!("key {} not found in map", k)),
                                };
                            }
                            _ => {}
                        }
                    }
                }
                let b = self.eval(base)?;
                match (b, i) {
                    (Value::Array(items), Value::Int(i)) => {
                        let len = items.len();
                        usize::try_from(i)
                            .ok()
                            .and_then(|u| items.into_iter().nth(u))
                            .ok_or_else(|| Ctl::Err(Error::new(*pos, format!("index out of bounds: len is {} but index is {}", len, i))))
                    }
                    (Value::Map(m), k) => m
                        .into_iter()
                        .find(|e| e.0 == k)
                        .map(|e| e.1)
                        .ok_or_else(|| Ctl::Err(Error::new(*pos, format!("key {} not found in map", k)))),
                    (Value::Str(s), Value::Int(i)) => usize::try_from(i)
                        .ok()
                        .and_then(|u| s.chars().nth(u))
                        .map(|c| Value::Str(c.to_string()))
                        .ok_or_else(|| Ctl::Err(Error::new(*pos, format!("string index {} out of bounds", i)))),
                    (b, i) => fail(*pos, format!("cannot index {} with {}", b.type_name(), i.type_name())),
                }
            }
            Expr::Field(base, name, pos) => {
                if let Expr::Var(n, _) = &**base {
                    if let Some(Slot { value: Value::Struct(_, fields), .. }) = self.lookup(n) {
                        return match fields.iter().find(|f| &f.0 == name) {
                            Some(f) => Ok(f.1.clone()),
                            None => fail(*pos, format!("no field `{}`", name)),
                        };
                    }
                }
                match self.eval(base)? {
                    Value::Struct(sn, fields) => fields
                        .into_iter()
                        .find(|f| &f.0 == name)
                        .map(|f| f.1)
                        .ok_or_else(|| Ctl::Err(Error::new(*pos, format!("struct `{}` has no field `{}`", sn, name)))),
                    v => fail(*pos, format!("cannot access field `{}` on a value of type {}", name, v.type_display())),
                }
            }
            Expr::Unary(op, inner, pos) => {
                let v = self.eval(inner)?;
                match (op, v) {
                    (UnOp::Neg, Value::Int(i)) => i.checked_neg().map(Value::Int).ok_or_else(|| Ctl::Err(Error::new(*pos, "integer overflow"))),
                    (UnOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
                    (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    (op, v) => fail(*pos, format!("cannot apply unary `{}` to {}", if *op == UnOp::Neg { "-" } else { "!" }, v.type_name())),
                }
            }
            Expr::Binary(BinOp::And, l, r, _) => Ok(Value::Bool(self.eval_bool(l)? && self.eval_bool(r)?)),
            Expr::Binary(BinOp::Or, l, r, _) => Ok(Value::Bool(self.eval_bool(l)? || self.eval_bool(r)?)),
            Expr::Binary(op, l, r, pos) => {
                let (l, r) = (self.eval(l)?, self.eval(r)?);
                self.binop(*op, l, r, *pos)
            }
            Expr::Range(a, b, incl, pos) => match (self.eval(a)?, self.eval(b)?) {
                (Value::Int(a), Value::Int(b)) => {
                    let end = if *incl { b.saturating_add(1) } else { b };
                    if end.saturating_sub(a) > 1_000_000 {
                        return fail(*pos, "range is too large to materialise (use it in a `for` loop instead)");
                    }
                    Ok(Value::Array((a..end).map(Value::Int).collect()))
                }
                _ => fail(*pos, "range bounds must be int"),
            },
            Expr::Call(name, args, pos) => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                self.call_name(name, vals, *pos)
            }
            Expr::PathCall(ty, member, args, pos) => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                if let Some(def) = self.enums.get(ty) {
                    if let Some((_, arity)) = def.variants.iter().find(|v| &v.0 == member) {
                        if *arity != vals.len() {
                            return fail(*pos, format!("variant `{}::{}` takes {} value(s) but {} were supplied", ty, member, arity, vals.len()));
                        }
                        return Ok(Value::Enum { ty: ty.clone(), variant: member.clone(), payload: vals });
                    }
                }
                if let Some(f) = self.methods.get(&(ty.clone(), member.clone())).cloned() {
                    return self.call_fn(&f, vals, *pos);
                }
                fail(*pos, format!("no variant or associated function `{}::{}`", ty, member))
            }
            Expr::Path(ty, member, pos) => match self.enums.get(ty).and_then(|d| d.variants.iter().find(|v| &v.0 == member)) {
                Some((_, 0)) => Ok(Value::Enum { ty: ty.clone(), variant: member.clone(), payload: Vec::new() }),
                Some((_, n)) => fail(*pos, format!("variant `{}::{}` needs {} value(s); call it like a function", ty, member, n)),
                None => fail(*pos, format!("no variant `{}::{}`", ty, member)),
            },
            Expr::Method(recv, name, args, pos) => self.eval_method(recv, name, args, *pos),
            Expr::StructLit(name, fields, pos) => {
                let def = self.structs.get(name).cloned().ok_or_else(|| Ctl::Err(Error::new(*pos, format!("cannot find struct `{}`", name))))?;
                let mut vals: Vec<(String, Value)> = Vec::new();
                for (f, e) in fields {
                    let v = self.eval(e)?;
                    let Some((_, ty)) = def.fields.iter().find(|d| &d.0 == f) else {
                        return fail(*pos, format!("struct `{}` has no field `{}`", name, f));
                    };
                    let v = match ty {
                        Some(t) => self.coerce(t, v, *pos, &format!("field `{}.{}`", name, f))?,
                        None => v,
                    };
                    vals.push((f.clone(), v));
                }
                // Store in declaration order; require every field.
                let mut ordered = Vec::with_capacity(def.fields.len());
                for (f, _) in &def.fields {
                    match vals.iter().position(|v| &v.0 == f) {
                        Some(i) => ordered.push(vals.swap_remove(i)),
                        None => return fail(*pos, format!("missing field `{}` in `{}` literal", f, name)),
                    }
                }
                Ok(Value::Struct(name.clone(), ordered))
            }
            Expr::Closure(def) => {
                let mut names = BTreeSet::new();
                collect_vars(&def.body, &mut names);
                let mut env = Vec::new();
                for n in names {
                    if def.params.contains(&n) {
                        continue;
                    }
                    if let Some(s) = self.lookup(&n) {
                        env.push((n, s.value.clone()));
                    }
                }
                Ok(Value::Closure(Rc::new(ClosureVal { def: def.clone(), env })))
            }
            Expr::If(cond, then, els) => {
                if self.eval_bool(cond)? {
                    self.exec_block(then)
                } else if let Some(e) = els {
                    self.eval(e)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Block(b) => self.exec_block(b),
            Expr::Match(scrut, arms, pos) => {
                let v = self.eval(scrut)?;
                for arm in arms {
                    let mut binds = Vec::new();
                    if !self.match_pat(&arm.pat, &v, &mut binds, *pos)? {
                        continue;
                    }
                    self.scopes.push(BTreeMap::new());
                    for (n, bv) in binds {
                        self.declare(&n, bv, false);
                    }
                    let guard_ok = match &arm.guard {
                        Some(g) => self.eval_bool(g),
                        None => Ok(true),
                    };
                    let r = match guard_ok {
                        Ok(true) => Some(self.eval(&arm.body)),
                        Ok(false) => None,
                        Err(e) => Some(Err(e)),
                    };
                    self.scopes.pop();
                    if let Some(r) = r {
                        return r;
                    }
                }
                fail(*pos, format!("non-exhaustive match: no arm matches {}", v))
            }
            Expr::Try(inner, pos) => match self.eval(inner)? {
                Value::Enum { ty, variant, mut payload } if ty == "Option" => {
                    if variant == "Some" {
                        Ok(payload.pop().unwrap_or(Value::Unit))
                    } else {
                        Err(Ctl::Ret(none()))
                    }
                }
                Value::Enum { ty, variant, mut payload } if ty == "Result" => {
                    if variant == "Ok" {
                        Ok(payload.pop().unwrap_or(Value::Unit))
                    } else {
                        Err(Ctl::Ret(Value::Enum { ty, variant, payload }))
                    }
                }
                v => fail(*pos, format!("the `?` operator needs an Option or Result, found {}", v.type_display())),
            },
        }
    }

    fn match_pat(&mut self, pat: &Pat, v: &Value, binds: &mut Vec<(String, Value)>, pos: Pos) -> R<bool> {
        Ok(match (pat, v) {
            (Pat::Wild, _) => true,
            (Pat::Bind(n), v) => {
                binds.push((n.clone(), v.clone()));
                true
            }
            (Pat::Int(a), Value::Int(b)) => a == b,
            (Pat::Str(a), Value::Str(b)) => a == b,
            (Pat::Bool(a), Value::Bool(b)) => a == b,
            (Pat::Or(alts), v) => {
                for a in alts {
                    let mut b = Vec::new();
                    if self.match_pat(a, v, &mut b, pos)? {
                        binds.extend(b);
                        return Ok(true);
                    }
                }
                false
            }
            (Pat::Variant { ty, name, args }, Value::Enum { ty: vt, variant, payload }) => {
                let prelude = matches!(name.as_str(), "Some" | "None" | "Ok" | "Err");
                if let Some(t) = ty {
                    if t != vt {
                        return Ok(false);
                    }
                } else if !prelude && !self.enums.contains_key(vt) {
                    return fail(pos, format!("unknown variant `{}`", name));
                }
                if name != variant || args.len() != payload.len() {
                    return Ok(false);
                }
                for (p, pv) in args.iter().zip(payload) {
                    if !self.match_pat(p, pv, binds, pos)? {
                        return Ok(false);
                    }
                }
                true
            }
            _ => false,
        })
    }

    // -------------------------------------------------------------- calls

    fn eval_method(&mut self, recv: &Expr, name: &str, args: &[Expr], pos: Pos) -> R<Value> {
        let place = if Self::is_place(recv) { Some(self.decompose(recv)?) } else { None };
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.eval(a)?);
        }
        if let Some((root, steps)) = &place {
            // What kind of value is the receiver? (inspect without cloning)
            let kind: Option<(String, bool)> = match self.lookup(root).map(|s| &s.value) {
                Some(v) => match Self::walk_ref(v, steps, pos)? {
                    Value::Struct(n, _) => Some((n.clone(), true)),
                    Value::Enum { ty, .. } => Some((ty.clone(), true)),
                    Value::Array(_) | Value::Map(_) | Value::Str(_) => Some((String::new(), false)),
                    _ => None,
                },
                None => return fail(pos, format!("cannot find value `{}` in this scope", root)),
            };
            match kind {
                Some((ty, true)) => {
                    if let Some(m) = self.methods.get(&(ty.clone(), name.to_string())).cloned() {
                        let recv_val = Self::walk_ref(&self.lookup(root).unwrap().value, steps, pos)?.clone();
                        let mut all = vec![recv_val];
                        all.extend(vals);
                        let writes_back = m.params.first().is_some_and(|p| p.name == "self" && p.mutable);
                        let (ret, new_self) = self.call_fn_with_self(&m, all, pos)?;
                        if writes_back {
                            if let Some(ns) = new_self {
                                self.store(root, steps, ns, pos)?;
                            }
                        }
                        return Ok(ret);
                    }
                }
                Some((_, false)) if MUTATING.contains(&name) => {
                    let rv = self.mutable_root(root, pos)?;
                    let target = Self::walk_mut(rv, steps, pos)?;
                    return Self::mutate(target, name, vals, pos);
                }
                _ => {}
            }
        }
        let rv = match &place {
            Some((root, steps)) => Self::walk_ref(&self.lookup(root).ok_or_else(|| Ctl::Err(Error::new(pos, "internal: lost variable")))?.value, steps, pos)?.clone(),
            None => self.eval(recv)?,
        };
        if let Value::Struct(n, _) | Value::Enum { ty: n, .. } = &rv {
            if let Some(m) = self.methods.get(&(n.clone(), name.to_string())).cloned() {
                let mut all = vec![rv];
                all.extend(vals);
                return self.call_fn(&m, all, pos);
            }
        }
        let mut all = vec![rv];
        all.extend(vals);
        self.call_name(name, all, pos)
    }

    /// In-place container methods (`xs.push(v)`, `m.insert(k, v)`, ...).
    fn mutate(target: &mut Value, name: &str, args: Vec<Value>, pos: Pos) -> R<Value> {
        let mut it = args.into_iter();
        match (target, name) {
            (Value::Array(a), "push") => {
                a.push(it.next().ok_or_else(|| Ctl::Err(Error::new(pos, "`push` needs a value")))?);
                Ok(Value::Unit)
            }
            (Value::Array(a), "pop") => Ok(a.pop().map_or_else(none, some)),
            (Value::Array(a), "clear") => {
                a.clear();
                Ok(Value::Unit)
            }
            (Value::Array(a), "reverse") => {
                a.reverse();
                Ok(Value::Unit)
            }
            (Value::Array(a), "extend") => match it.next() {
                Some(Value::Array(b)) => {
                    a.extend(b);
                    Ok(Value::Unit)
                }
                _ => fail(pos, "`extend` needs an array"),
            },
            (Value::Array(a), "insert") => match (it.next(), it.next()) {
                (Some(Value::Int(i)), Some(v)) if i >= 0 && (i as usize) <= a.len() => {
                    a.insert(i as usize, v);
                    Ok(Value::Unit)
                }
                _ => fail(pos, "`insert` needs (index, value) with index <= len"),
            },
            (Value::Array(a), "remove") => match it.next() {
                Some(Value::Int(i)) if i >= 0 && (i as usize) < a.len() => Ok(a.remove(i as usize)),
                _ => fail(pos, "`remove` needs a valid index"),
            },
            (Value::Array(a), "sort") => {
                Self::sort_values(a, pos)?;
                Ok(Value::Unit)
            }
            (Value::Map(m), "insert") => match (it.next(), it.next()) {
                (Some(k), Some(v)) if matches!(k, Value::Str(_) | Value::Int(_) | Value::Bool(_)) => {
                    match m.iter_mut().find(|e| e.0 == k) {
                        Some(e) => e.1 = v,
                        None => m.push((k, v)),
                    }
                    Ok(Value::Unit)
                }
                _ => fail(pos, "`insert` needs (key, value) with a str/int/bool key"),
            },
            (Value::Map(m), "remove") => match it.next() {
                Some(k) => match m.iter().position(|e| e.0 == k) {
                    Some(i) => Ok(some(m.remove(i).1)),
                    None => Ok(none()),
                },
                None => fail(pos, "`remove` needs a key"),
            },
            (Value::Map(m), "clear") => {
                m.clear();
                Ok(Value::Unit)
            }
            (Value::Str(s), "clear") => {
                s.clear();
                Ok(Value::Unit)
            }
            (Value::Str(s), "push") => match it.next() {
                Some(Value::Str(t)) => {
                    s.push_str(&t);
                    Ok(Value::Unit)
                }
                _ => fail(pos, "`push` on a str needs a str"),
            },
            (v, n) => fail(pos, format!("`{}` is not available on {}", n, v.type_name())),
        }
    }

    fn sort_values(a: &mut [Value], pos: Pos) -> R<()> {
        if a.iter().all(|v| matches!(v, Value::Int(_) | Value::Float(_))) {
            let key = |v: &Value| match v {
                Value::Int(i) => *i as f64,
                Value::Float(f) => *f,
                _ => 0.0,
            };
            a.sort_by(|x, y| key(x).partial_cmp(&key(y)).unwrap_or(core::cmp::Ordering::Equal));
        } else if a.iter().all(|v| matches!(v, Value::Str(_))) {
            a.sort_by(|x, y| match (x, y) {
                (Value::Str(x), Value::Str(y)) => x.cmp(y),
                _ => core::cmp::Ordering::Equal,
            });
        } else {
            return fail(pos, "`sort` needs an array of all numbers or all strs");
        }
        Ok(())
    }

    fn coerce(&self, t: &Type, v: Value, pos: Pos, what: &str) -> R<Value> {
        let ok = match (t, &v) {
            (Type::Float, Value::Int(i)) => return Ok(Value::Float(*i as f64)),
            (Type::Int, Value::Int(_)) | (Type::Float, Value::Float(_)) | (Type::Str, Value::Str(_)) | (Type::Bool, Value::Bool(_)) => true,
            (Type::Array, Value::Array(_)) | (Type::Map, Value::Map(_)) | (Type::Unit, Value::Unit) => true,
            (Type::Fn, Value::Closure(_) | Value::FnRef(_)) => true,
            (Type::Named(n), Value::Struct(sn, _)) => n == sn,
            (Type::Named(n), Value::Enum { ty, .. }) => n == ty,
            _ => false,
        };
        if ok {
            Ok(v)
        } else {
            fail(pos, format!("mismatched types: {} expects {}, found {}", what, t.name(), v.type_display()))
        }
    }

    fn call_fn(&mut self, f: &Rc<FnDef>, args: Vec<Value>, pos: Pos) -> R<Value> {
        self.call_fn_with_self(f, args, pos).map(|r| r.0)
    }

    /// Calls a user function; also returns the final value of `self` (for `mut self` write-back).
    fn call_fn_with_self(&mut self, f: &Rc<FnDef>, args: Vec<Value>, pos: Pos) -> R<(Value, Option<Value>)> {
        if args.len() != f.params.len() {
            return fail(pos, format!("function `{}` takes {} argument(s) but {} were supplied", f.name, f.params.len(), args.len()));
        }
        if self.depth >= self.limits.max_depth {
            return fail(pos, format!("recursion limit of {} exceeded", self.limits.max_depth));
        }
        let mut frame = BTreeMap::new();
        for (p, v) in f.params.iter().zip(args) {
            let v = match &p.ty {
                Some(t) => self.coerce(t, v, pos, &format!("parameter `{}` of `{}`", p.name, f.name))?,
                None => v,
            };
            frame.insert(p.name.clone(), Slot { value: v, mutable: p.mutable });
        }
        let saved = core::mem::replace(&mut self.scopes, vec![frame]);
        self.depth += 1;
        let result = self.exec_block(&f.body);
        self.depth -= 1;
        let new_self = self.scopes.first().and_then(|s| s.get("self")).map(|s| s.value.clone());
        self.scopes = saved;
        let v = match result {
            Ok(v) | Err(Ctl::Ret(v)) => v,
            Err(Ctl::Err(e)) => return Err(Ctl::Err(e)),
            Err(_) => return fail(f.pos, "`break`/`continue` outside of a loop"),
        };
        let v = match &f.ret {
            Some(t) => self.coerce(t, v, f.pos, &format!("return value of `{}`", f.name))?,
            None => v,
        };
        Ok((v, new_self))
    }

    pub fn call_value(&mut self, f: &Value, args: Vec<Value>, pos: Pos) -> R<Value> {
        match f {
            Value::FnRef(n) => self.call_name(n, args, pos),
            Value::Closure(c) => {
                if args.len() != c.def.params.len() {
                    return fail(pos, format!("closure takes {} argument(s) but {} were supplied", c.def.params.len(), args.len()));
                }
                if self.depth >= self.limits.max_depth {
                    return fail(pos, format!("recursion limit of {} exceeded", self.limits.max_depth));
                }
                let mut frame = BTreeMap::new();
                for (n, v) in &c.env {
                    frame.insert(n.clone(), Slot { value: v.clone(), mutable: false });
                }
                for (n, v) in c.def.params.iter().zip(args) {
                    frame.insert(n.clone(), Slot { value: v, mutable: false });
                }
                let saved = core::mem::replace(&mut self.scopes, vec![frame]);
                self.depth += 1;
                let r = self.eval(&c.def.body);
                self.depth -= 1;
                self.scopes = saved;
                match r {
                    Ok(v) | Err(Ctl::Ret(v)) => Ok(v),
                    Err(e) => Err(e),
                }
            }
            v => fail(pos, format!("`{}` is not callable", v.type_display())),
        }
    }

    fn call_name(&mut self, name: &str, args: Vec<Value>, pos: Pos) -> R<Value> {
        // A local variable holding a closure / function reference wins.
        if let Some(Slot { value: f @ (Value::Closure(_) | Value::FnRef(_)), .. }) = self.lookup(name) {
            let f = f.clone();
            return self.call_value(&f, args, pos);
        }
        if let Some(v) = self.builtin(name, &args, pos)? {
            return Ok(v);
        }
        if let Some(f) = self.funcs.get(name).cloned() {
            return self.call_fn(&f, args, pos);
        }
        match self.host.ext_call(name, &args) {
            Some(Ok(v)) => Ok(v),
            Some(Err(m)) => fail(pos, m),
            None => fail(pos, format!("cannot find function `{}`", name)),
        }
    }

    // ------------------------------------------------------------ builtins

    fn format(&self, fmt: &str, args: &[Value], pos: Pos) -> R<String> {
        let mut out = String::new();
        let mut it = fmt.chars().peekable();
        let mut next = 0;
        while let Some(c) = it.next() {
            match c {
                '{' if it.peek() == Some(&'{') => {
                    it.next();
                    out.push('{');
                }
                '}' if it.peek() == Some(&'}') => {
                    it.next();
                    out.push('}');
                }
                '{' => {
                    let mut spec = String::new();
                    for ch in it.by_ref() {
                        if ch == '}' {
                            break;
                        }
                        spec.push(ch);
                    }
                    let arg = args.get(next).ok_or_else(|| Ctl::Err(Error::new(pos, "format string has more `{}` than arguments")))?;
                    next += 1;
                    match (spec.strip_prefix(":."), arg) {
                        (Some(p), Value::Float(f)) => {
                            let prec: usize = p.parse().map_err(|_| Ctl::Err(Error::new(pos, "bad precision in format string")))?;
                            out.push_str(&format!("{:.*}", prec.min(12), f));
                        }
                        (Some(p), Value::Int(i)) => {
                            let prec: usize = p.parse().unwrap_or(0);
                            out.push_str(&format!("{:.*}", prec.min(12), *i as f64));
                        }
                        _ => out.push_str(&arg.to_string()),
                    }
                }
                c => out.push(c),
            }
        }
        Ok(out)
    }

    fn num(v: &Value) -> Option<f64> {
        match v {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// `Ok(None)` means "not a builtin".
    fn builtin(&mut self, name: &str, args: &[Value], pos: Pos) -> R<Option<Value>> {
        let argc = |n: usize| -> R<()> {
            if args.len() != n {
                fail(pos, format!("`{}` takes {} argument(s) but {} were supplied", name, n, args.len()))
            } else {
                Ok(())
            }
        };
        let bad = |what: &str| -> R<Option<Value>> { fail(pos, format!("`{}` expects {}", name, what)) };
        let v = match (name, args) {
            ("print", _) | ("println", _) => {
                let mut s = String::new();
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        s.push(' ');
                    }
                    s.push_str(&a.to_string());
                }
                if name == "println" {
                    s.push('\n');
                }
                self.host.write(&s);
                Value::Unit
            }
            ("format", [Value::Str(f), rest @ ..]) => Value::Str(self.format(f, rest, pos)?),
            ("len", _) => {
                argc(1)?;
                match &args[0] {
                    Value::Array(a) => Value::Int(a.len() as i64),
                    Value::Str(s) => Value::Int(s.chars().count() as i64),
                    Value::Map(m) => Value::Int(m.len() as i64),
                    v => return fail(pos, format!("`len` is not defined for {}", v.type_name())),
                }
            }
            ("push", [Value::Array(a), v]) => {
                let mut a = a.clone();
                a.push(v.clone());
                Value::Array(a)
            }
            ("pop", [Value::Array(a)]) if !a.is_empty() => {
                let mut a = a.clone();
                a.pop();
                Value::Array(a)
            }
            ("pop", _) => return bad("a non-empty array"),
            ("str", [v]) => Value::Str(v.to_string()),
            ("int", [v]) => match v {
                Value::Int(i) => Value::Int(*i),
                Value::Bool(b) => Value::Int(*b as i64),
                Value::Float(f) if f.is_finite() && f.abs() < 9.2e18 => Value::Int(*f as i64),
                Value::Float(_) => return fail(pos, "float is out of range for int"),
                Value::Str(s) => Value::Int(s.trim().parse::<i64>().map_err(|_| Ctl::Err(Error::new(pos, format!("cannot parse `{}` as int", s))))?),
                v => return fail(pos, format!("cannot convert {} to int", v.type_name())),
            },
            ("float", [v]) => match v {
                Value::Int(i) => Value::Float(*i as f64),
                Value::Float(f) => Value::Float(*f),
                Value::Str(s) => Value::Float(parse_float(s).ok_or_else(|| Ctl::Err(Error::new(pos, format!("cannot parse `{}` as float", s))))?),
                v => return fail(pos, format!("cannot convert {} to float", v.type_name())),
            },
            ("parse_int", [Value::Str(s)]) => match s.trim().parse::<i64>() {
                Ok(i) => ok(Value::Int(i)),
                Err(_) => errv(Value::Str(format!("invalid integer `{}`", s))),
            },
            ("parse_float", [Value::Str(s)]) => match parse_float(s) {
                Some(f) => ok(Value::Float(f)),
                None => errv(Value::Str(format!("invalid number `{}`", s))),
            },
            ("type_of", [v]) => Value::Str(v.type_display()),
            ("assert", _) => {
                if args.is_empty() || args.len() > 2 {
                    return fail(pos, "`assert` expects (cond) or (cond, message)");
                }
                match &args[0] {
                    Value::Bool(true) => Value::Unit,
                    Value::Bool(false) => {
                        return fail(pos, match args.get(1) {
                            Some(m) => format!("assertion failed: {}", m),
                            None => String::from("assertion failed"),
                        })
                    }
                    v => return fail(pos, format!("`assert` expects bool, found {}", v.type_name())),
                }
            }
            ("abs", [Value::Int(i)]) => Value::Int(i.checked_abs().ok_or_else(|| Ctl::Err(Error::new(pos, "integer overflow")))?),
            ("abs", [Value::Float(f)]) => Value::Float(if *f < 0.0 { -f } else { *f }),
            ("min", [a, b]) | ("max", [a, b]) => match (a, b) {
                (Value::Int(x), Value::Int(y)) => Value::Int(if name == "min" { *x.min(y) } else { *x.max(y) }),
                _ => match (Self::num(a), Self::num(b)) {
                    (Some(x), Some(y)) => Value::Float(if name == "min" { x.min(y) } else { x.max(y) }),
                    _ => return bad("numbers"),
                },
            },
            ("min", [Value::Array(a)]) | ("max", [Value::Array(a)]) => {
                let mut best: Option<&Value> = None;
                for x in a {
                    let (Some(xv), bv) = (Self::num(x), best.and_then(Self::num)) else { return bad("an array of numbers") };
                    if best.is_none() || (name == "min" && xv < bv.unwrap_or(xv)) || (name == "max" && xv > bv.unwrap_or(xv)) {
                        best = Some(x);
                    }
                }
                best.cloned().map_or_else(none, some)
            }
            ("sum", [Value::Array(a)]) => {
                if a.iter().all(|v| matches!(v, Value::Int(_))) {
                    let mut t: i64 = 0;
                    for v in a {
                        if let Value::Int(i) = v {
                            t = t.checked_add(*i).ok_or_else(|| Ctl::Err(Error::new(pos, "integer overflow")))?;
                        }
                    }
                    Value::Int(t)
                } else {
                    let mut t = 0.0;
                    for v in a {
                        t += Self::num(v).ok_or_else(|| Ctl::Err(Error::new(pos, "`sum` expects numbers")))?;
                    }
                    Value::Float(t)
                }
            }
            ("sqrt", [x]) => Value::Float(fsqrt(Self::num(x).ok_or_else(|| Ctl::Err(Error::new(pos, "`sqrt` expects a number")))?)),
            ("sin", [x]) => Value::Float(fsin(Self::num(x).ok_or_else(|| Ctl::Err(Error::new(pos, "`sin` expects a number")))?)),
            ("cos", [x]) => Value::Float(fsin(Self::num(x).ok_or_else(|| Ctl::Err(Error::new(pos, "`cos` expects a number")))? + PI / 2.0)),
            ("floor", [x]) => Value::Float(ffloor(Self::num(x).ok_or_else(|| Ctl::Err(Error::new(pos, "`floor` expects a number")))?)),
            ("ceil", [x]) => Value::Float(-ffloor(-Self::num(x).ok_or_else(|| Ctl::Err(Error::new(pos, "`ceil` expects a number")))?)),
            ("round", [x]) => Value::Float(ffloor(Self::num(x).ok_or_else(|| Ctl::Err(Error::new(pos, "`round` expects a number")))? + 0.5)),
            ("pow", [b, Value::Int(e)]) if *e >= 0 && *e <= 1024 => match b {
                Value::Int(bi) => {
                    let mut r: i64 = 1;
                    for _ in 0..*e {
                        r = r.checked_mul(*bi).ok_or_else(|| Ctl::Err(Error::new(pos, "integer overflow")))?;
                    }
                    Value::Int(r)
                }
                Value::Float(bf) => {
                    let mut r = 1.0;
                    for _ in 0..*e {
                        r *= bf;
                    }
                    Value::Float(r)
                }
                _ => return bad("(number, non-negative int)"),
            },
            ("range", [Value::Int(n)]) if *n >= 0 && *n <= 1_000_000 => Value::Array((0..*n).map(Value::Int).collect()),
            ("range", [Value::Int(a), Value::Int(b)]) if *b - *a <= 1_000_000 => Value::Array((*a..*b).map(Value::Int).collect()),
            ("range", _) => return bad("an int n, or (a, b), with at most 1000000 elements"),
            ("reverse", [Value::Array(a)]) => Value::Array(a.iter().rev().cloned().collect()),
            ("reverse", [Value::Str(s)]) => Value::Str(s.chars().rev().collect()),
            ("sort", [Value::Array(a)]) => {
                let mut a = a.clone();
                Self::sort_values(&mut a, pos)?;
                Value::Array(a)
            }
            ("slice", [Value::Array(a), Value::Int(i), Value::Int(j)]) => {
                if *i < 0 || j < i || *j as usize > a.len() {
                    return fail(pos, format!("slice {}..{} out of bounds (len {})", i, j, a.len()));
                }
                Value::Array(a[*i as usize..*j as usize].to_vec())
            }
            ("slice", [Value::Str(s), Value::Int(i), Value::Int(j)]) => {
                let chars: Vec<char> = s.chars().collect();
                if *i < 0 || j < i || *j as usize > chars.len() {
                    return fail(pos, format!("slice {}..{} out of bounds (len {})", i, j, chars.len()));
                }
                Value::Str(chars[*i as usize..*j as usize].iter().collect())
            }
            ("contains", [Value::Array(a), v]) => Value::Bool(a.contains(v)),
            ("contains", [Value::Str(s), Value::Str(t)]) => Value::Bool(s.contains(t.as_str())),
            ("contains", [Value::Map(m), k]) => Value::Bool(m.iter().any(|e| &e.0 == k)),
            ("has", [Value::Map(m), k]) => Value::Bool(m.iter().any(|e| &e.0 == k)),
            ("keys", [Value::Map(m)]) => Value::Array(m.iter().map(|e| e.0.clone()).collect()),
            ("values", [Value::Map(m)]) => Value::Array(m.iter().map(|e| e.1.clone()).collect()),
            ("items", [Value::Map(m)]) => Value::Array(m.iter().map(|e| Value::Array(vec![e.0.clone(), e.1.clone()])).collect()),
            ("get", [Value::Map(m), k]) => m.iter().find(|e| &e.0 == k).map_or_else(none, |e| some(e.1.clone())),
            ("get", [Value::Map(m), k, d]) => m.iter().find(|e| &e.0 == k).map_or_else(|| d.clone(), |e| e.1.clone()),
            ("get", [Value::Array(a), Value::Int(i)]) => usize::try_from(*i).ok().and_then(|u| a.get(u)).map_or_else(none, |v| some(v.clone())),
            ("split", [Value::Str(s), Value::Str(sep)]) if !sep.is_empty() => Value::Array(s.split(sep.as_str()).map(|p| Value::Str(p.to_string())).collect()),
            ("join", [Value::Array(a), Value::Str(sep)]) => {
                let parts: Vec<String> = a.iter().map(|v| v.to_string()).collect();
                Value::Str(parts.join(sep))
            }
            ("upper", [Value::Str(s)]) => Value::Str(s.to_uppercase()),
            ("lower", [Value::Str(s)]) => Value::Str(s.to_lowercase()),
            ("trim", [Value::Str(s)]) => Value::Str(s.trim().to_string()),
            ("starts_with", [Value::Str(s), Value::Str(t)]) => Value::Bool(s.starts_with(t.as_str())),
            ("ends_with", [Value::Str(s), Value::Str(t)]) => Value::Bool(s.ends_with(t.as_str())),
            ("replace", [Value::Str(s), Value::Str(a), Value::Str(b)]) if !a.is_empty() => Value::Str(s.replace(a.as_str(), b)),
            ("find", [Value::Str(s), Value::Str(t)]) => s.find(t.as_str()).map_or_else(none, |b| some(Value::Int(s[..b].chars().count() as i64))),
            ("repeat", [Value::Str(s), Value::Int(n)]) if *n >= 0 && (*n as usize) * s.len() <= 1 << 20 => Value::Str(s.repeat(*n as usize)),
            ("chars", [Value::Str(s)]) => Value::Array(s.chars().map(|c| Value::Str(c.to_string())).collect()),
            ("lines", [Value::Str(s)]) => Value::Array(s.lines().map(|l| Value::Str(l.to_string())).collect()),
            ("ord", [Value::Str(s)]) if s.chars().count() == 1 => Value::Int(s.chars().next().map_or(0, |c| c as i64)),
            ("chr", [Value::Int(i)]) => Value::Str(u32::try_from(*i).ok().and_then(char::from_u32).ok_or_else(|| Ctl::Err(Error::new(pos, "invalid code point")))?.to_string()),
            ("enumerate", [Value::Array(a)]) => Value::Array(a.iter().enumerate().map(|(i, v)| Value::Array(vec![Value::Int(i as i64), v.clone()])).collect()),
            ("zip", [Value::Array(a), Value::Array(b)]) => Value::Array(a.iter().zip(b).map(|(x, y)| Value::Array(vec![x.clone(), y.clone()])).collect()),
            ("is_some", [Value::Enum { ty, variant, .. }]) if ty == "Option" => Value::Bool(variant == "Some"),
            ("is_none", [Value::Enum { ty, variant, .. }]) if ty == "Option" => Value::Bool(variant == "None"),
            ("is_ok", [Value::Enum { ty, variant, .. }]) if ty == "Result" => Value::Bool(variant == "Ok"),
            ("is_err", [Value::Enum { ty, variant, .. }]) if ty == "Result" => Value::Bool(variant == "Err"),
            ("unwrap", [Value::Enum { ty, variant, payload }]) if ty == "Option" || ty == "Result" => {
                if variant == "Some" || variant == "Ok" {
                    payload[0].clone()
                } else {
                    return fail(pos, format!("called `unwrap` on {}{}", variant, payload.first().map_or(String::new(), |p| format!(": {}", p))));
                }
            }
            ("expect", [Value::Enum { variant, payload, .. }, Value::Str(msg)]) => {
                if variant == "Some" || variant == "Ok" {
                    payload[0].clone()
                } else {
                    return fail(pos, msg.clone());
                }
            }
            ("unwrap_or", [Value::Enum { variant, payload, .. }, d]) => {
                if variant == "Some" || variant == "Ok" {
                    payload[0].clone()
                } else {
                    d.clone()
                }
            }
            ("map", [Value::Array(a), f]) => {
                let mut out = Vec::with_capacity(a.len());
                for x in a {
                    out.push(self.call_value(f, vec![x.clone()], pos)?);
                }
                Value::Array(out)
            }
            ("filter", [Value::Array(a), f]) => {
                let mut out = Vec::new();
                for x in a {
                    if let Value::Bool(true) = self.call_value(f, vec![x.clone()], pos)? {
                        out.push(x.clone());
                    }
                }
                Value::Array(out)
            }
            ("fold", [Value::Array(a), init, f]) => {
                let mut acc = init.clone();
                for x in a {
                    acc = self.call_value(f, vec![acc, x.clone()], pos)?;
                }
                acc
            }
            ("any", [Value::Array(a), f]) | ("all", [Value::Array(a), f]) => {
                let want_any = name == "any";
                let mut result = !want_any;
                for x in a {
                    let hit = matches!(self.call_value(f, vec![x.clone()], pos)?, Value::Bool(true));
                    if want_any && hit {
                        result = true;
                        break;
                    }
                    if !want_any && !hit {
                        result = false;
                        break;
                    }
                }
                Value::Bool(result)
            }
            ("sort_by", [Value::Array(a), f]) => {
                let mut keyed: Vec<(Value, Value)> = Vec::with_capacity(a.len());
                for x in a {
                    keyed.push((self.call_value(f, vec![x.clone()], pos)?, x.clone()));
                }
                let mut keys: Vec<Value> = keyed.iter().map(|k| k.0.clone()).collect();
                Self::sort_values(&mut keys, pos)?;
                let mut out = Vec::with_capacity(a.len());
                let mut used = vec![false; keyed.len()];
                for k in &keys {
                    if let Some(i) = (0..keyed.len()).find(|&i| !used[i] && &keyed[i].0 == k) {
                        used[i] = true;
                        out.push(keyed[i].1.clone());
                    }
                }
                Value::Array(out)
            }
            ("Some", [v]) => some(v.clone()),
            ("Ok", [v]) => ok(v.clone()),
            ("Err", [v]) => errv(v.clone()),
            _ => return Ok(None),
        };
        Ok(Some(v))
    }

    // ----------------------------------------------------------- operators

    fn binop(&mut self, op: BinOp, l: Value, r: Value, pos: Pos) -> R<Value> {
        use core::cmp::Ordering;
        let cmp = |o: Ordering| -> Option<bool> {
            Some(match op {
                BinOp::Eq => o == Ordering::Equal,
                BinOp::Ne => o != Ordering::Equal,
                BinOp::Lt => o == Ordering::Less,
                BinOp::Le => o != Ordering::Greater,
                BinOp::Gt => o == Ordering::Greater,
                BinOp::Ge => o != Ordering::Less,
                _ => return None,
            })
        };
        let overflow = || Ctl::Err(Error::new(pos, "integer overflow"));
        let unsupported = |l: &Value, r: &Value| Ctl::Err(Error::new(pos, format!("unsupported operation: {} {} {}", l.type_name(), op.symbol(), r.type_name())));
        match (&l, &r) {
            (Value::Int(a), Value::Int(b)) => {
                let (a, b) = (*a, *b);
                Ok(Value::Int(match op {
                    BinOp::Add => a.checked_add(b).ok_or_else(overflow)?,
                    BinOp::Sub => a.checked_sub(b).ok_or_else(overflow)?,
                    BinOp::Mul => a.checked_mul(b).ok_or_else(overflow)?,
                    BinOp::Div | BinOp::Rem if b == 0 => return fail(pos, "attempt to divide by zero"),
                    BinOp::Div => a.checked_div(b).ok_or_else(overflow)?,
                    BinOp::Rem => a.checked_rem(b).ok_or_else(overflow)?,
                    _ => return cmp(a.cmp(&b)).map(Value::Bool).ok_or_else(|| unsupported(&l, &r)),
                }))
            }
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                // Mixed int/float arithmetic promotes to float.
                let (a, b) = (Self::num(&l).unwrap_or(0.0), Self::num(&r).unwrap_or(0.0));
                Ok(match op {
                    BinOp::Add => Value::Float(a + b),
                    BinOp::Sub => Value::Float(a - b),
                    BinOp::Mul => Value::Float(a * b),
                    BinOp::Div => Value::Float(a / b),
                    BinOp::Rem => Value::Float(a - ffloor(a / b) * b),
                    _ => Value::Bool(a.partial_cmp(&b).and_then(cmp).unwrap_or(op == BinOp::Ne)),
                })
            }
            (Value::Str(a), Value::Str(b)) => match op {
                BinOp::Add => {
                    let mut s = a.clone();
                    s.push_str(b);
                    Ok(Value::Str(s))
                }
                _ => cmp(a.cmp(b)).map(Value::Bool).ok_or_else(|| unsupported(&l, &r)),
            },
            (Value::Array(a), Value::Array(b)) if op == BinOp::Add => {
                let mut v = a.clone();
                v.extend(b.iter().cloned());
                Ok(Value::Array(v))
            }
            _ if matches!(op, BinOp::Eq | BinOp::Ne) && l.type_display() == r.type_display() => Ok(Value::Bool((l == r) == (op == BinOp::Eq))),
            _ => Err(unsupported(&l, &r)),
        }
    }
}
