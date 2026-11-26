use crate::lexer::Pos;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Str,
    Bool,
    Array,
    Map,
    Unit,
    Fn,
    Named(String),
}

impl Type {
    pub fn name(&self) -> String {
        match self {
            Type::Int => "int".into(),
            Type::Float => "float".into(),
            Type::Str => "str".into(),
            Type::Bool => "bool".into(),
            Type::Array => "array".into(),
            Type::Map => "map".into(),
            Type::Unit => "()".into(),
            Type::Fn => "fn".into(),
            Type::Named(n) => n.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Pat {
    Wild,
    Bind(String),
    Int(i64),
    Str(String),
    Bool(bool),
    /// `Enum::Variant(p, ..)`, or a prelude variant (`Some(p)`, `None`, `Ok(p)`, `Err(p)`) when `ty` is `None`.
    Variant { ty: Option<String>, name: String, args: Vec<Pat> },
    Or(Vec<Pat>),
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Debug)]
pub struct ClosureDef {
    pub params: Vec<String>,
    pub body: Expr,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Var(String, Pos),
    Array(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Index(Box<Expr>, Box<Expr>, Pos),
    Field(Box<Expr>, String, Pos),
    Unary(UnOp, Box<Expr>, Pos),
    Binary(BinOp, Box<Expr>, Box<Expr>, Pos),
    Call(String, Vec<Expr>, Pos),
    /// `Type::member(args)`: enum variant constructor or associated function.
    PathCall(String, String, Vec<Expr>, Pos),
    /// `Type::member` without call: a unit enum variant.
    Path(String, String, Pos),
    Method(Box<Expr>, String, Vec<Expr>, Pos),
    StructLit(String, Vec<(String, Expr)>, Pos),
    Closure(Rc<ClosureDef>),
    If(Box<Expr>, Vec<Stmt>, Option<Box<Expr>>),
    Match(Box<Expr>, Vec<Arm>, Pos),
    Block(Vec<Stmt>),
    Try(Box<Expr>, Pos),
    /// `a..b` / `a..=b` used as a value: produces an array.
    Range(Box<Expr>, Box<Expr>, bool, Pos),
}

#[derive(Debug, Clone)]
pub enum ForIter {
    Range(Expr, Expr, bool),
    Each(Expr),
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub mutable: bool,
    pub ty: Option<Type>,
}

#[derive(Debug)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub body: Vec<Stmt>,
    pub pos: Pos,
}

#[derive(Debug)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, Option<Type>)>,
}

#[derive(Debug)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let { name: String, mutable: bool, ty: Option<Type>, value: Expr, pos: Pos },
    /// `target (op)= value` where target is a variable, field or index chain.
    Assign { target: Expr, op: Option<BinOp>, value: Expr, pos: Pos },
    /// Expression statement; the bool records whether its value is discarded (`;` or not the last statement).
    Expr(Expr, bool),
    While { cond: Expr, body: Vec<Stmt> },
    Loop { body: Vec<Stmt> },
    For { var: String, iter: ForIter, body: Vec<Stmt>, pos: Pos },
    Return(Option<Expr>, Pos),
    Break(Pos),
    Continue(Pos),
    Fn(Rc<FnDef>),
    Struct(Rc<StructDef>),
    Enum(Rc<EnumDef>),
    Impl { ty: String, methods: Vec<Rc<FnDef>> },
}
