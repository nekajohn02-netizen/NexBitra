//! # The `.nex` application package format (v1)
//!
//! A `.nex` file is a self-describing, integrity-protected container. Layout
//! (all integers little-endian):
//!
//! ```text
//! +0   [8]  magic            b"NEXAPP\0\x01"
//! +8   u16  format_version   = 1
//! +10  u16  flags            bit0 = signed (reserved for v2)
//! +12  u32  section_count
//! +16  u64  total_len        length of the whole file including footer
//! +24  u64  reserved         = 0
//! +32  section table: section_count x 48-byte entries
//!        u32 kind | u32 reserved | u64 offset | u64 length | [24] name (UTF-8, NUL padded)
//! ...  section payloads
//! end-32 [32] SHA-256 of every byte before the footer
//! ```
//!
//! The parser is written defensively: every offset/length is bounds-checked
//! and the hash is verified before any section is exposed.

#![no_std]
extern crate alloc;

pub mod sha256;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

pub const MAGIC: [u8; 8] = *b"NEXAPP\0\x01";
pub const FORMAT_VERSION: u16 = 1;
const HEADER_LEN: usize = 32;
const ENTRY_LEN: usize = 48;
const FOOTER_LEN: usize = 32;
const NAME_LEN: usize = 24;
pub const MAX_SECTIONS: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SectionKind {
    Manifest = 1,
    Code = 2,
    Asset = 3,
    Icon = 4,
    Signature = 5,
}

impl SectionKind {
    pub fn from_u32(v: u32) -> Option<Self> {
        Some(match v {
            1 => Self::Manifest,
            2 => Self::Code,
            3 => Self::Asset,
            4 => Self::Icon,
            5 => Self::Signature,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Manifest => "manifest",
            Self::Code => "code",
            Self::Asset => "asset",
            Self::Icon => "icon",
            Self::Signature => "signature",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub kind: SectionKind,
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PkgError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u16),
    LengthMismatch,
    TooManySections,
    SectionOutOfBounds(usize),
    UnknownSectionKind(u32),
    BadName,
    HashMismatch,
    MissingManifest,
    Manifest(String),
    NameTooLong(String),
}

impl fmt::Display for PkgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PkgError::TooShort => write!(f, "file is too short to be a .nex package"),
            PkgError::BadMagic => write!(f, "not a .nex package (bad magic)"),
            PkgError::UnsupportedVersion(v) => write!(f, "unsupported .nex format version {}", v),
            PkgError::LengthMismatch => write!(f, "declared length does not match file size (truncated?)"),
            PkgError::TooManySections => write!(f, "too many sections"),
            PkgError::SectionOutOfBounds(i) => write!(f, "section {} points outside the file", i),
            PkgError::UnknownSectionKind(k) => write!(f, "unknown section kind {}", k),
            PkgError::BadName => write!(f, "section name is not valid UTF-8"),
            PkgError::HashMismatch => write!(f, "integrity check failed: SHA-256 mismatch (file corrupted or tampered)"),
            PkgError::MissingManifest => write!(f, "package has no manifest section"),
            PkgError::Manifest(m) => write!(f, "manifest error: {}", m),
            PkgError::NameTooLong(n) => write!(f, "section name `{}` exceeds {} bytes", n, NAME_LEN),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package {
    pub sections: Vec<Section>,
}

fn rd_u16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn rd_u64(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}

impl Package {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, kind: SectionKind, name: &str, data: Vec<u8>) -> Result<&mut Self, PkgError> {
        if name.len() > NAME_LEN {
            return Err(PkgError::NameTooLong(name.to_string()));
        }
        self.sections.push(Section { kind, name: name.to_string(), data });
        Ok(self)
    }

    pub fn section(&self, kind: SectionKind, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.kind == kind && s.name == name)
    }

    pub fn manifest(&self) -> Result<Manifest, PkgError> {
        let s = self.sections.iter().find(|s| s.kind == SectionKind::Manifest).ok_or(PkgError::MissingManifest)?;
        let text = core::str::from_utf8(&s.data).map_err(|_| PkgError::Manifest("not UTF-8".into()))?;
        Manifest::parse(text)
    }

