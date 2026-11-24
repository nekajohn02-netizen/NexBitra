use crate::ast::*;
use crate::lexer::Pos;
use crate::Error;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Unit,
    Int(i64),
    Bool(bool),
    Str(String),
    Array(Vec<Value>),
}

impl Value {
    pub fn ty(&self) -> Type {
        match self {
            Value::Unit => Type::Unit,
            Value::Int(_) => Type::Int,
            Value::Bool(_) => Type::Bool,
            Value::Str(_) => Type::Str,
            Value::Array(_) => Type::Array,
        }
    }
    pub fn type_name(&self) -> &'static str {
        self.ty().name()
    }
    fn fmt_inner(&self, f: &mut fmt::Formatter<'_>, nested: bool) -> fmt::Result {
        match self {
            Value::Unit => f.write_str("()"),
            Value::Int(v) => write!(f, "{}", v),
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
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_inner(f, false)
    }
}

/// Everything the interpreter needs from the outside world.
/// The kernel and the host toolchain each provide their own implementation;
/// this is also the single choke point where capabilities are enforced.
pub trait Host {
    fn write(&mut self, s: &str);
    /// Polled periodically; return true to abort the program (e.g. Ctrl+C).
    fn should_stop(&mut self) -> bool {
        false
    }
    /// Host-provided functions (time, crypto, files, ...). Return `None` if the
    /// name is unknown; `Some(Err(..))` to deny (e.g. missing capability).
    fn ext_call(&mut self, _name: &str, _args: &[Value]) -> Option<Result<Value, String>> {
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum number of evaluation steps.
    pub fuel: u64,
    /// Maximum call depth.
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { fuel: 50_000_000, max_depth: 64 }
    }
}

struct Slot {
    value: Value,
    mutable: bool,
}

enum Flow {
    Normal,
    Ret(Value),
    Break,
    Continue,
}

pub struct Interpreter<'h> {
    host: &'h mut dyn Host,
    funcs: BTreeMap<String, Rc<FnDef>>,
    scopes: Vec<BTreeMap<String, Slot>>,
    fuel: u64,
    depth: usize,
    limits: Limits,
}

type R<T> = Result<T, Error>;

impl<'h> Interpreter<'h> {
    pub fn new(host: &'h mut dyn Host, limits: Limits) -> Self {
        Interpreter {
            host,
            funcs: BTreeMap::new(),
            scopes: vec![BTreeMap::new()],
            fuel: limits.fuel,
            depth: 0,
            limits,
        }
    }

    /// Runs a program. Top-level statements execute in order; afterwards
    /// `main()` is called automatically if it is defined.
    pub fn run(&mut self, prog: &[Stmt]) -> R<Value> {
        for s in prog {
            if let Stmt::Fn(f) = s {
                self.funcs.insert(f.name.clone(), f.clone());
            }
        }
        let mut last = Value::Unit;
        for s in prog {
            match s {
                Stmt::Expr(e, semi) => {
                    let v = self.eval(e)?;
                    last = if *semi { Value::Unit } else { v };
                }
                Stmt::Fn(_) => {}
                _ => {
                    last = Value::Unit;
                    match self.exec(s)? {
                        Flow::Normal => {}
                        Flow::Ret(v) => return Ok(v),
                        Flow::Break | Flow::Continue => {
                            return Err(Error::new(Pos::default(), "`break`/`continue` outside of a loop"))
                        }
                    }
                }
            }
        }
        if let Some(main) = self.funcs.get("main").cloned() {
            last = self.call_user(&main, Vec::new(), main.pos)?;
        }
        Ok(last)
    }

    fn tick(&mut self, pos: Pos) -> R<()> {
        if self.fuel == 0 {
            return Err(Error::new(pos, "execution limit exceeded (possible infinite loop)"));
        }
        self.fuel -= 1;
        if self.fuel & 0x3ff == 0 && self.host.should_stop() {
            return Err(Error::new(pos, "interrupted"));
        }
        Ok(())
    }

