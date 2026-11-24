#!/usr/bin/env bash
# Boot NexBitra in QEMU. Serial is attached to this terminal (Ctrl+A X to quit).
#   scripts/run.sh          interactive, QEMU window (+ serial in terminal)
#   scripts/run.sh --nox    terminal only (no window)
cd "$(dirname "$0")/.."
ARGS=(-kernel build/nexbitra.elf -m 256M -no-reboot -serial mon:stdio)
[[ "${1:-}" == "--nox" ]] && ARGS+=(-display none)
exec qemu-system-x86_64 "${ARGS[@]}"
