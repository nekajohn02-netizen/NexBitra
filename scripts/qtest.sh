#!/usr/bin/env bash
# Feed shell commands (one per line on stdin) to a booted kernel over serial; print the transcript.
# usage: printf 'cmd1\ncmd2\n' | scripts/qtest.sh [seconds-to-wait-after-input]
cd "$(dirname "$0")/.."
WAIT=${1:-6}
(sleep 2; cat; sleep "$WAIT") | timeout $((WAIT + 20)) qemu-system-x86_64 -kernel build/nexbitra.elf -m 256M -no-reboot -serial stdio -display none 2>&1 \
  | sed 's/\x1b\[[0-9;]*[mJH]//g' | tr -d '\r'
