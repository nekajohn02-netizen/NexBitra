//! # nexgfx — software 2D renderer
//! Pixels are `0x00RRGGBB` in a `Vec<u32>`. Everything is clipped to the surface
//! and to an optional clip rectangle, so callers can never write out of bounds.
#![no_std]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}
pub fn channels(c: u32) -> (u32, u32, u32) {
    ((c >> 16) & 255, (c >> 8) & 255, c & 255)
}
/// `src` over `dst` with opacity `a` (0 = invisible, 255 = opaque).
pub fn blend(dst: u32, src: u32, a: u8) -> u32 {
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let (dr, dg, db) = channels(dst);
    let (sr, sg, sb) = channels(src);
    let a = a as u32;
    let mix = |d: u32, s: u32| (s * a + d * (255 - a) + 127) / 255;
    rgb(mix(dr, sr) as u8, mix(dg, sg) as u8, mix(db, sb) as u8)
}
pub fn lerp(c0: u32, c1: u32, t: u32, max: u32) -> u32 {
    let (r0, g0, b0) = channels(c0);
    let (r1, g1, b1) = channels(c1);
    let f = |a: u32, b: u32| ((a * (max - t) + b * t) / max.max(1)) as u8;
    rgb(f(r0, r1), f(g0, g1), f(b0, b1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        (x1 > x0 && y1 > y0).then_some(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.w <= 0 || self.h <= 0 {
            return *o;
        }
        if o.w <= 0 || o.h <= 0 {
            return *self;
        }
        let (x0, y0) = (self.x.min(o.x), self.y.min(o.y));
        let (x1, y1) = ((self.x + self.w).max(o.x + o.w), (self.y + self.h).max(o.y + o.h));
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }
    pub fn inset(&self, d: i32) -> Rect {
        Rect { x: self.x + d, y: self.y + d, w: (self.w - 2 * d).max(0), h: (self.h - 2 * d).max(0) }
    }
}

fn isqrt(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

/// 8x16 bitmap font: 256 glyphs x 16 rows, one byte per row, MSB = leftmost pixel.
#[derive(Clone, Copy)]
pub struct Font<'a> {
    pub data: &'a [u8],
}
pub const GLYPH_W: i32 = 8;
pub const GLYPH_H: i32 = 16;

pub struct Surface {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    clip: Rect,
}

impl Surface {
    pub fn new(w: i32, h: i32, color: u32) -> Surface {
        let (w, h) = (w.max(1), h.max(1));
        Surface { w, h, px: vec![color; (w * h) as usize], clip: Rect::new(0, 0, w, h) }
    }
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }
    /// Restrict all further drawing to `r` (intersected with the surface). Returns the old clip.
    pub fn set_clip(&mut self, r: Rect) -> Rect {
        let old = self.clip;
        self.clip = r.intersect(&self.bounds()).unwrap_or(Rect::new(0, 0, 0, 0));
        old
    }
    pub fn reset_clip(&mut self) {
        self.clip = self.bounds();
    }
    pub fn clear(&mut self, c: u32) {
        self.px.fill(c);
    }
    #[inline]
    pub fn get(&self, x: i32, y: i32) -> u32 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            0
        } else {
            self.px[(y * self.w + x) as usize]
        }
    }
    #[inline]
    pub fn set(&mut self, x: i32, y: i32, c: u32) {
        if self.clip.contains(x, y) {
            self.px[(y * self.w + x) as usize] = c;
        }
    }
    #[inline]
    pub fn blend_px(&mut self, x: i32, y: i32, c: u32, a: u8) {
        if self.clip.contains(x, y) {
            let i = (y * self.w + x) as usize;
            self.px[i] = blend(self.px[i], c, a);
        }
    }

    pub fn fill_rect(&mut self, r: Rect, c: u32) {
        if let Some(r) = r.intersect(&self.clip) {
            for y in r.y..r.y + r.h {
                let o = (y * self.w) as usize;
                self.px[o + r.x as usize..o + (r.x + r.w) as usize].fill(c);
            }
        }
    }
    pub fn blend_rect(&mut self, r: Rect, c: u32, a: u8) {
        if let Some(r) = r.intersect(&self.clip) {
            for y in r.y..r.y + r.h {
                for x in r.x..r.x + r.w {
                    let i = (y * self.w + x) as usize;
                    self.px[i] = blend(self.px[i], c, a);
                }
            }
        }
    }
    pub fn rect_outline(&mut self, r: Rect, c: u32) {
        self.fill_rect(Rect::new(r.x, r.y, r.w, 1), c);
        self.fill_rect(Rect::new(r.x, r.y + r.h - 1, r.w, 1), c);
        self.fill_rect(Rect::new(r.x, r.y, 1, r.h), c);
        self.fill_rect(Rect::new(r.x + r.w - 1, r.y, 1, r.h), c);
    }
    pub fn gradient_v(&mut self, r: Rect, top: u32, bottom: u32) {
        for i in 0..r.h {
            self.fill_rect(Rect::new(r.x, r.y + i, r.w, 1), lerp(top, bottom, i as u32, (r.h - 1).max(1) as u32));
        }
    }
    pub fn gradient_h(&mut self, r: Rect, left: u32, right: u32) {
        for i in 0..r.w {
            self.fill_rect(Rect::new(r.x + i, r.y, 1, r.h), lerp(left, right, i as u32, (r.w - 1).max(1) as u32));
        }
    }
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u32) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        loop {
            self.set(x, y, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Coverage (0..=255) of pixel (px,py) for a rounded rect with corner radius `rad`.
    fn corner_alpha(rad: i32, dx: i32, dy: i32) -> u8 {
        // (dx,dy): pixel offset from the corner circle's centre, in pixels (>= 0 means inside the corner square)
        let (fx, fy) = (dx * 2 + 1, dy * 2 + 1); // pixel centre in half-pixels
        let d = isqrt((fx * fx + fy * fy) as u64 * 256) as i32; // distance in 1/32 px  (sqrt(256)=16, half-px => /2)
        let r = rad * 32;
        let cov = r - d + 16; // 50% coverage exactly on the circle, one-pixel soft edge
        (cov * 255 / 32).clamp(0, 255) as u8
    }

    pub fn fill_rounded(&mut self, r: Rect, rad: i32, c: u32) {
        self.rounded(r, rad, c, 255, None);
    }
    pub fn blend_rounded(&mut self, r: Rect, rad: i32, c: u32, a: u8) {
        self.rounded(r, rad, c, a, None);
    }

    /// One horizontal run of pixels, clipped. Opaque runs are plain fills.
    fn span(&mut self, y: i32, x0: i32, x1: i32, c: u32, a: u8) {
        if y < self.clip.y || y >= self.clip.y + self.clip.h {
            return;
        }
        let (x0, x1) = (x0.max(self.clip.x), x1.min(self.clip.x + self.clip.w));
        if x1 <= x0 || a == 0 {
            return;
        }
        let row = (y * self.w) as usize;
        let run = &mut self.px[row + x0 as usize..row + x1 as usize];
        if a == 255 {
            run.fill(c);
        } else {
            for p in run {
                *p = blend(*p, c, a);
            }
        }
    }

    /// Like `span` but skipping the part covered by `hole` (used for shadows).
    fn span_ex(&mut self, y: i32, x0: i32, x1: i32, c: u32, a: u8, hole: Option<Rect>) {
        match hole {
            Some(h) if y >= h.y && y < h.y + h.h => {
                self.span(y, x0, x1.min(h.x), c, a);
                self.span(y, x0.max(h.x + h.w), x1, c, a);
            }
            _ => self.span(y, x0, x1, c, a),
        }
    }

    fn rounded(&mut self, r: Rect, rad: i32, c: u32, a: u8, hole: Option<Rect>) {
        let rad = rad.min(r.w / 2).min(r.h / 2).max(0);
        for y in r.y.max(self.clip.y)..(r.y + r.h).min(self.clip.y + self.clip.h) {
            let ly = y - r.y;
            let cy = if ly < rad { rad - 1 - ly } else if ly >= r.h - rad { ly - (r.h - rad) } else { -1 };
            if cy < 0 {
                self.span_ex(y, r.x, r.x + r.w, c, a, hole);
                continue;
            }
            // Corner band: anti-aliased edge pixels, solid middle.
            for cx in 0..rad {
                let cover = Self::corner_alpha(rad, cx, cy);
                if cover == 0 {
                    continue;
                }
                let alpha = (cover as u32 * a as u32 / 255) as u8;
                for x in [r.x + rad - 1 - cx, r.x + r.w - rad + cx] {
                    if hole.is_none_or(|h| !h.contains(x, y)) {
                        self.blend_px(x, y, c, alpha);
                    }
                }
            }
            self.span_ex(y, r.x + rad, r.x + r.w - rad, c, a, hole);
        }
    }
    pub fn fill_circle(&mut self, cx: i32, cy: i32, rad: i32, c: u32) {
        self.fill_rounded(Rect::new(cx - rad, cy - rad, rad * 2, rad * 2), rad, c);
    }

    /// Soft drop shadow around `r`: stacked translucent rounded rects, drawn only
    /// *outside* `r` (so the cost is proportional to the perimeter, not the area).
    pub fn shadow(&mut self, r: Rect, spread: i32, offset_y: i32, strength: u8) {
        let hole = Some(r.inset(2));
        for i in (1..=spread).rev() {
            let a = (strength as i32 * (spread - i + 1) / (spread * spread + 1)).clamp(0, 255) as u8;
            let g = Rect::new(r.x - i, r.y - i + offset_y, r.w + 2 * i, r.h + 2 * i);
            self.rounded(g, 6 + i, 0, a.max(1), hole);
        }
    }

    pub fn blit(&mut self, src: &Surface, dx: i32, dy: i32) {
        self.blit_part(src, Rect::new(0, 0, src.w, src.h), dx, dy);
    }
    /// Copy `part` of `src` to (dx,dy) (clipped).
    pub fn blit_part(&mut self, src: &Surface, part: Rect, dx: i32, dy: i32) {
        let Some(part) = part.intersect(&src.bounds()) else { return };
        let dst = Rect::new(dx, dy, part.w, part.h);
        let Some(vis) = dst.intersect(&self.clip) else { return };
        let (sx0, sy0) = (part.x + (vis.x - dx), part.y + (vis.y - dy));
        for row in 0..vis.h {
            let s = ((sy0 + row) * src.w + sx0) as usize;
            let d = ((vis.y + row) * self.w + vis.x) as usize;
            self.px[d..d + vis.w as usize].copy_from_slice(&src.px[s..s + vis.w as usize]);
        }
    }
    pub fn blit_alpha(&mut self, src: &Surface, dx: i32, dy: i32, a: u8) {
        let dst = Rect::new(dx, dy, src.w, src.h);
        let Some(vis) = dst.intersect(&self.clip) else { return };
        for y in vis.y..vis.y + vis.h {
            for x in vis.x..vis.x + vis.w {
                let c = src.px[((y - dy) * src.w + (x - dx)) as usize];
                let i = (y * self.w + x) as usize;
                self.px[i] = blend(self.px[i], c, a);
            }
        }
    }

    pub fn glyph(&mut self, font: &Font, x: i32, y: i32, ch: u8, c: u32, scale: i32) {
        let base = ch as usize * GLYPH_H as usize;
        if base + GLYPH_H as usize > font.data.len() {
            return;
        }
        for row in 0..GLYPH_H {
            let bits = font.data[base + row as usize];
            if bits == 0 {
                continue;
            }
            for col in 0..GLYPH_W {
                if bits & (0x80 >> col) != 0 {
                    if scale == 1 {
                        self.set(x + col, y + row, c);
                    } else {
                        self.fill_rect(Rect::new(x + col * scale, y + row * scale, scale, scale), c);
                    }
                }
            }
        }
    }
    /// Draw ASCII text; returns the x coordinate after the last glyph.
    pub fn text(&mut self, font: &Font, x: i32, y: i32, s: &str, c: u32, scale: i32) -> i32 {
        let mut cx = x;
        for b in s.bytes() {
            self.glyph(font, cx, y, if b < 128 { b } else { b'?' }, c, scale);
            cx += GLYPH_W * scale;
        }
        cx
    }
}

pub fn text_width(s: &str, scale: i32) -> i32 {
    s.len() as i32 * GLYPH_W * scale
}
