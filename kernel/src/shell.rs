//! The NexBitra command shell (`nsh`).
use crate::console::{self, Color};
use crate::{arch, heap, keyboard, print, println};
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use nexlang::{Host, Limits, Value};
use nexpkg::Package;

/// Packages shipped inside the kernel image (built by scripts/build.sh).
static BUILTIN_PKGS: &[(&str, &[u8])] = &[("hello", include_bytes!("../../build/hello.nex"))];

struct ShellHost {
    console: bool,
}
impl Host for ShellHost {
    fn write(&mut self, s: &str) {
        if self.console {
            print!("{}", s);
        }
    }
    fn should_stop(&mut self) -> bool {
        // Ctrl+C (0x03) interrupts a running program.
        keyboard::interrupted()
    }
}

struct Shell {
    files: BTreeMap<String, String>,
}

fn banner() {
    console::set_color(Color::Cyan);
    println!(r"  _   _           ____  _ _             ");
    println!(r" | \ | | _____  _| __ )(_) |_ _ __ __ _ ");
    println!(r" |  \| |/ _ \ \/ /  _ \| | __| '__/ _` |");
    println!(r" | |\  |  __/>  <| |_) | | |_| | | (_| |");
    println!(r" |_| \_|\___/_/\_\____/|_|\__|_|  \__,_|");
    console::set_color(Color::Default);
    println!(" NexBitra OS v0.1  -  Rust + Assembly  -  Nex language runtime");
    println!(" Type `help` for commands.\n");
}

fn read_line() -> String {
    let mut line = String::new();
    loop {
        match keyboard::read_blocking() {
            b'\n' => {
                println!();
                return line;
            }
            0x08 | 0x7F => {
                if line.pop().is_some() {
                    print!("\x08 \x08");
                }
            }
            c @ 0x20..=0x7E => {
                line.push(c as char);
                console::putc(c);
            }
            _ => {}
        }
    }
}

fn show_error(src: &str, e: &nexlang::Error) {
    console::set_color(Color::Red);
    println!("{}", e);
    console::set_color(Color::Default);
    if let Some(l) = src.lines().nth(e.pos.line.saturating_sub(1) as usize) {
        println!("  | {}", l);
        println!("  | {}^", " ".repeat(e.pos.col.saturating_sub(1) as usize));
    }
}

fn run_nex(src: &str, console_cap: bool) {
    let mut host = ShellHost { console: console_cap };
    match nexlang::run(src, &mut host, Limits::default()) {
        Ok(Value::Unit) => {}
        Ok(v) => println!("{}", v),
        Err(e) => show_error(src, &e),
    }
}

fn warn(msg: &str) {
    console::set_color(Color::Yellow);
    println!("{}", msg);
    console::set_color(Color::Default);
}

impl Shell {
    fn new() -> Self {
        let mut files = BTreeMap::new();
        files.insert(
            "hello.nx".to_string(),
            "fn main() {\n    println(\"Hello from Nex running inside the NexBitra kernel!\");\n}\n".to_string(),
        );
        files.insert(
            "fib.nx".to_string(),
            "fn fib(n: int) -> int { if n < 2 { return n; } fib(n - 1) + fib(n - 2) }\nprintln(\"fib(20) =\", fib(20));\n".to_string(),
        );
        Shell { files }
    }

