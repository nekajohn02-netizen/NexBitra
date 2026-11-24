//! Preemptive round-robin scheduler for kernel threads (10 ms slices).
use crate::arch::{self, Global};
use crate::pic::HZ;
use crate::sync::without_interrupts;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

const STACK: usize = 256 * 1024;
pub static TICKS: AtomicU64 = AtomicU64::new(0);
/// Timer ticks that arrived while the CPU was halted (i.e. nothing useful was running).
pub static IDLE_TICKS: AtomicU64 = AtomicU64::new(0);
static BOOT_CR3: AtomicU64 = AtomicU64::new(0);
static LOADED_CR3: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Ready,
    Running,
    Sleeping(u64),
    Dead,
}

pub struct Task {
    pub id: u32,
    pub name: String,
    pub state: State,
    rsp: u64,
    _stack: Option<Box<[u8]>>,
    entry: Option<Box<dyn FnOnce() + Send>>,
    pub cpu_ticks: u64,
    cr3: u64,
    kstack_top: u64,
}

struct Sched {
    tasks: Vec<Task>,
    cur: u32,
    next_id: u32,
    on: bool,
}
static S: Global<Sched> = Global::new(Sched { tasks: Vec::new(), cur: 0, next_id: 1, on: false });

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}
pub fn idle_ticks() -> u64 {
    IDLE_TICKS.load(Ordering::Relaxed)
}
pub fn uptime_ms() -> u64 {
    ticks() * 1000 / HZ
}

pub fn init() {
    let cr3: u64;
    unsafe { core::arch::asm!("mov {}, cr3", out(reg) cr3) };
    BOOT_CR3.store(cr3, Ordering::Relaxed);
    LOADED_CR3.store(cr3, Ordering::Relaxed);
    without_interrupts(|| {
        let s = S.get();
        s.tasks.push(Task { id: 0, name: "nsh".to_string(), state: State::Running, rsp: 0, _stack: None, entry: None, cpu_ticks: 0, cr3: 0, kstack_top: crate::gdt::ring0_top() });
        s.on = true;
    });
}

pub fn spawn(name: &str, f: Box<dyn FnOnce() + Send>) -> u32 {
    let stack = vec![0u8; STACK].into_boxed_slice();
    let top = (stack.as_ptr() as usize + STACK) & !15;
    let frame = top - 8 - 20 * 8;
    // Initial register image consumed by `irq0_stub` + `iretq`:
    // r15..rax (15 words), rip, cs, rflags (IF set), rsp, ss.
    unsafe {
        let p = frame as *mut u64;
        for i in 0..20 {
            p.add(i).write(0);
        }
        p.add(15).write(trampoline as usize as u64);
        p.add(16).write(0x08);
        p.add(17).write(0x202);
        p.add(18).write((top - 8) as u64);
        p.add(19).write(0x10);
    }
    let parent = current_id();
    let id = without_interrupts(|| {
        let s = S.get();
        let id = s.next_id;
        s.next_id += 1;
        s.tasks.push(Task { id, name: name.to_string(), state: State::Ready, rsp: frame as u64, _stack: Some(stack), entry: Some(f), cpu_ticks: 0, cr3: 0, kstack_top: top as u64 });
        id
    });
    crate::io::inherit(parent, id);
    id
}

extern "C" fn trampoline() -> ! {
    let f = without_interrupts(|| {
        let s = S.get();
        let c = s.cur;
        s.tasks.iter_mut().find(|t| t.id == c).and_then(|t| t.entry.take())
    });
    if let Some(f) = f {
        f();
    }
    exit()
}

/// Ring-3 -> ring-0 entries must land *below* the kernel context saved by
/// `enter_user`, or they would overwrite it. Called just before entering user mode.
pub fn set_kstack_top(top: u64) {
    without_interrupts(|| {
        let s = S.get();
        let c = s.cur;
        if let Some(t) = s.tasks.iter_mut().find(|t| t.id == c) {
            t.kstack_top = top;
        }
        crate::gdt::set_rsp0(top);
    })
}

