//! Aurora — the NexBitra desktop: compositor, window decorations, taskbar, start menu.
mod apps;
mod term;

use crate::gfx::{self, Display};
use crate::{arch, input, net, sched};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use nexgfx::{blend, Font, Rect, Surface};
use nexui::{Hit, Wm, TASKBAR_H, TITLE_H};

pub mod theme {
    pub const PANEL: u32 = 0x232633;
    pub const PANEL2: u32 = 0x2F3346;
    pub const BORDER: u32 = 0x3A3F55;
    pub const TEXT: u32 = 0xE6E8F0;
    pub const DIM: u32 = 0x9AA0B5;
    pub const ACCENT: u32 = 0x6C8CFF;
}
use theme::*;

#[derive(Clone, Copy)]
pub struct KeyEv {
    pub ch: u8,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}
#[derive(Clone, Copy)]
pub enum MouseEv {
    Down { x: i32, y: i32, btn: u8 },
    Up { x: i32, y: i32, btn: u8 },
    Move { x: i32, y: i32, buttons: u8 },
    Wheel { x: i32, y: i32, dy: i32 },
}
pub enum Launch {
    Terminal(Option<String>),
    Files,
    Editor(Option<String>),
    Paint(Option<String>),
    Monitor,
    About,
}
#[derive(Default)]
pub struct Ctx {
    pub launch: Vec<Launch>,
}

pub trait App {
    fn title(&self) -> String;
    fn size(&self) -> (i32, i32);
    fn resizable(&self) -> bool {
        true
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, focused: bool);
    fn key(&mut self, _k: &KeyEv, _ctx: &mut Ctx) {}
    fn mouse(&mut self, _ev: MouseEv, _ctx: &mut Ctx) {}
    /// Called ~every 15 ms; return true to request a repaint.
    fn tick(&mut self, _now: u64) -> bool {
        false
    }
    fn closed(&mut self) {}
}

struct Entry {
    id: u32,
    app: Box<dyn App>,
    surf: Surface,
    dirty: bool,
}

const MENU: [(&str, i32); 8] = [("Terminal", 0), ("Files", 1), ("Text Editor", 2), ("Paint", 3), ("System Monitor", 4), ("About NexBitra", 5), ("Restart", 6), ("Shut down", 7)];
const MENU_W: i32 = 230;
const MENU_ITEM_H: i32 = 34;

struct Desktop {
    display: Display,
    wm: Wm,
    entries: Vec<Entry>,
    wallpaper: Surface,
    scene: Surface,
    frame: Surface,
    font: Font<'static>,
    mx: i32,
    my: i32,
    buttons: u8,
    menu: bool,
    scene_dirty: bool,
    cursor_dirty: bool,
    /// Region of `scene` that changed since the last present.
    damage: Option<Rect>,
    /// Scene area that must be recomposed (window moved/resized, content changed).
    pending: Option<Rect>,
    cursor_old: (i32, i32),
    last_tick: u64,
    clock: String,
    last_clock: u64,
    frames_drawn: u64,
}

fn make_wallpaper(w: i32, h: i32, f: &Font) -> Surface {
    let mut s = Surface::new(w, h, 0);
    s.gradient_v(Rect::new(0, 0, w, h), 0x0E1330, 0x2A1450);
    // soft glows
    for (cx, cy, r, c, a) in [(w * 3 / 4, h / 4, 420, 0x4F6BFF, 16u8), (w / 5, h * 4 / 5, 380, 0xB44CFF, 14), (w / 2, h / 2, 300, 0x20D5C5, 8)] {
        let mut rad = r;
        while rad > 20 {
            s.blend_rounded(Rect::new(cx - rad, cy - rad, rad * 2, rad * 2), rad, c, a / 3 + 1);
            rad -= 26;
        }
    }
    // subtle dot grid
    for y in (0..h).step_by(40) {
        for x in (0..w).step_by(40) {
            s.blend_px(x, y, 0xFFFFFF, 26);
        }
    }
    // large, subtle watermark: drawn dim so it never competes with windows
    s.text(f, 44, h - TASKBAR_H - 118, "NexBitra", 0x3B3F78, 6);
    s.text(f, 48, h - TASKBAR_H - 44, "Rust + Assembly  -  Nex language  -  capability security", 0x6A72A8, 1);
    s
}

