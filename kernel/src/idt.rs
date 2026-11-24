//! IDT, CPU exception handlers and the timer vector.
use crate::arch::{self, Global};
use crate::console::{self, Color};
use crate::{gdt, println};
use core::arch::asm;

#[derive(Clone, Copy)]
#[repr(C)]
struct Entry {
    lo: u16,
    sel: u16,
    ist: u8,
    attr: u8,
    mid: u16,
    hi: u32,
    zero: u32,
}
const EMPTY: Entry = Entry { lo: 0, sel: 0, ist: 0, attr: 0, mid: 0, hi: 0, zero: 0 };
static IDT: Global<[Entry; 256]> = Global::new([EMPTY; 256]);

#[repr(C)]
pub struct Frame {
    rip: u64,
    cs: u64,
    rflags: u64,
    rsp: u64,
    ss: u64,
}

fn set(vec: usize, handler: u64, ist: u8) {
    set_attr(vec, handler, ist, 0x8E)
}

fn set_attr(vec: usize, handler: u64, ist: u8, attr: u8) {
    IDT.get()[vec] = Entry {
        lo: handler as u16,
        sel: 0x08,
        ist,
        attr, // 0x8E = present, ring0, interrupt gate; 0xEE = callable from ring 3
        mid: (handler >> 16) as u16,
        hi: (handler >> 32) as u32,
        zero: 0,
    };
}

fn fault(name: &str, f: &Frame, err: Option<u64>) -> ! {
    console::set_color(Color::Red);
    println!("\n*** CPU EXCEPTION: {}", name);
    println!("    rip={:#x} cs={:#x} rflags={:#x} rsp={:#x}", f.rip, f.cs, f.rflags, f.rsp);
    if let Some(e) = err {
        println!("    error code={:#x}", e);
    }
    console::set_color(Color::Default);
    arch::halt()
}

extern "x86-interrupt" fn divide(f: Frame) {
    if f.cs & 3 == 3 {
        crate::user::user_fault("divide error", f.rip, 0);
    }
    fault("divide error (#DE)", &f, None)
}
extern "x86-interrupt" fn breakpoint(f: Frame) {
    println!("[breakpoint] at rip={:#x}", f.rip);
}
extern "x86-interrupt" fn invalid_opcode(f: Frame) {
    if f.cs & 3 == 3 {
        crate::user::user_fault("invalid opcode", f.rip, 0);
    }
    fault("invalid opcode (#UD)", &f, None)
}
extern "x86-interrupt" fn double_fault(f: Frame, e: u64) -> ! {
    fault("DOUBLE FAULT (#DF)", &f, Some(e))
}
extern "x86-interrupt" fn gpf(f: Frame, e: u64) {
    if f.cs & 3 == 3 {
        crate::user::user_fault("general protection fault (privileged/illegal instruction)", f.rip, 0);
    }
    fault("general protection fault (#GP)", &f, Some(e))
}
extern "x86-interrupt" fn page_fault(f: Frame, e: u64) {
    if f.cs & 3 == 3 {
        crate::user::user_fault("page fault (illegal memory access)", f.rip, arch::cr2());
    }
    println!("    faulting address (cr2) = {:#x}", arch::cr2());
    fault("page fault (#PF)", &f, Some(e))
}
extern "x86-interrupt" fn generic(f: Frame) {
    fault("unhandled CPU exception", &f, None)
}

extern "C" {
    fn irq0_stub();
    fn syscall_stub();
}

pub fn init() {
    for v in 0..32 {
        set(v, generic as usize as u64, 0);
    }
    set(0, divide as usize as u64, 0);
    set(3, breakpoint as usize as u64, 0);
    set(6, invalid_opcode as usize as u64, 0);
    set(8, double_fault as usize as u64, gdt::IST_DOUBLE_FAULT);
    set(13, gpf as usize as u64, 0);
    set(14, page_fault as usize as u64, 0);
    set(32, irq0_stub as usize as u64, 0);
    set_attr(0x80, syscall_stub as usize as u64, 0, 0xEE);

    #[repr(C, packed)]
    struct Ptr {
        limit: u16,
        base: u64,
    }
    let idt = IDT.get();
    let ptr = Ptr { limit: (core::mem::size_of_val(idt) - 1) as u16, base: idt.as_ptr() as u64 };
    unsafe { asm!("lidt [{}]", in(reg) &ptr as *const Ptr) };
}
