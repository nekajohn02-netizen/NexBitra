//! GUI terminal: hosts a real `nsh` instance in its own task via console redirection.
use super::{theme::*, App, Ctx, KeyEv};
use crate::{io, sched, shell, user};
use alloc::string::String;
use alloc::vec::Vec;
use nexgfx::{Font, Rect, Surface};

#[derive(Clone, Copy)]
struct Cell {
    ch: u8,
    fg: u32,
}

enum Esc {
    None,
    Esc,
    Csi(String),
}

pub struct Terminal {
    task: u32,
    handle: usize,
    lines: Vec<Vec<Cell>>,
    x: usize,
    fg: u32,
    esc: Esc,
    cols: usize,
    rows: usize,
    scroll: usize,
    blink_on: bool,
    last_blink: u64,
    initial: Option<String>,
}

const DEF_FG: u32 = 0xD8DAE5;

fn ansi_color(code: u32) -> Option<u32> {
    Some(match code {
        30 => 0x2B2F3F,
        31 | 91 => 0xF87171,
        32 | 92 => 0x4ADE80,
        33 | 93 => 0xFBBF24,
        34 | 94 => 0x7AA2FF,
        35 | 95 => 0xC084FC,
        36 | 96 => 0x5EEAD4,
        37 | 97 => 0xFFFFFF,
        _ => return None,
    })
}

impl Terminal {
    pub fn new(initial: Option<String>) -> Terminal {
        // The shell runs as its own task; output/input flow through the redirection layer.
        let task = sched::spawn(
            "terminal",
            alloc::boxed::Box::new(|| {
                while !io::attached_current() {
                    sched::sleep_ms(1);
                }
                shell::run()
            }),
        );
        let handle = io::attach(task);
        if let Some(c) = &initial {
            io::with_handle(handle, |t| {
                t.inp.extend(c.bytes());
                t.inp.push_back(b'\n');
            });
        }
        Terminal { task, handle, lines: alloc::vec![Vec::new()], x: 0, fg: DEF_FG, esc: Esc::None, cols: 80, rows: 24, scroll: 0, blink_on: true, last_blink: 0, initial }
    }

    fn newline(&mut self) {
        self.lines.push(Vec::new());
        self.x = 0;
        if self.lines.len() > 1500 {
            self.lines.drain(..300);
        }
    }

    fn put(&mut self, ch: u8) {
        if self.x >= self.cols.max(1) {
            self.newline();
        }
        let x = self.x;
        let line = self.lines.last_mut().unwrap();
        while line.len() <= x {
            line.push(Cell { ch: b' ', fg: DEF_FG });
        }
        line[x] = Cell { ch, fg: self.fg };
        self.x += 1;
    }

    fn feed(&mut self, b: u8) {
        match core::mem::replace(&mut self.esc, Esc::None) {
            Esc::Esc => {
                if b == b'[' {
                    self.esc = Esc::Csi(String::new());
                }
            }
            Esc::Csi(mut p) => {
                if b.is_ascii_digit() || b == b';' {
                    p.push(b as char);
                    self.esc = Esc::Csi(p);
                } else {
                    match b {
                        b'm' => {
                            if p.is_empty() {
                                self.fg = DEF_FG;
                            }
                            for n in p.split(';').filter_map(|s| s.parse::<u32>().ok()) {
                                if n == 0 {
                                    self.fg = DEF_FG;
                                } else if let Some(c) = ansi_color(n) {
                                    self.fg = c;
                                }
                            }
                        }
                        b'J' => {
                            self.lines.clear();
                            self.lines.push(Vec::new());
                            self.x = 0;
                            self.scroll = 0;
                        }
                        _ => {}
                    }
                }
            }
            Esc::None => match b {
                0x1B => self.esc = Esc::Esc,
                b'\n' => self.newline(),
                b'\r' => self.x = 0,
                0x08 => self.x = self.x.saturating_sub(1),
                b'\t' => {
                    let n = 8 - self.x % 8;
                    for _ in 0..n {
                        self.put(b' ');
                    }
                }
                0x20..=0x7E => self.put(b),
                _ => {}
            },
        }
    }
}

impl App for Terminal {
    fn title(&self) -> String {
        String::from("Terminal")
    }
    fn size(&self) -> (i32, i32) {
        (736, 456)
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, focused: bool) {
        s.clear(0x12141C);
        self.cols = ((s.w - 16) / 8).max(10) as usize;
        self.rows = ((s.h - 12) / 16).max(3) as usize;
        let total = self.lines.len();
        let end = total.saturating_sub(self.scroll);
        let start = end.saturating_sub(self.rows);
        for (row, line) in self.lines[start..end].iter().enumerate() {
            let y = 6 + row as i32 * 16;
            for (col, c) in line.iter().enumerate() {
                if c.ch != b' ' {
                    s.glyph(f, 8 + col as i32 * 8, y, c.ch, c.fg, 1);
                }
            }
        }
        if self.scroll == 0 && end > start {
            let (cx, cy) = (8 + self.x.min(self.cols) as i32 * 8, 6 + (end - 1 - start) as i32 * 16);
            if focused && self.blink_on {
                s.fill_rect(Rect::new(cx, cy, 8, 16), 0x9FB4FF);
            } else if !focused {
                s.rect_outline(Rect::new(cx, cy, 8, 16), 0x6C8CFF);
            }
        }
        if self.scroll > 0 {
            let msg = alloc::format!(" scrolled back {} lines (End = bottom) ", self.scroll);
            s.fill_rect(Rect::new(s.w - 8 * msg.len() as i32 - 12, 4, 8 * msg.len() as i32 + 8, 18), 0x2B2F3F);
            s.text(f, s.w - 8 * msg.len() as i32 - 8, 5, &msg, 0xFBBF24, 1);
        }
    }
    fn key(&mut self, k: &KeyEv, _ctx: &mut Ctx) {
        use crate::input::*;
        let rows = self.rows.max(3);
        match k.ch {
            K_PGUP => self.scroll = (self.scroll + rows / 2).min(self.lines.len().saturating_sub(1)),
            K_PGDN => self.scroll = self.scroll.saturating_sub(rows / 2),
            K_END => self.scroll = 0,
            c => {
                let byte = match c {
                    b'c' | b'C' if k.ctrl => 3,
                    b'l' | b'L' if k.ctrl => {
                        self.feed(0x1B);
                        for b in b"[2J" {
                            self.feed(*b);
                        }
                        return;
                    }
                    0x20..=0x7E | b'\n' | 0x08 => c,
                    _ => return,
                };
                self.scroll = 0;
                io::with_handle(self.handle, |t| t.inp.push_back(byte));
            }
        }
    }
    fn mouse(&mut self, ev: super::MouseEv, _ctx: &mut Ctx) {
        if let super::MouseEv::Wheel { dy, .. } = ev {
            if dy > 0 {
                self.scroll = (self.scroll + 3).min(self.lines.len().saturating_sub(1));
            } else {
                self.scroll = self.scroll.saturating_sub(3);
            }
        }
    }
    fn tick(&mut self, now: u64) -> bool {
        let bytes: Vec<u8> = io::with_handle(self.handle, |t| t.out.drain(..).collect()).unwrap_or_default();
        let mut changed = !bytes.is_empty();
        for b in bytes {
            self.feed(b);
        }
        if now.saturating_sub(self.last_blink) >= 500 {
            self.last_blink = now;
            self.blink_on = !self.blink_on;
            changed = true;
        }
        changed
    }
    fn closed(&mut self) {
        io::detach(self.handle);
        user::kill(self.task);
        let _ = &self.initial;
    }
}
