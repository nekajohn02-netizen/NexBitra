//! Stage 0 — hand-written Assembly.
//!
//! A Multiboot loader (GRUB, QEMU `-kernel`) enters here in 32-bit protected
//! mode. We build identity-mapped page tables for the first 4 GiB (2 MiB
//! pages), enable PAE + long mode + paging, load a 64-bit GDT and jump into
//! Rust (`kernel_main`).

use core::arch::global_asm;

global_asm!(
    r#"
    .section .multiboot, "a"
    .align 4
    .long 0x1BADB002
    .long 0x00000003
    .long -(0x1BADB002 + 0x00000003)

    .section .bss.boot, "aw", @nobits
    .align 4096
pml4:  .skip 4096
pdpt:  .skip 4096
pd:    .skip 4096 * 4
    .align 16
boot_stack_bottom: .skip 0x200000
boot_stack_top:

    .section .rodata.boot, "a"
    .align 8
gdt:
    .quad 0
    .quad 0x00209A0000000000
    .quad 0x0000920000000000
gdt_end:
gdt_ptr:
    .word gdt_end - gdt - 1
    .long gdt

    .section .text.boot, "ax"
    .code32
    .global _start
_start:
    cli
    mov esp, offset boot_stack_top
    mov edi, ebx

    mov eax, offset pdpt
    or eax, 3
    mov dword ptr [pml4], eax

    xor ecx, ecx
1:  mov eax, ecx
    shl eax, 12
    add eax, offset pd
    or eax, 3
    mov dword ptr [pdpt + ecx*8], eax
    inc ecx
    cmp ecx, 4
    jne 1b

    xor ecx, ecx
2:  mov eax, ecx
    shl eax, 21
    or eax, 0x83
    mov dword ptr [pd + ecx*8], eax
    inc ecx
    cmp ecx, 2048
    jne 2b

    mov eax, offset pml4
    mov cr3, eax
    mov eax, cr4
    or eax, 0x20
    mov cr4, eax
    mov ecx, 0xC0000080
    rdmsr
    or eax, 0x100
    wrmsr
    mov eax, cr0
    or eax, 0x80000001
    mov cr0, eax

    lgdt [gdt_ptr]
    mov eax, offset long_mode
    push 0x08
    push eax
    retf

    .code64
long_mode:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov edi, edi
    mov rsp, offset boot_stack_top
    xor ebp, ebp
    call kernel_main
3:  cli
    hlt
    jmp 3b
"#
);
