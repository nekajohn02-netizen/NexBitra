//! PCI configuration-space enumeration (legacy port mechanism).
use crate::arch::{inl, outl};
use alloc::string::String;
use alloc::vec::Vec;

pub fn cfg_read(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    read(bus, dev, func, off)
}

pub fn cfg_write(bus: u8, dev: u8, func: u8, off: u8, v: u32) {
    let addr = 0x8000_0000 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xFC);
    outl(0xCF8, addr);
    outl(0xCFC, v);
}

/// Find the first device with this vendor/device id.
pub fn find(vendor: u16, device: u16) -> Option<Device> {
    scan().into_iter().find(|d| d.vendor == vendor && d.device == device)
}

fn read(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    let addr = 0x8000_0000 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xFC);
    outl(0xCF8, addr);
    inl(0xCFC)
}

pub struct Device {
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
}

impl Device {
    pub fn class_name(&self) -> &'static str {
        match (self.class, self.subclass) {
            (0x01, 0x01) => "IDE controller",
            (0x01, 0x06) => "SATA controller",
            (0x01, 0x08) => "NVMe controller",
            (0x01, _) => "Storage controller",
            (0x02, _) => "Network controller",
            (0x03, _) => "Display controller",
            (0x04, _) => "Multimedia controller",
            (0x06, 0x00) => "Host bridge",
            (0x06, 0x01) => "ISA bridge",
            (0x06, _) => "Bridge",
            (0x0C, 0x03) => "USB controller",
            (0x0C, _) => "Serial bus controller",
            _ => "Other device",
        }
    }
    pub fn vendor_name(&self) -> &'static str {
        match self.vendor {
            0x8086 => "Intel",
            0x1234 => "QEMU/Bochs",
            0x1AF4 => "Red Hat virtio",
            0x10EC => "Realtek",
            0x10DE => "NVIDIA",
            0x1002 => "AMD/ATI",
            0x1022 => "AMD",
            _ => "unknown vendor",
        }
    }
}

pub fn scan() -> Vec<Device> {
    let mut out = Vec::new();
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            if read(bus, dev, 0, 0) & 0xFFFF == 0xFFFF {
                continue;
            }
            let multi = read(bus, dev, 0, 0x0C) & 0x0080_0000 != 0;
            for func in 0..if multi { 8 } else { 1 } {
                let id = read(bus, dev, func, 0);
                if id & 0xFFFF == 0xFFFF {
                    continue;
                }
                let cls = read(bus, dev, func, 8);
                out.push(Device { bus, dev, func, vendor: id as u16, device: (id >> 16) as u16, class: (cls >> 24) as u8, subclass: (cls >> 16) as u8 });
            }
        }
        // Skip empty buses quickly: bus 0 present, stop after 8 buses in practice.
        if bus >= 7 {
            break;
        }
    }
    out
}

pub fn describe(d: &Device) -> String {
    alloc::format!("{:02x}:{:02x}.{} {:04x}:{:04x}  {} ({})", d.bus, d.dev, d.func, d.vendor, d.device, d.class_name(), d.vendor_name())
}