    fn dispatch(&mut self, line: &str) {
        let line = line.trim();
        let cmd = line.split_whitespace().next().unwrap_or("");
        let rest = line[cmd.len()..].trim();
        match cmd {
            "" => {}
            "help" => help(),
            "about" => banner(),
            "clear" | "cls" => console::clear(),
            "echo" => println!("{}", rest),
            "sysinfo" | "neofetch" => sysinfo(),
            "mem" => {
                let (u, t) = heap::stats();
                println!("heap: {} KiB used / {} KiB total ({} KiB free)", u / 1024, t / 1024, (t - u) / 1024);
            }
            "time" | "date" => {
                let (y, mo, d, h, mi, s) = arch::rtc();
                println!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} (RTC)", y, mo, d, h, mi, s);
            }
            "ls" => {
                for (n, c) in &self.files {
                    println!("{:<16} {:>6} bytes", n, c.len());
                }
            }
            "cat" => match self.files.get(rest) {
                Some(c) => print!("{}", c),
                None => warn("cat: no such file"),
            },
            "write" => match rest.split_once(' ') {
                Some((name, text)) => {
                    self.files.insert(name.to_string(), format!("{}\n", text));
                }
                None => warn("usage: write <name> <text>"),
            },
            "rm" => {
                if self.files.remove(rest).is_none() {
                    warn("rm: no such file");
                }
            }
            "nex" => {
                if rest.is_empty() {
                    warn("usage: nex <code>   (or `repl` for interactive mode)");
                } else {
                    run_nex(rest, true);
                }
            }
            "run" => match self.files.get(rest) {
                Some(src) => run_nex(&src.clone(), true),
                None => warn("usage: run <file.nx>   (see `ls`)"),
            },
            "repl" => self.repl(),
            "pkg" => self.pkg(rest),
            "reboot" => arch::reboot(),
            "poweroff" | "shutdown" => {
                println!("Powering off...");
                arch::poweroff()
            }
            other => warn(&format!("nsh: command not found: {} (try `help`)", other)),
        }
    }

    fn repl(&mut self) {
        println!("Nex REPL. `fn`/`let` definitions persist. `:q` to exit.");
        let mut history = String::new();
        loop {
            console::set_color(Color::Magenta);
            print!("nex> ");
            console::set_color(Color::Default);
            let l = read_line();
            let t = l.trim();
            if t == ":q" {
                return;
            }
            if t.starts_with("fn ") || t.starts_with("let ") {
                let cand = format!("{}{}\n", history, t);
                match nexlang::check(&cand) {
                    Ok(_) => history = cand,
                    Err(e) => show_error(t, &e),
                }
            } else if !t.is_empty() {
                run_nex(&format!("{}{}", history, t), true);
            }
        }
    }

    fn pkg(&mut self, args: &str) {
        let mut it = args.split_whitespace();
        match (it.next(), it.next()) {
            (Some("list"), _) | (None, _) => {
                for (n, b) in BUILTIN_PKGS {
                    match Package::parse(b) {
                        Ok(p) => match p.manifest() {
                            Ok(m) => println!("{:<12} v{:<8} caps: [{}]  ({} bytes)", n, m.version, m.capabilities.join(", "), b.len()),
                            Err(e) => warn(&format!("{}: {}", n, e)),
                        },
                        Err(e) => warn(&format!("{}: {}", n, e)),
                    }
                }
            }
            (Some("run"), Some(name)) => {
                let Some((_, bytes)) = BUILTIN_PKGS.iter().find(|(n, _)| *n == name) else {
                    return warn("pkg: no such package");
                };
                let pkg = match Package::parse(bytes) {
                    Ok(p) => p,
                    Err(e) => return warn(&format!("pkg: refusing to run: {}", e)),
                };
                let (m, code) = match (pkg.manifest(), pkg.entry_code()) {
                    (Ok(m), Ok(c)) => (m, c),
                    (Err(e), _) | (_, Err(e)) => return warn(&format!("pkg: {}", e)),
                };
                println!("[pkg] SHA-256 verified. Running {} {} with capabilities [{}]", m.name, m.version, m.capabilities.join(", "));
                run_nex(code, m.has_capability("console"));
            }
            _ => warn("usage: pkg [list] | pkg run <name>"),
        }
    }
}

fn help() {
    println!("NexBitra shell commands:");
    for (c, d) in [
        ("help", "this help"),
        ("about / sysinfo", "banner / system information"),
        ("clear, echo, time, mem", "basic utilities"),
        ("ls, cat, write, rm", "RAM filesystem (write <name> <text>)"),
        ("nex <code>", "run Nex code, e.g.  nex 6 * 7"),
        ("repl", "interactive Nex REPL"),
        ("run <file.nx>", "run a Nex script from the RAM filesystem"),
        ("pkg [list|run <n>]", "list/run signed-by-hash .nex packages (capability checked)"),
        ("reboot, poweroff", "restart / shut down"),
    ] {
        println!("  {:<24} {}", c, d);
    }
    println!("Ctrl+C interrupts a running Nex program.");
}

fn sysinfo() {
    let (u, t) = heap::stats();
    let rows: Vec<(&str, String)> = alloc::vec![
        ("OS", "NexBitra 0.1 (x86_64)".to_string()),
        ("Kernel", "Rust no_std + Assembly boot stage".to_string()),
        ("CPU", arch::cpu_brand()),
        ("Heap", format!("{} / {} MiB", u >> 20, t >> 20)),
        ("Language", format!("Nex {}", env!("CARGO_PKG_VERSION"))),
        ("Packages", ".nex v1 (SHA-256 integrity)".to_string()),
    ];
    for (k, v) in rows {
        console::set_color(Color::Cyan);
        print!("{:<10}", k);
        console::set_color(Color::Default);
        println!("{}", v);
    }
}

pub fn run() -> ! {
    banner();
    let mut sh = Shell::new();
    loop {
        console::set_color(Color::Green);
        print!("nex@bitra");
        console::set_color(Color::Default);
        print!(":/> ");
        let line = read_line();
        sh.dispatch(&line);
    }
}