const CURSOR: [&str; 19] = [
    "#...........",
    "##..........",
    "#O#.........",
    "#OO#........",
    "#OOO#.......",
    "#OOOO#......",
    "#OOOOO#.....",
    "#OOOOOO#....",
    "#OOOOOOO#...",
    "#OOOOOOOO#..",
    "#OOOOO#####.",
    "#OO#OO#.....",
    "#O#.#OO#....",
    "##..#OO#....",
    "#....#OO#...",
    ".....#OO#...",
    "......#OO#..",
    "......#OO#..",
    ".......##...",
];

impl Desktop {
    fn launch(&mut self, l: Launch) {
        let app: Box<dyn App> = match l {
            Launch::Terminal(cmd) => Box::new(term::Terminal::new(cmd)),
            Launch::Files => Box::new(apps::Files::new()),
            Launch::Editor(n) => Box::new(apps::Editor::new(n)),
            Launch::Paint(n) => Box::new(apps::Paint::new(n)),
            Launch::Monitor => Box::new(apps::Monitor::new()),
            Launch::About => Box::new(apps::About),
        };
        let (w, h) = app.size();
        let id = self.wm.open(&app.title(), w, h, app.resizable());
        self.entries.push(Entry { id, app, surf: Surface::new(w, h, PANEL), dirty: true });
        self.scene_dirty = true;
    }

    fn close_window(&mut self, id: u32) {
        if let Some(i) = self.entries.iter().position(|e| e.id == id) {
            let mut e = self.entries.remove(i);
            e.app.closed();
        }
        self.wm.close(id);
        self.scene_dirty = true;
    }

    fn entry(&mut self, id: u32) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    fn dispatch_ctx(&mut self, ctx: Ctx) {
        for l in ctx.launch {
            self.launch(l);
        }
    }

    // ------------------------------------------------------------- input

    fn on_key(&mut self, ch: u8, ctrl: bool, shift: bool, alt: bool) {
        if alt && ch == b'\t' {
            // Alt+Tab: raise the bottom-most visible window
            if let Some(id) = self.wm.wins.iter().find(|w| !w.minimized).map(|w| w.id) {
                self.wm.raise(id);
                self.scene_dirty = true;
            }
            return;
        }
        if ctrl && alt && matches!(ch, b't' | b'T') {
            self.launch(Launch::Terminal(None));
            return;
        }
        let Some(f) = self.wm.focus else { return };
        let mut ctx = Ctx::default();
        if let Some(e) = self.entry(f) {
            e.app.key(&KeyEv { ch, ctrl, shift, alt }, &mut ctx);
            e.dirty = true;
        }
        self.dispatch_ctx(ctx);
    }

    fn taskbar_click(&mut self, x: i32) {
        if (8..118).contains(&x) {
            self.menu = !self.menu;
            self.scene_dirty = true;
            return;
        }
        self.menu = false;
        let mut bx = 130;
        let ids: Vec<u32> = self.wm.wins.iter().map(|w| w.id).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        for id in sorted {
            if x >= bx && x < bx + 168 {
                self.wm.taskbar_click(id);
                break;
            }
            bx += 174;
        }
        self.scene_dirty = true;
    }

    fn menu_rect(&self) -> Rect {
        let h = MENU.len() as i32 * MENU_ITEM_H + 16;
        Rect::new(8, self.wm.screen_h - TASKBAR_H - h - 6, MENU_W, h)
    }

