//! NexBitra kernel (v0.1) — Rust, `no_std`.
#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

extern crate alloc;

mod arch;
mod boot;
mod console;
mod desktop;
mod fs;
mod gdt;
mod idt;
mod isr;
mod pci;
mod pic;
mod pmm;
mod sched;
mod sync;
mod user;
mod virtio_blk;
mod virtio_net;
mod vmm;
mod heap;
mod gfx;
mod httpd;
mod input;
mod io;
mod keyboard;
mod net;
mod serial;
mod shell;
mod vga;

use console::Color;

#[no_mangle]
pub extern "C" fn kernel_main(multiboot_info: u64) -> ! {
    serial::init();
    heap::init();
    gfx::read_vga_font();
    console::clear();
    gdt::init();
    idt::init();
    unsafe { pmm::init(multiboot_info) };
    pic::init();
    sched::init();
    fs::init();
    arch::sti(); // timer + preemptive scheduling start here
    net::init();
    if desktop::available() {
        sched::spawn("aurora", alloc::boxed::Box::new(|| desktop::run(1280, 800)));
    }
    shell::run()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    console::set_color(Color::Red);
    println!("\n*** KERNEL PANIC: {}", info);
    console::set_color(Color::Default);
    arch::halt()
}
