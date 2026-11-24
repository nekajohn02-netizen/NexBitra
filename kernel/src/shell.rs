//! The NexBitra command shell (`nsh`).
use crate::console::{self, Color};
use crate::{arch, fs, heap, httpd, keyboard, net, pci, pmm, print, println, sched, user};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use nexlang::{Host, Limits, Value};
use nexpkg::Package;

/// Packages shipped inside the kernel image (built by scripts/build.sh).
static BUILTIN_PKGS: &[(&str, &[u8])] = &[
    ("hello", include_bytes!("../../build/hello.nex")),
    ("clock", include_bytes!("../../build/clock.nex")),
    ("sneaky", include_bytes!("../../build/sneaky.nex")),
];

/// Execution context of a Nex program. `caps == None` means an interactive
/// user session (all host functions allowed); packages run with exactly the
/// capabilities their manifest declares.
struct ShellHost {
    console: bool,
    caps: Option<Vec<String>>,
    interactive: bool,
    tag: Option<u32>,
}

impl ShellHost {
    fn user() -> Self {
        ShellHost { console: true, caps: None, interactive: true, tag: None }
    }
    fn allowed(&self, cap: &str) -> bool {
        self.caps.as_ref().map_or(true, |c| c.iter().any(|x| x == cap))
    }
}