    fn menu_click(&mut self, x: i32, y: i32) -> bool {
        let r = self.menu_rect();
        self.menu = false;
        self.scene_dirty = true;
        if !r.contains(x, y) {
            return false;
        }
        let idx = (y - r.y - 8) / MENU_ITEM_H;
        match MENU.get(idx as usize).map(|m| m.1) {
            Some(0) => self.launch(Launch::Terminal(None)),
            Some(1) => self.launch(Launch::Files),
            Some(2) => self.launch(Launch::Editor(None)),
            Some(3) => self.launch(Launch::Paint(None)),
            Some(4) => self.launch(Launch::Monitor),
            Some(5) => self.launch(Launch::About),
            Some(6) => arch::reboot(),
            Some(7) => arch::poweroff(),
            _ => {}
        }
        true
    }

    fn local(&self, id: u32, x: i32, y: i32) -> (i32, i32) {
        let (ox, oy) = self.wm.client_origin(id).unwrap_or((0, 0));
        (x - ox, y - oy)
    }

    fn send_mouse(&mut self, id: u32, ev: MouseEv) {
        let mut ctx = Ctx::default();
        if let Some(e) = self.entry(id) {
            e.app.mouse(ev, &mut ctx);
            e.dirty = true;
        }
        self.dispatch_ctx(ctx);
    }

    fn on_mouse(&mut self, x: i32, y: i32, buttons: u8, wheel: i8) {
        let prev = self.buttons;
        let moved = (x, y) != (self.mx, self.my);
        (self.mx, self.my, self.buttons) = (x, y, buttons);
        self.cursor_dirty = true;

        if wheel != 0 {
            if let Hit::Client(id, lx, ly) = self.wm.hit_test(x, y) {
                self.send_mouse(id, MouseEv::Wheel { x: lx, y: ly, dy: -(wheel as i32) });
            }
        }
        let (l_now, l_prev) = (buttons & 1 != 0, prev & 1 != 0);
        if l_now && !l_prev {
            if self.menu && self.menu_click(x, y) {
                return;
            }
            self.menu = false;
            match self.wm.mouse_down(x, y) {
                Hit::Close(id) => self.close_window(id),
                Hit::Maximize(id) => self.wm.toggle_max(id),
                Hit::Minimize(id) => self.wm.minimize(id),
                Hit::Taskbar => self.taskbar_click(x),
                Hit::Client(id, lx, ly) => self.send_mouse(id, MouseEv::Down { x: lx, y: ly, btn: 1 }),
                _ => {}
            }
            self.scene_dirty = true;
        } else if !l_now && l_prev {
            if let Some(id) = self.wm.mouse_up() {
                let (lx, ly) = self.local(id, x, y);
                self.send_mouse(id, MouseEv::Up { x: lx, y: ly, btn: 1 });
            }
            self.scene_dirty = true;
        } else if moved {
            if self.wm.is_dragging() {
                // Only the area covered by the window before and after the move needs redrawing.
                let rect_of = |wm: &Wm| wm.focus.and_then(|f| wm.get(f)).map(|w| w.rect.inset(-24));
                let before = rect_of(&self.wm);
                self.wm.mouse_move(x, y);
                if let (Some(a), Some(b)) = (before, rect_of(&self.wm)) {
                    let r = a.union(&b);
                    self.pending = Some(self.pending.map_or(r, |p| p.union(&r)));
                } else {
                    self.scene_dirty = true;
                }
            } else if let Some(id) = self.wm.capture() {
                let (lx, ly) = self.local(id, x, y);
                self.send_mouse(id, MouseEv::Move { x: lx, y: ly, buttons });
            } else if let Hit::Client(id, lx, ly) = self.wm.hit_test(x, y) {
                self.send_mouse(id, MouseEv::Move { x: lx, y: ly, buttons });
            }
            if self.menu {
                self.scene_dirty = true;
            }
        }
    }

    // ----------------------------------------------------------- drawing

