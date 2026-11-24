//! Physical memory manager: bitmap frame allocator fed by the Multiboot map.
use crate::arch::Global;
use crate::sync::without_interrupts;

const FRAME: u64 = 4096;
/// Only the first GiB is managed: every process address space shares the
/// kernel's identity map of [0, 1 GiB) and replaces the next GiB with user pages.
const MAX_FRAMES: usize = 1 << 18;
static BITMAP: Global<[u64; MAX_FRAMES / 64]> = Global::new([!0; MAX_FRAMES / 64]); // 1 = used
static INFO: Global<(usize, usize)> = Global::new((0, 0)); // (total usable, free)

extern "C" {
    static __kernel_end: u8;
}

fn mark(frame: usize, used: bool) {
    let b = BITMAP.get();
    if used {
        b[frame / 64] |= 1 << (frame % 64);
    } else {
        b[frame / 64] &= !(1 << (frame % 64));
    }
}

/// # Safety
/// `mb` must be the physical address of a valid Multiboot info structure.
pub unsafe fn init(mb: u64) {
    let rd32 = |a: u64| (a as *const u32).read_unaligned();
    let rd64 = |a: u64| (a as *const u64).read_unaligned();
    let mut total = 0;
    if rd32(mb) & (1 << 6) != 0 {
        let (len, mut addr) = (rd32(mb + 44) as u64, rd32(mb + 48) as u64);
        let end = addr + len;
        while addr < end {
            let size = rd32(addr) as u64;
            let (base, length, kind) = (rd64(addr + 4), rd64(addr + 12), rd32(addr + 20));
            if kind == 1 {
                let first = base.div_ceil(FRAME) as usize;
                let last = ((base + length) / FRAME) as usize;
                for f in first..last.min(MAX_FRAMES) {
                    mark(f, false);
                    total += 1;
                }
            }
            addr += size + 4;
        }
    }
    // Reserve everything up to the end of the kernel image (incl. low 1 MiB).
    let kend = (&__kernel_end as *const u8 as u64).div_ceil(FRAME) as usize;
    for f in 0..kend {
        BITMAP.get()[f / 64] |= 1 << (f % 64);
    }
    let free = BITMAP.get().iter().map(|w| w.count_zeros() as usize).sum();
    *INFO.get() = (total, free);
}

pub fn alloc_frame() -> Option<u64> {
    without_interrupts(|| {
        let b = BITMAP.get();
        for (i, w) in b.iter_mut().enumerate() {
            if *w != !0 {
                let bit = w.trailing_ones() as usize;
                *w |= 1 << bit;
                INFO.get().1 -= 1;
                return Some(((i * 64 + bit) as u64) * FRAME);
            }
        }
        None
    })
}

pub fn free_frame(addr: u64) {
    without_interrupts(|| {
        let f = (addr / FRAME) as usize;
        if BITMAP.get()[f / 64] & (1 << (f % 64)) != 0 {
            mark(f, false);
            INFO.get().1 += 1;
        }
    })
}

/// (usable frames reported by firmware, currently free frames)
pub fn stats() -> (usize, usize) {
    *INFO.get()
}