impl Host for ShellHost {
    fn write(&mut self, s: &str) {
        if !self.console {
            return;
        }
        match self.tag {
            Some(id) => print!("[{}] {}", id, s),
            None => print!("{}", s),
        }
    }
    fn should_stop(&mut self) -> bool {
        // Ctrl+C interrupts interactive programs; background tasks are stopped with `kill`.
        self.interactive && keyboard::interrupted()
    }
    fn ext_call(&mut self, name: &str, args: &[Value]) -> Option<Result<Value, String>> {
        let need = match name {
            "ticks" | "uptime_ms" | "sleep" => "time",
            "sha256" => "crypto",
            "random" => "random",
            "http_get" => "net",
            _ => return None,
        };
        if !self.allowed(need) {
            return Some(Err(format!("capability `{}` not granted to this program (needed by `{}`)", need, name)));
        }
        Some(match (name, args) {
            ("ticks", []) => Ok(Value::Int(sched::ticks() as i64)),
            ("uptime_ms", []) => Ok(Value::Int(sched::uptime_ms() as i64)),
            ("sleep", [Value::Int(ms)]) if *ms >= 0 => {
                sched::sleep_ms(*ms as u64);
                Ok(Value::Unit)
            }
            ("sha256", [Value::Str(s)]) => Ok(Value::Str(nexpkg::hex(&nexpkg::sha256::sha256(s.as_bytes())))),
            ("random", [Value::Int(n)]) if *n > 0 => {
                // xorshift seeded from the TSC: fine for demos, NOT cryptographic.
                let mut x = arch::rdtsc() | 1;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                Ok(Value::Int((x % (*n as u64)) as i64))
            }
            ("http_get", [Value::Str(url)]) => match net::http_get(url, 64 * 1024) {
                Ok((_, body)) => Ok(Value::Str(String::from_utf8_lossy(&body).into_owned())),
                Err(e) => Err(e),
            },
            _ => Err(format!("wrong arguments to `{}`", name)),
        })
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
    println!(" NexBitra OS v0.5  -  Rust + Assembly  -  Nex language runtime");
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

fn run_nex(src: &str, mut host: ShellHost) {
    match nexlang::run(src, &mut host, Limits::default()) {
        Ok(Value::Unit) => {}
        Ok(v) => println!("{}", v),
        Err(e) => show_error(src, &e),
    }
}

/// Run a Nex program in its own ring-3 process and wait for it (Ctrl+C kills it).
fn run_sandboxed(name: &str, src: &str, caps: Vec<String>) {
    if let Err(e) = nexlang::check(src) {
        return show_error(src, &e);
    }
    let id = user::spawn_nex(name, src.to_string(), caps);
    while sched::alive(id) {
        if keyboard::interrupted() {
            user::kill(id);
            println!("^C  (process {} killed)", id);
            return;
        }
        arch::wait_irq();
    }
}

/// Hostile "programs" in raw machine code: each must be contained by the kernel.
static ATTACKS: &[(&str, &[u8])] = &[
    ("write kernel memory  (mov byte [0x100000], 1)", &[0xC6, 0x04, 0x25, 0x00, 0x00, 0x10, 0x00, 0x01]),
    ("read kernel memory   (mov al, [0x100000])", &[0x8A, 0x04, 0x25, 0x00, 0x00, 0x10, 0x00]),
    ("disable interrupts   (cli)", &[0xFA]),
    ("halt the CPU         (hlt)", &[0xF4]),
    ("divide by zero       (xor ecx,ecx; div ecx)", &[0x31, 0xC9, 0xF7, 0xF1]),
    ("illegal instruction  (ud2)", &[0x0F, 0x0B]),
];

fn usertest() {
    let (_, free_before) = pmm::stats();
    for (what, code) in ATTACKS {
        println!("attack: {}", what);
        let id = user::spawn_image("attack", code, String::new(), Vec::new());
        while sched::alive(id) {
            arch::wait_irq();
        }
    }
    let (_, free_after) = pmm::stats();
    println!("kernel survived all attacks. physical frames before/after: {}/{} (leak: {})", free_before, free_after, free_before as i64 - free_after as i64);
}

fn now() -> u64 {
    sched::uptime_ms()
}

fn show_fs_err(e: nexfs::Error) {
    console::set_color(Color::Red);
    println!("fs: {}", e);
    console::set_color(Color::Default);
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
                println!("heap:     {} KiB used / {} KiB total", u / 1024, t / 1024);
                let (tot, free) = pmm::stats();
                println!("physical: {} MiB usable, {} MiB free ({} frames)", tot * 4 / 1024, free * 4 / 1024, free);
            }
            "time" | "date" => {
                let (y, mo, d, h, mi, s) = arch::rtc();
                println!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} (RTC)", y, mo, d, h, mi, s);
            }
            "ls" => {
                if fs::mounted() {
                    let rows = fs::with(|f| f.list()).unwrap_or_default();
                    for i in rows.iter().filter(|i| i.name.starts_with(rest)) {
                        println!("{:<34} {:>9} bytes", i.name, i.size);
                    }
                } else {
                    for (n, c) in &self.files {
                        println!("{:<34} {:>9} bytes  (RAM)", n, c.len());
                    }
                }
            }
            "cat" => match self.try_load(rest) {
                Err(Some(e)) => show_fs_err(e),
                Err(None) => warn("cat: no such file"),
                Ok(bytes) => {
                    let shown = &bytes[..bytes.len().min(16 * 1024)];
                    print!("{}", String::from_utf8_lossy(shown));
                    if bytes.len() > shown.len() {
                        println!("\n... ({} more bytes)", bytes.len() - shown.len());
                    }
                }
            },
            "write" => match rest.split_once(' ') {
                Some((name, text)) => {
                    let data = format!("{}\n", text);
                    if fs::mounted() {
                        if let Some(Err(e)) = fs::with(|f| f.write(name, data.as_bytes(), now())) {
                            show_fs_err(e);
                        }
                    } else {
                        self.files.insert(name.to_string(), data);
                    }
                }
                None => warn("usage: write <name> <text>"),
            },
            "rm" => {
                if fs::mounted() {
                    if let Some(Err(e)) = fs::with(|f| f.remove(rest)) {
                        show_fs_err(e);
                    }
                } else if self.files.remove(rest).is_none() {
                    warn("rm: no such file");
                }
            }
            "df" => println!("{}", fs::describe()),
            "fsck" => match fs::with(|f| f.fsck()) {
                Some(Ok(r)) => {
                    println!("{} file(s) checked", r.files);
                    for n in &r.bad_hash {
                        println!("  DAMAGED (SHA-256 mismatch): {}", n);
                    }
                    for n in &r.out_of_range {
                        println!("  extent out of range: {}", n);
                    }
                    for (a, b) in &r.overlaps {
                        println!("  extents overlap: {} / {}", a, b);
                    }
                    if r.is_clean() {
                        println!("filesystem clean");
                    }
                }
                Some(Err(e)) => show_fs_err(e),
                None => warn("fsck: no mounted filesystem"),
            },
            "format" => {
                if rest == "yes" {
                    match fs::format() {
                        Ok(()) => println!("formatted: {}", fs::describe()),
                        Err(e) => show_fs_err(e),
                    }
                } else {
                    warn("this ERASES the disk. type `format yes` to confirm");
                }
            }
            "nex" => {
                if rest.is_empty() {
                    warn("usage: nex <code>   (or `repl` for interactive mode)");
                } else {
                    run_nex(rest, ShellHost::user());
                }
            }
            "run" => match self.load(rest) {
                Some(src) => run_sandboxed(rest, &String::from_utf8_lossy(&src), ["console", "time", "crypto", "random", "net"].map(String::from).to_vec()),
                None => warn("usage: run <file.nx>   (see `ls`)"),
            },
            "repl" => self.repl(),
            "pkg" => self.pkg(rest),
            "ps" => {
                println!("{:<4} {:<14} {:<12} {:>8}", "PID", "NAME", "STATE", "CPU(ms)");
                for (id, name, st, t) in sched::list() {
                    let st = match st {
                        sched::State::Running => "running".to_string(),
                        sched::State::Ready => "ready".to_string(),
                        sched::State::Sleeping(_) => "sleeping".to_string(),
                        sched::State::Dead => "dead".to_string(),
                    };
                    println!("{:<4} {:<14} {:<12} {:>8}", id, name, st, t * 1000 / crate::pic::HZ);
                }
            }
            "spawn" => match rest.split_once(' ') {
                Some((name, code)) if !name.is_empty() => {
                    if let Err(e) = nexlang::check(code) {
                        return show_error(code, &e);
                    }
                    let caps = ["console", "time", "crypto", "random", "net"].map(String::from).to_vec();
                    let id = user::spawn_nex(name, code.to_string(), caps);
                    println!("spawned task {} ({})", id, name);
                }
                _ => warn("usage: spawn <name> <nex code>   e.g. spawn ticker for i in 0..5 { println(i); sleep(500); }"),
            },
            "ifconfig" | "net" => net::describe(),
            "resolve" => match net::resolve(rest) {
                Ok(ip) => println!("{} has address {}", rest, ip),
                Err(e) => warn(&e),
            },
            "ping" => {
                let mut it = rest.split_whitespace();
                let host = it.next().unwrap_or("");
                let count: u16 = it.next().and_then(|c| c.parse().ok()).unwrap_or(4).min(50);
                match net::resolve(host) {
                    Err(e) => warn(&e),
                    Ok(ip) => {
                        let (mut ok, mut total) = (0u16, 0u64);
                        for seq in 1..=count {
                            match net::ping(ip, seq) {
                                Some(ms) => {
                                    ok += 1;
                                    total += ms;
                                    println!("reply from {}: seq={} time={} ms", ip, seq, ms);
                                }
                                None => println!("request timed out: seq={}", seq),
                            }
                            sched::sleep_ms(300);
                        }
                        println!("{} sent, {} received, avg {} ms", count, ok, if ok > 0 { total / ok as u64 } else { 0 });
                    }
                }
            }
            "fetch" => {
                let mut it = rest.split_whitespace();
                match (it.next(), it.next()) {
                    (Some(url), save) => match net::http_get(url, 4 << 20) {
                        Ok((status, body)) => {
                            println!("{}  ({} bytes)", status, body.len());
                            match save {
                                Some(name) if fs::mounted() => match fs::with(|f| f.write(name, &body, now())) {
                                    Some(Ok(())) => println!("saved to {}", name),
                                    Some(Err(e)) => show_fs_err(e),
                                    None => {}
                                },
                                _ => {
                                    let shown = &body[..body.len().min(2000)];
                                    println!("{}", String::from_utf8_lossy(shown));
                                    if body.len() > shown.len() {
                                        println!("... ({} more bytes; `fetch <url> <name>` saves to disk)", body.len() - shown.len());
                                    }
                                }
                            }
                        }
                        Err(e) => warn(&e),
                    },
                    _ => warn("usage: fetch http://host[:port]/path [save-as-name]"),
                }
            }
            "httpd" => match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
                ["stop"] => println!("{}", if httpd::stop() { "httpd stopped" } else { "httpd is not running" }),
                ["status"] => println!("httpd: {}, {} request(s) served", if httpd::running() { "running" } else { "stopped" }, httpd::served()),
                args => {
                    let port = args.first().and_then(|p| p.parse().ok()).unwrap_or(80);
                    match httpd::start(port) {
                        Ok(id) => println!("httpd started as task {} on port {}", id, port),
                        Err(e) => warn(e),
                    }
                }
            },
            "usertest" => usertest(),
            "kill" => match rest.parse::<u32>() {
                Ok(id) if user::kill(id) => println!("killed {}", id),
                _ => warn("kill: no such killable task (see `ps`)"),
            },
            "sleep" => match rest.parse::<u64>() {
                Ok(ms) => sched::sleep_ms(ms),
                Err(_) => warn("usage: sleep <ms>"),
            },
            "uptime" => {
                let ms = sched::uptime_ms();
                println!("up {}.{:03} s  ({} ticks @ {} Hz)", ms / 1000, ms % 1000, sched::ticks(), crate::pic::HZ);
            }
            "lspci" => {
                for d in pci::scan() {
                    println!("{}", pci::describe(&d));
                }
            }
            "int3" => unsafe { core::arch::asm!("int3") },
            "crash" => {
                warn("triggering a page fault on purpose; the kernel will report it and halt");
                unsafe { (0x0000_7000_0000_0000u64 as *mut u8).write_volatile(1) };
            }
            "reboot" => arch::reboot(),
            "poweroff" | "shutdown" => {
                println!("Powering off...");
                arch::poweroff()
            }
            other => warn(&format!("nsh: command not found: {} (try `help`)", other)),
        }
    }

    /// Read a file from the disk if mounted, else from the RAM filesystem.
    /// `Err(None)` = not found; `Err(Some(e))` = the filesystem reported a real problem.
    fn try_load(&self, name: &str) -> Result<Vec<u8>, Option<nexfs::Error>> {
        if fs::mounted() {
            match fs::with(|f| f.read(name)) {
                Some(Ok(d)) => Ok(d),
                Some(Err(nexfs::Error::NotFound)) | None => Err(None),
                Some(Err(e)) => Err(Some(e)),
            }
        } else {
            self.files.get(name).map(|s| s.clone().into_bytes()).ok_or(None)
        }
    }

    /// Like `try_load`, but reports filesystem errors itself.
    fn load(&self, name: &str) -> Option<Vec<u8>> {
        match self.try_load(name) {
            Ok(d) => Some(d),
            Err(Some(e)) => {
                show_fs_err(e);
                None
            }
            Err(None) => None,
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
                run_nex(&format!("{}{}", history, t), ShellHost::user());
            }
        }
    }

    fn pkg(&mut self, args: &str) {
        let mut it = args.split_whitespace();
        match (it.next(), it.next()) {
            (Some("list"), _) | (None, _) => {
                for (n, b) in BUILTIN_PKGS {
                    describe_pkg(n, b, "built-in");
                }
                let disk: Vec<String> = fs::with(|f| f.list().into_iter().map(|i| i.name).filter(|n| n.starts_with("apps/") && n.ends_with(".nex")).collect()).unwrap_or_default();
                for n in disk {
                    if let Some(b) = self.load(&n) {
                        describe_pkg(&n, &b, "disk");
                    }
                }
            }
            (Some("run"), Some(name)) => {
                let bytes: Vec<u8> = match BUILTIN_PKGS.iter().find(|(n, _)| *n == name) {
                    Some((_, b)) => b.to_vec(),
                    None => match self.try_load(&format!("apps/{}.nex", name)).or_else(|_| self.try_load(name)) {
                        Ok(b) => b,
                        Err(Some(e)) => return show_fs_err(e),
                        Err(None) => return warn("pkg: no such package (built-in or apps/<name>.nex on disk)"),
                    },
                };
                let pkg = match Package::parse(&bytes) {
                    Ok(p) => p,
                    Err(e) => return warn(&format!("pkg: refusing to run: {}", e)),
                };
                let (m, code) = match (pkg.manifest(), pkg.entry_code()) {
                    (Ok(m), Ok(c)) => (m, c),
                    (Err(e), _) | (_, Err(e)) => return warn(&format!("pkg: {}", e)),
                };
                println!("[pkg] SHA-256 verified. Running {} {} in an isolated ring-3 process, capabilities [{}]", m.name, m.version, m.capabilities.join(", "));
                run_sandboxed(&m.name, code, m.capabilities.clone());
            }
            _ => warn("usage: pkg [list] | pkg run <name>"),
        }
    }
}

