use crate::Error;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kw {
    Fn,
    Let,
    Mut,
    If,
    Else,
    While,
    For,
    In,
    Return,
    True,
    False,
    Break,
    Continue,
    Struct,
    Impl,
    Enum,
    Match,
    Loop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Int(i64),
    Float(f64),
    Str(String),
    Ident(String),
    Kw(Kw),
    Sym(&'static str),
    Eof,
}

impl Tok {
    pub fn describe(&self) -> String {
        match self {
            Tok::Int(v) => format!("integer `{}`", v),
            Tok::Float(v) => format!("number `{:?}`", v),
            Tok::Str(_) => String::from("string literal"),
            Tok::Ident(n) => format!("identifier `{}`", n),
            Tok::Kw(k) => format!("keyword `{:?}`", k).to_lowercase(),
            Tok::Sym(s) => format!("`{}`", s),
            Tok::Eof => String::from("end of input"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub pos: Pos,
}

// Longest symbols first so that greedy matching works.
const SYMS: &[&str] = &[
    "..=", "..", "->", "=>", "::", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "+", "-", "*", "/", "%", "<", ">", "=", "!", "(", ")", "{", "}", "[", "]", ",", ";", ":", ".", "?", "|",
];

fn keyword(word: &str) -> Option<Kw> {
    Some(match word {
        "fn" => Kw::Fn,
        "let" => Kw::Let,
        "mut" => Kw::Mut,
        "if" => Kw::If,
        "else" => Kw::Else,
        "while" => Kw::While,
        "for" => Kw::For,
        "in" => Kw::In,
        "return" => Kw::Return,
        "true" => Kw::True,
        "false" => Kw::False,
        "break" => Kw::Break,
        "continue" => Kw::Continue,
        "struct" => Kw::Struct,
        "impl" => Kw::Impl,
        "enum" => Kw::Enum,
        "match" => Kw::Match,
        "loop" => Kw::Loop,
        _ => return None,
    })
}

pub fn lex(src: &str) -> Result<Vec<Token>, Error> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);

    while i < chars.len() {
        let c = chars[i];
        let pos = Pos { line, col };

        if c == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_digit() {
            let mut v: i64 = 0;
            let mut overflow = false;
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                if chars[i] != '_' {
                    let d = chars[i] as i64 - '0' as i64;
                    match v.checked_mul(10).and_then(|v| v.checked_add(d)) {
                        Some(n) => v = n,
                        None => overflow = true,
                    }
                }
                i += 1;
                col += 1;
            }
            // `1.5` is a float, but `0..10` and `x.method()` must keep the dot as a separate token.
            if chars.get(i) == Some(&'.') && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
                i += 1;
                col += 1;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                    col += 1;
                }
                let text: String = chars[start..i].iter().filter(|c| **c != '_').collect();
                let (ip, fp) = text.split_once('.').unwrap_or((&text, ""));
                let f = parse_decimal(ip, fp).ok_or_else(|| Error::new(pos, "invalid float literal"))?;
                out.push(Token { tok: Tok::Float(f), pos });
                continue;
            }
            if overflow {
                return Err(Error::new(pos, "integer literal is too large for int"));
            }
            out.push(Token { tok: Tok::Int(v), pos });
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
                col += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let tok = match keyword(&word) {
                Some(k) => Tok::Kw(k),
                None => Tok::Ident(word),
            };
            out.push(Token { tok, pos });
            continue;
        }
        if c == '"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            loop {
                match chars.get(i).copied() {
                    None => return Err(Error::new(pos, "unterminated string literal")),
                    Some('"') => {
                        i += 1;
                        col += 1;
                        break;
                    }
                    Some('\\') => {
                        let esc = chars.get(i + 1).copied();
                        i += 2;
                        col += 2;
                        s.push(match esc {
                            Some('n') => '\n',
                            Some('t') => '\t',
                            Some('r') => '\r',
                            Some('0') => '\0',
                            Some('"') => '"',
                            Some('\\') => '\\',
                            _ => return Err(Error::new(pos, "invalid escape sequence in string")),
                        });
                    }
                    Some(ch) => {
                        if ch == '\n' {
                            line += 1;
                            col = 1;
                        } else {
                            col += 1;
                        }
                        s.push(ch);
                        i += 1;
                    }
                }
            }
            out.push(Token { tok: Tok::Str(s), pos });
            continue;
        }

        let sym = SYMS.iter().copied().find(|s| {
            let n = s.len();
            i + n <= chars.len() && chars[i..i + n].iter().copied().eq(s.chars())
        });
        match sym {
            Some(s) => {
                i += s.len();
                col += s.len() as u32;
                out.push(Token { tok: Tok::Sym(s), pos });
            }
            None => return Err(Error::new(pos, format!("unexpected character `{}`", c))),
        }
    }
    out.push(Token { tok: Tok::Eof, pos: Pos { line, col } });
    Ok(out)
}

/// Decimal float parsing without `std`. Correctly rounded for ordinary literals:
/// the digits become an exact integer mantissa, divided by an exact power of ten.
pub(crate) fn parse_decimal(int: &str, frac: &str) -> Option<f64> {
    const POW10: [f64; 23] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22];
    let mut mant: u64 = 0;
    let mut exact = true;
    for c in int.chars().chain(frac.chars()) {
        let d = c.to_digit(10)? as u64;
        match mant.checked_mul(10).and_then(|m| m.checked_add(d)) {
            Some(m) => mant = m,
            None => exact = false,
        }
    }
    if exact && mant < (1u64 << 53) && frac.len() <= 22 {
        return Some(mant as f64 / POW10[frac.len()]);
    }
    // Very long literals: fall back to accumulation (tiny rounding error is acceptable here).
    let mut v = 0f64;
    for c in int.chars() {
        v = v * 10.0 + c.to_digit(10)? as f64;
    }
    let mut scale = 0.1f64;
    for c in frac.chars() {
        v += c.to_digit(10)? as f64 * scale;
        scale /= 10.0;
    }
    Some(v)
}
