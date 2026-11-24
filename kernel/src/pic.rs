//! 8259 PIC remap + 8254 PIT at 1000 Hz.
use crate::arch::outb;
pub const HZ: u64 = 1000;

pub fn init() {
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    outb(0x21, 0x20); // master vectors 32..39
    outb(0xA1, 0x28); // slave vectors 40..47
    outb(0x21, 4);
    outb(0xA1, 2);
    outb(0x21, 1);
    outb(0xA1, 1);
    outb(0x21, 0xFE); // only IRQ0 (timer) unmasked
    outb(0xA1, 0xFF);
    let div = (1_193_182 / HZ) as u16;
    outb(0x43, 0x36);
    outb(0x40, div as u8);
    outb(0x40, (div >> 8) as u8);
}
pub fn eoi() {
    outb(0x20, 0x20);
}
