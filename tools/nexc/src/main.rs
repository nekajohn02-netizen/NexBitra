//! `nexc` — host toolchain for the Nex language.
//!
//!   nexc run <file.nx>     run a program
//!   nexc check <file.nx>   parse/validate only
//!   nexc -e "<code>"       evaluate inline code
//!   nexc                   interactive REPL

use nexlang::{Host, Limits, Value};
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

struct Stdout;
impl Host for Stdout {
    fn write(&mut self, s: &str) {
        print!("{}", s);
        let _ = io::stdout().flush();
    }
}

fn report(src: &str, file: &str, e: &nexlang::Error) {
    eprintln!("\x1b[1;31merror\x1b[0m: {}", e.msg);
    eprintln!("  \x1b[34m-->\x1b[0m {}:{}:{}", file, e.pos.line, e.pos.col);
    if let Some(line) = src.lines().nth(e.pos.line.saturating_sub(1) as usize) {
        eprintln!("   \x1b[34m|\x1b[0m {}", line);
        eprintln!("   \x1b[34m|\x1b[0m {}\x1b[1;31m^\x1b[0m", " ".repeat(e.pos.col.saturating_sub(1) as usize));
    }
}

fn run_src(src: &str, file: &str) -> ExitCode {
    match nexlang::run(src, &mut Stdout, Limits { fuel: u64::MAX, max_depth: 2_000 }) {
        Ok(Value::Unit) => ExitCode::SUCCESS,
        Ok(v) => {
            println!("{}", v);
            ExitCode::SUCCESS
        }
        Err(e) => {
            report(src, file, &e);
            ExitCode::FAILURE
        }
    }
}

fn repl() -> ExitCode {
    println!("Nex {} REPL — NexBitra. Type `:q` to quit.", env!("CARGO_PKG_VERSION"));
    let mut history = String::new();
    let stdin = io::stdin();
    loop {
        print!("nex> ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 || line.trim() == ":q" {
            return ExitCode::SUCCESS;
        }
        // Definitions persist across lines; expressions are evaluated against them.
        let t = line.trim();
        if t.starts_with("fn ") || t.starts_with("let ") {
            let candidate = format!("{}{}\n", history, t);
            match nexlang::check(&candidate) {
                Ok(_) => history = candidate,
                Err(e) => report(t, "<repl>", &e),
            }
            continue;
        }
        let src = format!("{}{}", history, t);
        match nexlang::run(&src, &mut Stdout, Limits::default()) {
            Ok(Value::Unit) => {}
            Ok(v) => println!("{}", v),
            Err(e) => eprintln!("\x1b[1;31merror\x1b[0m: {}", e.msg),
        }
    }
}

fn main() -> ExitCode {
    // The interpreter is recursive; run it on a large stack so the depth limit
    // (not a native stack overflow) is what stops runaway recursion.
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(real_main)
        .expect("spawn")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

fn real_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => repl(),
        [flag, code] if flag == "-e" => run_src(code, "<inline>"),
        [cmd, file] if cmd == "run" || cmd == "check" => {
            let src = match std::fs::read_to_string(file) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("nexc: cannot read {}: {}", file, e);
                    return ExitCode::FAILURE;
                }
            };
            if cmd == "check" {
                match nexlang::check(&src) {
                    Ok(p) => {
                        println!("{}: ok ({} top-level items)", file, p.len());
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        report(&src, file, &e);
                        ExitCode::FAILURE
                    }
                }
            } else {
                run_src(&src, file)
            }
        }
        _ => {
            eprintln!("usage: nexc [run|check] <file.nx> | nexc -e \"<code>\" | nexc");
            ExitCode::from(2)
        }
    }
}
