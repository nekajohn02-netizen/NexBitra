//! Desktop applications: Files, Text Editor, Paint, System Monitor, About.
use super::{theme::*, App, Ctx, KeyEv, Launch, MouseEv};
use crate::{fs, heap, input::*, net, pmm, sched};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use nexgfx::{blend, Font, Rect, Surface};

fn button(s: &mut Surface, f: &Font, r: Rect, label: &str, hot: bool) {
    s.fill_rounded(r, 5, if hot { ACCENT } else { PANEL2 });
    let tx = r.x + (r.w - label.len() as i32 * 8) / 2;
    s.text(f, tx, r.y + (r.h - 16) / 2, label, if hot { 0x0B0D14 } else { TEXT }, 1);
}

// =============================================================== Files

pub struct Files {
    rows: Vec<(String, u64)>,
    sel: Option<usize>,
    scroll: usize,
    last_click: (usize, u64),
    msg: String,
    last_refresh: u64,
    confirm: bool,
    now: u64,
}

const ROW_H: i32 = 24;
const LIST_Y: i32 = 78;

impl Files {
    pub fn new() -> Files {
        let mut f = Files { rows: Vec::new(), sel: None, scroll: 0, last_click: (usize::MAX, 0), msg: String::new(), last_refresh: 0, confirm: false, now: 0 };
        f.refresh();
        f
    }
    fn refresh(&mut self) {
        self.rows = fs::with(|f| f.list().into_iter().map(|i| (i.name, i.size)).collect()).unwrap_or_default();
        if let Some(i) = self.sel {
            if i >= self.rows.len() {
                self.sel = None;
            }
        }
    }
    fn open_selected(&mut self, ctx: &mut Ctx) {
        let Some(i) = self.sel else { return };
        let name = self.rows[i].0.clone();
        let ext = name.rsplit('.').next().unwrap_or("");
        ctx.launch.push(match ext {
            "nex" => Launch::Terminal(Some(alloc::format!("pkg run {}", name))),
            "nxi" => Launch::Paint(Some(name)),
            _ => Launch::Editor(Some(name)),
        });
    }
    fn btn(i: i32) -> Rect {
        Rect::new(10 + i * 92, 8, 84, 28)
    }
}

