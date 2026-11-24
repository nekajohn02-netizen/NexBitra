#!/usr/bin/env bash
# Builds host tools, the example .nex package, the kernel, and a QEMU-bootable image.
set -euo pipefail
cd "$(dirname "$0")/.."
source "$HOME/.cargo/env" 2>/dev/null || true
mkdir -p build
cargo build --release -q -p nexc -p nexpkg-cli
for app in hello clock sneaky; do ./target/release/nexpkg pack examples/$app -o build/$app.nex; done
# Ring-3 Nex runtime (flat binary loaded at 0x40000000 by the kernel)
(cd user/nexrt && cargo build --release -q)
objcopy -O binary user/nexrt/target/x86_64-unknown-none/release/nexrt build/nexrt.bin
(cd kernel && cargo build --release -q)
cp kernel/target/x86_64-unknown-none/release/nexkernel build/nexbitra.elf64
# QEMU's Multiboot loader needs a 32-bit ELF container; the contents are unchanged.
objcopy -O elf32-i386 build/nexbitra.elf64 build/nexbitra.elf
echo "built build/nexbitra.elf ($(stat -c %s build/nexbitra.elf) bytes)"
