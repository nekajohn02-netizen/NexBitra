//! NexBitra HTTP server: serves the files of the system disk (NexFS) over TCP.
use crate::{fs, net, println, sched};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use nexnet::TcpState;

static TASK: AtomicU32 = AtomicU32::new(0);
static LISTENER: AtomicU32 = AtomicU32::new(0);
static SERVED: AtomicU32 = AtomicU32::new(0);

pub fn running() -> bool {
    TASK.load(Ordering::Relaxed) != 0 && sched::alive(TASK.load(Ordering::Relaxed))
}
pub fn served() -> u32 {
    SERVED.load(Ordering::Relaxed)
}

pub fn start(port: u16) -> Result<u32, &'static str> {
    if !net::present() {
        return Err("no network device");
    }
    if running() {
        return Err("httpd is already running");
    }
    let id = sched::spawn("httpd", alloc::boxed::Box::new(move || serve(port)));
    TASK.store(id, Ordering::Relaxed);
    Ok(id)
}

pub fn stop() -> bool {
    let id = TASK.swap(0, Ordering::Relaxed);
    let l = LISTENER.swap(0, Ordering::Relaxed);
    if l != 0 {
        net::with(|s, d, now| s.tcp_release(d, now, l));
    }
    id != 0 && sched::kill(id)
}

fn serve(port: u16) {
    let Some(l) = net::with(|s, _, _| s.tcp_listen(port)) else { return };
    LISTENER.store(l, Ordering::Relaxed);
    println!("[httpd] listening on port {}", port);
    loop {
        net::poll();
        if let Some(Some(c)) = net::with(|s, _, _| s.tcp_accept(l)) {
            handle(c);
        }
        sched::sleep_ms(2);
    }
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" | "nx" | "md" | "toml" => "text/plain; charset=utf-8",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

fn reply(c: u32, status: &str, ctype: &str, body: &[u8], head_only: bool) {
    let head = format!("HTTP/1.0 {}\r\nServer: NexBitra/0.5\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", status, ctype, body.len());
    net::tcp_send_all(c, head.as_bytes());
    if !head_only {
        net::tcp_send_all(c, body);
    }
}

fn handle(c: u32) {
    let mut req: Vec<u8> = Vec::new();
    let ok = net::wait_until(3000, |s, d, now| {
        let data = s.tcp_recv(d, now, c, 4096);
        req.extend_from_slice(&data);
        req.windows(4).any(|w| w == b"\r\n\r\n") || req.len() > 8192 || s.tcp_eof(c)
    });
    if ok {
        let text = String::from_utf8_lossy(&req).into_owned();
        let mut parts = text.lines().next().unwrap_or("").split_whitespace();
        let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let path = target.split(['?', '#']).next().unwrap_or("/");
        let head_only = method == "HEAD";
        if method != "GET" && method != "HEAD" {
            reply(c, "405 Method Not Allowed", "text/plain", b"405 method not allowed\n", false);
        } else if path == "/" {
            let mut page = String::from("<!doctype html><meta charset=utf-8><title>NexBitra</title><h1>NexBitra</h1><p>Served by the NexBitra kernel.</p><ul>");
            for f in fs::with(|f| f.list()).unwrap_or_default() {
                page += &format!("<li><a href=\"/{0}\">{0}</a> ({1} bytes)</li>", f.name, f.size);
            }
            page += "</ul>";
            reply(c, "200 OK", "text/html; charset=utf-8", page.as_bytes(), head_only);
        } else {
            let name = path.trim_start_matches('/');
            match fs::with(|f| f.read(name)) {
                Some(Ok(data)) => reply(c, "200 OK", content_type(name), &data, head_only),
                Some(Err(nexfs::Error::NotFound)) | None => reply(c, "404 Not Found", "text/plain", b"404 not found\n", head_only),
                Some(Err(_)) => reply(c, "500 Internal Server Error", "text/plain", b"500 storage error (file failed its integrity check)\n", head_only),
            }
        }
        SERVED.fetch_add(1, Ordering::Relaxed);
    }
    net::tcp_close_and_release(c);
    let _ = TcpState::Closed;
}
