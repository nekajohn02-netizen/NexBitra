//! # Nex — the NexBitra programming language
//!
//! Nex is a small, Rust-inspired, memory-safe language designed to be the
//! native application language of NexBitra. This crate contains the whole
//! front-end and a sandboxed tree-walking interpreter. It is `no_std + alloc`
//! so the exact same implementation runs inside the kernel shell and in the
//! host toolchain (`nexc`).
//!
//! Language: `fn`, `struct` + `impl`, `enum` with payloads, `match`, closures, maps, floats,
//! `Option`/`Result` with `?`, expression-oriented `if`/`match`/blocks.
//!
//! Safety properties enforced by the runtime:
//! * immutable bindings by default (`let mut` required to reassign)
//! * checked integer arithmetic (overflow / division by zero are errors)
//! * bounds-checked indexing
//! * an execution "fuel" budget and a recursion-depth limit so untrusted
//!   scripts can never hang or crash the host

#![no_std]
extern crate alloc;

pub mod ast;
pub mod interp;
pub mod lexer;
pub mod parser;

use alloc::string::String;
use core::fmt;

pub use interp::{Ctl, Host, Interpreter, Limits, Value};
pub use lexer::Pos;

/// A diagnostic with a source position.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub pos: Pos,
    pub msg: String,
}

impl Error {
    pub fn new(pos: Pos, msg: impl Into<String>) -> Self {
        Error { pos, msg: msg.into() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error[{}:{}]: {}", self.pos.line, self.pos.col, self.msg)
    }
}

/// Lex + parse a source file without running it.
pub fn check(src: &str) -> Result<alloc::vec::Vec<ast::Stmt>, Error> {
    let toks = lexer::lex(src)?;
    parser::parse(toks)
}

/// Parse and run a program with the given host and limits.
/// Returns the value of the final expression (if it had no trailing `;`).
pub fn run(src: &str, host: &mut dyn Host, limits: Limits) -> Result<Value, Error> {
    let prog = check(src)?;
    let mut it = Interpreter::new(host, limits);
    it.run(&prog)
}
