use core::arch::asm;
use core::cell::UnsafeCell;

/// Single-core global cell. The kernel is single-threaded and runs with
/// interrupts disabled, so exclusive access is guaranteed by construction.
pub struct Global<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Global<T> {}
impl<T> Global<T> {
    pub const fn new(v: T) -> Self {
        Global(UnsafeCell::new(v))
    }
    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

#[inline]
pub fn outb(port: u16, v: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack, preserves_flags)) }
}
#[inline]
pub fn outw(port: u16, v: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") v, options(nomem, nostack, preserves_flags)) }
}
#[inline]
pub fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack, preserves_flags)) }
    v
}
pub fn halt() -> ! {
    loop {
        unsafe { asm!("cli", "hlt") }
    }
}
pub fn pause() {
    core::hint::spin_loop();
}
pub fn reboot() -> ! {
    outb(0x64, 0xFE);
    halt()
}
pub fn poweroff() -> ! {
    outw(0x604, 0x2000); // QEMU / Bochs ACPI shutdown
    outw(0xB004, 0x2000);
    halt()
}
pub fn rdtsc() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { asm!("rdtsc", out("eax") lo, out("edx") hi, options(nomem, nostack)) }
    ((hi as u64) << 32) | lo as u64
}

pub fn cpu_brand() -> alloc::string::String {
    use core::arch::x86_64::__cpuid;
    let mut bytes = alloc::vec::Vec::new();
    unsafe {
        if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
            for leaf in 0x8000_0002..=0x8000_0004u32 {
                let r = __cpuid(leaf);
                for w in [r.eax, r.ebx, r.ecx, r.edx] {
                    bytes.extend_from_slice(&w.to_le_bytes());
                }
            }
        }
    }
    let s = alloc::string::String::from_utf8_lossy(&bytes).into_owned();
    let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if s.is_empty() { "unknown x86_64 CPU".into() } else { s.into() }
}

/// Read the CMOS real-time clock: (year, month, day, hour, min, sec).
pub fn rtc() -> (u32, u8, u8, u8, u8, u8) {
    let rd = |r: u8| {
        outb(0x70, r);
        inb(0x71)
    };
    while rd(0x0A) & 0x80 != 0 {}
    let (mut s, mut mi, mut h, mut d, mut mo, mut y) = (rd(0), rd(2), rd(4), rd(7), rd(8), rd(9));
    if rd(0x0B) & 4 == 0 {
        let bcd = |v: u8| (v & 0x0F) + (v >> 4) * 10;
        let pm = h & 0x80;
        s = bcd(s);
        mi = bcd(mi);
        h = bcd(h & 0x7F) | pm;
        d = bcd(d);
        mo = bcd(mo);
        y = bcd(y);
    }
    (2000 + y as u32, mo, d, h & 0x7F, mi, s)
}

pub fn outl(port: u16, v: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack, preserves_flags)) }
}
pub fn inl(port: u16) -> u32 {
    let v: u32;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") v, options(nomem, nostack, preserves_flags)) }
    v
}
pub fn cr2() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr2", out(reg) v, options(nomem, nostack)) }
    v
}
pub fn sti() {
    unsafe { asm!("sti") }
}
/// True while the CPU is halted waiting for an interrupt (used to tell idle time from busy time).
pub static HALTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Sleep the CPU until the next interrupt.
pub fn wait_irq() {
    HALTED.store(true, core::sync::atomic::Ordering::Relaxed);
    unsafe { asm!("hlt") }
    HALTED.store(false, core::sync::atomic::Ordering::Relaxed);
}

pub fn outw16(port: u16, v: u16) {
    outw(port, v)
}
pub fn inw(port: u16) -> u16 {
    let v: u16;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack, preserves_flags)) }
    v
}
