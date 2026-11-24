//! Ring-3 processes: loading, the `int 0x80` syscall interface, and fault containment.
use crate::arch::{self, Global};
use crate::sync::without_interrupts;
use crate::{print, println, sched, vmm};
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::arch::global_asm;

pub const BASE: u64 = 0x4000_0000;
pub const SIZE: u64 = 8 << 20;
pub const STACK_TOP: u64 = BASE + SIZE;
pub static NEXRT: &[u8] = include_bytes!("../../build/nexrt.bin");

const EACCES: i64 = -13;
const ENOSYS: i64 = -38;
const EFAULT: i64 = -14;

struct Proc {
    task: u32,
    caps: Vec<String>,
    source: String,
    kctx: *mut u64,
    aspace: Option<vmm::AddressSpace>,
}
static PROCS: Global<Vec<Box<Proc>>> = Global::new(Vec::new());

extern "C" {
    fn enter_user(entry: u64, user_rsp: u64, kctx: *mut u64) -> i64;
    fn exit_to_kernel(kctx: u64, code: i64) -> !;
}

global_asm!(
    r#"
    .section .text
    .global enter_user
enter_user:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    mov [rdx], rsp
    push 0x1b
    push rsi
    push 0x202
    push 0x23
    push rdi
    iretq

    .global exit_to_kernel
exit_to_kernel:
    mov rsp, rdi
    mov rax, rsi
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

    .global syscall_stub
syscall_stub:
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    mov rdi, rsp
    sti
    call syscall_dispatch
    cli
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    iretq
"#
);

#[repr(C)]
pub struct Regs {
    r15: u64,
    r14: u64,
    r13: u64,
    r12: u64,
    r11: u64,
    r10: u64,
    r9: u64,
    r8: u64,
    rbp: u64,
    rdi: u64,
    rsi: u64,
    rdx: u64,
    rcx: u64,
    rbx: u64,
    rax: u64,
}

fn with_cur<R>(f: impl FnOnce(&mut Proc) -> R) -> Option<R> {
    let id = sched::current_id();
    without_interrupts(|| PROCS.get().iter_mut().find(|p| p.task == id).map(|p| f(p)))
}

fn user_range(ptr: u64, len: u64) -> bool {
    ptr >= BASE && len <= SIZE && ptr.checked_add(len).is_some_and(|e| e <= STACK_TOP)
}

fn has_cap(cap: &str) -> bool {
    with_cur(|p| p.caps.iter().any(|c| c == cap)).unwrap_or(false)
}

#[no_mangle]
extern "C" fn syscall_dispatch(r: &mut Regs) {
    let (a, b, c) = (r.rdi, r.rsi, r.rdx);
    let ret: i64 = match r.rax {
        0 => exit_current(a as i64),
        1 => {
            if !has_cap("console") {
                EACCES
            } else if !user_range(a, b) || b > 1 << 16 {
                EFAULT
            } else {
                let bytes = unsafe { core::slice::from_raw_parts(a as *const u8, b as usize) };
                print!("{}", String::from_utf8_lossy(bytes));
                b as i64
            }
        }
        7 => with_cur(|p| p.source.len() as i64).unwrap_or(0),
        2 => {
            if !user_range(a, b) {
                EFAULT
            } else {
                with_cur(|p| {
                    let n = p.source.len().min(b as usize);
                    unsafe { core::ptr::copy_nonoverlapping(p.source.as_ptr(), a as *mut u8, n) };
                    n as i64
                })
                .unwrap_or(0)
            }
        }
        3 | 4 if !has_cap("time") => EACCES,
        3 => sched::uptime_ms() as i64,
        4 => {
            sched::sleep_ms(a.min(60_000));
            0
        }
        5 => {
            if !has_cap("crypto") {
                EACCES
            } else if !user_range(a, b) || b > 1 << 20 || !user_range(c, 32) {
                EFAULT
            } else {
                let data = unsafe { core::slice::from_raw_parts(a as *const u8, b as usize) };
                let d = nexpkg::sha256::sha256(data);
                unsafe { core::ptr::copy_nonoverlapping(d.as_ptr(), c as *mut u8, 32) };
                0
            }
        }
        6 => {
            if !has_cap("random") {
                EACCES
            } else if a == 0 {
                EFAULT
            } else {
                // xorshift seeded from the TSC: fine for demos, NOT cryptographic.
                let mut x = arch::rdtsc() | 1;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % a) as i64
            }
        }
        8 => {
            // http_get(url_ptr, url_len, out_ptr) with out_cap in rcx-less ABI: out buffer is 64 KiB at `c`
            if !has_cap("net") {
                EACCES
            } else if !user_range(a, b) || b > 2048 || !user_range(c, 65536) {
                EFAULT
            } else {
                let url = unsafe { core::slice::from_raw_parts(a as *const u8, b as usize) };
                match core::str::from_utf8(url).ok().map(|u| crate::net::http_get(u, 65536 - 4)) {
                    Some(Ok((_, body))) => {
                        unsafe { core::ptr::copy_nonoverlapping(body.as_ptr(), c as *mut u8, body.len()) };
                        body.len() as i64
                    }
                    _ => -5, // EIO
                }
            }
        }
        _ => ENOSYS,
    };
    r.rax = ret as u64;
}