    fn lookup(&self, name: &str) -> Option<&Slot> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn lookup_mut(&mut self, name: &str) -> Option<&mut Slot> {
        self.scopes.iter_mut().rev().find_map(|s| s.get_mut(name))
    }

    fn exec_block(&mut self, body: &[Stmt], bind: Option<(&str, Value)>) -> R<Flow> {
        let mut scope = BTreeMap::new();
        if let Some((n, v)) = bind {
            scope.insert(n.to_string(), Slot { value: v, mutable: false });
        }
        self.scopes.push(scope);
        let mut flow = Flow::Normal;
        for s in body {
            match self.exec(s) {
                Ok(Flow::Normal) => {}
                Ok(f) => {
                    flow = f;
                    break;
                }
                Err(e) => {
                    self.scopes.pop();
                    return Err(e);
                }
            }
        }
        self.scopes.pop();
        Ok(flow)
    }

    fn exec(&mut self, s: &Stmt) -> R<Flow> {
        match s {
            Stmt::Let { name, mutable, ty, value, pos } => {
                self.tick(*pos)?;
                let v = self.eval(value)?;
                if let Some(t) = ty {
                    check_type(*t, &v, *pos, &format!("variable `{}`", name))?;
                }
                self.scopes
                    .last_mut()
                    .expect("scope stack is never empty")
                    .insert(name.clone(), Slot { value: v, mutable: *mutable });
                Ok(Flow::Normal)
            }
            Stmt::Assign { name, indices, op, value, pos } => {
                self.tick(*pos)?;
                let rhs = self.eval(value)?;
                let mut idx = Vec::with_capacity(indices.len());
                for e in indices {
                    match self.eval(e)? {
                        Value::Int(i) => idx.push(i),
                        v => return Err(Error::new(*pos, format!("index must be int, found {}", v.type_name()))),
                    }
                }
                let slot = self
                    .lookup_mut(name)
                    .ok_or_else(|| Error::new(*pos, format!("cannot find value `{}` in this scope", name)))?;
                if !slot.mutable {
                    return Err(Error::new(
                        *pos,
                        format!("cannot assign twice to immutable variable `{}` (help: declare it with `let mut {}`)", name, name),
                    ));
                }
                let mut target = &mut slot.value;
                for i in idx {
                    target = match target {
                        Value::Array(items) => {
                            let len = items.len();
                            usize::try_from(i)
                                .ok()
                                .and_then(|u| items.get_mut(u))
                                .ok_or_else(|| Error::new(*pos, format!("index out of bounds: len is {} but index is {}", len, i)))?
                        }
                        v => return Err(Error::new(*pos, format!("cannot index into a value of type {}", v.type_name()))),
                    };
                }
                let new = match op {
                    Some(op) => binop(*op, target.clone(), rhs, *pos)?,
                    None => rhs,
                };
                *target = new;
                Ok(Flow::Normal)
            }
            Stmt::Expr(e, _) => {
                self.eval(e)?;
                Ok(Flow::Normal)
            }
            Stmt::If { cond, then, els } => {
                if self.eval_bool(cond)? {
                    self.exec_block(then, None)
                } else if let Some(els) = els {
                    self.exec_block(els, None)
                } else {
                    Ok(Flow::Normal)
                }
            }
            Stmt::While { cond, body } => {
                while self.eval_bool(cond)? {
                    match self.exec_block(body, None)? {
                        Flow::Break => break,
                        Flow::Ret(v) => return Ok(Flow::Ret(v)),
                        _ => {}
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::For { var, iter, body, pos } => {
                let items: Vec<Value> = match iter {
                    ForIter::Range(a, b) => {
                        let (a, b) = (self.eval(a)?, self.eval(b)?);
                        match (a, b) {
                            (Value::Int(a), Value::Int(b)) => {
                                // Iterate lazily for ranges to avoid huge allocations.
                                let mut i = a;
                                while i < b {
                                    self.tick(*pos)?;
                                    match self.exec_block(body, Some((var, Value::Int(i))))? {
                                        Flow::Break => break,
                                        Flow::Ret(v) => return Ok(Flow::Ret(v)),
                                        _ => {}
                                    }
                                    i += 1;
                                }
                                return Ok(Flow::Normal);
                            }
                            _ => return Err(Error::new(*pos, "range bounds must be int")),
                        }
                    }
                    ForIter::Each(e) => match self.eval(e)? {
                        Value::Array(items) => items,
                        Value::Str(s) => s.chars().map(|c| Value::Str(c.to_string())).collect(),
                        v => return Err(Error::new(*pos, format!("`{}` is not iterable", v.type_name()))),
                    },
                };
                for it in items {
                    self.tick(*pos)?;
                    match self.exec_block(body, Some((var, it)))? {
                        Flow::Break => break,
                        Flow::Ret(v) => return Ok(Flow::Ret(v)),
                        _ => {}
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::Return(e, _) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Unit,
                };
                Ok(Flow::Ret(v))
            }
            Stmt::Break(_) => Ok(Flow::Break),
            Stmt::Continue(_) => Ok(Flow::Continue),
            Stmt::Fn(f) => {
                self.funcs.insert(f.name.clone(), f.clone());
                Ok(Flow::Normal)
            }
        }
    }

    fn eval_bool(&mut self, e: &Expr) -> R<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            v => Err(Error::new(expr_pos(e), format!("expected bool in condition, found {}", v.type_name()))),
        }
    }

    pub fn eval(&mut self, e: &Expr) -> R<Value> {
        self.tick(expr_pos(e))?;
        match e {
            Expr::Int(v) => Ok(Value::Int(*v)),
            Expr::Str(s) => Ok(Value::Str(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Var(n, pos) => self
                .lookup(n)
                .map(|s| s.value.clone())
                .ok_or_else(|| Error::new(*pos, format!("cannot find value `{}` in this scope", n))),
            Expr::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.eval(it)?);
                }
                Ok(Value::Array(out))
            }
            Expr::Index(base, idx, pos) => {
                let i = self.eval(idx)?;
                if let (Expr::Var(n, vpos), Value::Int(iv)) = (&**base, &i) {
                    // Fast path: index in place, no clone of the container.
                    let slot = self
                        .lookup(n)
                        .ok_or_else(|| Error::new(*vpos, format!("cannot find value `{}` in this scope", n)))?;
                    if let Value::Array(items) = &slot.value {
                        return usize::try_from(*iv)
                            .ok()
                            .and_then(|u| items.get(u))
                            .cloned()
                            .ok_or_else(|| Error::new(*pos, format!("index out of bounds: len is {} but index is {}", items.len(), iv)));
                    }
                }
                let b = self.eval(base)?;
                match (b, i) {
                    (Value::Array(items), Value::Int(i)) => {
                        let len = items.len();
                        usize::try_from(i)
                            .ok()
                            .and_then(|u| items.into_iter().nth(u))
                            .ok_or_else(|| Error::new(*pos, format!("index out of bounds: len is {} but index is {}", len, i)))
                    }
                    (Value::Str(s), Value::Int(i)) => usize::try_from(i)
                        .ok()
                        .and_then(|u| s.chars().nth(u))
                        .map(|c| Value::Str(c.to_string()))
                        .ok_or_else(|| Error::new(*pos, format!("string index {} out of bounds", i))),
                    (b, i) => Err(Error::new(*pos, format!("cannot index {} with {}", b.type_name(), i.type_name()))),
                }
            }
            Expr::Unary(op, inner, pos) => {
                let v = self.eval(inner)?;
                match (op, v) {
                    (UnOp::Neg, Value::Int(i)) => i.checked_neg().map(Value::Int).ok_or_else(|| Error::new(*pos, "integer overflow")),
                    (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    (op, v) => Err(Error::new(
                        *pos,
                        format!("cannot apply unary `{}` to {}", if *op == UnOp::Neg { "-" } else { "!" }, v.type_name()),
                    )),
                }
            }
            Expr::Binary(BinOp::And, l, r, _) => Ok(Value::Bool(self.eval_bool(l)? && self.eval_bool(r)?)),
            Expr::Binary(BinOp::Or, l, r, _) => Ok(Value::Bool(self.eval_bool(l)? || self.eval_bool(r)?)),
            Expr::Binary(op, l, r, pos) => {
                let l = self.eval(l)?;
                let r = self.eval(r)?;
                binop(*op, l, r, *pos)
            }
            Expr::Call(name, args, pos) => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                self.call(name, vals, *pos)
            }
        }
    }

    fn call(&mut self, name: &str, args: Vec<Value>, pos: Pos) -> R<Value> {
        let argc = |n: usize| -> R<()> {
            if args.len() != n {
                Err(Error::new(pos, format!("`{}` takes {} argument(s) but {} were supplied", name, n, args.len())))
            } else {
                Ok(())
            }
        };
        match name {
            "print" | "println" => {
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
                Ok(Value::Unit)
            }
            "len" => {
                argc(1)?;
                match &args[0] {
                    Value::Array(a) => Ok(Value::Int(a.len() as i64)),
                    Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
                    v => Err(Error::new(pos, format!("`len` is not defined for {}", v.type_name()))),
                }
            }
            "push" => {
                argc(2)?;
                let mut it = args.into_iter();
                match (it.next(), it.next()) {
                    (Some(Value::Array(mut a)), Some(v)) => {
                        a.push(v);
                        Ok(Value::Array(a))
                    }
                    _ => Err(Error::new(pos, "`push` expects (array, value)")),
                }
            }
            "str" => {
                argc(1)?;
                Ok(Value::Str(args[0].to_string()))
            }
            "int" => {
                argc(1)?;
                match &args[0] {
                    Value::Int(i) => Ok(Value::Int(*i)),
                    Value::Bool(b) => Ok(Value::Int(*b as i64)),
                    Value::Str(s) => s
                        .trim()
                        .parse::<i64>()
                        .map(Value::Int)
                        .map_err(|_| Error::new(pos, format!("cannot parse `{}` as int", s))),
                    v => Err(Error::new(pos, format!("cannot convert {} to int", v.type_name()))),
                }
            }
            "type_of" => {
                argc(1)?;
                Ok(Value::Str(args[0].type_name().to_string()))
            }
            "assert" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(Error::new(pos, "`assert` expects (cond) or (cond, message)"));
                }
                match &args[0] {
                    Value::Bool(true) => Ok(Value::Unit),
                    Value::Bool(false) => Err(Error::new(
                        pos,
                        match args.get(1) {
                            Some(m) => format!("assertion failed: {}", m),
                            None => String::from("assertion failed"),
                        },
                    )),
                    v => Err(Error::new(pos, format!("`assert` expects bool, found {}", v.type_name()))),
                }
            }
            "abs" | "min" | "max" => {
                let ints: Option<Vec<i64>> = args.iter().map(|a| if let Value::Int(i) = a { Some(*i) } else { None }).collect();
                let ints = ints.ok_or_else(|| Error::new(pos, format!("`{}` expects int arguments", name)))?;
                match (name, ints.as_slice()) {
                    ("abs", [a]) => a.checked_abs().map(Value::Int).ok_or_else(|| Error::new(pos, "integer overflow")),
                    ("min", [a, b]) => Ok(Value::Int(*a.min(b))),
                    ("max", [a, b]) => Ok(Value::Int(*a.max(b))),
                    _ => Err(Error::new(pos, format!("wrong number of arguments to `{}`", name))),
                }
            }
            "pop" => match args.into_iter().next() {
                Some(Value::Array(mut a)) if !a.is_empty() => {
                    a.pop();
                    Ok(Value::Array(a))
                }
                _ => Err(Error::new(pos, "`pop` expects a non-empty array")),
            },
            "reverse" => match args.into_iter().next() {
                Some(Value::Array(mut a)) => {
                    a.reverse();
                    Ok(Value::Array(a))
                }
                Some(Value::Str(s)) => Ok(Value::Str(s.chars().rev().collect())),
                _ => Err(Error::new(pos, "`reverse` expects array or str")),
            },
            "sort" => match args.into_iter().next() {
                Some(Value::Array(mut a)) => {
                    if a.iter().all(|v| matches!(v, Value::Int(_))) {
                        a.sort_by_key(|v| if let Value::Int(i) = v { *i } else { 0 });
                    } else if a.iter().all(|v| matches!(v, Value::Str(_))) {
                        a.sort_by(|x, y| match (x, y) {
                            (Value::Str(x), Value::Str(y)) => x.cmp(y),
                            _ => core::cmp::Ordering::Equal,
                        });
                    } else {
                        return Err(Error::new(pos, "`sort` needs an array of all ints or all strs"));
                    }
                    Ok(Value::Array(a))
                }
                _ => Err(Error::new(pos, "`sort` expects an array")),
            },
            "range" => match args.as_slice() {
                [Value::Int(n)] if *n >= 0 && *n <= 1_000_000 => Ok(Value::Array((0..*n).map(Value::Int).collect())),
                _ => Err(Error::new(pos, "`range` expects an int in 0..=1000000")),
            },
            "slice" => match args.as_slice() {
                [Value::Array(a), Value::Int(i), Value::Int(j)] => {
                    let (i, j) = (*i, *j);
                    if i < 0 || j < i || j as usize > a.len() {
                        return Err(Error::new(pos, format!("slice {}..{} out of bounds (len {})", i, j, a.len())));
                    }
                    Ok(Value::Array(a[i as usize..j as usize].to_vec()))
                }
                _ => Err(Error::new(pos, "`slice` expects (array, int, int)")),
            },
            "contains" => match args.as_slice() {
                [Value::Array(a), v] => Ok(Value::Bool(a.contains(v))),
                [Value::Str(s), Value::Str(t)] => Ok(Value::Bool(s.contains(t.as_str()))),
                _ => Err(Error::new(pos, "`contains` expects (array, value) or (str, str)")),
            },
            "split" => match args.as_slice() {
                [Value::Str(s), Value::Str(sep)] if !sep.is_empty() => {
                    Ok(Value::Array(s.split(sep.as_str()).map(|p| Value::Str(p.to_string())).collect()))
                }
                _ => Err(Error::new(pos, "`split` expects (str, non-empty str)")),
            },
            "join" => match args.as_slice() {
                [Value::Array(a), Value::Str(sep)] => {
                    let parts: Vec<String> = a.iter().map(|v| v.to_string()).collect();
                    Ok(Value::Str(parts.join(sep)))
                }
                _ => Err(Error::new(pos, "`join` expects (array, str)")),
            },
            "upper" | "lower" | "trim" => match args.as_slice() {
                [Value::Str(s)] => Ok(Value::Str(match name {
                    "upper" => s.to_uppercase(),
                    "lower" => s.to_lowercase(),
                    _ => s.trim().to_string(),
                })),
                _ => Err(Error::new(pos, format!("`{}` expects a str", name))),
            },
            "ord" => match args.as_slice() {
                [Value::Str(s)] if s.chars().count() == 1 => Ok(Value::Int(s.chars().next().map_or(0, |c| c as i64))),
                _ => Err(Error::new(pos, "`ord` expects a one-character str")),
            },
            "chr" => match args.as_slice() {
                [Value::Int(i)] => u32::try_from(*i)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| Value::Str(c.to_string()))
                    .ok_or_else(|| Error::new(pos, "invalid code point")),
                _ => Err(Error::new(pos, "`chr` expects an int")),
            },
            _ => {
                if let Some(f) = self.funcs.get(name).cloned() {
                    return self.call_user(&f, args, pos);
                }
                match self.host.ext_call(name, &args) {
                    Some(Ok(v)) => Ok(v),
                    Some(Err(m)) => Err(Error::new(pos, m)),
                    None => Err(Error::new(pos, format!("cannot find function `{}`", name))),
                }
            }
        }
    }

    fn call_user(&mut self, f: &Rc<FnDef>, args: Vec<Value>, pos: Pos) -> R<Value> {
        if args.len() != f.params.len() {
            return Err(Error::new(
                pos,
                format!("function `{}` takes {} argument(s) but {} were supplied", f.name, f.params.len(), args.len()),
            ));
        }
        if self.depth >= self.limits.max_depth {
            return Err(Error::new(pos, format!("recursion limit of {} exceeded", self.limits.max_depth)));
        }
        let mut frame = BTreeMap::new();
        for (p, v) in f.params.iter().zip(args) {
            if let Some(t) = p.ty {
                check_type(t, &v, pos, &format!("parameter `{}` of `{}`", p.name, f.name))?;
            }
            frame.insert(p.name.clone(), Slot { value: v, mutable: p.mutable });
        }
        let saved = core::mem::replace(&mut self.scopes, vec![frame]);
        self.depth += 1;
        let result = self.run_body(&f.body);
        self.depth -= 1;
        self.scopes = saved;
        let v = result?;
        if let Some(t) = f.ret {
            check_type(t, &v, f.pos, &format!("return value of `{}`", f.name))?;
        }
        Ok(v)
    }

    fn run_body(&mut self, body: &[Stmt]) -> R<Value> {
        let n = body.len();
        for (i, s) in body.iter().enumerate() {
            if i + 1 == n {
                if let Stmt::Expr(e, false) = s {
                    return self.eval(e); // implicit return, Rust style
                }
            }
            match self.exec(s)? {
                Flow::Normal => {}
                Flow::Ret(v) => return Ok(v),
                Flow::Break | Flow::Continue => return Err(Error::new(Pos::default(), "`break`/`continue` outside of a loop")),
            }
        }
        Ok(Value::Unit)
    }
}