impl App for Files {
    fn title(&self) -> String {
        String::from("Files")
    }
    fn size(&self) -> (i32, i32) {
        (600, 440)
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, _focused: bool) {
        s.clear(PANEL);
        s.fill_rect(Rect::new(0, 0, s.w, 44), 0x2A2D3D);
        for (i, l) in ["Open", "New", "Delete", "Refresh"].iter().enumerate() {
            button(s, f, Self::btn(i as i32), if i == 2 && self.confirm { "Sure?" } else { l }, i == 2 && self.confirm);
        }
        s.text(f, 12, 54, "Name", DIM, 1);
        s.text(f, s.w - 200, 54, "Size", DIM, 1);
        s.text(f, s.w - 100, 54, "Type", DIM, 1);
        s.fill_rect(Rect::new(8, 72, s.w - 16, 1), BORDER);
        let visible = ((s.h - LIST_Y - 30) / ROW_H).max(1) as usize;
        for (n, (name, size)) in self.rows.iter().enumerate().skip(self.scroll).take(visible) {
            let y = LIST_Y + (n - self.scroll) as i32 * ROW_H;
            if Some(n) == self.sel {
                s.fill_rounded(Rect::new(6, y, s.w - 12, ROW_H - 2), 4, 0x35406B);
            }
            let ext = name.rsplit('.').next().unwrap_or("");
            let (kind, color) = match ext {
                "nex" => ("package", 0xC084FC),
                "nx" => ("script", 0x5EEAD4),
                "nxi" => ("image", 0xFBBF24),
                "txt" | "md" | "toml" => ("text", 0x7AA2FF),
                _ => ("file", DIM),
            };
            s.fill_rounded(Rect::new(14, y + 5, 12, 12), 3, color);
            let shown: String = name.chars().take(((s.w - 260) / 8).max(8) as usize).collect();
            s.text(f, 34, y + 3, &shown, TEXT, 1);
            let sz = if *size >= 1024 * 1024 { format!("{:.1} MB", *size as f64 / 1048576.0) } else if *size >= 1024 { format!("{} KB", size / 1024) } else { format!("{} B", size) };
            s.text(f, s.w - 200, y + 3, &sz, DIM, 1);
            s.text(f, s.w - 100, y + 3, kind, color, 1);
        }
        if self.rows.is_empty() {
            let m = if fs::mounted() { "This disk is empty." } else { "No disk attached." };
            s.text(f, 16, LIST_Y + 8, m, DIM, 1);
        }
        s.fill_rect(Rect::new(0, s.h - 24, s.w, 24), 0x1E2030);
        let st = fs::describe();
        s.text(f, 10, s.h - 20, if self.msg.is_empty() { &st } else { &self.msg }, DIM, 1);
    }
    fn mouse(&mut self, ev: MouseEv, ctx: &mut Ctx) {
        match ev {
            MouseEv::Down { x, y, .. } => {
                self.confirm = self.confirm && Self::btn(2).contains(x, y);
                if y < 44 {
                    if Self::btn(0).contains(x, y) {
                        self.open_selected(ctx);
                    } else if Self::btn(1).contains(x, y) {
                        ctx.launch.push(Launch::Editor(None));
                    } else if Self::btn(2).contains(x, y) {
                        if let Some(i) = self.sel {
                            if self.confirm {
                                let name = self.rows[i].0.clone();
                                self.msg = match fs::with(|f| f.remove(&name)) {
                                    Some(Ok(())) => format!("deleted {}", name),
                                    _ => String::from("delete failed"),
                                };
                                self.confirm = false;
                                self.refresh();
                            } else {
                                self.confirm = true;
                            }
                        }
                    } else if Self::btn(3).contains(x, y) {
                        self.refresh();
                        self.msg = String::from("refreshed");
                    }
                } else if y >= LIST_Y {
                    let n = self.scroll + ((y - LIST_Y) / ROW_H) as usize;
                    if n < self.rows.len() {
                        if self.last_click.0 == n && self.now.saturating_sub(self.last_click.1) < 450 {
                            self.sel = Some(n);
                            self.open_selected(ctx);
                        }
                        self.sel = Some(n);
                        self.last_click = (n, self.now);
                    }
                }
            }
            MouseEv::Wheel { dy, .. } => {
                self.scroll = if dy > 0 { self.scroll.saturating_sub(2) } else { (self.scroll + 2).min(self.rows.len().saturating_sub(1)) };
            }
            _ => {}
        }
    }
    fn key(&mut self, k: &KeyEv, ctx: &mut Ctx) {
        match k.ch {
            K_F5 => self.refresh(),
            K_DOWN => self.sel = Some(self.sel.map_or(0, |i| (i + 1).min(self.rows.len().saturating_sub(1)))),
            K_UP => self.sel = Some(self.sel.map_or(0, |i| i.saturating_sub(1))),
            b'\n' => self.open_selected(ctx),
            _ => {}
        }
    }
    fn tick(&mut self, now: u64) -> bool {
        self.now = now;
        if now.saturating_sub(self.last_refresh) > 2000 {
            self.last_refresh = now;
            let before = self.rows.len();
            self.refresh();
            return before != self.rows.len();
        }
        false
    }
}

// =============================================================== Editor

pub struct Editor {
    lines: Vec<String>,
    row: usize,
    col: usize,
    top: usize,
    name: Option<String>,
    modified: bool,
    msg: String,
    blink: bool,
    last_blink: u64,
    rows_visible: usize,
}

const KEYWORDS: &[&str] = &["fn", "let", "mut", "if", "else", "while", "for", "in", "return", "break", "continue", "true", "false"];

