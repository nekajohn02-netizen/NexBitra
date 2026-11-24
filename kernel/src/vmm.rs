//! Per-process address spaces (4-level page tables).
//!
//! Every process gets its own PML4. PDPT slots 0, 2, 3 are copied from the
//! boot tables (kernel identity map, supervisor-only, so ring 3 cannot touch
//! it); slot 1 (virtual 1–2 GiB) is replaced by the process's private
//! user-accessible 4 KiB pages.
use crate::pmm;
use alloc::vec::Vec;

const P: u64 = 1;
const W: u64 = 2;
const U: u64 = 4;
const PAGE: usize = 4096;

pub struct AddressSpace {
    pub pml4: u64,
    frames: Vec<u64>,
}

impl AddressSpace {
    fn frame(&mut self) -> Option<u64> {
        let f = pmm::alloc_frame()?;
        unsafe { core::ptr::write_bytes(f as *mut u8, 0, PAGE) };
        self.frames.push(f);
        Some(f)
    }

    /// Build an address space with `size` bytes of zeroed user memory at
    /// `base` (1 GiB aligned, must be in PDPT slot 1) and `image` copied to its start.
    pub fn new_user(boot_cr3: u64, base: u64, size: u64, image: &[u8]) -> Option<Self> {
        assert!(base == 0x4000_0000 && size % (2 << 20) == 0 && image.len() as u64 <= size);
        let mut a = AddressSpace { pml4: 0, frames: Vec::new() };
        let pml4 = a.frame()?;
        let pdpt = a.frame()?;
        let pd = a.frame()?;
        a.pml4 = pml4;
        unsafe {
            let boot_pdpt = (*(boot_cr3 as *const u64) & !0xFFF) as *const u64;
            let new_pdpt = pdpt as *mut u64;
            for i in 0..512 {
                new_pdpt.add(i).write(boot_pdpt.add(i).read());
            }
            (pml4 as *mut u64).write(pdpt | P | W | U);
            new_pdpt.add(1).write(pd | P | W | U);
            for pdi in 0..(size / (2 << 20)) as usize {
                let pt = a.frame()?;
                (pd as *mut u64).add(pdi).write(pt | P | W | U);
                for k in 0..512 {
                    let f = a.frame()?;
                    (pt as *mut u64).add(k).write(f | P | W | U);
                    let page_index = pdi * 512 + k;
                    let off = page_index * PAGE;
                    if off < image.len() {
                        let n = (image.len() - off).min(PAGE);
                        core::ptr::copy_nonoverlapping(image.as_ptr().add(off), f as *mut u8, n);
                    }
                }
            }
        }
        Some(a)
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        for &f in &self.frames {
            pmm::free_frame(f);
        }
    }
}
