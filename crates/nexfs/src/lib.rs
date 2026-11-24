//! # NexFS
//!
//! Design goals: crash safety without a journal, silent-corruption detection,
//! and tiny code (so it can be audited).
//!
//! ```text
//! block 0            superblock (magic, geometry, SHA-256)
//! blocks 1..=4       inode table, copy A   (4 blocks x 31 inodes)
//! blocks 5..=8       inode table, copy B   (mirror)
//! blocks 9..         data extents (contiguous, copy-on-write)
//! ```
//! * **Copy-on-write data**: an overwrite writes a *new* extent first; the old
//!   extent stays intact until the inode commit succeeds.
//! * **Atomic commit**: one inode-table block (carrying a generation number
//!   and SHA-256) is rewritten to copy A, then copy B. At mount, per block the
//!   valid copy with the highest generation wins and the other is *healed*.
//!   A crash at any point therefore yields either the old or the new state.
//! * **No free-space bitmap**: free space is derived from the inode extents,
//!   so it can never disagree with them.
//! * **End-to-end integrity**: every file stores the SHA-256 of its contents,
//!   verified on every read.
#![no_std]
extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use nexpkg::sha256::sha256;

pub const BS: usize = 4096;
pub const NAME_MAX: usize = 47;
const SB_MAGIC: &[u8; 8] = b"NEXFS\0\x01\0";
const IT_MAGIC: u64 = 0x4E45_5849_5442_4C31; // "NEXITBL1"
const INODE_SIZE: usize = 128;
const PER_BLOCK: usize = 31;
const INODE_BLOCKS: usize = 4;
pub const MAX_FILES: usize = PER_BLOCK * INODE_BLOCKS;
const COPY_A: u64 = 1;
const COPY_B: u64 = 1 + INODE_BLOCKS as u64;
pub const DATA_START: u64 = 1 + 2 * INODE_BLOCKS as u64;
const HDR_OFF: usize = INODE_SIZE * PER_BLOCK; // 3968

pub type Block = [u8; BS];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Io,
    NotFormatted,
    Corrupt(String),
    NotFound,
    NoSpace,
    TooManyFiles,
    BadName,
    TooSmall,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io => write!(f, "device I/O error"),
            Error::NotFormatted => write!(f, "device is not formatted with NexFS"),
            Error::Corrupt(w) => write!(f, "corruption detected: {}", w),
            Error::NotFound => write!(f, "no such file"),
            Error::NoSpace => write!(f, "no space left on device"),
            Error::TooManyFiles => write!(f, "too many files (max {})", MAX_FILES),
            Error::BadName => write!(f, "invalid file name (1..={} printable bytes)", NAME_MAX),
            Error::TooSmall => write!(f, "device too small"),
        }
    }
}

