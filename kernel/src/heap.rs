//! Kernel heap: shared `nexalloc` free-list over a static region, guarded by
//! interrupt-disable critical sections.
use crate::arch::Global;
use crate::sync::without_interrupts;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::addr_of_mut;
use nexalloc::FreeList;

const HEAP_SIZE: usize = 48 << 20;

#[repr(align(4096))]
struct Region([u8; HEAP_SIZE]);
static mut REGION: Region = Region([0; HEAP_SIZE]);

pub struct Allocator(Global<FreeList>);
unsafe impl Sync for Allocator {}

#[global_allocator]
pub static ALLOC: Allocator = Allocator(Global::new(FreeList::new()));

pub fn init() {
    unsafe { ALLOC.0.get().init(addr_of_mut!(REGION) as usize, HEAP_SIZE) };
}

pub fn stats() -> (usize, usize) {
    without_interrupts(|| (ALLOC.0.get().used(), ALLOC.0.get().total()))
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        without_interrupts(|| self.0.get().alloc(layout))
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        without_interrupts(|| self.0.get().dealloc(ptr, layout))
    }
}
