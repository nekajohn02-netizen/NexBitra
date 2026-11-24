#![no_std]
use core::alloc::Layout;
use core::ptr::null_mut;

const GRAN: usize = 16;

#[repr(C)]
struct Node {
    size: usize,
    next: *mut Node,
}

/// Address-ordered free list. Not thread-safe: callers provide locking.
pub struct FreeList {
    head: *mut Node,
    used: usize,
    total: usize,
}
unsafe impl Send for FreeList {}

fn round(size: usize) -> usize {
    (size.max(1) + GRAN - 1) & !(GRAN - 1)
}

impl FreeList {
    pub const fn new() -> Self {
        FreeList { head: null_mut(), used: 0, total: 0 }
    }
    pub fn used(&self) -> usize {
        self.used
    }
    pub fn total(&self) -> usize {
        self.total
    }

    /// # Safety
    /// `start` must be 16-byte aligned and `[start, start+size)` exclusively owned.
    pub unsafe fn init(&mut self, start: usize, size: usize) {
        let n = start as *mut Node;
        (*n).size = size & !(GRAN - 1);
        (*n).next = null_mut();
        self.head = n;
        self.total = (*n).size;
        self.used = 0;
    }

    /// # Safety
    /// The list must have been initialised.
    pub unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        if layout.align() > GRAN {
            return null_mut();
        }
        let size = round(layout.size());
        let mut link: *mut *mut Node = &mut self.head;
        let mut cur = self.head;
        while !cur.is_null() {
            if (*cur).size >= size {
                let rem = (*cur).size - size;
                if rem >= GRAN {
                    let nn = (cur as usize + size) as *mut Node;
                    (*nn).size = rem;
                    (*nn).next = (*cur).next;
                    *link = nn;
                } else {
                    *link = (*cur).next;
                }
                self.used += size;
                return cur as *mut u8;
            }
            link = &mut (*cur).next;
            cur = (*cur).next;
        }
        null_mut()
    }

    /// # Safety
    /// `ptr`/`layout` must come from a previous `alloc` on this list.
    pub unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout) {
        let size = round(layout.size());
        self.used -= size;
        let node = ptr as *mut Node;
        (*node).size = size;
        let (mut prev, mut cur) = (null_mut::<Node>(), self.head);
        while !cur.is_null() && (cur as usize) < (node as usize) {
            prev = cur;
            cur = (*cur).next;
        }
        (*node).next = cur;
        if prev.is_null() {
            self.head = node;
        } else {
            (*prev).next = node;
        }
        if !cur.is_null() && node as usize + (*node).size == cur as usize {
            (*node).size += (*cur).size;
            (*node).next = (*cur).next;
        }
        if !prev.is_null() && prev as usize + (*prev).size == node as usize {
            (*prev).size += (*node).size;
            (*prev).next = (*node).next;
        }
    }
}

impl Default for FreeList {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    #[repr(align(16))]
    struct Arena([u8; 4096]);

    #[test]
    fn alloc_free_coalesce() {
        let mut arena = std::boxed::Box::new(Arena([0; 4096]));
        let mut fl = FreeList::new();
        unsafe {
            fl.init(arena.0.as_mut_ptr() as usize, 4096);
            let l = Layout::from_size_align(100, 8).unwrap();
            let ptrs: Vec<_> = (0..10).map(|_| fl.alloc(l)).collect();
            assert!(ptrs.iter().all(|p| !p.is_null()));
            assert_eq!(fl.used(), 10 * 112);
            for p in ptrs {
                fl.dealloc(p, l);
            }
            assert_eq!(fl.used(), 0);
            // After coalescing, one near-full-size block must fit again.
            assert!(!fl.alloc(Layout::from_size_align(4000, 16).unwrap()).is_null());
            assert!(fl.alloc(Layout::from_size_align(4000, 16).unwrap()).is_null());
        }
    }
}