fn describe_pkg(name: &str, bytes: &[u8], origin: &str) {
    match Package::parse(bytes).and_then(|p| p.manifest()) {
        Ok(m) => println!("{:<22} v{:<7} [{}] caps: [{}]  ({} bytes)", name, m.version, origin, m.capabilities.join(", "), bytes.len()),
        Err(e) => warn(&format!("{}: {}", name, e)),
    }
}

fn help() {
    println!("NexBitra shell commands:");
    for (c, d) in [
        ("help", "this help"),
        ("about / sysinfo", "banner / system information"),
        ("clear, echo, time, mem", "basic utilities"),
        ("ls [prefix], cat, write, rm", "files (NexFS on disk if present, else RAM)"),
        ("df, fsck, format yes", "filesystem info / verify all checksums / erase+format disk"),
        ("nex <code>", "run Nex code in the shell itself (trusted, fast)"),
        ("repl", "interactive Nex REPL"),
        ("run <file.nx>", "run a script in an isolated ring-3 process"),
        ("pkg [list|run <n>]", "list/run signed-by-hash .nex packages (capability checked)"),
        ("ps, spawn, kill, sleep", "sandboxed background tasks: spawn <name> <nex code>"),
        ("usertest", "run hostile ring-3 programs; the kernel must survive them"),
        ("uptime, lspci", "timer uptime / PCI devices"),
        ("ifconfig, ping, resolve", "network info, ICMP echo, DNS lookup"),
        ("fetch <url> [name]", "HTTP GET (print, or save to disk)"),
        ("httpd [port]|stop|status", "web server for the files on the disk"),
        ("int3, crash", "test CPU exception handlers (crash halts)"),
        ("reboot, poweroff", "restart / shut down"),
    ] {
        println!("  {:<24} {}", c, d);
    }
    println!("Ctrl+C interrupts a running Nex program. Host fns (need caps): sleep ticks uptime_ms sha256 random.");
}

fn sysinfo() {
    let (u, t) = heap::stats();
    let rows: Vec<(&str, String)> = alloc::vec![
        ("OS", "NexBitra 0.5 (x86_64)".to_string()),
        ("Kernel", "Rust no_std + Assembly boot stage".to_string()),
        ("CPU", arch::cpu_brand()),
        ("Heap", format!("{} / {} MiB", u >> 20, t >> 20)),
        ("Language", format!("Nex {}", env!("CARGO_PKG_VERSION"))),
        ("Packages", ".nex v1 (SHA-256 integrity)".to_string()),
        ("Storage", fs::describe()),
        ("Network", if net::present() { net::with(|st, _, _| if st.configured { format!("{} (virtio-net)", st.cfg.ip) } else { "not configured".to_string() }).unwrap_or_default() } else { "no device".to_string() }),
        ("Memory", format!("{} MiB usable physical", pmm::stats().0 * 4 / 1024)),
        ("Uptime", format!("{} s", sched::uptime_ms() / 1000)),
        ("Tasks", format!("{} (preemptive, {} Hz), {} user process(es)", sched::list().len(), crate::pic::HZ, user::count())),
        ("Isolation", "ring-3 processes, per-process page tables, int 0x80 syscalls".to_string()),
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
