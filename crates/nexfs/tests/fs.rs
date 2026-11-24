use nexfs::*;

#[derive(Clone)]
struct MemDev {
    blocks: Vec<Block>,
    /// Number of writes still allowed before the "power fails" (None = unlimited).
    budget: Option<usize>,
}
impl MemDev {
    fn new(n: usize) -> Self {
        MemDev { blocks: vec![[0; BS]; n], budget: None }
    }
}
impl BlockDevice for MemDev {
    fn block_count(&self) -> u64 {
        self.blocks.len() as u64
    }
    fn read_block(&mut self, n: u64, buf: &mut Block) -> Result<(), Error> {
        *buf = *self.blocks.get(n as usize).ok_or(Error::Io)?;
        Ok(())
    }
    fn write_block(&mut self, n: u64, buf: &Block) -> Result<(), Error> {
        if let Some(b) = &mut self.budget {
            if *b == 0 {
                return Err(Error::Io); // power lost: this and later writes never reach the disk
            }
            *b -= 1;
        }
        *self.blocks.get_mut(n as usize).ok_or(Error::Io)? = *buf;
        Ok(())
    }
}

fn fresh() -> NexFs<MemDev> {
    NexFs::format(MemDev::new(256), "test").unwrap()
}

#[test]
fn roundtrip_overwrite_remove_list() {
    let mut fs = fresh();
    fs.write("a.txt", b"hello", 1).unwrap();
    fs.write("dir/b.bin", &vec![7u8; 10_000], 2).unwrap();
    assert_eq!(fs.read("a.txt").unwrap(), b"hello");
    assert_eq!(fs.read("dir/b.bin").unwrap().len(), 10_000);
    fs.write("a.txt", b"hello world, longer now", 3).unwrap();
    assert_eq!(fs.read("a.txt").unwrap(), b"hello world, longer now");
    let names: Vec<_> = fs.list().into_iter().map(|i| i.name).collect();
    assert_eq!(names, ["a.txt", "dir/b.bin"]);
    fs.remove("a.txt").unwrap();
    assert_eq!(fs.read("a.txt"), Err(Error::NotFound));
    // Persistence: remount from the same device.
    let dev = fs.into_device();
    let mut fs = NexFs::mount(dev).unwrap();
    assert_eq!(fs.read("dir/b.bin").unwrap(), vec![7u8; 10_000]);
    assert_eq!(fs.stats().files, 1);
}

#[test]
fn empty_files_and_bad_names() {
    let mut fs = fresh();
    fs.write("empty", b"", 0).unwrap();
    assert_eq!(fs.read("empty").unwrap(), b"");
    assert_eq!(fs.write("", b"x", 0), Err(Error::BadName));
    assert_eq!(fs.write(&"n".repeat(48), b"x", 0), Err(Error::BadName));
    assert_eq!(fs.write("bad\nname", b"x", 0), Err(Error::BadName));
}

#[test]
fn space_is_reused_and_exhaustion_reported() {
    let mut fs = fresh();
    let big = vec![1u8; 200 * BS]; // 200 of the 247 data blocks
    fs.write("big", &big, 0).unwrap();
    assert_eq!(fs.write("big2", &big, 0), Err(Error::NoSpace));
    fs.remove("big").unwrap();
    fs.write("big2", &big, 0).unwrap();
    // Overwriting a big file needs room for the new copy first (copy-on-write).
    assert_eq!(fs.write("big2", &big, 0), Err(Error::NoSpace));
    assert_eq!(fs.read("big2").unwrap(), big); // ...and the old data is untouched by the failure
}

#[test]
fn too_many_files() {
    let mut fs = NexFs::format(MemDev::new(512), "t").unwrap();
    for i in 0..MAX_FILES {
        fs.write(&format!("f{}", i), b"x", 0).unwrap();
    }
    assert_eq!(fs.write("one-too-many", b"x", 0), Err(Error::TooManyFiles));
    assert_eq!(fs.stats().files, MAX_FILES);
}

#[test]
fn data_corruption_is_detected() {
    let mut fs = fresh();
    fs.write("f", &vec![9u8; 5000], 0).unwrap();
    let first = fs.stat("f").unwrap().first as usize;
    let mut dev = fs.into_device();
    dev.blocks[first + 1][100] ^= 0x01; // flip one bit in the second data block
    let mut fs = NexFs::mount(dev).unwrap();
    assert!(matches!(fs.read("f"), Err(Error::Corrupt(_))));
    let rep = fs.fsck().unwrap();
    assert_eq!(rep.bad_hash, ["f"]);
    assert!(!rep.is_clean());
}

#[test]
fn damaged_inode_copy_self_heals() {
    let mut fs = fresh();
    fs.write("keep", b"important", 0).unwrap();
    let mut dev = fs.into_device();
    dev.blocks[1][10] ^= 0xFF; // damage copy A of inode block 0
    let mut fs = NexFs::mount(dev).unwrap();
    assert_eq!(fs.stats().healed, 1);
    assert_eq!(fs.read("keep").unwrap(), b"important");
    // After healing, damaging the *other* copy is survivable too.
    let mut dev = fs.into_device();
    dev.blocks[5][10] ^= 0xFF;
    let mut fs = NexFs::mount(dev).unwrap();
    assert_eq!(fs.read("keep").unwrap(), b"important");
    // Both copies damaged => reported, never silently accepted.
    let mut dev = fs.into_device();
    dev.blocks[1][10] ^= 0xFF;
    dev.blocks[5][10] ^= 0xFF;
    assert!(matches!(NexFs::mount(dev), Err(Error::Corrupt(_))));
}

#[test]
fn unformatted_and_tiny_devices() {
    assert!(matches!(NexFs::mount(MemDev::new(64)), Err(Error::NotFormatted)));
    assert!(matches!(NexFs::format(MemDev::new(10), "x"), Err(Error::TooSmall)));
}

/// The key property: cut the power after *every possible number of writes*
/// during an overwrite / create / delete and the filesystem must mount and
/// contain either the complete old state or the complete new state.
#[test]
fn crash_consistency_at_every_write_boundary() {
    let old = vec![0xAAu8; 3 * BS + 17];
    let new = vec![0xBBu8; 5 * BS + 3];
    for scenario in 0..3 {
        for budget in 0..14 {
            let mut fs = fresh();
            fs.write("victim", &old, 1).unwrap();
            fs.write("bystander", b"untouched", 1).unwrap();
            fs.device().budget = Some(budget);
            let _ = match scenario {
                0 => fs.write("victim", &new, 2),    // overwrite
                1 => fs.write("created", &new, 2),   // create
                _ => fs.remove("victim"),            // delete
            };
            let mut dev = fs.into_device();
            dev.budget = None;
            let mut fs = NexFs::mount(dev).unwrap_or_else(|e| panic!("scenario {} budget {}: mount failed: {}", scenario, budget, e));
            assert_eq!(fs.read("bystander").unwrap(), b"untouched", "bystander damaged (s{} b{})", scenario, budget);
            let v = fs.read("victim");
            match scenario {
                0 => assert!(v.as_ref().is_ok_and(|d| *d == old || *d == new), "s0 b{}: victim is neither old nor new", budget),
                1 => {
                    assert_eq!(v.unwrap(), old);
                    if let Ok(c) = fs.read("created") {
                        assert_eq!(c, new);
                    }
                }
                _ => assert!(matches!(&v, Ok(d) if *d == old) || v == Err(Error::NotFound)),
            }
            assert!(fs.fsck().unwrap().is_clean(), "fsck dirty after crash (s{} b{})", scenario, budget);
        }
    }
}