impl Editor {
    pub fn new(name: Option<String>) -> Editor {
        let mut e = Editor { lines: vec![String::new()], row: 0, col: 0, top: 0, name: None, modified: false, msg: String::new(), blink: true, last_blink: 0, rows_visible: 20 };
        if let Some(n) = name {
            match fs::with(|f| f.read(&n)) {
                Some(Ok(d)) => {
                    let text = String::from_utf8_lossy(&d).replace('\t', "    ");
                    e.lines = text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
                    if e.lines.len() > 1 && e.lines.last().is_some_and(|l| l.is_empty()) {
                        e.lines.pop();
                    }
                    e.msg = format!("opened {} ({} lines)", n, e.lines.len());
                }
                Some(Err(err)) => e.msg = format!("cannot open: {}", err),
                None => e.msg = String::from("no disk: file will not be saved"),
            }
            e.name = Some(n);
        }
        e
    }
    fn save(&mut self) {
        let name = match &self.name {
            Some(n) => n.clone(),
            None => {
                let mut i = 1;
                loop {
                    let n = format!("untitled{}.txt", i);
                    if fs::with(|f| f.stat(&n).is_none()).unwrap_or(true) {
                        break n;
                    }
                    i += 1;
                }
            }
        };
        let mut text = self.lines.join("\n");
        text.push('\n');
        self.msg = match fs::with(|f| f.write(&name, text.as_bytes(), sched::uptime_ms())) {
            Some(Ok(())) => {
                self.modified = false;
                self.name = Some(name.clone());
                format!("saved {} ({} bytes)", name, text.len())
            }
            Some(Err(e)) => format!("save failed: {}", e),
            None => String::from("save failed: no disk"),
        };
    }
    fn is_code(&self) -> bool {
        self.name.as_ref().is_some_and(|n| n.ends_with(".nx"))
    }
    fn clamp(&mut self) {
        self.col = self.col.min(self.lines[self.row].chars().count());
        if self.row < self.top {
            self.top = self.row;
        }
        if self.row >= self.top + self.rows_visible {
            self.top = self.row + 1 - self.rows_visible;
        }
    }
    fn byte_idx(line: &str, col: usize) -> usize {
        line.char_indices().nth(col).map_or(line.len(), |(i, _)| i)
    }
}

