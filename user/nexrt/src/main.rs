//! `nexrt` — runs one Nex program in ring 3. Everything it can do to the
//! outside world is a syscall the kernel checks against the program's
//! manifest capabilities. It has no pointers into kernel memory.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use nexalloc::FreeList;
use nexlang::{Host, Limits, Value};

const HEAP_SIZE: usize = 4 << 20;
const STACK_SIZE: usize = 512 << 10;

global_asm!(
    r#"
    .section .text._start, "ax"
    .global _start
_start:
    lea rsp, [rip + USER_STACK + {stack}]
    call user_main
    ud2

    .section .bss.stack, "aw", @nobits
    .balign 16
USER_STACK:
    .skip {stack}
"#,
    stack = const STACK_SIZE
);

const SYS_EXIT: i64 = 0;
const SYS_WRITE: i64 = 1;
const SYS_READ_SRC: i64 = 2;
const SYS_UPTIME_MS: i64 = 3;
const SYS_SLEEP: i64 = 4;
const SYS_SHA256: i64 = 5;
const SYS_RANDOM: i64 = 6;
const SYS_SRC_LEN: i64 = 7;
const SYS_HTTP_GET: i64 = 8;
const EACCES: i64 = -13;

fn syscall(nr: i64, a: u64, b: u64, c: u64) -> i64 {
    let r: i64;
    unsafe { asm!("int 0x80", inlateout("rax") nr => r, in("rdi") a, in("rsi") b, in("rdx") c, options(nostack)) };
    r
}

fn out(s: &str) {
    syscall(SYS_WRITE, s.as_ptr() as u64, s.len() as u64, 0);
}

fn exit(code: i64) -> ! {
    syscall(SYS_EXIT, code as u64, 0, 0);
    loop {}
}

struct Alloc(UnsafeCell<FreeList>);
unsafe impl Sync for Alloc {}
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        (*self.0.get()).alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        (*self.0.get()).dealloc(p, l)
    }
}
#[global_allocator]
static ALLOC: Alloc = Alloc(UnsafeCell::new(FreeList::new()));

#[repr(align(16))]
struct Heap([u8; HEAP_SIZE]);
static mut HEAP: Heap = Heap([0; HEAP_SIZE]);

struct UHost;

impl Host for UHost {
    fn write(&mut self, s: &str) {
        out(s);
    }
    fn ext_call(&mut self, name: &str, args: &[Value]) -> Option<Result<Value, String>> {
        let cap = match name {
            "ticks" | "uptime_ms" | "sleep" => "time",
            "sha256" => "crypto",
            "random" => "random",
            "http_get" => "net",
            _ => return None,
        };
        let r = match (name, args) {
            ("uptime_ms", []) => syscall(SYS_UPTIME_MS, 0, 0, 0),
            ("ticks", []) => syscall(SYS_UPTIME_MS, 0, 0, 0) / 10,
            ("sleep", [Value::Int(ms)]) if *ms >= 0 => syscall(SYS_SLEEP, *ms as u64, 0, 0),
            ("random", [Value::Int(n)]) if *n > 0 => syscall(SYS_RANDOM, *n as u64, 0, 0),
            ("sha256", [Value::Str(s)]) => {
                let mut digest = [0u8; 32];
                let r = syscall(SYS_SHA256, s.as_ptr() as u64, s.len() as u64, digest.as_mut_ptr() as u64);
                if r == 0 {
                    const H: &[u8; 16] = b"0123456789abcdef";
                    let mut hex = String::new();
                    for b in digest {
                        hex.push(H[(b >> 4) as usize] as char);
                        hex.push(H[(b & 15) as usize] as char);
                    }
                    return Some(Ok(Value::Str(hex)));
                }
                r
            }
            ("http_get", [Value::Str(url)]) => {
                let mut buf: Vec<u8> = vec![0; 65536];
                let r = syscall(SYS_HTTP_GET, url.as_ptr() as u64, url.len() as u64, buf.as_mut_ptr() as u64);
                if r >= 0 {
                    buf.truncate(r as usize);
                    return Some(Ok(Value::Str(String::from_utf8_lossy(&buf).into_owned())));
                }
                if r != EACCES {
                    return Some(Err(String::from("http_get failed (network error)")));
                }
                r
            }
            _ => return Some(Err(format!("wrong arguments to `{}`", name))),
        };
        Some(if r == EACCES {
            Err(format!("capability `{}` not granted to this program (needed by `{}`)", cap, name))
        } else if name == "sleep" {
            Ok(Value::Unit)
        } else {
            Ok(Value::Int(r))
        })
    }
}

#[no_mangle]
extern "C" fn user_main() -> ! {
    unsafe { (*ALLOC.0.get()).init(core::ptr::addr_of_mut!(HEAP) as usize, HEAP_SIZE) };
    let n = syscall(SYS_SRC_LEN, 0, 0, 0).max(0) as usize;
    let mut buf: Vec<u8> = vec![0; n];
    syscall(SYS_READ_SRC, buf.as_mut_ptr() as u64, n as u64, 0);
    let src = String::from_utf8(buf).unwrap_or_default();
    match nexlang::run(&src, &mut UHost, Limits::default()) {
        Ok(Value::Unit) => exit(0),
        Ok(v) => {
            out(&format!("{}\n", v));
            exit(0)
        }
        Err(e) => {
            out(&format!("{}\n", e));
            if let Some(l) = src.lines().nth(e.pos.line.saturating_sub(1) as usize) {
                out(&format!("  | {}\n  | {}^\n", l, " ".repeat(e.pos.col.saturating_sub(1) as usize)));
            }
            exit(1)
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    out(&format!("nexrt panic: {}\n", info.to_string()));
    exit(101)
}