fn check_type(t: Type, v: &Value, pos: Pos, what: &str) -> R<()> {
    if v.ty() == t {
        Ok(())
    } else {
        Err(Error::new(pos, format!("mismatched types: {} expects {}, found {}", what, t.name(), v.type_name())))
    }
}

fn expr_pos(e: &Expr) -> Pos {
    match e {
        Expr::Var(_, p) | Expr::Index(_, _, p) | Expr::Unary(_, _, p) | Expr::Binary(_, _, _, p) | Expr::Call(_, _, p) => *p,
        _ => Pos::default(),
    }
}

fn binop(op: BinOp, l: Value, r: Value, pos: Pos) -> R<Value> {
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
    let overflow = || Error::new(pos, "integer overflow");
    let unsupported = |l: &Value, r: &Value| {
        Error::new(pos, format!("unsupported operation: {} {} {}", l.type_name(), op.symbol(), r.type_name()))
    };
    match (&l, &r) {
        (Value::Int(a), Value::Int(b)) => {
            let (a, b) = (*a, *b);
            Ok(Value::Int(match op {
                BinOp::Add => a.checked_add(b).ok_or_else(overflow)?,
                BinOp::Sub => a.checked_sub(b).ok_or_else(overflow)?,
                BinOp::Mul => a.checked_mul(b).ok_or_else(overflow)?,
                BinOp::Div | BinOp::Rem if b == 0 => return Err(Error::new(pos, "attempt to divide by zero")),
                BinOp::Div => a.checked_div(b).ok_or_else(overflow)?,
                BinOp::Rem => a.checked_rem(b).ok_or_else(overflow)?,
                _ => return cmp(a.cmp(&b)).map(Value::Bool).ok_or_else(|| unsupported(&l, &r)),
            }))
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
        _ if l.ty() == r.ty() && matches!(op, BinOp::Eq | BinOp::Ne) => {
            Ok(Value::Bool((l == r) == (op == BinOp::Eq)))
        }
        _ => Err(unsupported(&l, &r)),
    }
}
