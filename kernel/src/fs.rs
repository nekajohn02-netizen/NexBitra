//! The system volume: NexFS on virtio-blk, if a disk is attached.
use crate::arch::Global;
use crate::sync::without_interrupts;
use crate::virtio_blk::VirtioBlk;
use nexfs::{Error, NexFs};

pub enum State {
    NoDisk,
    Unformatted(VirtioBlk),
    Failed(Error),
    Mounted(NexFs<VirtioBlk>),
}

static FS: Global<State> = Global::new(State::NoDisk);

pub fn init() {
    *FS.get() = match VirtioBlk::probe() {
        None => State::NoDisk,
        Some(dev) => match NexFs::mount(dev) {
            Ok(fs) => State::Mounted(fs),
            Err(Error::NotFormatted) => match VirtioBlk::probe() {
                Some(d) => State::Unformatted(d),
                None => State::NoDisk,
            },
            Err(e) => State::Failed(e),
        },
    };
}

/// Run `f` on the mounted filesystem (under a critical section: disk I/O is polled).
pub fn with<R>(f: impl FnOnce(&mut NexFs<VirtioBlk>) -> R) -> Option<R> {
    without_interrupts(|| match FS.get() {
        State::Mounted(fs) => Some(f(fs)),
        _ => None,
    })
}

pub fn mounted() -> bool {
    matches!(FS.get(), State::Mounted(_))
}

pub fn describe() -> alloc::string::String {
    match FS.get() {
        State::NoDisk => "no disk attached".into(),
        State::Unformatted(_) => "disk present but not formatted (use `format yes`)".into(),
        State::Failed(e) => alloc::format!("mount failed: {}", e),
        State::Mounted(fs) => {
            let s = fs.stats();
            alloc::format!("NexFS, {} MiB, {} file(s), {} healed at mount", s.total_blocks * 4 / 1024, s.files, s.healed)
        }
    }
}

/// Create a fresh filesystem on an unformatted or damaged disk.
pub fn format() -> Result<(), Error> {
    let dev = VirtioBlk::probe().ok_or(Error::Io)?;
    *FS.get() = State::Mounted(NexFs::format(dev, "nexbitra")?);
    Ok(())
}