impl App for Editor {
    fn title(&self) -> String {
        format!("{}{} - Editor", self.name.as_deref().unwrap_or("untitled"), if self.modified { " *" } else { "" })
    }
    fn size(&self) -> (i32, i32) {
        (680, 460)
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, focused: bool) {
        s.clear(0x161821);
        self.rows_visible = ((s.h - 28) / 16).max(1) as usize;
        let gutter = 52;
        s.fill_rect(Rect::new(0, 0, gutter - 6, s.h - 24), 0x1C1F2B);
        let code = self.is_code();
        for (i, line) in self.lines.iter().enumerate().skip(self.top).take(self.rows_visible) {
            let y = 4 + (i - self.top) as i32 * 16;
            if i == self.row {
                s.fill_rect(Rect::new(gutter - 6, y, s.w, 16), 0x1F2335);
            }
            s.text(f, 6, y, &format!("{:>4}", i + 1), if i == self.row { TEXT } else { 0x5A6078 }, 1);
            if !code {
                s.text(f, gutter, y, line, TEXT, 1);
                continue;
            }
            // lightweight syntax highlighting for Nex
            let b = line.as_bytes();
            let mut x = gutter;
            let mut k = 0;
            while k < b.len() {
                let c = b[k];
                let (end, col) = if c == b'/' && b.get(k + 1) == Some(&b'/') {
                    (b.len(), 0x5A8F6A)
                } else if c == b'"' {
                    let mut e = k + 1;
                    while e < b.len() && b[e] != b'"' {
                        e += 1;
                    }
                    ((e + 1).min(b.len()), 0xF0A56B)
                } else if c.is_ascii_digit() {
                    let mut e = k;
                    while e < b.len() && (b[e].is_ascii_digit() || b[e] == b'_') {
                        e += 1;
                    }
                    (e, 0x5EEAD4)
                } else if c.is_ascii_alphabetic() || c == b'_' {
                    let mut e = k;
                    while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
                        e += 1;
                    }
                    let w = &line[k..e];
                    if KEYWORDS.contains(&w) {
                        (e, 0xC792EA)
                    } else if b.get(e) == Some(&b'(') {
                        (e, 0x82AAFF)
                    } else {
                        (e, TEXT)
                    }
                } else {
                    (k + 1, if c.is_ascii_punctuation() { 0x89DDFF } else { TEXT })
                };
                let seg = &line[k..end];
                x = s.text(f, x, y, seg, col, 1);
                k = end;
            }
        }
        if focused && self.blink && self.row >= self.top && self.row < self.top + self.rows_visible {
            let (cx, cy) = (gutter + self.col as i32 * 8, 4 + (self.row - self.top) as i32 * 16);
            s.fill_rect(Rect::new(cx, cy, 2, 16), 0x9FB4FF);
        }
        s.fill_rect(Rect::new(0, s.h - 24, s.w, 24), 0x1E2030);
        let status = format!("Ln {}, Col {}   {}   Ctrl+S save", self.row + 1, self.col + 1, if self.modified { "modified" } else { "saved" });
        s.text(f, 10, s.h - 20, &status, DIM, 1);
        if !self.msg.is_empty() {
            let w = self.msg.len() as i32 * 8;
            s.text(f, s.w - w - 10, s.h - 20, &self.msg, 0x4ADE80, 1);
        }
    }
    fn key(&mut self, k: &KeyEv, _ctx: &mut Ctx) {
        self.blink = true;
        if k.ctrl {
            if matches!(k.ch, b's' | b'S') {
                self.save();
            }
            return;
        }
        let line_len = self.lines[self.row].chars().count();
        match k.ch {
            K_UP => self.row = self.row.saturating_sub(1),
            K_DOWN => self.row = (self.row + 1).min(self.lines.len() - 1),
            K_LEFT => {
                if self.col > 0 {
                    self.col -= 1;
                } else if self.row > 0 {
                    self.row -= 1;
                    self.col = self.lines[self.row].chars().count();
                }
            }
            K_RIGHT => {
                if self.col < line_len {
                    self.col += 1;
                } else if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.col = 0;
                }
            }
            K_HOME => self.col = 0,
            K_END => self.col = line_len,
            K_PGUP => self.row = self.row.saturating_sub(self.rows_visible),
            K_PGDN => self.row = (self.row + self.rows_visible).min(self.lines.len() - 1),
            K_DEL => {
                if self.col < line_len {
                    let i = Self::byte_idx(&self.lines[self.row], self.col);
                    self.lines[self.row].remove(i);
                    self.modified = true;
                } else if self.row + 1 < self.lines.len() {
                    let next = self.lines.remove(self.row + 1);
                    self.lines[self.row].push_str(&next);
                    self.modified = true;
                }
            }
            0x08 => {
                if self.col > 0 {
                    let i = Self::byte_idx(&self.lines[self.row], self.col - 1);
                    self.lines[self.row].remove(i);
                    self.col -= 1;
                    self.modified = true;
                } else if self.row > 0 {
                    let cur = self.lines.remove(self.row);
                    self.row -= 1;
                    self.col = self.lines[self.row].chars().count();
                    self.lines[self.row].push_str(&cur);
                    self.modified = true;
                }
            }
            b'\n' => {
                let i = Self::byte_idx(&self.lines[self.row], self.col);
                let rest = self.lines[self.row].split_off(i);
                // keep the indentation of the current line
                let indent: String = self.lines[self.row].chars().take_while(|c| *c == ' ').collect();
                self.row += 1;
                self.col = indent.len();
                self.lines.insert(self.row, format!("{}{}", indent, rest));
                self.modified = true;
            }
            b'\t' => {
                let i = Self::byte_idx(&self.lines[self.row], self.col);
                self.lines[self.row].insert_str(i, "    ");
                self.col += 4;
                self.modified = true;
            }
            c @ 0x20..=0x7E => {
                let i = Self::byte_idx(&self.lines[self.row], self.col);
                self.lines[self.row].insert(i, c as char);
                self.col += 1;
                self.modified = true;
            }
            _ => return,
        }
        self.msg.clear();
        self.clamp();
    }
    fn mouse(&mut self, ev: MouseEv, _ctx: &mut Ctx) {
        match ev {
            MouseEv::Down { x, y, .. } => {
                let r = self.top + ((y - 4).max(0) / 16) as usize;
                self.row = r.min(self.lines.len() - 1);
                self.col = ((x - 52).max(0) / 8) as usize;
                self.clamp();
            }
            MouseEv::Wheel { dy, .. } => {
                self.top = if dy > 0 { self.top.saturating_sub(3) } else { (self.top + 3).min(self.lines.len().saturating_sub(1)) };
            }
            _ => {}
        }
    }
    fn tick(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.last_blink) >= 500 {
            self.last_blink = now;
            self.blink = !self.blink;
            return true;
        }
        false
    }
}

// =============================================================== Paint

const PALETTE: [u32; 16] = [0x000000, 0xFFFFFF, 0x7F7F7F, 0xC3C3C3, 0xED1C24, 0xFF7F27, 0xFFF200, 0x22B14C, 0x00A2E8, 0x3F48CC, 0xA349A4, 0xB97A57, 0xFFAEC9, 0xFFC90E, 0xB5E61D, 0x99D9EA];
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Pen,
    Eraser,
    Line,
    Rect,
    Circle,
    Fill,
}

pub struct Paint {
    canvas: Surface,
    color: u32,
    tool: Tool,
    size: i32,
    drag: Option<(i32, i32)>,
    cur: (i32, i32),
    last: (i32, i32),
    name: Option<String>,
    msg: String,
}
const CW: i32 = 640;
const CH: i32 = 400;
const TOP: i32 = 70;