/// Terminate the current process and return control to its supervising kernel thread.
fn exit_current(code: i64) -> ! {
    let kctx = with_cur(|p| p.kctx).unwrap_or(core::ptr::null_mut());
    if kctx.is_null() {
        sched::exit();
    }
    arch::sti();
    unsafe { exit_to_kernel(*kctx, code) }
}

/// A CPU exception raised in ring 3: contain it by killing only that process.
pub fn user_fault(what: &str, rip: u64, addr: u64) -> ! {
    crate::console::set_color(crate::console::Color::Red);
    let id = sched::current_id();
    if addr != 0 {
        println!("[proc {}] KILLED: {} at rip={:#x}, address={:#x}", id, what, rip, addr);
    } else {
        println!("[proc {}] KILLED: {} at rip={:#x}", id, what, rip);
    }
    crate::console::set_color(crate::console::Color::Default);
    exit_current(-11)
}

fn thread_main(image: &'static [u8], source: String, caps: Vec<String>) {
    let id = sched::current_id();
    let Some(aspace) = vmm::AddressSpace::new_user(sched::boot_cr3(), BASE, SIZE, image) else {
        println!("[proc {}] cannot start: out of physical memory", id);
        return;
    };
    let pml4 = aspace.pml4;
    let mut kctx: u64 = 0;
    without_interrupts(|| {
        PROCS.get().push(Box::new(Proc { task: id, caps, source, kctx: &mut kctx, aspace: Some(aspace) }))
    });
    sched::set_cr3(pml4);
    // Kernel entries from ring 3 must not clobber this frame or the context saved by enter_user.
    let rsp: u64;
    unsafe { core::arch::asm!("mov {}, rsp", out(reg) rsp) };
    sched::set_kstack_top((rsp - 1024) & !15);
    let code = unsafe { enter_user(BASE, STACK_TOP - 16, &mut kctx) };
    sched::set_cr3(0);
    let p = without_interrupts(|| {
        let v = PROCS.get();
        v.iter().position(|p| p.task == id).map(|i| v.remove(i))
    });
    drop(p); // returns every page-table and user frame to the PMM
    if code != 0 {
        println!("[proc {}] exited with code {}", id, code);
    }
}

/// Start a sandboxed Nex program (the `nexrt` runtime in ring 3).
pub fn spawn_nex(name: &str, source: String, caps: Vec<String>) -> u32 {
    spawn_image(name, NEXRT, source, caps)
}

pub fn spawn_image(name: &str, image: &'static [u8], source: String, caps: Vec<String>) -> u32 {
    sched::spawn(name, Box::new(move || thread_main(image, source, caps)))
}

/// Kill a task; if it is a user process its address space is reclaimed.
pub fn kill(id: u32) -> bool {
    if !sched::kill(id) {
        return false;
    }
    let p = without_interrupts(|| {
        let v = PROCS.get();
        v.iter().position(|p| p.task == id).map(|i| v.remove(i))
    });
    drop(p);
    true
}

pub fn count() -> usize {
    without_interrupts(|| PROCS.get().len())
}
