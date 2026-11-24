//! Display driver: Bochs VBE ("BGA") linear framebuffer, as provided by QEMU's
//! standard VGA, Bochs and VirtualBox. The 8x16 system font is read out of the
//! VGA hardware (plane 2) *before* leaving text mode.
use crate::arch::{inb, outb, Global};
use crate::pci;
use nexgfx::{Font, Surface};

const VBE_INDEX: u16 = 0x1CE;
const VBE_DATA: u16 = 0x1CF;

static FONT: Global<[u8; 4096]> = Global::new([0; 4096]);
static HAVE_FONT: Global<bool> = Global::new(false);

pub fn font() -> Font<'static> {
    Font { data: &FONT.get()[..] }
}

fn vbe_write(i: u16, v: u16) {
    crate::arch::outw(VBE_INDEX, i);
    crate::arch::outw(VBE_DATA, v);
}
fn vbe_read(i: u16) -> u16 {
    crate::arch::outw(VBE_INDEX, i);
    crate::arch::inw(VBE_DATA)
}

/// Copy the 256 glyphs of the VGA text-mode font into RAM (must run while in text mode).
pub fn read_vga_font() {
    let rd = |idx: u16, data: u16, i: u8| {
        outb(idx, i);
        inb(data)
    };
    let wr = |idx: u16, data: u16, i: u8, v: u8| {
        outb(idx, i);
        outb(data, v);
    };
    let (s2, s4) = (rd(0x3C4, 0x3C5, 2), rd(0x3C4, 0x3C5, 4));
    let (g4, g5, g6) = (rd(0x3CE, 0x3CF, 4), rd(0x3CE, 0x3CF, 5), rd(0x3CE, 0x3CF, 6));
    wr(0x3C4, 0x3C5, 2, 0x04); // write plane 2 only
    wr(0x3C4, 0x3C5, 4, 0x07); // sequential access
    wr(0x3CE, 0x3CF, 4, 0x02); // read plane 2
    wr(0x3CE, 0x3CF, 5, 0x00);
    wr(0x3CE, 0x3CF, 6, 0x04); // map A0000-AFFFF
    let font = FONT.get();
    for c in 0..256usize {
        for r in 0..16usize {
            font[c * 16 + r] = unsafe { core::ptr::read_volatile((0xA0000 + c * 32 + r) as *const u8) };
        }
    }
    wr(0x3C4, 0x3C5, 2, s2);
    wr(0x3C4, 0x3C5, 4, s4);
    wr(0x3CE, 0x3CF, 4, g4);
    wr(0x3CE, 0x3CF, 5, g5);
    wr(0x3CE, 0x3CF, 6, g6);
    *HAVE_FONT.get() = font['A' as usize * 16..'A' as usize * 16 + 16].iter().any(|&b| b != 0);
}
pub fn font_ok() -> bool {
    *HAVE_FONT.get()
}

pub struct Display {
    fb: *mut u32,
    pub w: i32,
    pub h: i32,
}
unsafe impl Send for Display {}

impl Display {
    pub fn init(w: i32, h: i32) -> Option<Display> {
        let dev = pci::find(0x1234, 0x1111)?;
        let id = vbe_read(0);
        if !(0xB0C0..=0xB0CF).contains(&id) {
            return None;
        }
        let bar0 = pci::cfg_read(dev.bus, dev.dev, dev.func, 0x10);
        if bar0 & 1 != 0 {
            return None;
        }
        let cmd = pci::cfg_read(dev.bus, dev.dev, dev.func, 4) & 0xFFFF;
        pci::cfg_write(dev.bus, dev.dev, dev.func, 4, cmd | 0x2); // memory space
        let fb = (bar0 & !0xF) as usize;
        vbe_write(4, 0); // disable
        vbe_write(1, w as u16);
        vbe_write(2, h as u16);
        vbe_write(3, 32);
        vbe_write(6, w as u16);
        vbe_write(4, 0x01 | 0x40); // enabled + linear framebuffer
        if vbe_read(1) != w as u16 || vbe_read(2) != h as u16 {
            return None;
        }
        let d = Display { fb: fb as *mut u32, w, h };
        unsafe { core::ptr::write_bytes(d.fb, 0, (w * h) as usize) };
        Some(d)
    }

    /// Copy only `r` of the surface to the screen.
    pub fn present_rect(&mut self, s: &Surface, r: nexgfx::Rect) {
        let Some(r) = r.intersect(&nexgfx::Rect::new(0, 0, s.w.min(self.w), s.h.min(self.h))) else { return };
        for y in r.y..r.y + r.h {
            let off = (y * s.w + r.x) as usize;
            unsafe { core::ptr::copy_nonoverlapping(s.px.as_ptr().add(off), self.fb.add((y * self.w + r.x) as usize), r.w as usize) };
        }
    }

    /// Copy a whole surface to the screen.
    pub fn present(&mut self, s: &Surface) {
        let n = (s.w.min(self.w) * s.h.min(self.h)) as usize;
        unsafe { core::ptr::copy_nonoverlapping(s.px.as_ptr(), self.fb, n) };
    }
}