impl Paint {
    pub fn new(name: Option<String>) -> Paint {
        let mut p = Paint { canvas: Surface::new(CW, CH, 0xFFFFFF), color: 0x000000, tool: Tool::Pen, size: 3, drag: None, cur: (0, 0), last: (0, 0), name: None, msg: String::new() };
        if let Some(n) = name {
            match fs::with(|f| f.read(&n)) {
                Some(Ok(d)) => match Self::decode(&d) {
                    Some(c) => {
                        p.canvas = c;
                        p.msg = format!("opened {}", n);
                    }
                    None => p.msg = String::from("not a valid .nxi image"),
                },
                _ => p.msg = String::from("cannot open file"),
            }
            p.name = Some(n);
        }
        p
    }
    // .nxi: "NXI1", w:u16, h:u16, then RLE runs of (count:u8, r, g, b)
    fn encode(&self) -> Vec<u8> {
        let mut out = b"NXI1".to_vec();
        out.extend_from_slice(&(self.canvas.w as u16).to_le_bytes());
        out.extend_from_slice(&(self.canvas.h as u16).to_le_bytes());
        let mut i = 0;
        let px = &self.canvas.px;
        while i < px.len() {
            let c = px[i];
            let mut n = 1;
            while i + n < px.len() && px[i + n] == c && n < 255 {
                n += 1;
            }
            out.extend_from_slice(&[n as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8]);
            i += n;
        }
        out
    }
    fn decode(d: &[u8]) -> Option<Surface> {
        if d.len() < 8 || &d[..4] != b"NXI1" {
            return None;
        }
        let (w, h) = (u16::from_le_bytes([d[4], d[5]]) as i32, u16::from_le_bytes([d[6], d[7]]) as i32);
        if !(1..=2048).contains(&w) || !(1..=2048).contains(&h) {
            return None;
        }
        let mut s = Surface::new(w, h, 0xFFFFFF);
        let mut i = 0usize;
        for run in d[8..].chunks_exact(4) {
            let c = ((run[1] as u32) << 16) | ((run[2] as u32) << 8) | run[3] as u32;
            for _ in 0..run[0] {
                if i < s.px.len() {
                    s.px[i] = c;
                    i += 1;
                }
            }
        }
        Some(s)
    }
    fn save(&mut self) {
        let name = self.name.clone().unwrap_or_else(|| format!("drawing-{}.nxi", sched::uptime_ms() / 1000));
        let data = self.encode();
        self.msg = match fs::with(|f| f.write(&name, &data, sched::uptime_ms())) {
            Some(Ok(())) => {
                self.name = Some(name.clone());
                format!("saved {} ({} bytes)", name, data.len())
            }
            _ => String::from("save failed"),
        };
    }
    fn stamp(&mut self, x: i32, y: i32) {
        let c = if self.tool == Tool::Eraser { 0xFFFFFF } else { self.color };
        let r = if self.tool == Tool::Eraser { self.size * 2 + 2 } else { self.size };
        self.canvas.fill_circle(x, y, r.max(1), c);
    }
    fn stroke(&mut self, a: (i32, i32), b: (i32, i32)) {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).max(1);
        for i in 0..=steps {
            self.stamp(a.0 + (b.0 - a.0) * i / steps, a.1 + (b.1 - a.1) * i / steps);
        }
    }
    fn flood(&mut self, x: i32, y: i32) {
        let target = self.canvas.get(x, y);
        if target == self.color || x < 0 || y < 0 || x >= self.canvas.w || y >= self.canvas.h {
            return;
        }
        let mut stack = vec![(x, y)];
        while let Some((px, py)) = stack.pop() {
            if px < 0 || py < 0 || px >= self.canvas.w || py >= self.canvas.h || self.canvas.get(px, py) != target {
                continue;
            }
            self.canvas.set(px, py, self.color);
            stack.extend_from_slice(&[(px + 1, py), (px - 1, py), (px, py + 1), (px, py - 1)]);
        }
    }
    fn shape(&self, s: &mut Surface, a: (i32, i32), b: (i32, i32), commit_to_canvas: bool) {
        let col = self.color;
        let draw = |t: &mut Surface| match self.tool {
            Tool::Line => {
                for o in 0..self.size {
                    t.line(a.0, a.1 + o, b.0, b.1 + o, col);
                }
            }
            Tool::Rect => {
                for o in 0..self.size {
                    t.rect_outline(Rect::new(a.0.min(b.0) + o, a.1.min(b.1) + o, ((b.0 - a.0).abs() - 2 * o).max(1), ((b.1 - a.1).abs() - 2 * o).max(1)), col);
                }
            }
            Tool::Circle => {
                let r = ((b.0 - a.0).abs().max((b.1 - a.1).abs())).max(1);
                t.fill_circle(a.0, a.1, r, col);
                if r > self.size {
                    t.fill_circle(a.0, a.1, r - self.size, 0xFFFFFF);
                }
            }
            _ => {}
        };
        let _ = commit_to_canvas;
        draw(s);
    }
    fn tool_rect(i: i32) -> Rect {
        Rect::new(8 + i * 60, 6, 56, 26)
    }
}

