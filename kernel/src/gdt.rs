//! GDT + TSS. Layout: 0x08 kcode, 0x10 kdata, 0x18 udata, 0x20 ucode, 0x28 TSS.
use crate::arch::Global;
use core::arch::asm;

#[repr(align(16))]
struct Stack([u8; 16384]);
static DF_STACK: Global<Stack> = Global::new(Stack([0; 16384]));
static RING0_STACK: Global<Stack> = Global::new(Stack([0; 16384]));
static TSS: Global<[u8; 104]> = Global::new([0; 104]);
static GDT: Global<[u64; 7]> = Global::new([0; 7]);

pub const IST_DOUBLE_FAULT: u8 = 1;

#[repr(C, packed)]
struct Ptr {
    limit: u16,
    base: u64,
}

pub fn init() {
    let tss = TSS.get();
    let rsp0 = RING0_STACK.get().0.as_ptr() as u64 + 16384;
    let ist1 = DF_STACK.get().0.as_ptr() as u64 + 16384;
    tss[4..12].copy_from_slice(&rsp0.to_le_bytes());
    tss[36..44].copy_from_slice(&ist1.to_le_bytes());
    tss[102..104].copy_from_slice(&104u16.to_le_bytes());

    let base = tss.as_ptr() as u64;
    let limit = 103u64;
    let low = (limit & 0xFFFF)
        | ((base & 0xFF_FFFF) << 16)
        | (0x89u64 << 40)
        | (((limit >> 16) & 0xF) << 48)
        | (((base >> 24) & 0xFF) << 56);
    let g = GDT.get();
    *g = [0, 0x0020_9A00_0000_0000, 0x0000_9200_0000_0000, 0x0000_F200_0000_0000, 0x0020_FA00_0000_0000, low, base >> 32];

    let ptr = Ptr { limit: (core::mem::size_of_val(g) - 1) as u16, base: g.as_ptr() as u64 };
    unsafe {
        asm!("lgdt [{}]", in(reg) &ptr as *const Ptr);
        asm!("push 0x08", "lea {t}, [rip + 2f]", "push {t}", "retfq", "2:", t = out(reg) _);
        asm!("mov ax, 0x10", "mov ds, ax", "mov es, ax", "mov ss, ax", "xor eax, eax", "mov fs, ax", "mov gs, ax", out("ax") _);
        asm!("mov ax, 0x28", "ltr ax", out("ax") _);
    }
}

/// Kernel stack used when an interrupt arrives from ring 3 (set per task by the scheduler).
pub fn set_rsp0(top: u64) {
    TSS.get()[4..12].copy_from_slice(&top.to_le_bytes());
}
pub fn ring0_top() -> u64 {
    RING0_STACK.get().0.as_ptr() as u64 + 16384
}
