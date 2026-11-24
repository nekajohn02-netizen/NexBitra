use core::arch::asm;

/// Run `f` with interrupts disabled, restoring the previous state afterwards.
/// This is the kernel's only lock: with one core it is sufficient and cheap.
pub fn without_interrupts<R>(f: impl FnOnce() -> R) -> R {
    let flags: u64;
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags) };
    let r = f();
    if flags & 0x200 != 0 {
        unsafe { asm!("sti") };
    }
    r
}
