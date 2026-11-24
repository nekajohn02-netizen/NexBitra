ENTRY(_start)
SECTIONS {
    . = 0x40000000;
    .text : { *(.text._start) *(.text .text.*) }
    .rodata : ALIGN(16) { *(.rodata .rodata.*) }
    .data : ALIGN(16) { *(.data .data.*) }
    .bss : ALIGN(4096) { *(.bss .bss.*) *(COMMON) }
    _end = .;
    /DISCARD/ : { *(.eh_frame*) *(.comment) *(.note*) }
    ASSERT(_end <= 0x40800000, "user image does not fit in the 8 MiB process address space")
}
