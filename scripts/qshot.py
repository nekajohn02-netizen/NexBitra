#!/usr/bin/env python3
"""Headless GUI test driver: boots NexBitra in QEMU, drives input via the QEMU monitor,
saves PNG screenshots.   usage: qshot.py out_dir  step...   (see STEPS below)

steps:  wait=SECONDS  shot=name  move=X,Y (absolute)  click  dclick  down  up
        key=NAME (qemu key name)  type=TEXT  combo=ctrl-s  serial=TEXT (to the serial shell)
"""
import os, socket, struct, subprocess, sys, time, zlib, shutil

def ppm_to_png(ppm, png):
    d = open(ppm, 'rb').read()
    parts = d.split(b'\n', 3)
    w, h = map(int, parts[1].split())
    pix = parts[3]
    raw = b''.join(b'\x00' + pix[y * w * 3:(y + 1) * w * 3] for y in range(h))
    def chunk(t, c):
        x = struct.pack('>I', len(c)) + t + c
        return x + struct.pack('>I', zlib.crc32(t + c) & 0xffffffff)
    open(png, 'wb').write(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw, 6)) + chunk(b'IEND', b''))
    return w, h

class Q:
    def __init__(self, out, disk=None, extra=()):
        self.out = out
        os.makedirs(out, exist_ok=True)
        self.sock_path = f'{out}/mon.sock'
        if os.path.exists(self.sock_path): os.unlink(self.sock_path)
        self.serial_log = f'{out}/serial.log'
        self.serial_in = f'{out}/serial.in'
        open(self.serial_in, 'w').close()
        disk = disk or 'build/disk.img'
        args = ['qemu-system-x86_64', '-kernel', 'build/nexbitra.elf', '-m', '256M', '-no-reboot',
                '-display', 'none', '-vga', 'std', *(['-enable-kvm', '-cpu', 'host'] if os.access('/dev/kvm', os.W_OK) else []),
                '-monitor', f'unix:{self.sock_path},server,nowait',
                '-serial', 'pty' if False else f'file:{self.serial_log}',
                '-netdev', 'user,id=n0,hostfwd=tcp::18080-:80', '-device', 'virtio-net-pci,netdev=n0,disable-modern=on']
        if os.path.exists(disk):
            args += ['-drive', f'file={disk},if=none,id=d0,format=raw', '-device', 'virtio-blk-pci,drive=d0,disable-modern=on']
        args += list(extra)
        self.p = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(100):
            if os.path.exists(self.sock_path): break
            time.sleep(0.1)
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(self.sock_path); self.s.settimeout(5)
        time.sleep(0.3); self.recv()
    def recv(self):
        try: return self.s.recv(65536)
        except Exception: return b''
    def cmd(self, c):
        self.s.sendall((c + '\n').encode()); time.sleep(0.05); return self.recv()
    def shot(self, name):
        ppm = f'{self.out}/{name}.ppm'
        self.cmd(f'screendump {ppm}')
        for _ in range(50):
            if os.path.exists(ppm) and os.path.getsize(ppm) > 100: break
            time.sleep(0.1)
        time.sleep(0.2)
        wh = ppm_to_png(ppm, f'{self.out}/{name}.png'); os.unlink(ppm)
        print(f'shot {name}.png {wh[0]}x{wh[1]}')
    def move_abs(self, x, y):
        # QEMU's PS/2 mouse is relative: use mouse_move with relative deltas from a tracked origin
        dx, dy = x - self.mx, y - self.my
        step = 40
        while dx or dy:
            sx = max(-step, min(step, dx)); sy = max(-step, min(step, dy))
            self.cmd(f'mouse_move {sx} {sy}'); dx -= sx; dy -= sy
        self.mx, self.my = x, y
    mx, my = 640, 400
    def close(self):
        try: self.cmd('quit')
        except Exception: pass
        self.p.terminate()
        try: self.p.wait(5)
        except Exception: self.p.kill()

KEYMAP = {' ': 'spc', '\n': 'ret', '.': 'dot', ',': 'comma', '/': 'slash', '-': 'minus', '=': 'equal', ';': 'semicolon', "'": 'apostrophe', '\t': 'tab'}
SHIFTED = {'"': 'apostrophe', '(': '9', ')': '0', '{': 'bracket_left', '}': 'bracket_right', '+': 'equal', '_': 'minus', ':': 'semicolon', '*': '8', '>': 'dot', '<': 'comma', '!': '1'}

def type_text(q, text):
    for ch in text:
        if ch in KEYMAP: k = KEYMAP[ch]
        elif ch in SHIFTED: k = 'shift-' + SHIFTED[ch]
        elif ch.isupper(): k = 'shift-' + ch.lower()
        else: k = ch
        q.cmd(f'sendkey {k}'); time.sleep(0.04)

def main():
    out = sys.argv[1]
    q = Q(out, disk=os.environ.get('DISK'))
    try:
        for step in sys.argv[2:]:
            k, _, v = step.partition('=')
            if k == 'wait': time.sleep(float(v))
            elif k == 'park':
                for _ in range(12): q.cmd('mouse_move -200 -200')
                q.mx = q.my = 0
            elif k == 'shot': q.shot(v)
            elif k == 'move': x, y = map(int, v.split(',')); q.move_abs(x, y)
            elif k == 'click': q.cmd('mouse_button 1'); time.sleep(0.08); q.cmd('mouse_button 0'); time.sleep(0.15)
            elif k == 'dclick':
                for _ in range(2): q.cmd('mouse_button 1'); time.sleep(0.04); q.cmd('mouse_button 0'); time.sleep(0.06)
                time.sleep(0.2)
            elif k == 'down': q.cmd('mouse_button 1'); time.sleep(0.1)
            elif k == 'up': q.cmd('mouse_button 0'); time.sleep(0.15)
            elif k == 'key': q.cmd(f'sendkey {v}'); time.sleep(0.1)
            elif k == 'type': type_text(q, v)
            elif k == 'serial': open(q.serial_in, 'a').write(v + '\n')
            else: print('unknown step', step)
    finally:
        q.close()
        print('--- serial log (tail) ---'); 
        try: print(open(q.serial_log, errors='replace').read()[-600:])
        except Exception: pass

main()
