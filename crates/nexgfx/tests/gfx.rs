use nexgfx::*;

#[test]
fn blend_math() {
    assert_eq!(blend(0x000000, 0xFFFFFF, 255), 0xFFFFFF);
    assert_eq!(blend(0x123456, 0xFFFFFF, 0), 0x123456);
    let half = blend(0x000000, 0xFFFFFF, 128);
    assert!((0x7F..=0x80).contains(&(half & 255)));
    assert_eq!(lerp(0, 0xFF0000, 5, 10) >> 16, 127);
}

#[test]
fn rects_clip_and_intersect() {
    let mut s = Surface::new(10, 10, 0);
    s.fill_rect(Rect::new(-5, -5, 8, 8), 7); // only 3x3 visible
    assert_eq!(s.px.iter().filter(|&&p| p == 7).count(), 9);
    s.fill_rect(Rect::new(100, 100, 5, 5), 9); // fully outside: no panic, no effect
    assert!(s.px.iter().all(|&p| p != 9));
    assert_eq!(Rect::new(0, 0, 5, 5).intersect(&Rect::new(3, 3, 5, 5)), Some(Rect::new(3, 3, 2, 2)));
    assert_eq!(Rect::new(0, 0, 5, 5).intersect(&Rect::new(5, 0, 5, 5)), None);
    assert_eq!(Rect::new(0, 0, 2, 2).union(&Rect::new(5, 5, 2, 2)), Rect::new(0, 0, 7, 7));
}

#[test]
fn clip_rect_restricts_drawing() {
    let mut s = Surface::new(20, 20, 0);
    s.set_clip(Rect::new(5, 5, 4, 4));
    s.fill_rect(Rect::new(0, 0, 20, 20), 1);
    assert_eq!(s.px.iter().filter(|&&p| p == 1).count(), 16);
    s.reset_clip();
    s.set(0, 0, 2);
    assert_eq!(s.get(0, 0), 2);
}

#[test]
fn rounded_corners_are_cut_but_centre_is_solid() {
    let mut s = Surface::new(40, 40, 0);
    s.fill_rounded(Rect::new(0, 0, 40, 40), 10, 0xFFFFFF);
    assert_eq!(s.get(0, 0), 0, "corner pixel must stay background");
    assert_eq!(s.get(20, 20), 0xFFFFFF);
    assert_eq!(s.get(20, 0), 0xFFFFFF, "straight edge is solid");
    let edge = s.get(2, 2); // anti-aliased region: neither fully in nor out
    assert!(edge != 0 || s.get(3, 3) != 0);
}

#[test]
fn blit_clips_on_all_sides() {
    let mut src = Surface::new(4, 4, 5);
    src.set(0, 0, 9);
    let mut dst = Surface::new(10, 10, 0);
    dst.blit(&src, -2, -2); // only the bottom-right 2x2 of src shows
    assert_eq!(dst.px.iter().filter(|&&p| p == 5).count(), 4);
    dst.blit(&src, 8, 8);
    assert_eq!(dst.get(8, 8), 9);
    dst.blit(&src, 1000, 1000);
}

#[test]
fn text_uses_font_bits() {
    let mut data = vec![0u8; 256 * 16];
    data['A' as usize * 16] = 0b1000_0001; // top row: leftmost and rightmost pixel
    let font = Font { data: &data };
    let mut s = Surface::new(40, 40, 0);
    let end = s.text(&font, 2, 3, "AA", 0xFF, 1);
    assert_eq!(end, 2 + 16);
    assert_eq!((s.get(2, 3), s.get(9, 3), s.get(3, 3), s.get(10, 3)), (0xFF, 0xFF, 0, 0xFF));
    let mut s2 = Surface::new(40, 40, 0);
    s2.text(&font, 0, 0, "A", 0xFF, 2);
    assert_eq!((s2.get(0, 0), s2.get(1, 1), s2.get(14, 0)), (0xFF, 0xFF, 0xFF));
    assert_eq!(text_width("abc", 2), 48);
}

#[test]
fn lines_and_gradients() {
    let mut s = Surface::new(10, 10, 0);
    s.line(0, 0, 9, 9, 1);
    assert!((0..10).all(|i| s.get(i, i) == 1));
    s.line(-50, 5, 50, 5, 2); // far outside the surface must not panic
    assert_eq!(s.get(5, 5), 2);
    let mut g = Surface::new(2, 11, 0);
    g.gradient_v(Rect::new(0, 0, 2, 11), 0x000000, 0x0000FF);
    assert_eq!(g.get(0, 0), 0);
    assert_eq!(g.get(1, 10), 0x0000FF);
}
