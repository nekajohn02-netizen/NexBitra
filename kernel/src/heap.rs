//! First-fit free-list allocator with coalescing. Backed by a static region.
use crate::arch::Global;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::{addr_of_mut, null_mut};

const GRAN: usize = 16;
const HEAP_SIZE: usize = 48 << 20;

#[repr(C)]
struct Node {
    size: usize,
    next: *mut Node,
}

#[repr(align(4096))]
struct Region([u8; HEAP_SIZE]);
static mut REGION: Region = Region([0; HEAP_SIZE]);

pub struct Heap {
    head: *mut Node,
    pub used: usize,
    pub total: usize,
}

pub struct Allocator(Global<Heap>);
unsafe impl Sync for Allocator {}

#[global_allocator]
pub static ALLOC: Allocator = Allocator(Global::new(Heap { head: null_mut(), used: 0, total: 0 }));

pub fn init() {
    let h = ALLOC.0.get();
    unsafe {
        let n = addr_of_mut!(REGION) as *mut Node;
        (*n).size = HEAP_SIZE;
        (*n).next = null_mut();
        h.head = n;
        h.total = HEAP_SIZE;
    }
}

pub fn stats() -> (usize, usize) {
    let h = ALLOC.0.get();
    (h.used, h.total)
}

fn round(size: usize) -> usize {
    (size.max(1) + GRAN - 1) & !(GRAN - 1)
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        crate::sync::without_interrupts(|| self.alloc_inner(layout))
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        crate::sync::without_interrupts(|| self.dealloc_inner(ptr, layout))
    }
}

impl Allocator {
    unsafe fn alloc_inner(&self, layout: Layout) -> *mut u8 {
        if layout.align() > GRAN {
            return null_mut();
        }
        let h = self.0.get();
        let size = round(layout.size());
        let mut link: *mut *mut Node = &mut h.head;
        let mut cur = h.head;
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
                h.used += size;
                return cur as *mut u8;
            }
            link = &mut (*cur).next;
            cur = (*cur).next;
        }
        null_mut()
    }

    unsafe fn dealloc_inner(&self, ptr: *mut u8, layout: Layout) {
        let h = self.0.get();
        let size = round(layout.size());
        h.used -= size;
        let node = ptr as *mut Node;
        (*node).size = size;
        let (mut prev, mut cur) = (null_mut::<Node>(), h.head);
        while !cur.is_null() && (cur as usize) < (node as usize) {
            prev = cur;
            cur = (*cur).next;
        }
        (*node).next = cur;
        if prev.is_null() {
            h.head = node;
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
