use nexui::*;

fn wm() -> Wm {
    Wm::new(1280, 800)
}

#[test]
fn open_cascades_and_focuses_newest() {
    let mut w = wm();
    let a = w.open("A", 400, 300, true);
    let b = w.open("B", 400, 300, true);
    assert_eq!(w.focus, Some(b));
    let (ra, rb) = (w.get(a).unwrap().rect, w.get(b).unwrap().rect);
    assert!(rb.x > ra.x && rb.y > ra.y, "second window must be offset");
    assert_eq!(w.get(a).unwrap().client().w, 400);
}

#[test]
fn hit_testing_regions() {
    let mut w = wm();
    let id = w.open("A", 400, 300, true);
    let r = w.get(id).unwrap().rect;
    assert!(matches!(w.hit_test(r.x + 50, r.y + 10), Hit::Title(i) if i == id));
    assert!(matches!(w.hit_test(r.x + 50, r.y + 100), Hit::Client(i, 49, _) if i == id));
    let c = w.get(id).unwrap().close_btn();
    assert_eq!(w.hit_test(c.x + 3, c.y + 3), Hit::Close(id));
    let m = w.get(id).unwrap().max_btn();
    assert_eq!(w.hit_test(m.x + 3, m.y + 3), Hit::Maximize(id));
    assert_eq!(w.hit_test(r.x + r.w - 3, r.y + r.h - 3), Hit::Resize(id));
    assert_eq!(w.hit_test(5, 790), Hit::Taskbar);
    assert_eq!(w.hit_test(1270, 5), Hit::Desktop);
}

#[test]
fn clicking_raises_and_focuses() {
    let mut w = wm();
    let a = w.open("A", 300, 200, true);
    let _b = w.open("B", 300, 200, true);
    // click on the exposed part of A's title bar
    let ra = w.get(a).unwrap().rect;
    w.mouse_down(ra.x + 20, ra.y + 5);
    w.mouse_up();
    assert_eq!(w.focus, Some(a));
    assert_eq!(w.wins.last().unwrap().id, a);
    w.mouse_down(1270, 5); // desktop click clears focus
    assert_eq!(w.focus, None);
}

#[test]
fn dragging_moves_window_and_stays_reachable() {
    let mut w = wm();
    let id = w.open("A", 300, 200, true);
    let r = w.get(id).unwrap().rect;
    w.mouse_down(r.x + 40, r.y + 10);
    assert!(w.mouse_move(r.x + 140, r.y + 110));
    let r2 = w.get(id).unwrap().rect;
    assert_eq!((r2.x, r2.y), (r.x + 100, r.y + 100));
    w.mouse_move(-5000, -5000); // can't be dragged off-screen entirely
    let r3 = w.get(id).unwrap().rect;
    assert!(r3.y >= 0 && r3.x + r3.w >= 80);
    w.mouse_move(9000, 9000);
    let r4 = w.get(id).unwrap().rect;
    assert!(r4.y <= 800 - TASKBAR_H - TITLE_H && r4.x <= 1280 - 80);
    w.mouse_up();
    assert!(!w.mouse_move(10, 10), "no drag after release");
}

#[test]
fn resizing_respects_minimum() {
    let mut w = wm();
    let id = w.open("A", 400, 300, true);
    let r = w.get(id).unwrap().rect;
    w.mouse_down(r.x + r.w - 4, r.y + r.h - 4);
    w.mouse_move(r.x + r.w + 96, r.y + r.h + 46);
    let n = w.get(id).unwrap().rect;
    assert_eq!((n.w, n.h), (r.w + 100, r.h + 50));
    w.mouse_move(0, 0);
    let n = w.get(id).unwrap();
    assert_eq!((n.rect.w, n.rect.h), (n.min_w, n.min_h));
}

#[test]
fn maximize_and_restore() {
    let mut w = wm();
    let id = w.open("A", 400, 300, true);
    let before = w.get(id).unwrap().rect;
    w.toggle_max(id);
    assert_eq!(w.get(id).unwrap().rect, w.work_area());
    w.toggle_max(id);
    assert_eq!(w.get(id).unwrap().rect, before);
    let fixed = w.open("dialog", 200, 100, false);
    w.toggle_max(fixed);
    assert!(!w.get(fixed).unwrap().maximized, "non-resizable windows never maximise");
}

#[test]
fn close_minimize_and_taskbar_logic() {
    let mut w = wm();
    let a = w.open("A", 300, 200, true);
    let b = w.open("B", 300, 200, true);
    w.taskbar_click(b); // focused -> minimise
    assert!(w.get(b).unwrap().minimized);
    assert_eq!(w.focus, Some(a));
    let r = w.get(b).unwrap().rect;
    assert!(!matches!(w.hit_test(r.x + 100, r.y + 100), Hit::Client(i, _, _) if i == b), "minimised windows are not hit");
    w.taskbar_click(b); // minimised -> restore + focus
    assert_eq!(w.focus, Some(b));
    w.close(b);
    assert_eq!(w.focus, Some(a));
    assert!(w.get(b).is_none());
    w.close(a);
    assert_eq!(w.focus, None);
}

#[test]
fn client_drag_is_captured() {
    let mut w = wm();
    let id = w.open("A", 300, 200, true);
    let (cx, cy) = w.client_origin(id).unwrap();
    assert!(matches!(w.mouse_down(cx + 10, cy + 10), Hit::Client(..)));
    assert_eq!(w.capture(), Some(id));
    assert_eq!(w.mouse_up(), Some(id));
    assert_eq!(w.capture(), None);
}
