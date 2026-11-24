//! `nexpkg` — build, inspect, verify and run `.nex` application packages.
//!
//!   nexpkg pack <app-dir> [-o out.nex]   app-dir must contain Nex.toml + the entry file
//!   nexpkg inspect <file.nex>
//!   nexpkg verify <file.nex>
//!   nexpkg run <file.nex>

use nexpkg::{hex, sha256::sha256, Manifest, Package, SectionKind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("\x1b[1;31mnexpkg\x1b[0m: {}", msg);
    ExitCode::FAILURE
}

fn load(path: &str) -> Result<Package, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path, e))?;
    Package::parse(&bytes).map_err(|e| e.to_string())
}

fn pack(dir: &Path, out: Option<PathBuf>) -> Result<PathBuf, String> {
    let mtext = std::fs::read_to_string(dir.join("Nex.toml")).map_err(|e| format!("Nex.toml: {}", e))?;
    let m = Manifest::parse(&mtext).map_err(|e| e.to_string())?;
    let entry = std::fs::read_to_string(dir.join(&m.entry)).map_err(|e| format!("{}: {}", m.entry, e))?;
    nexlang::check(&entry).map_err(|e| format!("{}: {}", m.entry, e))?;
    let mut p = Package::new();
    p.add(SectionKind::Manifest, "Nex.toml", mtext.into_bytes()).map_err(|e| e.to_string())?;
    p.add(SectionKind::Code, &m.entry, entry.into_bytes()).map_err(|e| e.to_string())?;
    let assets = dir.join("assets");
    if assets.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(&assets).map_err(|e| e.to_string())?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if e.path().is_file() {
                let name = e.file_name().to_string_lossy().into_owned();
                let data = std::fs::read(e.path()).map_err(|e| e.to_string())?;
                p.add(SectionKind::Asset, &name, data).map_err(|e| e.to_string())?;
            }
        }
    }
    let out = out.unwrap_or_else(|| PathBuf::from(format!("{}.nex", m.name)));
    std::fs::write(&out, p.to_bytes()).map_err(|e| e.to_string())?;
    Ok(out)
}

struct Console;
impl nexlang::Host for Console {
    fn write(&mut self, s: &str) {
        print!("{}", s);
    }
}

fn main() -> ExitCode {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(real_main)
        .expect("spawn")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

fn real_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["pack", dir, rest @ ..] => {
            let out = match rest {
                ["-o", o] => Some(PathBuf::from(o)),
                [] => None,
                _ => return fail("usage: nexpkg pack <dir> [-o out.nex]"),
            };
            match pack(Path::new(dir), out) {
                Ok(p) => {
                    println!("packed {}", p.display());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        ["inspect", file] => match load(file) {
            Ok(p) => {
                let m = p.manifest().ok();
                if let Some(m) = &m {
                    println!("app:          {} {}", m.name, m.version);
                    println!("entry:        {}", m.entry);
                    if !m.author.is_empty() {
                        println!("author:       {}", m.author);
                    }
                    println!("capabilities: {}", if m.capabilities.is_empty() { "(none)".into() } else { m.capabilities.join(", ") });
                }
                println!("sections:");
                for s in &p.sections {
                    println!("  {:<10} {:<24} {:>8} bytes  sha256:{}", s.kind.name(), s.name, s.data.len(), &hex(&sha256(&s.data))[..16]);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        ["verify", file] => match load(file) {
            Ok(p) => match p.manifest() {
                Ok(m) => {
                    println!("\x1b[32mOK\x1b[0m {} — integrity verified, manifest valid ({} {})", file, m.name, m.version);
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            },
            Err(e) => fail(e),
        },
        ["run", file] => match load(file) {
            Ok(p) => {
                let code = match p.entry_code() {
                    Ok(c) => c.to_string(),
                    Err(e) => return fail(e),
                };
                match nexlang::run(&code, &mut Console, nexlang::Limits::default()) {
                    Ok(_) => ExitCode::SUCCESS,
                    Err(e) => fail(e),
                }
            }
            Err(e) => fail(e),
        },
        _ => fail("usage: nexpkg pack <dir> [-o out.nex] | inspect <f.nex> | verify <f.nex> | run <f.nex>"),
    }
}