pub trait BlockDevice {
    fn block_count(&self) -> u64;
    fn read_block(&mut self, n: u64, buf: &mut Block) -> Result<(), Error>;
    fn write_block(&mut self, n: u64, buf: &Block) -> Result<(), Error>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inode {
    pub name: String,
    pub size: u64,
    pub first: u32,
    pub nblocks: u32,
    pub gen: u64,
    pub mtime: u64,
    pub sha: [u8; 32],
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FsckReport {
    pub files: usize,
    pub bad_hash: Vec<String>,
    pub out_of_range: Vec<String>,
    pub overlaps: Vec<(String, String)>,
}

impl FsckReport {
    pub fn is_clean(&self) -> bool {
        self.bad_hash.is_empty() && self.out_of_range.is_empty() && self.overlaps.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub total_blocks: u64,
    pub data_blocks: u64,
    pub used_blocks: u64,
    pub files: usize,
    pub healed: u32,
}

pub struct NexFs<D: BlockDevice> {
    dev: D,
    block_count: u64,
    table: Vec<Option<Inode>>,
    block_gen: [u64; INODE_BLOCKS],
    gen: u64,
    healed: u32,
}

fn le64(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}
fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn encode_inode(i: &Inode, out: &mut [u8]) {
    out[..INODE_SIZE].fill(0);
    out[..i.name.len()].copy_from_slice(i.name.as_bytes());
    out[48..56].copy_from_slice(&i.size.to_le_bytes());
    out[56..60].copy_from_slice(&i.first.to_le_bytes());
    out[60..64].copy_from_slice(&i.nblocks.to_le_bytes());
    out[64..72].copy_from_slice(&i.gen.to_le_bytes());
    out[72..80].copy_from_slice(&i.mtime.to_le_bytes());
    out[80..112].copy_from_slice(&i.sha);
}

fn decode_inode(b: &[u8]) -> Option<Inode> {
    let n = b[..48].iter().position(|&c| c == 0).unwrap_or(48);
    if n == 0 {
        return None;
    }
    let name = core::str::from_utf8(&b[..n]).ok()?.to_string();
    let mut sha = [0u8; 32];
    sha.copy_from_slice(&b[80..112]);
    Some(Inode { name, size: le64(b, 48), first: le32(b, 56), nblocks: le32(b, 60), gen: le64(b, 64), mtime: le64(b, 72), sha })
}

fn encode_table_block(slots: &[Option<Inode>], gen: u64) -> Block {
    let mut b = [0u8; BS];
    for (k, s) in slots.iter().enumerate() {
        if let Some(i) = s {
            encode_inode(i, &mut b[k * INODE_SIZE..(k + 1) * INODE_SIZE]);
        }
    }
    b[HDR_OFF..HDR_OFF + 8].copy_from_slice(&IT_MAGIC.to_le_bytes());
    b[HDR_OFF + 8..HDR_OFF + 16].copy_from_slice(&gen.to_le_bytes());
    let h = sha256(&b[..HDR_OFF]);
    b[HDR_OFF + 16..HDR_OFF + 48].copy_from_slice(&h);
    b
}

/// Returns (generation, inodes) if the block is internally consistent.
fn decode_table_block(b: &Block) -> Option<(u64, Vec<Option<Inode>>)> {
    if le64(b, HDR_OFF) != IT_MAGIC || sha256(&b[..HDR_OFF])[..] != b[HDR_OFF + 16..HDR_OFF + 48] {
        return None;
    }
    let slots = (0..PER_BLOCK).map(|k| decode_inode(&b[k * INODE_SIZE..(k + 1) * INODE_SIZE])).collect();
    Some((le64(b, HDR_OFF + 8), slots))
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= NAME_MAX && n.bytes().all(|c| (0x20..0x7F).contains(&c))
}

impl<D: BlockDevice> NexFs<D> {
    /// Create an empty filesystem (destroys existing contents).
    pub fn format(mut dev: D, label: &str) -> Result<Self, Error> {
        let block_count = dev.block_count();
        if block_count < DATA_START + 8 {
            return Err(Error::TooSmall);
        }
        let mut sb = [0u8; BS];
        sb[..8].copy_from_slice(SB_MAGIC);
        sb[8..12].copy_from_slice(&1u32.to_le_bytes());
        sb[16..24].copy_from_slice(&block_count.to_le_bytes());
        let l = label.as_bytes();
        let l = &l[..l.len().min(31)];
        sb[24..24 + l.len()].copy_from_slice(l);
        let h = sha256(&sb[..BS - 32]);
        sb[BS - 32..].copy_from_slice(&h);

        let empty: Vec<Option<Inode>> = vec![None; PER_BLOCK];
        let tb = encode_table_block(&empty, 1);
        for i in 0..INODE_BLOCKS as u64 {
            dev.write_block(COPY_A + i, &tb)?;
            dev.write_block(COPY_B + i, &tb)?;
        }
        dev.write_block(0, &sb)?; // superblock last: a half-formatted disk stays "not formatted"
        Self::mount(dev)
    }

    pub fn mount(mut dev: D) -> Result<Self, Error> {
        let mut sb = [0u8; BS];
        dev.read_block(0, &mut sb)?;
        if &sb[..8] != SB_MAGIC {
            return Err(Error::NotFormatted);
        }
        if sha256(&sb[..BS - 32])[..] != sb[BS - 32..] {
            return Err(Error::Corrupt("superblock checksum mismatch".into()));
        }
        let block_count = le64(&sb, 16);
        if block_count > dev.block_count() {
            return Err(Error::Corrupt("filesystem larger than device".into()));
        }
        let mut fs = NexFs { dev, block_count, table: vec![None; MAX_FILES], block_gen: [0; INODE_BLOCKS], gen: 1, healed: 0 };
        for i in 0..INODE_BLOCKS {
            let (mut a, mut b) = ([0u8; BS], [0u8; BS]);
            fs.dev.read_block(COPY_A + i as u64, &mut a)?;
            fs.dev.read_block(COPY_B + i as u64, &mut b)?;
            let (da, db) = (decode_table_block(&a), decode_table_block(&b));
            let (win, good, other_idx, other_ok_same) = match (da, db) {
                (Some(x), Some(y)) => {
                    if x.0 >= y.0 {
                        let same = x.0 == y.0;
                        (x, a, COPY_B, same)
                    } else {
                        (y, b, COPY_A, false)
                    }
                }
                (Some(x), None) => (x, a, COPY_B, false),
                (None, Some(y)) => (y, b, COPY_A, false),
                (None, None) => return Err(Error::Corrupt(alloc::format!("both copies of inode block {} are damaged", i))),
            };
            if !other_ok_same {
                // Self-heal: rewrite the stale/damaged mirror from the good copy.
                fs.dev.write_block(other_idx + i as u64, &good)?;
                fs.healed += 1;
            }
            fs.block_gen[i] = win.0;
            fs.gen = fs.gen.max(win.0);
            for (k, s) in win.1.into_iter().enumerate() {
                fs.table[i * PER_BLOCK + k] = s;
            }
        }
        Ok(fs)
    }

    pub fn into_device(self) -> D {
        self.dev
    }
    pub fn device(&mut self) -> &mut D {
        &mut self.dev
    }

    fn commit(&mut self, blk: usize) -> Result<(), Error> {
        self.gen += 1;
        let g = self.gen;
        let tb = encode_table_block(&self.table[blk * PER_BLOCK..(blk + 1) * PER_BLOCK], g);
        self.dev.write_block(COPY_A + blk as u64, &tb)?; // commit point
        self.dev.write_block(COPY_B + blk as u64, &tb)?;
        self.block_gen[blk] = g;
        Ok(())
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.table.iter().position(|s| s.as_ref().is_some_and(|i| i.name == name))
    }

    /// First-fit search for `n` contiguous free blocks, derived from the inodes.
    fn alloc(&self, n: u64) -> Result<u64, Error> {
        let mut used: Vec<(u64, u64)> = self.table.iter().flatten().filter(|i| i.nblocks > 0).map(|i| (i.first as u64, i.first as u64 + i.nblocks as u64)).collect();
        used.sort();
        let mut cursor = DATA_START;
        for (s, e) in used {
            if s >= cursor && s - cursor >= n {
                return Ok(cursor);
            }
            cursor = cursor.max(e);
        }
        if self.block_count >= cursor && self.block_count - cursor >= n {
            Ok(cursor)
        } else {
            Err(Error::NoSpace)
        }
    }

    pub fn write(&mut self, name: &str, data: &[u8], mtime: u64) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        let slot = match self.find(name) {
            Some(s) => s,
            None => self.table.iter().position(|s| s.is_none()).ok_or(Error::TooManyFiles)?,
        };
        let n = data.len().div_ceil(BS) as u64;
        let first = if n == 0 { 0 } else { self.alloc(n)? };
        for k in 0..n {
            let mut b = [0u8; BS];
            let chunk = &data[(k as usize) * BS..data.len().min((k as usize + 1) * BS)];
            b[..chunk.len()].copy_from_slice(chunk);
            self.dev.write_block(first + k, &b)?;
        }
        self.table[slot] = Some(Inode { name: name.to_string(), size: data.len() as u64, first: first as u32, nblocks: n as u32, gen: self.gen + 1, mtime, sha: sha256(data) });
        self.commit(slot / PER_BLOCK)
    }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        let ino = self.table[self.find(name).ok_or(Error::NotFound)?].clone().ok_or(Error::NotFound)?;
        if ino.first as u64 + ino.nblocks as u64 > self.block_count || (ino.nblocks > 0 && (ino.first as u64) < DATA_START) {
            return Err(Error::Corrupt(alloc::format!("{}: extent out of range", name)));
        }
        let mut out = Vec::with_capacity(ino.nblocks as usize * BS);
        let mut b = [0u8; BS];
        for k in 0..ino.nblocks as u64 {
            self.dev.read_block(ino.first as u64 + k, &mut b)?;
            out.extend_from_slice(&b);
        }
        out.truncate(ino.size as usize);
        if sha256(&out) != ino.sha {
            return Err(Error::Corrupt(alloc::format!("{}: SHA-256 mismatch (data damaged)", name)));
        }
        Ok(out)
    }

    pub fn remove(&mut self, name: &str) -> Result<(), Error> {
        let slot = self.find(name).ok_or(Error::NotFound)?;
        self.table[slot] = None;
        self.commit(slot / PER_BLOCK)
    }

    pub fn list(&self) -> Vec<Inode> {
        let mut v: Vec<Inode> = self.table.iter().flatten().cloned().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub fn stat(&self, name: &str) -> Option<Inode> {
        self.find(name).and_then(|s| self.table[s].clone())
    }

    pub fn stats(&self) -> Stats {
        let used: u64 = self.table.iter().flatten().map(|i| i.nblocks as u64).sum();
        Stats { total_blocks: self.block_count, data_blocks: self.block_count - DATA_START, used_blocks: used, files: self.table.iter().flatten().count(), healed: self.healed }
    }

    /// Verify every file's checksum and the extent map.
    pub fn fsck(&mut self) -> Result<FsckReport, Error> {
        let mut r = FsckReport::default();
        let files = self.list();
        r.files = files.len();
        for f in &files {
            if f.nblocks > 0 && (f.first as u64) < DATA_START || f.first as u64 + f.nblocks as u64 > self.block_count {
                r.out_of_range.push(f.name.clone());
                continue;
            }
            match self.read(&f.name) {
                Ok(_) => {}
                Err(Error::Corrupt(_)) => r.bad_hash.push(f.name.clone()),
                Err(e) => return Err(e),
            }
        }
        for (i, a) in files.iter().enumerate() {
            for b in &files[i + 1..] {
                let (a0, a1, b0, b1) = (a.first as u64, a.first as u64 + a.nblocks as u64, b.first as u64, b.first as u64 + b.nblocks as u64);
                if a.nblocks > 0 && b.nblocks > 0 && a0 < b1 && b0 < a1 {
                    r.overlaps.push((a.name.clone(), b.name.clone()));
                }
            }
        }
        Ok(r)
    }
}
