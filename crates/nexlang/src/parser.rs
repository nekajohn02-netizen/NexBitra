use crate::ast::*;
use crate::lexer::{Kw, Pos, Tok, Token};
use crate::Error;
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

pub fn parse(toks: Vec<Token>) -> Result<Vec<Stmt>, Error> {
    let mut p = Parser { toks, i: 0 };
    let mut prog = Vec::new();
    while !matches!(p.peek(), Tok::Eof) {
        prog.push(p.stmt()?);
    }
    Ok(prog)
}

struct Parser {
    toks: Vec<Token>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.i].tok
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
    fn end_stmt(&mut self) -> Result<bool, Error> {
        if self.eat_sym(";") {
            Ok(true)
        } else if self.is_sym("}") || matches!(self.peek(), Tok::Eof) {
            Ok(false)
        } else {
            Err(self.err_expected("`;`"))
        }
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
        let pos = self.pos();
        let name = self.ident()?;
        Ok(match name.as_str() {
            "int" | "i64" => Type::Int,
            "str" | "String" => Type::Str,
            "bool" => Type::Bool,
            "array" => Type::Array,
            _ => return Err(Error::new(pos, format!("unknown type `{}`", name))),
        })
    }

    fn block(&mut self) -> Result<Vec<Stmt>, Error> {
        self.expect_sym("{")?;
        let mut body = Vec::new();
        while !self.is_sym("}") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(Error::new(self.pos(), "unclosed block: expected `}`"));
            }
            body.push(self.stmt()?);
        }
        self.expect_sym("}")?;
        Ok(body)
    }

    fn stmt(&mut self) -> Result<Stmt, Error> {
        let pos = self.pos();
        match self.peek() {
            Tok::Kw(Kw::Fn) => {
                self.bump();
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
                Ok(Stmt::Fn(Rc::new(FnDef { name, params, ret, body, pos })))
            }
            Tok::Kw(Kw::Let) => {
                self.bump();
                let mutable = self.eat_kw(Kw::Mut);
                let name = self.ident()?;
                let ty = if self.eat_sym(":") { Some(self.ty()?) } else { None };
                self.expect_sym("=")?;
                let value = self.expr()?;
                self.end_stmt()?;
                Ok(Stmt::Let { name, mutable, ty, value, pos })
            }
            Tok::Kw(Kw::If) => self.if_stmt(),
            Tok::Kw(Kw::While) => {
                self.bump();
                let cond = self.expr()?;
                let body = self.block()?;
                Ok(Stmt::While { cond, body })
            }
            Tok::Kw(Kw::For) => {
                self.bump();
                let var = self.ident()?;
                if !self.eat_kw(Kw::In) {
                    return Err(self.err_expected("`in`"));
                }
                let a = self.expr()?;
                let iter = if self.eat_sym("..") { ForIter::Range(a, self.expr()?) } else { ForIter::Each(a) };
                let body = self.block()?;
                Ok(Stmt::For { var, iter, body, pos })
            }
            Tok::Kw(Kw::Return) => {
                self.bump();
                let v = if self.is_sym(";") || self.is_sym("}") { None } else { Some(self.expr()?) };
                self.end_stmt()?;
                Ok(Stmt::Return(v, pos))
            }
            Tok::Kw(Kw::Break) => {
                self.bump();
                self.end_stmt()?;
                Ok(Stmt::Break(pos))
            }
            Tok::Kw(Kw::Continue) => {
                self.bump();
                self.end_stmt()?;
                Ok(Stmt::Continue(pos))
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
                    let (name, indices) = to_target(e, pos)?;
                    let value = self.expr()?;
                    self.end_stmt()?;
                    return Ok(Stmt::Assign { name, indices, op, value, pos });
                }
                let semi = self.end_stmt()?;
                Ok(Stmt::Expr(e, semi))
            }
        }
    }

    fn if_stmt(&mut self) -> Result<Stmt, Error> {
        self.bump(); // `if`
        let cond = self.expr()?;
        let then = self.block()?;
        let els = if self.eat_kw(Kw::Else) {
            if self.is_kw(Kw::If) {
                Some(alloc::vec![self.if_stmt()?])
            } else {
                Some(self.block()?)
            }
        } else {
            None
        };
        Ok(Stmt::If { cond, then, els })
    }

    // ---- expressions (precedence climbing) ----

    fn expr(&mut self) -> Result<Expr, Error> {
        self.binary(0)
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
        if self.eat_sym("-") {
            return Ok(Expr::Unary(UnOp::Neg, Box::new(self.unary()?), pos));
        }
        if self.eat_sym("!") {
            return Ok(Expr::Unary(UnOp::Not, Box::new(self.unary()?), pos));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut e = self.primary()?;
        while self.is_sym("[") {
            let pos = self.pos();
            self.bump();
            let idx = self.expr()?;
            self.expect_sym("]")?;
            e = Expr::Index(Box::new(e), Box::new(idx), pos);
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                Ok(Expr::Int(v))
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
            Tok::Ident(name) => {
                self.bump();
                if self.eat_sym("(") {
                    let mut args = Vec::new();
                    while !self.is_sym(")") {
                        args.push(self.expr()?);
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.expect_sym(")")?;
                    Ok(Expr::Call(name, args, pos))
                } else {
                    Ok(Expr::Var(name, pos))
                }
            }
            Tok::Sym("(") => {
                self.bump();
                let e = self.expr()?;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym("[") => {
                self.bump();
                let mut items = Vec::new();
                while !self.is_sym("]") {
                    items.push(self.expr()?);
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym("]")?;
                Ok(Expr::Array(items))
            }
            _ => Err(self.err_expected("expression")),
        }
    }
}

fn to_target(e: Expr, pos: Pos) -> Result<(String, Vec<Expr>), Error> {
    match e {
        Expr::Var(n, _) => Ok((n, Vec::new())),
        Expr::Index(base, idx, _) => {
            let (n, mut v) = to_target(*base, pos)?;
            v.push(*idx);
            Ok((n, v))
        }
        _ => Err(Error::new(pos, "invalid left-hand side of assignment")),
    }
}
