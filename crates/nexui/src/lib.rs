//! # nexui — Aurora window manager core
//! Pure logic, no drawing and no hardware: feed it mouse events and it tells you
//! what was hit and keeps window geometry/z-order/focus consistent.
#![no_std]
extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use nexgfx::Rect;

pub const TITLE_H: i32 = 30;
pub const BORDER: i32 = 1;
pub const GRIP: i32 = 12;
pub const TASKBAR_H: i32 = 44;
const BTN: i32 = 22;

#[derive(Clone, Debug)]
pub struct Win {
    pub id: u32,
    pub title: String,
    pub rect: Rect,
    pub min_w: i32,
    pub min_h: i32,
    pub resizable: bool,
    pub minimized: bool,
    pub maximized: bool,
    restore: Rect,
}

impl Win {
    pub fn client(&self) -> Rect {
        Rect::new(self.rect.x + BORDER, self.rect.y + TITLE_H, self.rect.w - 2 * BORDER, self.rect.h - TITLE_H - BORDER)
    }
    pub fn title_bar(&self) -> Rect {
        Rect::new(self.rect.x, self.rect.y, self.rect.w, TITLE_H)
    }
    fn btn(&self, n: i32) -> Rect {
        Rect::new(self.rect.x + self.rect.w - (n + 1) * (BTN + 6) - 2, self.rect.y + (TITLE_H - BTN) / 2, BTN, BTN)
    }
    pub fn close_btn(&self) -> Rect {
        self.btn(0)
    }
    pub fn max_btn(&self) -> Rect {
        self.btn(1)
    }
    pub fn min_btn(&self) -> Rect {
        self.btn(2)
    }
    fn grip(&self) -> Rect {
        Rect::new(self.rect.x + self.rect.w - GRIP, self.rect.y + self.rect.h - GRIP, GRIP, GRIP)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Desktop,
    Taskbar,
    Title(u32),
    Close(u32),
    Minimize(u32),
    Maximize(u32),
    Resize(u32),
    /// Window id and position relative to the client area.
    Client(u32, i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    Move { id: u32, dx: i32, dy: i32 },
    Resize { id: u32, ox: i32, oy: i32 },
    Client(u32),
}

pub struct Wm {
    /// Back-to-front: the last window is on top.
    pub wins: Vec<Win>,
    pub focus: Option<u32>,
    pub screen_w: i32,
    pub screen_h: i32,
    next_id: u32,
    drag: Drag,
}

impl Wm {
    pub fn new(screen_w: i32, screen_h: i32) -> Wm {
        Wm { wins: Vec::new(), focus: None, screen_w, screen_h, next_id: 1, drag: Drag::None }
    }
    pub fn work_area(&self) -> Rect {
        Rect::new(0, 0, self.screen_w, self.screen_h - TASKBAR_H)
    }

    /// Open a window with a *client* size of `cw` x `ch`; cascades the position.
    pub fn open(&mut self, title: &str, cw: i32, ch: i32, resizable: bool) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let (w, h) = (cw + 2 * BORDER, ch + TITLE_H + BORDER);
        let n = (self.wins.len() as i32) % 8;
        let wa = self.work_area();
        let x = (60 + n * 34).min((wa.w - w).max(0));
        let y = (40 + n * 30).min((wa.h - h).max(0));
        let rect = Rect::new(x, y, w, h);
        self.wins.push(Win { id, title: title.into(), rect, min_w: 220, min_h: TITLE_H + 80, resizable, minimized: false, maximized: false, restore: rect });
        self.focus = Some(id);
        id
    }

    pub fn get(&self, id: u32) -> Option<&Win> {
        self.wins.iter().find(|w| w.id == id)
    }
    fn get_mut(&mut self, id: u32) -> Option<&mut Win> {
        self.wins.iter_mut().find(|w| w.id == id)
    }

    pub fn close(&mut self, id: u32) {
        self.wins.retain(|w| w.id != id);
        if self.focus == Some(id) {
            self.focus = self.wins.iter().rev().find(|w| !w.minimized).map(|w| w.id);
        }
        self.drag = Drag::None;
    }

    pub fn raise(&mut self, id: u32) {
        if let Some(i) = self.wins.iter().position(|w| w.id == id) {
            let w = self.wins.remove(i);
            self.wins.push(w);
            self.focus = Some(id);
        }
    }

    pub fn minimize(&mut self, id: u32) {
        if let Some(w) = self.get_mut(id) {
            w.minimized = true;
        }
        if self.focus == Some(id) {
            self.focus = self.wins.iter().rev().find(|w| !w.minimized).map(|w| w.id);
        }
    }
    pub fn restore(&mut self, id: u32) {
        if let Some(w) = self.get_mut(id) {
            w.minimized = false;
        }
        self.raise(id);
    }
    /// Taskbar button behaviour: minimised -> restore; focused -> minimise; otherwise raise.
    pub fn taskbar_click(&mut self, id: u32) {
        match self.get(id) {
            Some(w) if w.minimized => self.restore(id),
            Some(_) if self.focus == Some(id) => self.minimize(id),
            Some(_) => self.raise(id),
            None => {}
        }
    }

    pub fn toggle_max(&mut self, id: u32) {
        let wa = self.work_area();
        if let Some(w) = self.get_mut(id) {
            if w.maximized {
                w.rect = w.restore;
                w.maximized = false;
            } else if w.resizable {
                w.restore = w.rect;
                w.rect = wa;
                w.maximized = true;
            }
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Hit {
        if y >= self.screen_h - TASKBAR_H {
            return Hit::Taskbar;
        }
        for w in self.wins.iter().rev().filter(|w| !w.minimized) {
            if !w.rect.contains(x, y) {
                continue;
            }
            if w.close_btn().contains(x, y) && y < w.rect.y + TITLE_H {
                return Hit::Close(w.id);
            }
            if w.resizable && w.max_btn().contains(x, y) && y < w.rect.y + TITLE_H {
                return Hit::Maximize(w.id);
            }
            if w.min_btn().contains(x, y) && y < w.rect.y + TITLE_H {
                return Hit::Minimize(w.id);
            }
            if y < w.rect.y + TITLE_H {
                return Hit::Title(w.id);
            }
            if w.resizable && !w.maximized && w.grip().contains(x, y) {
                return Hit::Resize(w.id);
            }
            let c = w.client();
            return Hit::Client(w.id, x - c.x, y - c.y);
        }
        Hit::Desktop
    }

    /// Left button pressed at (x,y). Applies focus/raise and starts drags. Returns what was hit.
    pub fn mouse_down(&mut self, x: i32, y: i32) -> Hit {
        let hit = self.hit_test(x, y);
        match hit {
            Hit::Title(id) => {
                self.raise(id);
                let w = self.get(id).unwrap();
                if !w.maximized {
                    self.drag = Drag::Move { id, dx: x - w.rect.x, dy: y - w.rect.y };
                }
            }
            Hit::Resize(id) => {
                self.raise(id);
                let w = self.get(id).unwrap();
                self.drag = Drag::Resize { id, ox: w.rect.x + w.rect.w - x, oy: w.rect.y + w.rect.h - y };
            }
            Hit::Client(id, _, _) => {
                self.raise(id);
                self.drag = Drag::Client(id);
            }
            Hit::Close(id) | Hit::Minimize(id) | Hit::Maximize(id) => self.raise(id),
            Hit::Desktop => self.focus = None,
            Hit::Taskbar => {}
        }
        hit
    }

    /// Mouse moved. Returns true if window geometry changed.
    pub fn mouse_move(&mut self, x: i32, y: i32) -> bool {
        let wa = self.work_area();
        match self.drag {
            Drag::Move { id, dx, dy } => {
                if let Some(w) = self.get_mut(id) {
                    w.rect.x = (x - dx).clamp(-(w.rect.w - 80), wa.w - 80);
                    w.rect.y = (y - dy).clamp(0, wa.h - TITLE_H);
                }
                true
            }
            Drag::Resize { id, ox, oy } => {
                if let Some(w) = self.get_mut(id) {
                    w.rect.w = (x + ox - w.rect.x).max(w.min_w);
                    w.rect.h = (y + oy - w.rect.y).max(w.min_h);
                }
                true
            }
            _ => false,
        }
    }

    /// Button released. Returns the window that was receiving a client drag, if any.
    pub fn mouse_up(&mut self) -> Option<u32> {
        let d = core::mem::replace(&mut self.drag, Drag::None);
        match d {
            Drag::Client(id) => Some(id),
            _ => None,
        }
    }
    /// Window currently capturing the mouse (so move/up events go to it even outside its bounds).
    pub fn capture(&self) -> Option<u32> {
        match self.drag {
            Drag::Client(id) => Some(id),
            _ => None,
        }
    }
    pub fn is_dragging(&self) -> bool {
        matches!(self.drag, Drag::Move { .. } | Drag::Resize { .. })
    }
    pub fn client_origin(&self, id: u32) -> Option<(i32, i32)> {
        self.get(id).map(|w| (w.client().x, w.client().y))
    }
}
