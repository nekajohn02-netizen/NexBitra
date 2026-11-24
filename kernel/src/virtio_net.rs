//! virtio-net driver (legacy PCI I/O-port transport, polled).
use crate::arch::{inb, inl, inw, outb, outl, outw, Global};
use crate::pci;
use crate::sync::without_interrupts;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use nexnet::{Mac, NetDevice};

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_NET_LEGACY: u16 = 0x1000;
const HDR: usize = 10; // virtio_net_hdr without MRG_RXBUF
const BUF: usize = 2048;
const RX_BUFS: usize = 32;
const QMEM: usize = 40960;

#[repr(C, align(4096))]
struct QueueMem([u8; QMEM]);
static RXQ: Global<QueueMem> = Global::new(QueueMem([0; QMEM]));
static TXQ: Global<QueueMem> = Global::new(QueueMem([0; QMEM]));
#[repr(C, align(16))]
struct Bufs {
    rx: [[u8; BUF]; RX_BUFS],
    tx: [u8; BUF],
}
static BUFS: Global<Bufs> = Global::new(Bufs { rx: [[0; BUF]; RX_BUFS], tx: [0; BUF] });

struct Vq {
    base: *mut u8,
    qsize: usize,
    avail_idx: u16,
    last_used: u16,
}

impl Vq {
    fn avail(&self) -> *mut u8 {
        unsafe { self.base.add(16 * self.qsize) }
    }
    fn used(&self) -> *mut u8 {
        unsafe { self.base.add((16 * self.qsize + 6 + 2 * self.qsize + 4095) & !4095) }
    }
    unsafe fn desc(&self, i: usize, addr: u64, len: u32, flags: u16) {
        let d = self.base.add(i * 16);
        write_volatile(d as *mut u64, addr);
        write_volatile(d.add(8) as *mut u32, len);
        write_volatile(d.add(12) as *mut u16, flags);
        write_volatile(d.add(14) as *mut u16, 0);
    }
    unsafe fn push(&mut self, head: u16) {
        let slot = self.avail_idx as usize % self.qsize;
        write_volatile(self.avail().add(4 + 2 * slot) as *mut u16, head);
        fence(Ordering::SeqCst);
        self.avail_idx = self.avail_idx.wrapping_add(1);
        write_volatile(self.avail().add(2) as *mut u16, self.avail_idx);
        fence(Ordering::SeqCst);
    }
    unsafe fn pop(&mut self) -> Option<(u32, u32)> {
        if read_volatile(self.used().add(2) as *const u16) == self.last_used {
            return None;
        }
        fence(Ordering::SeqCst);
        let e = self.used().add(4 + 8 * (self.last_used as usize % self.qsize));
        let r = (read_volatile(e as *const u32), read_volatile(e.add(4) as *const u32));
        self.last_used = self.last_used.wrapping_add(1);
        Some(r)
    }
}

pub struct VirtioNet {
    io: u16,
    mac: Mac,
    rx: Vq,
    tx: Vq,
}

impl VirtioNet {
    pub fn probe() -> Option<VirtioNet> {
        let d = pci::find(VIRTIO_VENDOR, VIRTIO_NET_LEGACY)?;
        let bar0 = pci::cfg_read(d.bus, d.dev, d.func, 0x10);
        if bar0 & 1 == 0 {
            return None;
        }
        let io = (bar0 & !3) as u16;
        let cmd = pci::cfg_read(d.bus, d.dev, d.func, 4) & 0xFFFF;
        pci::cfg_write(d.bus, d.dev, d.func, 4, cmd | 0x5);

        outb(io + 18, 0);
        outb(io + 18, 1);
        outb(io + 18, 3);
        let _ = inl(io);
        outl(io + 4, 0); // no offloads: we send/receive plain, fully-checksummed frames

        let mut setup = |q: u16, mem: &Global<QueueMem>| -> Option<Vq> {
            outw(io + 14, q);
            let qsize = inw(io + 12) as usize;
            if qsize == 0 || qsize > 1024 {
                return None;
            }
            let base = mem.get().0.as_mut_ptr();
            unsafe { core::ptr::write_bytes(base, 0, QMEM) };
            outl(io + 8, (base as u64 >> 12) as u32);
            Some(Vq { base, qsize, avail_idx: 0, last_used: 0 })
        };
        let mut rx = setup(0, &RXQ)?;
        let tx = setup(1, &TXQ)?;

        let bufs = BUFS.get();
        for i in 0..RX_BUFS.min(rx.qsize) {
            unsafe {
                rx.desc(i, bufs.rx[i].as_ptr() as u64, BUF as u32, 2); // device-writable
                rx.push(i as u16);
            }
        }
        outb(io + 18, 1 | 2 | 4); // DRIVER_OK
        outw(io + 16, 0); // tell the device the RX buffers are available
        let mut m = [0u8; 6];
        for (i, b) in m.iter_mut().enumerate() {
            *b = inb(io + 20 + i as u16);
        }
        Some(VirtioNet { io, mac: Mac(m), rx, tx })
    }
}

impl NetDevice for VirtioNet {
    fn mac(&self) -> Mac {
        self.mac
    }

    fn send(&mut self, frame: &[u8]) {
        if frame.len() + HDR > BUF {
            return;
        }
        without_interrupts(|| unsafe {
            let b = &mut BUFS.get().tx;
            b[..HDR].fill(0);
            b[HDR..HDR + frame.len()].copy_from_slice(frame);
            self.tx.desc(0, b.as_ptr() as u64, (HDR + frame.len()) as u32, 0);
            self.tx.push(0);
            outw(self.io + 16, 1); // notify TX queue
            let mut spins = 0u32;
            while self.tx.pop().is_none() {
                core::hint::spin_loop();
                spins += 1;
                if spins > 50_000_000 {
                    return; // device stuck: drop the frame rather than hang the kernel
                }
            }
        });
    }

    fn recv(&mut self) -> Option<Vec<u8>> {
        without_interrupts(|| unsafe {
            let (id, len) = self.rx.pop()?;
            let id = id as usize;
            let len = len as usize;
            let out = if id < RX_BUFS && len > HDR && len <= BUF { Some(BUFS.get().rx[id][HDR..len].to_vec()) } else { None };
            if id < RX_BUFS {
                self.rx.push(id as u16); // give the buffer back to the device
                outw(self.io + 16, 0);
            }
            let _ = inb(self.io + 19);
            out
        })
    }
}
