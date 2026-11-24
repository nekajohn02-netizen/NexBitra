//! PS/2 keyboard + mouse (with scroll wheel) -> a single event queue for the GUI.
use crate::arch::{inb, outb, Global};
use alloc::collections::VecDeque;
use core::sync::atomic::{AtomicBool, Ordering};

pub const K_UP: u8 = 0x80;
pub const K_DOWN: u8 = 0x81;
pub const K_LEFT: u8 = 0x82;
pub const K_RIGHT: u8 = 0x83;
pub const K_HOME: u8 = 0x84;
pub const K_END: u8 = 0x85;
pub const K_DEL: u8 = 0x86;
pub const K_PGUP: u8 = 0x87;
pub const K_PGDN: u8 = 0x88;
pub const K_F5: u8 = 0x89;

/// While the desktop runs it owns the PS/2 controller; the text console only reads serial.
pub static GUI_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug)]
pub enum Ev {
    Key { ch: u8, down: bool, ctrl: bool, shift: bool, alt: bool },
    Mouse { x: i32, y: i32, buttons: u8, wheel: i8 },
}

struct State {
    shift: bool,
    ctrl: bool,
    alt: bool,
    caps: bool,
    e0: bool,
    mx: i32,
    my: i32,
    bounds: (i32, i32),
    buttons: u8,
    pkt: [u8; 4],
    pkt_n: usize,
    wheel: bool,
    q: VecDeque<Ev>,
}
static ST: Global<State> = Global::new(State {
    shift: false,
    ctrl: false,
    alt: false,
    caps: false,
    e0: false,
    mx: 0,
    my: 0,
    bounds: (1024, 768),
    buttons: 0,
    pkt: [0; 4],
    pkt_n: 0,
    wheel: false,
    q: VecDeque::new(),
});

fn wait_write() {
    for _ in 0..100_000 {
        if inb(0x64) & 2 == 0 {
            return;
        }
    }
}
fn wait_read() -> bool {
    for _ in 0..100_000 {
        if inb(0x64) & 1 != 0 {
            return true;
        }
    }
    false
}
fn aux(b: u8) -> Option<u8> {
    wait_write();
    outb(0x64, 0xD4);
    wait_write();
    outb(0x60, b);
    wait_read().then(|| inb(0x60))
}

/// Initialise the PS/2 mouse. Returns true if a (wheel) mouse answered.
pub fn init_mouse(w: i32, h: i32) -> bool {
    let st = ST.get();
    st.bounds = (w, h);
    st.mx = w / 2;
    st.my = h / 2;
    while inb(0x64) & 1 != 0 {
        inb(0x60); // flush
    }
    wait_write();
    outb(0x64, 0xA8); // enable the auxiliary device
    wait_write();
    outb(0x64, 0x20);
    let cfg = if wait_read() { inb(0x60) } else { 0 };
    wait_write();
    outb(0x64, 0x60);
    wait_write();
    outb(0x60, (cfg | 0x02) & !0x20);
    if aux(0xF6).is_none() {
        return false;
    }
    // "Magic" sample-rate sequence that switches an IntelliMouse into wheel mode (device id 3).
    for rate in [200u8, 100, 80] {
        aux(0xF3);
        aux(rate);
    }
    aux(0xF2);
    let id = if wait_read() { inb(0x60) } else { 0 };
    st.wheel = id == 3;
    aux(0xF3);
    aux(100);
    aux(0xF4); // start streaming
    true
}

use crate::keyboard::{NORMAL, SHIFT};

fn push(ev: Ev) {
    let q = &mut ST.get().q;
    if q.len() < 512 {
        q.push_back(ev);
    }
}

fn key_byte(sc: u8) {
    let st = ST.get();
    if sc == 0xE0 {
        st.e0 = true;
        return;
    }
    let e0 = core::mem::take(&mut st.e0);
    let down = sc & 0x80 == 0;
    let code = sc & 0x7F;
    match (e0, code) {
        (_, 0x2A) | (_, 0x36) => return st.shift = down,
        (_, 0x1D) => return st.ctrl = down,
        (_, 0x38) => return st.alt = down,
        (false, 0x3A) => {
            if down {
                st.caps = !st.caps;
            }
            return;
        }
        _ => {}
    }
    let ch = if e0 {
        match code {
            0x48 => K_UP,
            0x50 => K_DOWN,
            0x4B => K_LEFT,
            0x4D => K_RIGHT,
            0x47 => K_HOME,
            0x4F => K_END,
            0x53 => K_DEL,
            0x49 => K_PGUP,
            0x51 => K_PGDN,
            _ => 0,
        }
    } else if code == 0x3F {
        K_F5
    } else if (code as usize) < NORMAL.len() {
        let mut c = if st.shift { SHIFT[code as usize] } else { NORMAL[code as usize] };
        if st.caps && c.is_ascii_alphabetic() {
            c = if st.shift { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() };
        }
        c
    } else {
        0
    };
    if ch != 0 {
        push(Ev::Key { ch, down, ctrl: st.ctrl, shift: st.shift, alt: st.alt });
    }
}

fn mouse_byte(b: u8) {
    let st = ST.get();
    if st.pkt_n == 0 && b & 0x08 == 0 {
        return; // out of sync: the first byte of a packet always has bit 3 set
    }
    st.pkt[st.pkt_n] = b;
    st.pkt_n += 1;
    let need = if st.wheel { 4 } else { 3 };
    if st.pkt_n < need {
        return;
    }
    st.pkt_n = 0;
    let p = st.pkt;
    if p[0] & 0xC0 != 0 {
        return; // overflow: discard
    }
    let dx = p[1] as i32 - if p[0] & 0x10 != 0 { 256 } else { 0 };
    let dy = p[2] as i32 - if p[0] & 0x20 != 0 { 256 } else { 0 };
    let wheel = if st.wheel { ((p[3] & 0x0F) as i8) << 4 >> 4 } else { 0 };
    st.mx = (st.mx + dx).clamp(0, st.bounds.0 - 1);
    st.my = (st.my - dy).clamp(0, st.bounds.1 - 1);
    st.buttons = p[0] & 7;
    push(Ev::Mouse { x: st.mx, y: st.my, buttons: st.buttons, wheel });
}

/// Drain the PS/2 controller into the event queue.
pub fn poll() {
    for _ in 0..64 {
        let status = inb(0x64);
        if status & 1 == 0 {
            break;
        }
        let b = inb(0x60);
        if status & 0x20 != 0 {
            mouse_byte(b);
        } else {
            key_byte(b);
        }
    }
}

pub fn pop() -> Option<Ev> {
    crate::sync::without_interrupts(|| ST.get().q.pop_front())
}

pub fn gui_active() -> bool {
    GUI_ACTIVE.load(Ordering::Relaxed)
}
