use crate::arch::{outb, Global};
const BUF: *mut u16 = 0xB8000 as *mut u16;
const W: usize = 80;
const H: usize = 25;

pub struct Vga {
    row: usize,
    col: usize,
    pub attr: u8,
}
pub static VGA: Global<Vga> = Global::new(Vga { row: 0, col: 0, attr: 0x07 });

impl Vga {
    fn put_at(&self, r: usize, c: usize, ch: u8) {
        unsafe { BUF.add(r * W + c).write_volatile(((self.attr as u16) << 8) | ch as u16) }
    }
    pub fn clear(&mut self) {
        for r in 0..H {
            for c in 0..W {
                self.put_at(r, c, b' ');
            }
        }
        self.row = 0;
        self.col = 0;
        self.cursor();
    }
    fn scroll(&mut self) {
        unsafe {
            for i in 0..(H - 1) * W {
                BUF.add(i).write_volatile(BUF.add(i + W).read_volatile());
            }
        }
        for c in 0..W {
            self.put_at(H - 1, c, b' ');
        }
        self.row = H - 1;
    }
    fn newline(&mut self) {
        self.col = 0;
        self.row += 1;
        if self.row == H {
            self.scroll();
        }
    }
    pub fn putc(&mut self, b: u8) {
        match b {
            b'\n' => self.newline(),
            b'\r' => self.col = 0,
            0x08 => {
                if self.col > 0 {
                    self.col -= 1;
                    self.put_at(self.row, self.col, b' ');
                }
            }
            b => {
                if self.col == W {
                    self.newline();
                }
                // Non-CP437-printable bytes become '?'
                self.put_at(self.row, self.col, if (0x20..0x7F).contains(&b) { b } else { b'?' });
                self.col += 1;
            }
        }
        self.cursor();
    }
    fn cursor(&self) {
        let pos = (self.row * W + self.col.min(W - 1)) as u16;
        outb(0x3D4, 14);
        outb(0x3D5, (pos >> 8) as u8);
        outb(0x3D4, 15);
        outb(0x3D5, pos as u8);
    }
}
