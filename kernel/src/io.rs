//! Per-task console redirection: lets a GUI terminal window host the very same
//! shell code that normally talks to the serial port / VGA text screen.
//! Tasks spawned by an attached task inherit its terminal.
use crate::arch::Global;
use crate::sched;
use crate::sync::without_interrupts;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

#[derive(Default)]
pub struct TermIo {
    pub out: VecDeque<u8>,
    pub inp: VecDeque<u8>,
}

static IOS: Global<Vec<Option<TermIo>>> = Global::new(Vec::new());
static MAP: Global<Vec<(u32, usize)>> = Global::new(Vec::new());

/// Create a terminal and bind `task` to it. Returns the terminal handle.
pub fn attach(task: u32) -> usize {
    without_interrupts(|| {
        let ios = IOS.get();
        let h = match ios.iter().position(|s| s.is_none()) {
            Some(i) => i,
            None => {
                ios.push(None);
                ios.len() - 1
            }
        };
        ios[h] = Some(TermIo::default());
        MAP.get().retain(|m| m.0 != task);
        MAP.get().push((task, h));
        h
    })
}

/// Bind `child` to the same terminal as `parent` (no-op if the parent has none).
pub fn inherit(parent: u32, child: u32) {
    without_interrupts(|| {
        if let Some(h) = MAP.get().iter().find(|m| m.0 == parent).map(|m| m.1) {
            MAP.get().push((child, h));
        }
    })
}

/// Destroy a terminal; every task bound to it falls back to the serial console.
pub fn detach(h: usize) {
    without_interrupts(|| {
        if let Some(s) = IOS.get().get_mut(h) {
            *s = None;
        }
        MAP.get().retain(|m| m.1 != h);
    })
}

fn handle_of(task: u32) -> Option<usize> {
    MAP.get().iter().find(|m| m.0 == task).map(|m| m.1)
}

pub fn with_current<R>(f: impl FnOnce(&mut TermIo) -> R) -> Option<R> {
    without_interrupts(|| {
        let h = handle_of(sched::current_id())?;
        IOS.get().get_mut(h)?.as_mut().map(f)
    })
}

pub fn with_handle<R>(h: usize, f: impl FnOnce(&mut TermIo) -> R) -> Option<R> {
    without_interrupts(|| IOS.get().get_mut(h)?.as_mut().map(f))
}

pub fn attached_current() -> bool {
    without_interrupts(|| handle_of(sched::current_id()).is_some())
}

/// Send bytes to the current task's terminal. Returns false if it has none.
pub fn write_current(bytes: &[u8]) -> bool {
    with_current(|t| {
        if t.out.len() < 1 << 20 {
            t.out.extend(bytes);
        }
    })
    .is_some()
}