    fn draw_window(&mut self, idx: usize) {
        let w = self.wm.wins[idx].clone();
        let focused = self.wm.focus == Some(w.id);
        let s = &mut self.scene;
        s.shadow(w.rect, 14, 6, if focused { 120 } else { 70 });
        s.fill_rounded(w.rect, 9, if focused { 0x4A5176 } else { 0x343850 });
        s.fill_rounded(w.rect.inset(1), 8, PANEL);
        // title bar
        let old = s.set_clip(w.title_bar());
        s.fill_rounded(w.rect.inset(1), 8, if focused { 0x333957 } else { 0x272A3C });
        s.set_clip(old);
        if focused {
            s.fill_rect(Rect::new(w.rect.x + 1, w.rect.y + TITLE_H - 1, w.rect.w - 2, 1), ACCENT);
        }
        s.fill_circle(w.rect.x + 18, w.rect.y + TITLE_H / 2, 5, if focused { ACCENT } else { 0x5A6078 });
        let max_chars = ((w.rect.w - 160) / 8).max(4) as usize;
        let title: String = w.title.chars().take(max_chars).collect();
        s.text(&self.font, w.rect.x + 32, w.rect.y + (TITLE_H - 16) / 2, &title, if focused { TEXT } else { DIM }, 1);
        let dot = |s: &mut Surface, r: Rect, c: u32, glyph: &str, f: &Font| {
            s.fill_circle(r.x + r.w / 2, r.y + r.h / 2, 9, c);
            s.text(f, r.x + r.w / 2 - glyph.len() as i32 * 4, r.y + 3, glyph, 0x1B1D26, 1);
        };
        dot(s, w.close_btn(), 0xFF5F57, "x", &self.font);
        if w.resizable {
            dot(s, w.max_btn(), 0x28C840, if w.maximized { "-" } else { "+" }, &self.font);
        }
        dot(s, w.min_btn(), 0xFEBC2E, "_", &self.font);
        // content
        let c = w.client();
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == w.id) {
            if e.surf.w != c.w || e.surf.h != c.h {
                e.surf = Surface::new(c.w, c.h, PANEL);
                e.dirty = true;
            }
            if e.dirty {
                e.app.paint(&mut e.surf, &self.font, focused);
                e.dirty = false;
            }
            let old = s.set_clip(c);
            s.blit(&e.surf, c.x, c.y);
            s.set_clip(old);
        }
    }

    fn draw_taskbar(&mut self) {
        let (sw, sh) = (self.wm.screen_w, self.wm.screen_h);
        let bar = Rect::new(0, sh - TASKBAR_H, sw, TASKBAR_H);
        let s = &mut self.scene;
        s.blend_rect(bar, 0x0B0D16, 225);
        s.fill_rect(Rect::new(0, bar.y, sw, 1), 0x3A3F55);
        let start = Rect::new(8, bar.y + 6, 110, 32);
        s.fill_rounded(start, 8, if self.menu { 0x8FA8FF } else { ACCENT });
        s.fill_circle(start.x + 20, start.y + 16, 8, 0x0B0D16);
        s.fill_circle(start.x + 20, start.y + 16, 4, if self.menu { 0x8FA8FF } else { ACCENT });
        s.text(&self.font, start.x + 36, start.y + 8, "NexBitra", 0x0B0D16, 1);
        let mut bx = 130;
        let mut ids: Vec<(u32, String, bool, bool)> = self.wm.wins.iter().map(|w| (w.id, w.title.clone(), w.minimized, self.wm.focus == Some(w.id))).collect();
        ids.sort_by_key(|i| i.0);
        for (_, title, min, foc) in ids {
            let r = Rect::new(bx, bar.y + 6, 168, 32);
            s.fill_rounded(r, 7, if foc { 0x3A4170 } else { 0x1B1E2E });
            if foc {
                s.fill_rect(Rect::new(r.x + 12, r.y + r.h - 3, r.w - 24, 2), ACCENT);
            }
            let t: String = title.chars().take(18).collect();
            s.text(&self.font, r.x + 12, r.y + 8, &t, if min { 0x6C728A } else { TEXT }, 1);
            bx += 174;
        }
        // tray: network + clock
        let net_ok = net::configured();
        let ip = net::with(|st, _, _| format!("{}", st.cfg.ip)).unwrap_or_else(|| "no net".to_string());
        let tray_w = 8 * (ip.len() as i32 + 8 + 5) + 56;
        let tx = sw - tray_w;
        s.fill_circle(tx + 8, bar.y + 22, 5, if net_ok { 0x4ADE80 } else { 0xF87171 });
        s.text(&self.font, tx + 22, bar.y + 14, &ip, DIM, 1);
        s.text(&self.font, sw - 70, bar.y + 14, &self.clock, TEXT, 1);
    }

    fn draw_menu(&mut self) {
        let r = self.menu_rect();
        let s = &mut self.scene;
        s.shadow(r, 12, 4, 130);
        s.fill_rounded(r, 10, 0x3A3F55);
        s.fill_rounded(r.inset(1), 9, 0x1B1E2E);
        for (i, (label, id)) in MENU.iter().enumerate() {
            let y = r.y + 8 + i as i32 * MENU_ITEM_H;
            let row = Rect::new(r.x + 6, y, r.w - 12, MENU_ITEM_H - 2);
            if row.contains(self.mx, self.my) {
                s.fill_rounded(row, 6, 0x35406B);
            }
            let color = match id {
                6 => 0xFBBF24,
                7 => 0xF87171,
                _ => ACCENT,
            };
            if *id == 6 {
                s.fill_rect(Rect::new(r.x + 10, y - 3, r.w - 20, 1), BORDER);
            }
            s.fill_rounded(Rect::new(row.x + 8, row.y + 9, 12, 12), 3, color);
            s.text(&self.font, row.x + 30, row.y + 8, label, TEXT, 1);
        }
    }

    /// Redraw `region` of the scene by painting everything that intersects it, back to front.
    /// All primitives clip to the region, so cost is proportional to its area.
    fn compose(&mut self, region: Rect) {
        let Some(region) = region.intersect(&Rect::new(0, 0, self.wm.screen_w, self.wm.screen_h)) else { return };
        self.scene.set_clip(region);
        let wp = core::mem::replace(&mut self.wallpaper, Surface::new(1, 1, 0));
        self.scene.blit_part(&wp, region, region.x, region.y);
        self.wallpaper = wp;
        for i in 0..self.wm.wins.len() {
            let w = &self.wm.wins[i];
            // shadows extend ~20 px beyond the window
            if !w.minimized && w.rect.inset(-22).intersect(&region).is_some() {
                self.draw_window(i);
            }
        }
        if region.y + region.h > self.wm.screen_h - TASKBAR_H {
            self.draw_taskbar();
        }
        if self.menu {
            self.draw_menu();
        }
        self.scene.reset_clip();
        self.add_damage(region);
    }

    fn add_damage(&mut self, r: Rect) {
        self.damage = Some(self.damage.map_or(r, |d| d.union(&r)));
    }

    fn present(&mut self) {
        let full = Rect::new(0, 0, self.wm.screen_w, self.wm.screen_h);
        let cur = |p: (i32, i32)| Rect::new(p.0, p.1, 13, 20);
        let mut r = cur((self.mx, self.my)).union(&cur(self.cursor_old));
        if let Some(d) = self.damage.take() {
            r = r.union(&d);
        }
        let Some(r) = r.intersect(&full) else { return };
        self.frame.blit_part(&self.scene, r, r.x, r.y);
        let (mx, my) = (self.mx, self.my);
        for (j, row) in CURSOR.iter().enumerate() {
            for (i, ch) in row.bytes().enumerate() {
                match ch {
                    b'#' => self.frame.set(mx + i as i32, my + j as i32, 0x000000),
                    b'O' => self.frame.set(mx + i as i32, my + j as i32, 0xFFFFFF),
                    _ => {}
                }
            }
        }
        self.display.present_rect(&self.frame, r);
        self.cursor_old = (mx, my);
        self.cursor_dirty = false;
        self.frames_drawn += 1;
    }
}

