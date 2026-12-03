ENTRY(_start)

SECTIONS
{
    . = 0xFFFFFFFF80000000;

    .text : ALIGN(4096)
    {
        *(.text .text.*)
    }

    .rodata : ALIGN(4096)
    {
        *(.rodata .rodata.*)
    }

    .eh_frame : ALIGN(8)
    {
        KEEP(*(.eh_frame))
    }

    .gcc_except_table : ALIGN(8)
    {
        KEEP(*(.gcc_except_table .gcc_except_table.*))
    }

    .data : ALIGN(4096)
    {
        *(.data .data.*)
    }

    .bss : ALIGN(4096)
    {
        *(.bss .bss.*)
        *(COMMON)
    }

    /DISCARD/ :
    {
        *(.note.gnu.build-id)
        *(.comment)
        *(.llvm_addrsig)
    }
}
