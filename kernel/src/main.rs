//! NexBitra kernel (v0.1) — Rust, `no_std`.
#![no_std]
#![no_main]

extern crate alloc;

mod arch;
mod boot;
mod console;
mod heap;
mod keyboard;
mod serial;
mod shell;
mod vga;

use console::Color;

#[no_mangle]
pub extern "C" fn kernel_main(_multiboot_info: u64) -> ! {
    serial::init();
    heap::init();
    console::clear();
    shell::run()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    console::set_color(Color::Red);
    println!("\n*** KERNEL PANIC: {}", info);
    console::set_color(Color::Default);
    arch::halt()
}
