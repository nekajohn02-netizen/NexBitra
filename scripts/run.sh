#!/usr/bin/env bash
# Boot NexBitra in QEMU. Serial is attached to this terminal (Ctrl+A X to quit).
#   scripts/run.sh          interactive, QEMU window (+ serial in terminal)
#   scripts/run.sh --nox    terminal only (no window)
cd "$(dirname "$0")/.."
ARGS=(-kernel build/nexbitra.elf -m 256M -no-reboot -serial mon:stdio -vga std)
[[ -w /dev/kvm ]] && ARGS+=(-enable-kvm -cpu host)   # hardware acceleration when available
[[ -f build/disk.img ]] && ARGS+=(-drive file=build/disk.img,if=none,id=d0,format=raw -device virtio-blk-pci,drive=d0,disable-modern=on)
ARGS+=(-netdev user,id=n0,hostfwd=tcp::8080-:80 -device virtio-net-pci,netdev=n0,disable-modern=on)
[[ "${1:-}" == "--nox" ]] && ARGS+=(-display none)
exec qemu-system-x86_64 "${ARGS[@]}"
