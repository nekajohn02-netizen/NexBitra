//! Console output: mirrored to the VGA text screen and the serial port.
use crate::{serial, vga};
use core::fmt::{self, Write};

#[derive(Clone, Copy)]
pub enum Color {
    Default = 0x07,
    Cyan = 0x0B,
    Green = 0x0A,
    Red = 0x0C,
    Yellow = 0x0E,
    Magenta = 0x0D,
    Blue = 0x09,
}

fn ansi(c: Color) -> &'static str {
    match c {
        Color::Default => "\x1b[0m",
        Color::Cyan => "\x1b[96m",
        Color::Green => "\x1b[92m",
        Color::Red => "\x1b[91m",
        Color::Yellow => "\x1b[93m",
        Color::Magenta => "\x1b[95m",
        Color::Blue => "\x1b[94m",
    }
}

pub fn set_color(c: Color) {
    crate::sync::without_interrupts(|| set_color_inner(c))
}

fn set_color_inner(c: Color) {
    if crate::io::write_current(ansi(c).as_bytes()) {
        return;
    }
    vga::VGA.get().attr = c as u8;
    for b in ansi(c).bytes() {
        serial::put(b);
    }
}

pub fn putc(b: u8) {
    crate::sync::without_interrupts(|| putc_inner(b))
}

fn putc_inner(b: u8) {
    if crate::io::write_current(&[b]) {
        return;
    }
    if b == b'\n' {
        serial::put(b'\r');
    }
    serial::put(b);
    vga::VGA.get().putc(b);
}

pub fn clear() {
    crate::sync::without_interrupts(clear_inner)
}

fn clear_inner() {
    if crate::io::write_current(b"\x1b[2J\x1b[H") {
        return;
    }
    vga::VGA.get().clear();
    for b in "\x1b[2J\x1b[H".bytes() {
        serial::put(b);
    }
}

pub struct Console;
impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        s.bytes().for_each(putc_inner);
        Ok(())
    }
}

pub fn _print(args: fmt::Arguments) {
    crate::sync::without_interrupts(|| {
        let _ = Console.write_fmt(args);
    });
}

#[macro_export]
macro_rules! print { ($($t:tt)*) => { $crate::console::_print(format_args!($($t)*)) }; }
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($t:tt)*) => { $crate::print!("{}\n", format_args!($($t)*)) };
}