impl App for Paint {
    fn title(&self) -> String {
        format!("{} - Paint", self.name.as_deref().unwrap_or("untitled"))
    }
    fn size(&self) -> (i32, i32) {
        (CW + 20, CH + TOP + 40)
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, _focused: bool) {
        s.clear(PANEL);
        s.fill_rect(Rect::new(0, 0, s.w, TOP - 4), 0x2A2D3D);
        for (i, (t, l)) in [(Tool::Pen, "Pen"), (Tool::Eraser, "Erase"), (Tool::Line, "Line"), (Tool::Rect, "Rect"), (Tool::Circle, "Circ"), (Tool::Fill, "Fill")].iter().enumerate() {
            button(s, f, Self::tool_rect(i as i32), l, self.tool == *t);
        }
        for (i, sz) in [1, 3, 6, 12].iter().enumerate() {
            let r = Rect::new(380 + i as i32 * 34, 6, 30, 26);
            s.fill_rounded(r, 5, if self.size == *sz { ACCENT } else { PANEL2 });
            s.fill_circle(r.x + 15, r.y + 13, (*sz / 2).max(1), if self.size == *sz { 0x0B0D14 } else { TEXT });
        }
        button(s, f, Rect::new(520, 6, 60, 26), "Clear", false);
        button(s, f, Rect::new(586, 6, 60, 26), "Save", false);
        for (i, c) in PALETTE.iter().enumerate() {
            let r = Rect::new(8 + (i as i32 % 8) * 26, 36 + (i as i32 / 8) * 14, 22, 12);
            s.fill_rect(r, *c);
            if *c == self.color {
                s.rect_outline(r.inset(-1), ACCENT);
            }
        }
        s.fill_rect(Rect::new(226, 38, 24, 24), self.color);
        s.rect_outline(Rect::new(226, 38, 24, 24), TEXT);
        s.blit(&self.canvas, 10, TOP);
        // live preview of the shape being dragged
        if let Some(a) = self.drag {
            if matches!(self.tool, Tool::Line | Tool::Rect | Tool::Circle) {
                let old = s.set_clip(Rect::new(10, TOP, CW, CH));
                self.shape(s, (a.0 + 10, a.1 + TOP), (self.cur.0 + 10, self.cur.1 + TOP), false);
                s.set_clip(old);
            }
        }
        s.rect_outline(Rect::new(9, TOP - 1, CW + 2, CH + 2), BORDER);
        s.fill_rect(Rect::new(0, s.h - 24, s.w, 24), 0x1E2030);
        let st = if self.msg.is_empty() { format!("{},{}  tool: {}", self.cur.0, self.cur.1, ["pen", "eraser", "line", "rect", "circle", "fill"][self.tool as usize]) } else { self.msg.clone() };
        s.text(f, 10, s.h - 20, &st, DIM, 1);
    }
    fn mouse(&mut self, ev: MouseEv, _ctx: &mut Ctx) {
        match ev {
            MouseEv::Down { x, y, .. } => {
                self.msg.clear();
                if y < TOP - 4 {
                    for (i, t) in [Tool::Pen, Tool::Eraser, Tool::Line, Tool::Rect, Tool::Circle, Tool::Fill].iter().enumerate() {
                        if Self::tool_rect(i as i32).contains(x, y) {
                            self.tool = *t;
                        }
                    }
                    for (i, sz) in [1, 3, 6, 12].iter().enumerate() {
                        if Rect::new(380 + i as i32 * 34, 6, 30, 26).contains(x, y) {
                            self.size = *sz;
                        }
                    }
                    if Rect::new(520, 6, 60, 26).contains(x, y) {
                        self.canvas.clear(0xFFFFFF);
                    }
                    if Rect::new(586, 6, 60, 26).contains(x, y) {
                        self.save();
                    }
                    for (i, c) in PALETTE.iter().enumerate() {
                        if Rect::new(8 + (i as i32 % 8) * 26, 36 + (i as i32 / 8) * 14, 22, 12).contains(x, y) {
                            self.color = *c;
                        }
                    }
                    return;
                }
                let (cx, cy) = (x - 10, y - TOP);
                self.cur = (cx, cy);
                match self.tool {
                    Tool::Pen | Tool::Eraser => {
                        self.stamp(cx, cy);
                        self.last = (cx, cy);
                        self.drag = Some((cx, cy));
                    }
                    Tool::Fill => self.flood(cx, cy),
                    _ => self.drag = Some((cx, cy)),
                }
            }
            MouseEv::Move { x, y, buttons } => {
                self.cur = (x - 10, y - TOP);
                if buttons & 1 != 0 && self.drag.is_some() && matches!(self.tool, Tool::Pen | Tool::Eraser) {
                    let to = self.cur;
                    self.stroke(self.last, to);
                    self.last = to;
                }
            }
            MouseEv::Up { x, y, .. } => {
                if let Some(a) = self.drag.take() {
                    let b = (x - 10, y - TOP);
                    if matches!(self.tool, Tool::Line | Tool::Rect | Tool::Circle) {
                        let mut c = core::mem::replace(&mut self.canvas, Surface::new(1, 1, 0));
                        self.shape(&mut c, a, b, true);
                        self.canvas = c;
                    }
                }
            }
            _ => {}
        }
    }
    fn tick(&mut self, _now: u64) -> bool {
        self.drag.is_some()
    }
}