pub fn available() -> bool {
    crate::gfx::font_ok()
}

/// Switch to graphics mode and run the desktop (never returns).
pub fn run(w: i32, h: i32) -> ! {
    let Some(display) = Display::init(w, h) else {
        crate::println!("[aurora] no supported display (needs Bochs VBE / QEMU std VGA)");
        sched::exit();
    };
    let font = gfx::font();
    input::init_mouse(w, h);
    input::GUI_ACTIVE.store(true, core::sync::atomic::Ordering::Relaxed);
    let mut d = Desktop {
        display,
        wm: Wm::new(w, h),
        entries: Vec::new(),
        wallpaper: make_wallpaper(w, h, &font),
        scene: Surface::new(w, h, 0),
        frame: Surface::new(w, h, 0),
        font,
        mx: w / 2,
        my: h / 2,
        buttons: 0,
        menu: false,
        scene_dirty: true,
        cursor_dirty: true,
        damage: None,
        pending: None,
        cursor_old: (w / 2, h / 2),
        last_tick: 0,
        clock: String::new(),
        last_clock: 0,
        frames_drawn: 0,
    };
    d.launch(Launch::About);
    d.launch(Launch::Terminal(None));
    d.wm.minimize(1);
    loop {
        input::poll();
        while let Some(ev) = input::pop() {
            match ev {
                input::Ev::Key { ch, down: true, ctrl, shift, alt } => d.on_key(ch, ctrl, shift, alt),
                input::Ev::Mouse { x, y, buttons, wheel } => d.on_mouse(x, y, buttons, wheel),
                _ => {}
            }
        }
        let now = sched::uptime_ms();
        if now.saturating_sub(d.last_tick) >= 15 {
            d.last_tick = now;
            let mut ctx = Ctx::default();
            for e in d.entries.iter() {
                let t = e.app.title();
                if let Some(w) = d.wm.wins.iter_mut().find(|w| w.id == e.id) {
                    if w.title != t {
                        w.title = t;
                        d.scene_dirty = true;
                    }
                }
            }
            for e in d.entries.iter_mut() {
                if e.app.tick(now) {
                    e.dirty = true;
                }
            }
            d.dispatch_ctx(core::mem::take(&mut ctx));
            if now.saturating_sub(d.last_clock) >= 1000 {
                d.last_clock = now;
                let (_, _, _, hh, mm, _) = arch::rtc();
                let c = format!("{:02}:{:02}", hh, mm);
                if c != d.clock {
                    d.clock = c;
                    d.scene_dirty = true;
                }
            }
        }
        let full = Rect::new(0, 0, d.wm.screen_w, d.wm.screen_h);
        if d.scene_dirty {
            let t0 = sched::uptime_ms();
            d.compose(full);
            d.scene_dirty = false;
            let t1 = sched::uptime_ms();
            d.present();
            let t2 = sched::uptime_ms();
            if t2 - t0 > 60 {
                crate::println!("[aurora] full frame: compose {} ms, present {} ms", t1 - t0, t2 - t1);
            }
        } else {
            // Content-only changes: repaint just the affected window areas (correct under overlap).
            let mut region: Option<Rect> = None;
            for e in d.entries.iter().filter(|e| e.dirty) {
                if let Some(w) = d.wm.get(e.id) {
                    if !w.minimized {
                        let c = w.client();
                        region = Some(region.map_or(c, |r| r.union(&c)));
                    }
                }
            }
            for e in d.entries.iter_mut().filter(|e| e.dirty && d.wm.get(e.id).is_some_and(|w| w.minimized)) {
                e.dirty = false;
            }
            if let Some(p) = d.pending.take() {
                region = Some(region.map_or(p, |r| r.union(&p)));
            }
            if let Some(r) = region {
                let t0 = sched::uptime_ms();
                d.compose(r);
                let dt = sched::uptime_ms() - t0;
                if dt > 60 {
                    crate::println!("[aurora] partial frame {}x{}: compose {} ms", r.w, r.h, dt);
                }
            }
            if d.cursor_dirty || d.damage.is_some() {
                d.present();
            } else {
                sched::sleep_ms(2);
            }
        }
        let _ = blend;
    }
}