pub fn boot_cr3() -> u64 {
    BOOT_CR3.load(Ordering::Relaxed)
}
pub fn current_id() -> u32 {
    without_interrupts(|| S.get().cur)
}
pub fn alive(id: u32) -> bool {
    without_interrupts(|| S.get().tasks.iter().any(|t| t.id == id && t.state != State::Dead))
}

fn load_cr3(want: u64) {
    if LOADED_CR3.load(Ordering::Relaxed) != want {
        unsafe { core::arch::asm!("mov cr3, {}", in(reg) want) };
        LOADED_CR3.store(want, Ordering::Relaxed);
    }
}

/// Give the current task its own address space (0 = back to the kernel's).
pub fn set_cr3(cr3: u64) {
    without_interrupts(|| {
        let s = S.get();
        let c = s.cur;
        if let Some(t) = s.tasks.iter_mut().find(|t| t.id == c) {
            t.cr3 = cr3;
        }
        load_cr3(if cr3 == 0 { boot_cr3() } else { cr3 });
    })
}

pub fn exit() -> ! {
    without_interrupts(|| set_state(State::Dead));
    loop {
        arch::wait_irq();
    }
}

fn set_state(st: State) {
    let s = S.get();
    let c = s.cur;
    if let Some(t) = s.tasks.iter_mut().find(|t| t.id == c) {
        t.state = st;
    }
}

pub fn sleep_ms(ms: u64) {
    let wake = ticks() + (ms * HZ).div_ceil(1000).max(1);
    without_interrupts(|| set_state(State::Sleeping(wake)));
    while ticks() < wake {
        arch::wait_irq();
    }
    without_interrupts(|| set_state(State::Running));
}

pub fn kill(id: u32) -> bool {
    without_interrupts(|| {
        let s = S.get();
        if id == 0 || id == s.cur {
            return false;
        }
        match s.tasks.iter_mut().find(|t| t.id == id && t.state != State::Dead) {
            Some(t) => {
                t.state = State::Dead;
                true
            }
            None => false,
        }
    })
}

pub fn list() -> Vec<(u32, String, State, u64)> {
    without_interrupts(|| {
        S.get().tasks.iter().filter(|t| t.state != State::Dead).map(|t| (t.id, t.name.clone(), t.state, t.cpu_ticks)).collect()
    })
}

/// Called from the timer interrupt (interrupts are disabled).
pub fn schedule(rsp: u64) -> u64 {
    let s = S.get();
    if !s.on {
        return rsp;
    }
    let now = ticks();
    let cur = s.cur;
    if let Some(t) = s.tasks.iter_mut().find(|t| t.id == cur) {
        t.rsp = rsp;
        // The flag describes the context that was just interrupted; consume it so it cannot
        // leak into whichever task we switch to.
        if crate::arch::HALTED.swap(false, Ordering::Relaxed) {
            IDLE_TICKS.fetch_add(1, Ordering::Relaxed);
        } else {
            t.cpu_ticks += 1;
        }
        if t.state == State::Running {
            t.state = State::Ready;
        }
    }
    // Free finished tasks (never the one whose stack we are still standing on).
    s.tasks.retain(|t| t.state != State::Dead || t.id == cur);
    let n = s.tasks.len();
    let ci = s.tasks.iter().position(|t| t.id == cur).unwrap_or(0);
    let mut next = ci;
    for k in 1..=n {
        let i = (ci + k) % n;
        let ok = match s.tasks[i].state {
            State::Ready => true,
            State::Sleeping(w) => w <= now,
            _ => false,
        };
        if ok {
            next = i;
            break;
        }
    }
    if matches!(s.tasks[next].state, State::Ready | State::Sleeping(_)) {
        s.tasks[next].state = State::Running;
    }
    s.cur = s.tasks[next].id;
    let t = &s.tasks[next];
    crate::gdt::set_rsp0(t.kstack_top);
    load_cr3(if t.cr3 == 0 { boot_cr3() } else { t.cr3 });
    t.rsp
}