// =============================================================== Monitor

pub struct Monitor {
    net_hist: Vec<u32>,
    heap_hist: Vec<u32>,
    last_sample: u64,
    last_frames: u64,
    prev_ticks: Vec<(u32, u64)>,
    cpu: Vec<(u32, String, u64, u32)>, // id, name, state ticks, cpu%
    load: u32,
    prev_total: (u64, u64),
    load_hist: Vec<u32>,
}
impl Monitor {
    pub fn new() -> Monitor {
        Monitor { net_hist: vec![0; 120], heap_hist: vec![0; 120], last_sample: 0, last_frames: 0, prev_ticks: Vec::new(), cpu: Vec::new(), load: 0, prev_total: (0, 0), load_hist: vec![0; 120] }
    }
}
fn bar(s: &mut Surface, r: Rect, frac_pct: u32, color: u32) {
    s.fill_rounded(r, 4, 0x1E2030);
    let w = (r.w * frac_pct.min(100) as i32 / 100).max(0);
    if w > 0 {
        s.fill_rounded(Rect::new(r.x, r.y, w.max(8), r.h), 4, color);
    }
}
fn spark(s: &mut Surface, r: Rect, data: &[u32], color: u32) {
    s.fill_rounded(r, 4, 0x1A1C28);
    let max = data.iter().copied().max().unwrap_or(1).max(1);
    let n = data.len() as i32;
    for (i, v) in data.iter().enumerate() {
        let h = (*v as i64 * (r.h - 6) as i64 / max as i64) as i32;
        let x = r.x + 3 + i as i32 * (r.w - 6) / n;
        s.fill_rect(Rect::new(x, r.y + r.h - 3 - h, ((r.w - 6) / n).max(1), h.max(1)), color);
    }
}
impl App for Monitor {
    fn title(&self) -> String {
        String::from("System Monitor")
    }
    fn size(&self) -> (i32, i32) {
        (560, 460)
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, _focused: bool) {
        s.clear(PANEL);
        let (hu, ht) = heap::stats();
        let (pt, pf) = pmm::stats();
        s.text(f, 14, 12, &format!("CPU  {}%", self.load), ACCENT, 1);
        spark(s, Rect::new(110, 8, s.w - 124, 24), &self.load_hist, if self.load > 70 { 0xF87171 } else { 0x4ADE80 });
        s.text(f, 14, 40, "Memory", ACCENT, 1);
        s.text(f, 14, 62, &format!("Kernel heap  {} / {} MiB", hu >> 20, ht >> 20), TEXT, 1);
        bar(s, Rect::new(14, 82, s.w - 28, 12), (hu * 100 / ht.max(1)) as u32, ACCENT);
        s.text(f, 14, 102, &format!("Physical     {} / {} MiB used", (pt - pf) * 4 / 1024, pt * 4 / 1024), TEXT, 1);
        bar(s, Rect::new(14, 122, s.w - 28, 12), ((pt - pf) * 100 / pt.max(1)) as u32, 0x8B5CF6);
        s.text(f, 14, 146, "Network (frames/s)", ACCENT, 1);
        spark(s, Rect::new(14, 166, s.w - 28, 40), &self.net_hist, 0x5EEAD4);
        s.text(f, 14, 212, "Heap usage history", ACCENT, 1);
        spark(s, Rect::new(14, 232, s.w - 28, 32), &self.heap_hist, 0xFBBF24);
        s.text(f, 14, 272, "Tasks", ACCENT, 1);
        s.text(f, 14, 292, "PID  NAME             CPU", DIM, 1);
        let mut y = 310;
        for (id, name, _t, pct) in self.cpu.iter().take(7) {
            s.text(f, 14, y, &format!("{:<4} {:<16}", id, name), TEXT, 1);
            bar(s, Rect::new(200, y + 2, s.w - 214, 10), *pct, if *pct > 50 { 0xF87171 } else { 0x4ADE80 });
            y += 16;
        }
        let up = sched::uptime_ms() / 1000;
        s.text(f, 14, s.h - 22, &format!("uptime {}:{:02}:{:02}   {} user process(es)", up / 3600, up / 60 % 60, up % 60, crate::user::count()), DIM, 1);
    }
    fn tick(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.last_sample) < 1000 {
            return false;
        }
        let dt = now - self.last_sample.max(1).min(now);
        self.last_sample = now;
        let frames = net::with(|st, _, _| st.stats.rx_frames + st.stats.tx_frames).unwrap_or(0);
        self.net_hist.remove(0);
        self.net_hist.push(frames.saturating_sub(self.last_frames) as u32);
        self.last_frames = frames;
        self.heap_hist.remove(0);
        self.heap_hist.push((heap::stats().0 >> 10) as u32);
        let tasks = sched::list();
        self.cpu = tasks
            .iter()
            .map(|(id, name, _st, ticks)| {
                let prev = self.prev_ticks.iter().find(|p| p.0 == *id).map_or(0, |p| p.1);
                let pct = ((ticks.saturating_sub(prev)) * 100 / dt.max(1)).min(100) as u32;
                (*id, name.clone(), *ticks, pct)
            })
            .collect();
        self.cpu.sort_by(|a, b| b.3.cmp(&a.3));
        self.prev_ticks = tasks.iter().map(|t| (t.0, t.3)).collect();
        let (tot, idle) = (sched::ticks(), sched::idle_ticks());
        let (dt_tot, dt_idle) = (tot - self.prev_total.0, idle - self.prev_total.1);
        self.prev_total = (tot, idle);
        self.load = if dt_tot > 0 { (100 - (dt_idle * 100 / dt_tot).min(100)) as u32 } else { 0 };
        self.load_hist.remove(0);
        self.load_hist.push(self.load);
        true
    }
}

