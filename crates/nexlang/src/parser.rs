use crate::ast::*;
use crate::lexer::{Kw, Pos, Tok, Token};
use crate::Error;
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

const MAX_DEPTH: u32 = 120;

pub fn parse(toks: Vec<Token>) -> Result<Vec<Stmt>, Error> {
    let mut p = Parser { toks, i: 0, no_struct: false, depth: 0 };
    let mut prog = Vec::new();
    while !matches!(p.peek(), Tok::Eof) {
        prog.push(p.stmt()?);
    }
    Ok(prog)
}

struct Parser {
    toks: Vec<Token>,
    i: usize,
    /// True while parsing `if`/`while`/`match`/`for` heads, where `Name {` starts a block, not a struct literal.
    no_struct: bool,
    depth: u32,
}

fn is_upper(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.i].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.i + n).min(self.toks.len() - 1)].tok
    }
    fn pos(&self) -> Pos {
        self.toks[self.i].pos
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.i].clone();
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        t
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn is_kw(&self, k: Kw) -> bool {
        matches!(self.peek(), Tok::Kw(x) if *x == k)
    }
    fn eat_kw(&mut self, k: Kw) -> bool {
        if self.is_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn err_expected(&self, what: &str) -> Error {
        Error::new(self.pos(), format!("expected {}, found {}", what, self.peek().describe()))
    }
    fn expect_sym(&mut self, s: &str) -> Result<(), Error> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            Err(self.err_expected(&format!("`{}`", s)))
        }
    }
    fn ident(&mut self) -> Result<String, Error> {
        match self.peek().clone() {
            Tok::Ident(n) => {
                self.bump();
                Ok(n)
            }
            _ => Err(self.err_expected("identifier")),
        }
    }
    fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::new(self.pos(), "expression is nested too deeply"));
        }
        Ok(())
    }

    fn ty(&mut self) -> Result<Type, Error> {
        if self.eat_sym("[") {
            self.ty()?;
            self.expect_sym("]")?;
            return Ok(Type::Array);
        }
        if self.eat_sym("(") {
            self.expect_sym(")")?;
            return Ok(Type::Unit);
        }
        let name = self.ident()?;
        Ok(match name.as_str() {
            "int" | "i64" => Type::Int,
            "float" | "f64" => Type::Float,
            "str" | "String" => Type::Str,
            "bool" => Type::Bool,
            "array" | "Vec" => Type::Array,
            "map" | "Map" => Type::Map,
            "fn" => Type::Fn,
            _ => Type::Named(name),
        })
    }

    fn block(&mut self) -> Result<Vec<Stmt>, Error> {
        self.enter()?;
        let saved = core::mem::replace(&mut self.no_struct, false);
        self.expect_sym("{")?;
        let mut body = Vec::new();
        while !self.is_sym("}") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(Error::new(self.pos(), "unclosed block: expected `}`"));
            }
            body.push(self.stmt()?);
        }
        self.expect_sym("}")?;
        self.no_struct = saved;
        self.depth -= 1;
        Ok(body)
    }

    fn fn_def(&mut self) -> Result<Rc<FnDef>, Error> {
        let pos = self.pos();
        self.bump(); // fn
        let name = self.ident()?;
        self.expect_sym("(")?;
        let mut params = Vec::new();
        while !self.is_sym(")") {
            let mutable = self.eat_kw(Kw::Mut);
            let pname = self.ident()?;
            let ty = if self.eat_sym(":") { Some(self.ty()?) } else { None };
            params.push(Param { name: pname, mutable, ty });
            if !self.eat_sym(",") {
                break;
            }
        }
        self.expect_sym(")")?;
        let ret = if self.eat_sym("->") { Some(self.ty()?) } else { None };
        let body = self.block()?;
        Ok(Rc::new(FnDef { name, params, ret, body, pos }))
    }

    /// After a statement-level expression: `;` means "discard", `}`/EOF means "this is the block's value".
    fn finish_expr_stmt(&mut self, blocklike: bool) -> Result<bool, Error> {
        if self.eat_sym(";") {
            Ok(true)
        } else if self.is_sym("}") || matches!(self.peek(), Tok::Eof) {
            Ok(false)
        } else if blocklike {
            Ok(true) // `if`/`match`/`{}` statements need no semicolon
        } else {
            Err(self.err_expected("`;`"))
        }
    }

    fn stmt(&mut self) -> Result<Stmt, Error> {
        let pos = self.pos();
        match self.peek() {
            Tok::Kw(Kw::Fn) => Ok(Stmt::Fn(self.fn_def()?)),
            Tok::Kw(Kw::Struct) => {
                self.bump();
                let name = self.ident()?;
                self.expect_sym("{")?;
                let mut fields = Vec::new();
                while !self.is_sym("}") {
                    let f = self.ident()?;
                    let ty = if self.eat_sym(":") { Some(self.ty()?) } else { None };
                    fields.push((f, ty));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym("}")?;
                Ok(Stmt::Struct(Rc::new(StructDef { name, fields })))
            }
            Tok::Kw(Kw::Enum) => {
                self.bump();
                let name = self.ident()?;
                self.expect_sym("{")?;
                let mut variants = Vec::new();
                while !self.is_sym("}") {
                    let v = self.ident()?;
                    let mut arity = 0;
                    if self.eat_sym("(") {
                        while !self.is_sym(")") {
                            self.ty()?;
                            arity += 1;
                            if !self.eat_sym(",") {
                                break;
                            }
                        }
                        self.expect_sym(")")?;
                    }
                    variants.push((v, arity));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym("}")?;
                Ok(Stmt::Enum(Rc::new(EnumDef { name, variants })))
            }
            Tok::Kw(Kw::Impl) => {
                self.bump();
                let ty = self.ident()?;
                self.expect_sym("{")?;
                let mut methods = Vec::new();
                while !self.is_sym("}") {
                    if !self.is_kw(Kw::Fn) {
                        return Err(self.err_expected("`fn` inside impl block"));
                    }
                    methods.push(self.fn_def()?);
                }
                self.expect_sym("}")?;
                Ok(Stmt::Impl { ty, methods })
            }
            Tok::Kw(Kw::Let) => {
                self.bump();
                let mutable = self.eat_kw(Kw::Mut);
                let name = self.ident()?;
                let ty = if self.eat_sym(":") { Some(self.ty()?) } else { None };
                self.expect_sym("=")?;
                let value = self.expr()?;
                if !self.eat_sym(";") && !self.is_sym("}") && !matches!(self.peek(), Tok::Eof) {
                    return Err(self.err_expected("`;`"));
                }
                Ok(Stmt::Let { name, mutable, ty, value, pos })
            }
            Tok::Kw(Kw::While) => {
                self.bump();
                let cond = self.expr_no_struct()?;
                let body = self.block()?;
                Ok(Stmt::While { cond, body })
            }
            Tok::Kw(Kw::Loop) => {
                self.bump();
                Ok(Stmt::Loop { body: self.block()? })
            }
            Tok::Kw(Kw::For) => {
                self.bump();
                let var = self.ident()?;
                if !self.eat_kw(Kw::In) {
                    return Err(self.err_expected("`in`"));
                }
                let saved = core::mem::replace(&mut self.no_struct, true);
                let a = self.binary(0)?;
                let iter = if self.eat_sym("..") {
                    ForIter::Range(a, self.binary(0)?, false)
                } else if self.eat_sym("..=") {
                    ForIter::Range(a, self.binary(0)?, true)
                } else {
                    ForIter::Each(a)
                };
                self.no_struct = saved;
                let body = self.block()?;
                Ok(Stmt::For { var, iter, body, pos })
            }
            Tok::Kw(Kw::Return) => {
                self.bump();
                let v = if self.is_sym(";") || self.is_sym("}") { None } else { Some(self.expr()?) };
                self.eat_sym(";");
                Ok(Stmt::Return(v, pos))
            }
            Tok::Kw(Kw::Break) => {
                self.bump();
                self.eat_sym(";");
                Ok(Stmt::Break(pos))
            }
            Tok::Kw(Kw::Continue) => {
                self.bump();
                self.eat_sym(";");
                Ok(Stmt::Continue(pos))
            }
            Tok::Kw(Kw::If) | Tok::Kw(Kw::Match) => {
                let e = self.expr_atom_blocklike()?;
                let semi = self.finish_expr_stmt(true)?;
                Ok(Stmt::Expr(e, semi))
            }
            Tok::Sym("{") => {
                let b = self.block()?;
                let semi = self.finish_expr_stmt(true)?;
                Ok(Stmt::Expr(Expr::Block(b), semi))
            }
            _ => {
                let e = self.expr()?;
                let op = match self.peek() {
                    Tok::Sym("=") => Some(None),
                    Tok::Sym("+=") => Some(Some(BinOp::Add)),
                    Tok::Sym("-=") => Some(Some(BinOp::Sub)),
                    Tok::Sym("*=") => Some(Some(BinOp::Mul)),
                    Tok::Sym("/=") => Some(Some(BinOp::Div)),
                    Tok::Sym("%=") => Some(Some(BinOp::Rem)),
                    _ => None,
                };
                if let Some(op) = op {
                    self.bump();
                    if !matches!(e, Expr::Var(..) | Expr::Field(..) | Expr::Index(..)) {
                        return Err(Error::new(pos, "invalid left-hand side of assignment"));
                    }
                    let value = self.expr()?;
                    if !self.eat_sym(";") && !self.is_sym("}") && !matches!(self.peek(), Tok::Eof) {
                        return Err(self.err_expected("`;`"));
                    }
                    return Ok(Stmt::Assign { target: e, op, value, pos });
                }
                let semi = self.finish_expr_stmt(false)?;
                Ok(Stmt::Expr(e, semi))
            }
        }
    }

    // ---------------------------------------------------------- expressions

    fn expr(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let r = self.range_expr();
        self.depth -= 1;
        r
    }

    fn expr_no_struct(&mut self) -> Result<Expr, Error> {
        let saved = core::mem::replace(&mut self.no_struct, true);
        let r = self.expr();
        self.no_struct = saved;
        r
    }

    fn range_expr(&mut self) -> Result<Expr, Error> {
        let a = self.binary(0)?;
        let pos = self.pos();
        if self.is_sym("..") || self.is_sym("..=") {
            let incl = self.is_sym("..=");
            self.bump();
            let b = self.binary(0)?;
            return Ok(Expr::Range(Box::new(a), Box::new(b), incl, pos));
        }
        Ok(a)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, Error> {
        const LEVELS: &[&[(&str, BinOp)]] = &[
            &[("||", BinOp::Or)],
            &[("&&", BinOp::And)],
            &[("==", BinOp::Eq), ("!=", BinOp::Ne)],
            &[("<", BinOp::Lt), ("<=", BinOp::Le), (">", BinOp::Gt), (">=", BinOp::Ge)],
            &[("+", BinOp::Add), ("-", BinOp::Sub)],
            &[("*", BinOp::Mul), ("/", BinOp::Div), ("%", BinOp::Rem)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut lhs = self.binary(level + 1)?;
        'outer: loop {
            for (sym, op) in LEVELS[level] {
                if self.is_sym(sym) {
                    let pos = self.pos();
                    self.bump();
                    let rhs = self.binary(level + 1)?;
                    lhs = Expr::Binary(*op, Box::new(lhs), Box::new(rhs), pos);
                    continue 'outer;
                }
            }
            return Ok(lhs);
        }
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        self.enter()?;
        let r = if self.eat_sym("-") {
            Ok(Expr::Unary(UnOp::Neg, Box::new(self.unary()?), pos))
        } else if self.eat_sym("!") {
            Ok(Expr::Unary(UnOp::Not, Box::new(self.unary()?), pos))
        } else {
            self.postfix()
        };
        self.depth -= 1;
        r
    }

    fn args(&mut self) -> Result<Vec<Expr>, Error> {
        let saved = core::mem::replace(&mut self.no_struct, false);
        let mut args = Vec::new();
        while !self.is_sym(")") {
            args.push(self.expr()?);
            if !self.eat_sym(",") {
                break;
            }
        }
        self.expect_sym(")")?;
        self.no_struct = saved;
        Ok(args)
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut e = self.primary()?;
        loop {
            let pos = self.pos();
            if self.eat_sym("[") {
                let saved = core::mem::replace(&mut self.no_struct, false);
                let idx = self.expr()?;
                self.no_struct = saved;
                self.expect_sym("]")?;
                e = Expr::Index(Box::new(e), Box::new(idx), pos);
            } else if self.eat_sym(".") {
                let name = self.ident()?;
                if self.eat_sym("(") {
                    let args = self.args()?;
                    e = Expr::Method(Box::new(e), name, args, pos);
                } else {
                    e = Expr::Field(Box::new(e), name, pos);
                }
            } else if self.eat_sym("?") {
                e = Expr::Try(Box::new(e), pos);
            } else {
                return Ok(e);
            }
        }
    }

    /// `if` / `match` as an expression (also used for statements that start with them).
    fn expr_atom_blocklike(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        self.enter()?;
        let r = if self.eat_kw(Kw::If) {
            let cond = self.expr_no_struct()?;
            let then = self.block()?;
            let els = if self.eat_kw(Kw::Else) {
                if self.is_kw(Kw::If) {
                    Some(Box::new(self.expr_atom_blocklike()?))
                } else {
                    Some(Box::new(Expr::Block(self.block()?)))
                }
            } else {
                None
            };
            Ok(Expr::If(Box::new(cond), then, els))
        } else {
            self.bump(); // match
            let scrut = self.expr_no_struct()?;
            self.expect_sym("{")?;
            let saved = core::mem::replace(&mut self.no_struct, false);
            let mut arms = Vec::new();
            while !self.is_sym("}") {
                let pat = self.pattern()?;
                let guard = if self.eat_kw(Kw::If) { Some(self.expr()?) } else { None };
                self.expect_sym("=>")?;
                let body = if self.is_sym("{") { Expr::Block(self.block()?) } else { self.expr()? };
                arms.push(Arm { pat, guard, body });
                if !self.eat_sym(",") && !self.is_sym("}") && !matches!(arms.last().map(|a| &a.body), Some(Expr::Block(_))) {
                    return Err(self.err_expected("`,` or `}` after match arm"));
                }
            }
            self.expect_sym("}")?;
            self.no_struct = saved;
            Ok(Expr::Match(Box::new(scrut), arms, pos))
        };
        self.depth -= 1;
        r
    }

    fn pattern(&mut self) -> Result<Pat, Error> {
        let first = self.pattern_primary()?;
        if self.is_sym("|") {
            let mut alts = alloc::vec![first];
            while self.eat_sym("|") {
                alts.push(self.pattern_primary()?);
            }
            return Ok(Pat::Or(alts));
        }
        Ok(first)
    }

    fn pattern_primary(&mut self) -> Result<Pat, Error> {
        match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                Ok(Pat::Int(v))
            }
            Tok::Sym("-") => {
                self.bump();
                match self.bump().tok {
                    Tok::Int(v) => Ok(Pat::Int(-v)),
                    _ => Err(self.err_expected("integer after `-` in pattern")),
                }
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Pat::Str(s))
            }
            Tok::Kw(Kw::True) => {
                self.bump();
                Ok(Pat::Bool(true))
            }
            Tok::Kw(Kw::False) => {
                self.bump();
                Ok(Pat::Bool(false))
            }
            Tok::Ident(name) => {
                self.bump();
                if name == "_" {
                    return Ok(Pat::Wild);
                }
                let (ty, vname) = if self.eat_sym("::") { (Some(name), self.ident()?) } else { (None, name) };
                let mut args = Vec::new();
                let has_args = self.eat_sym("(");
                if has_args {
                    while !self.is_sym(")") {
                        args.push(self.pattern()?);
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.expect_sym(")")?;
                }
                if ty.is_some() || has_args || is_upper(&vname) {
                    Ok(Pat::Variant { ty, name: vname, args })
                } else {
                    Ok(Pat::Bind(vname))
                }
            }
            _ => Err(self.err_expected("pattern")),
        }
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                Ok(Expr::Int(v))
            }
            Tok::Float(v) => {
                self.bump();
                Ok(Expr::Float(v))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s))
            }
            Tok::Kw(Kw::True) => {
                self.bump();
                Ok(Expr::Bool(true))
            }
            Tok::Kw(Kw::False) => {
                self.bump();
                Ok(Expr::Bool(false))
            }
            Tok::Kw(Kw::If) | Tok::Kw(Kw::Match) => self.expr_atom_blocklike(),
            Tok::Sym("{") => {
                // In expression position a `{` starts a map literal or a block.
                if matches!(self.peek_at(1), Tok::Sym("}")) || (matches!(self.peek_at(1), Tok::Str(_) | Tok::Int(_)) && matches!(self.peek_at(2), Tok::Sym(":"))) {
                    self.bump();
                    let saved = core::mem::replace(&mut self.no_struct, false);
                    let mut items = Vec::new();
                    while !self.is_sym("}") {
                        let k = self.expr()?;
                        self.expect_sym(":")?;
                        let v = self.expr()?;
                        items.push((k, v));
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.expect_sym("}")?;
                    self.no_struct = saved;
                    Ok(Expr::Map(items))
                } else {
                    Ok(Expr::Block(self.block()?))
                }
            }
            Tok::Sym("|") | Tok::Sym("||") => {
                let mut params = Vec::new();
                if self.eat_sym("|") {
                    while !self.is_sym("|") {
                        params.push(self.ident()?);
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.expect_sym("|")?;
                } else {
                    self.bump();
                }
                let saved = core::mem::replace(&mut self.no_struct, false);
                let body = if self.is_sym("{") { Expr::Block(self.block()?) } else { self.expr()? };
                self.no_struct = saved;
                Ok(Expr::Closure(Rc::new(ClosureDef { params, body })))
            }
            Tok::Ident(name) => {
                self.bump();
                if self.eat_sym("::") {
                    let member = self.ident()?;
                    if self.eat_sym("(") {
                        let args = self.args()?;
                        return Ok(Expr::PathCall(name, member, args, pos));
                    }
                    return Ok(Expr::Path(name, member, pos));
                }
                if self.eat_sym("(") {
                    let args = self.args()?;
                    return Ok(Expr::Call(name, args, pos));
                }
                if is_upper(&name) && self.is_sym("{") && !self.no_struct {
                    self.bump();
                    let saved = core::mem::replace(&mut self.no_struct, false);
                    let mut fields = Vec::new();
                    while !self.is_sym("}") {
                        let f = self.ident()?;
                        self.expect_sym(":")?;
                        fields.push((f, self.expr()?));
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.expect_sym("}")?;
                    self.no_struct = saved;
                    return Ok(Expr::StructLit(name, fields, pos));
                }
                Ok(Expr::Var(name, pos))
            }
            Tok::Sym("(") => {
                self.bump();
                let saved = core::mem::replace(&mut self.no_struct, false);
                let e = self.expr()?;
                self.no_struct = saved;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym("[") => {
                self.bump();
                let saved = core::mem::replace(&mut self.no_struct, false);
                let mut items = Vec::new();
                while !self.is_sym("]") {
                    items.push(self.expr()?);
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym("]")?;
                self.no_struct = saved;
                Ok(Expr::Array(items))
            }
            _ => Err(self.err_expected("expression")),
        }
    }
}
