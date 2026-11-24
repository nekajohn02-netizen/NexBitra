//! PS/2 keyboard (scancode set 1, US layout) + serial input, polled.
use crate::arch::{inb, Global};
use crate::serial;
use alloc::collections::VecDeque;

/// Type-ahead queue: input that arrived while a program was running.
static QUEUE: Global<VecDeque<u8>> = Global::new(VecDeque::new());

pub const NORMAL: &[u8; 58] = b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
pub const SHIFT: &[u8; 58] = b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

struct State {
    shift: bool,
    caps: bool,
}
static ST: Global<State> = Global::new(State { shift: false, caps: false });

/// Non-blocking: returns the next input byte from keyboard or serial.
pub fn try_read() -> Option<u8> {
    crate::sync::without_interrupts(|| {
        if crate::io::attached_current() {
            return crate::io::with_current(|t| t.inp.pop_front()).flatten();
        }
        if let Some(b) = QUEUE.get().pop_front() {
            return Some(b);
        }
        poll_hw()
    })
}

/// Called while a program runs: true if Ctrl+C was pressed. Any other input
/// is kept in the type-ahead queue instead of being dropped.
pub fn interrupted() -> bool {
    crate::sync::without_interrupts(interrupted_inner)
}

fn interrupted_inner() -> bool {
    if crate::io::attached_current() {
        return crate::io::with_current(|t| match t.inp.iter().position(|&b| b == 3) {
            Some(i) => {
                t.inp.remove(i);
                true
            }
            None => false,
        })
        .unwrap_or(false);
    }
    while let Some(b) = poll_hw() {
        if b == 3 {
            return true;
        }
        let q = QUEUE.get();
        if q.len() < 4096 {
            q.push_back(b);
        }
    }
    false
}

fn poll_hw() -> Option<u8> {
    if let Some(b) = serial::try_get() {
        return Some(if b == b'\r' { b'\n' } else { b });
    }
    if crate::input::gui_active() || inb(0x64) & 1 == 0 {
        return None; // the desktop owns the PS/2 controller
    }
    let sc = inb(0x60);
    let st = ST.get();
    match sc {
        0x2A | 0x36 => st.shift = true,
        0xAA | 0xB6 => st.shift = false,
        0x3A => st.caps = !st.caps,
        s if s & 0x80 == 0 && (s as usize) < NORMAL.len() => {
            let table = if st.shift { SHIFT } else { NORMAL };
            let mut c = table[s as usize];
            if st.caps && c.is_ascii_alphabetic() {
                c = if st.shift { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() };
            }
            if c != 0 {
                return Some(c);
            }
        }
        _ => {}
    }
    None
}

pub fn read_blocking() -> u8 {
    loop {
        if let Some(b) = try_read() {
            return b;
        }
        crate::arch::wait_irq();
    }
}