// =============================================================== About

pub struct About;
impl App for About {
    fn title(&self) -> String {
        String::from("About NexBitra")
    }
    fn size(&self) -> (i32, i32) {
        (440, 300)
    }
    fn resizable(&self) -> bool {
        false
    }
    fn paint(&mut self, s: &mut Surface, f: &Font, _focused: bool) {
        s.gradient_v(Rect::new(0, 0, s.w, s.h), 0x23263A, 0x15161F);
        s.fill_circle(70, 80, 40, 0x2B3050);
        s.fill_circle(70, 80, 34, ACCENT);
        s.fill_circle(70, 80, 24, 0x15161F);
        s.text(f, 62, 72, "N", TEXT, 2);
        s.text(f, 130, 52, "NexBitra", TEXT, 3);
        s.text(f, 132, 90, "version 0.6  \"Aurora\"", ACCENT, 1);
        s.fill_rect(Rect::new(20, 130, s.w - 40, 1), BORDER);
        for (i, l) in ["A new operating system written in", "Rust and Assembly, with its own", "language (Nex), package format (.nex),", "network stack, filesystem (NexFS)", "and capability-based security."].iter().enumerate() {
            s.text(f, 24, 146 + i as i32 * 20, l, DIM, 1);
        }
    }
}

#[allow(dead_code)]
fn _unused(_: u32) -> u32 {
    blend(0, 0, 0)
}