    /// The entry-point source code named by the manifest.
    pub fn entry_code(&self) -> Result<&str, PkgError> {
        let m = self.manifest()?;
        let s = self
            .section(SectionKind::Code, &m.entry)
            .ok_or_else(|| PkgError::Manifest(alloc::format!("entry `{}` not found in package", m.entry)))?;
        core::str::from_utf8(&s.data).map_err(|_| PkgError::Manifest("entry code is not UTF-8".into()))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let table_end = HEADER_LEN + ENTRY_LEN * self.sections.len();
        let payload: usize = self.sections.iter().map(|s| s.data.len()).sum();
        let total = table_end + payload + FOOTER_LEN;
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(self.sections.len() as u32).to_le_bytes());
        out.extend_from_slice(&(total as u64).to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        let mut off = table_end as u64;
        for s in &self.sections {
            out.extend_from_slice(&(s.kind as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&(s.data.len() as u64).to_le_bytes());
            let mut name = [0u8; NAME_LEN];
            name[..s.name.len()].copy_from_slice(s.name.as_bytes());
            out.extend_from_slice(&name);
            off += s.data.len() as u64;
        }
        for s in &self.sections {
            out.extend_from_slice(&s.data);
        }
        let digest = sha256::sha256(&out);
        out.extend_from_slice(&digest);
        out
    }

    pub fn parse(b: &[u8]) -> Result<Package, PkgError> {
        if b.len() < HEADER_LEN + FOOTER_LEN {
            return Err(PkgError::TooShort);
        }
        if b[..8] != MAGIC {
            return Err(PkgError::BadMagic);
        }
        let ver = rd_u16(b, 8);
        if ver != FORMAT_VERSION {
            return Err(PkgError::UnsupportedVersion(ver));
        }
        if rd_u64(b, 16) != b.len() as u64 {
            return Err(PkgError::LengthMismatch);
        }
        let body_len = b.len() - FOOTER_LEN;
        if sha256::sha256(&b[..body_len])[..] != b[body_len..] {
            return Err(PkgError::HashMismatch);
        }
        let count = rd_u32(b, 12);
        if count > MAX_SECTIONS {
            return Err(PkgError::TooManySections);
        }
        let count = count as usize;
        let table_end = HEADER_LEN + ENTRY_LEN * count;
        if table_end > body_len {
            return Err(PkgError::TooShort);
        }
        let mut sections = Vec::with_capacity(count);
        for i in 0..count {
            let e = HEADER_LEN + i * ENTRY_LEN;
            let kind_raw = rd_u32(b, e);
            let kind = SectionKind::from_u32(kind_raw).ok_or(PkgError::UnknownSectionKind(kind_raw))?;
            let off = rd_u64(b, e + 8);
            let len = rd_u64(b, e + 16);
            let end = off.checked_add(len).ok_or(PkgError::SectionOutOfBounds(i))?;
            if off < table_end as u64 || end > body_len as u64 {
                return Err(PkgError::SectionOutOfBounds(i));
            }
            let raw_name = &b[e + 24..e + 24 + NAME_LEN];
            let nlen = raw_name.iter().position(|&c| c == 0).unwrap_or(NAME_LEN);
            let name = core::str::from_utf8(&raw_name[..nlen]).map_err(|_| PkgError::BadName)?;
            sections.push(Section { kind, name: name.to_string(), data: b[off as usize..end as usize].to_vec() });
        }
        Ok(Package { sections })
    }
}

/// Application manifest (`Nex.toml` inside the package).
///
/// ```toml
/// name = "hello"
/// version = "1.0.0"
/// entry = "main.nx"
/// capabilities = ["console", "fs.read:/home"]
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub author: String,
    pub description: String,
    /// Capability-based permissions: the app can do *nothing* not listed here.
    pub capabilities: Vec<String>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, PkgError> {
        let mut m = Manifest::default();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('[') {
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| PkgError::Manifest(alloc::format!("line {}: expected `key = value`", n + 1)))?;
            let (k, v) = (k.trim(), v.trim());
            let unq = |v: &str| v.trim().trim_matches('"').to_string();
            match k {
                "name" => m.name = unq(v),
                "version" => m.version = unq(v),
                "entry" => m.entry = unq(v),
                "author" => m.author = unq(v),
                "description" => m.description = unq(v),
                "capabilities" => {
                    let inner = v.trim().trim_start_matches('[').trim_end_matches(']');
                    m.capabilities = inner.split(',').map(unq).filter(|s| !s.is_empty()).collect();
                }
                _ => {} // forward compatible: ignore unknown keys
            }
        }
        if m.name.is_empty() {
            return Err(PkgError::Manifest("missing `name`".into()));
        }
        if m.entry.is_empty() {
            return Err(PkgError::Manifest("missing `entry`".into()));
        }
        if m.version.is_empty() {
            m.version = "0.0.0".into();
        }
        Ok(m)
    }

    pub fn to_text(&self) -> String {
        let caps: Vec<String> = self.capabilities.iter().map(|c| alloc::format!("\"{}\"", c)).collect();
        alloc::format!(
            "name = \"{}\"\nversion = \"{}\"\nentry = \"{}\"\nauthor = \"{}\"\ndescription = \"{}\"\ncapabilities = [{}]\n",
            self.name,
            self.version,
            self.entry,
            self.author,
            self.description,
            caps.join(", ")
        )
    }

    pub fn has_capability(&self, cap: &str) -> bool {
        self.capabilities.iter().any(|c| c == cap)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}
