//! virtio-blk driver (legacy PCI I/O-port transport, polled, one request at a time).
use crate::arch::{inb, inl, inw, outb, outl, outw, Global};
use crate::pci;
use crate::sync::without_interrupts;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use nexfs::{Block, BlockDevice, Error, BS};

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_BLK_LEGACY: u16 = 0x1001;
const MAX_QUEUE: usize = 1024;

#[repr(C, align(4096))]
struct QueueMem([u8; 40960]);
static QUEUE: Global<QueueMem> = Global::new(QueueMem([0; 40960]));

#[repr(C, align(4096))]
struct Dma {
    data: [u8; BS],
    hdr: [u8; 16],
    status: u8,
}
static DMA: Global<Dma> = Global::new(Dma { data: [0; BS], hdr: [0; 16], status: 0 });

pub struct VirtioBlk {
    io: u16,
    qsize: usize,
    avail_idx: u16,
    last_used: u16,
    blocks: u64,
}

impl VirtioBlk {
    pub fn probe() -> Option<VirtioBlk> {
        let d = pci::find(VIRTIO_VENDOR, VIRTIO_BLK_LEGACY)?;
        let bar0 = pci::cfg_read(d.bus, d.dev, d.func, 0x10);
        if bar0 & 1 == 0 {
            return None; // not an I/O BAR
        }
        let io = (bar0 & !3) as u16;
        // Enable I/O space + bus mastering.
        let cmd = pci::cfg_read(d.bus, d.dev, d.func, 4) & 0xFFFF;
        pci::cfg_write(d.bus, d.dev, d.func, 4, cmd | 0x5);

        outb(io + 18, 0); // reset
        outb(io + 18, 1); // ACKNOWLEDGE
        outb(io + 18, 1 | 2); // DRIVER
        let _features = inl(io);
        outl(io + 4, 0); // we use no optional features
        outw(io + 14, 0); // select queue 0
        let qsize = inw(io + 12) as usize;
        if qsize == 0 || qsize > MAX_QUEUE {
            return None;
        }
        let base = QUEUE.get().0.as_mut_ptr();
        unsafe { core::ptr::write_bytes(base, 0, 40960) };
        outl(io + 8, (base as u64 >> 12) as u32);
        outb(io + 18, 1 | 2 | 4); // DRIVER_OK

        let sectors = inl(io + 20) as u64 | (inl(io + 24) as u64) << 32;
        Some(VirtioBlk { io, qsize, avail_idx: 0, last_used: 0, blocks: sectors / (BS as u64 / 512) })
    }

    fn avail_off(&self) -> usize {
        16 * self.qsize
    }
    fn used_off(&self) -> usize {
        (16 * self.qsize + 6 + 2 * self.qsize + 4095) & !4095
    }

    fn request(&mut self, write: bool, block: u64, buf: &mut Block) -> Result<(), Error> {
        without_interrupts(|| unsafe {
            let q = QUEUE.get().0.as_mut_ptr();
            let dma = DMA.get();
            if write {
                dma.data.copy_from_slice(buf);
            }
            let sector = block * (BS as u64 / 512);
            dma.hdr[0..4].copy_from_slice(&(write as u32).to_le_bytes()); // 0 = IN (read), 1 = OUT (write)
            dma.hdr[4..8].copy_from_slice(&0u32.to_le_bytes());
            dma.hdr[8..16].copy_from_slice(&sector.to_le_bytes());
            dma.status = 0xFF;

            let desc = |i: usize, addr: u64, len: u32, flags: u16, next: u16| {
                let d = q.add(i * 16);
                write_volatile(d as *mut u64, addr);
                write_volatile(d.add(8) as *mut u32, len);
                write_volatile(d.add(12) as *mut u16, flags);
                write_volatile(d.add(14) as *mut u16, next);
            };
            desc(0, dma.hdr.as_ptr() as u64, 16, 1, 1);
            desc(1, dma.data.as_ptr() as u64, BS as u32, 1 | if write { 0 } else { 2 }, 2);
            desc(2, &dma.status as *const u8 as u64, 1, 2, 0);

            let avail = q.add(self.avail_off());
            let slot = self.avail_idx as usize % self.qsize;
            write_volatile(avail.add(4 + 2 * slot) as *mut u16, 0);
            fence(Ordering::SeqCst);
            self.avail_idx = self.avail_idx.wrapping_add(1);
            write_volatile(avail.add(2) as *mut u16, self.avail_idx);
            fence(Ordering::SeqCst);
            outw(self.io + 16, 0); // notify queue 0

            let used = q.add(self.used_off());
            let mut spins = 0u64;
            while read_volatile(used.add(2) as *const u16) == self.last_used {
                core::hint::spin_loop();
                spins += 1;
                if spins > 200_000_000 {
                    return Err(Error::Io);
                }
            }
            fence(Ordering::SeqCst);
            self.last_used = self.last_used.wrapping_add(1);
            let _ = inb(self.io + 19); // reading ISR acknowledges the interrupt line
            if read_volatile(&dma.status) != 0 {
                return Err(Error::Io);
            }
            if !write {
                buf.copy_from_slice(&dma.data);
            }
            Ok(())
        })
    }
}

impl BlockDevice for VirtioBlk {
    fn block_count(&self) -> u64 {
        self.blocks
    }
    fn read_block(&mut self, n: u64, buf: &mut Block) -> Result<(), Error> {
        if n >= self.blocks {
            return Err(Error::Io);
        }
        self.request(false, n, buf)
    }
    fn write_block(&mut self, n: u64, buf: &Block) -> Result<(), Error> {
        if n >= self.blocks {
            return Err(Error::Io);
        }
        let mut b = *buf;
        self.request(true, n, &mut b)
    }
}
