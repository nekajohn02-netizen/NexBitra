#!/usr/bin/env bash
# Feed shell commands (one per line on stdin) to a booted kernel over serial; print the transcript.
# usage: printf 'cmd1\ncmd2\n' | scripts/qtest.sh [seconds-to-wait-after-input]
# env:   DISK=path   disk image to attach (default: a throw-away copy of build/disk.img)
#        PERSIST=1   use DISK as-is (changes survive; for reboot tests)
cd "$(dirname "$0")/.."
WAIT=${1:-6}
DISK=${DISK:-build/disk.img}
if [[ -z "${PERSIST:-}" && -f "$DISK" ]]; then cp "$DISK" build/.qtest.img; DISK=build/.qtest.img; fi
ARGS=(-kernel build/nexbitra.elf -m 256M -no-reboot -serial stdio -display none)
ARGS+=(-netdev "user,id=n0,hostfwd=tcp::${HOSTFWD:-18080}-:80" -device virtio-net-pci,netdev=n0,disable-modern=on)
[[ -f "$DISK" ]] && ARGS+=(-drive "file=$DISK,if=none,id=d0,format=raw" -device virtio-blk-pci,drive=d0,disable-modern=on)
(sleep 2; cat; sleep "$WAIT") | timeout $((WAIT + 20)) qemu-system-x86_64 "${ARGS[@]}" 2>&1 \
  | sed 's/\x1b\[[0-9;]*[mJH]//g' | tr -d '\r'
