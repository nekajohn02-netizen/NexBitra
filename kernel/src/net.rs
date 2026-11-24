//! Kernel networking: owns the NIC + `nexnet` stack and offers blocking helpers.
use crate::arch::{self, Global};
use crate::sync::without_interrupts;
use crate::virtio_net::VirtioNet;
use crate::{println, sched};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use nexnet::{Config, Ip, NetDevice, NetStack, TcpState};

pub struct Net {
    pub dev: VirtioNet,
    pub stack: NetStack,
}
static NET: Global<Option<Net>> = Global::new(None);

pub fn init() {
    let Some(dev) = VirtioNet::probe() else { return };
    let stack = NetStack::new(dev.mac());
    *NET.get() = Some(Net { dev, stack });
    with(|s, d, now| s.dhcp_start(d, now));
    let ok = wait_until(3000, |s, _, _| s.configured || s.dhcp_failed());
    if !ok || !configured() {
        // No DHCP server: fall back to QEMU's user-mode network defaults.
        with(|s, _, _| {
            s.set_static(Config { ip: Ip([10, 0, 2, 15]), mask: Ip([255, 255, 255, 0]), gw: Ip([10, 0, 2, 2]), dns: Ip([10, 0, 2, 3]) })
        });
    }
    // Background poller: keeps timers, ARP and listening sockets alive between shell commands.
    sched::spawn("netd", alloc::boxed::Box::new(|| loop {
        poll();
        sched::sleep_ms(2);
    }));
}

pub fn present() -> bool {
    NET.get().is_some()
}

pub fn configured() -> bool {
    with(|s, _, _| s.configured).unwrap_or(false)
}

pub fn with<R>(f: impl FnOnce(&mut NetStack, &mut VirtioNet, u64) -> R) -> Option<R> {
    without_interrupts(|| NET.get().as_mut().map(|n| f(&mut n.stack, &mut n.dev, sched::uptime_ms())))
}

pub fn poll() {
    with(|s, d, now| {
        s.poll(d, now);
    });
}

/// Poll until `cond` is true or `timeout_ms` passes.
pub fn wait_until(timeout_ms: u64, mut cond: impl FnMut(&mut NetStack, &mut VirtioNet, u64) -> bool) -> bool {
    let start = sched::uptime_ms();
    loop {
        if with(|s, d, now| {
            s.poll(d, now);
            cond(s, d, now)
        }) == Some(true)
        {
            return true;
        }
        if sched::uptime_ms().saturating_sub(start) >= timeout_ms {
            return false;
        }
        arch::wait_irq();
    }
}

pub fn resolve(name: &str) -> Result<Ip, String> {
    if let Some(ip) = Ip::parse(name) {
        return Ok(ip);
    }
    if !present() {
        return Err("no network device".into());
    }
    let id = with(|s, d, now| s.dns_start(d, now, name)).ok_or("no network device")?.map_err(|_| "invalid host name".to_string())?;
    let mut result = None;
    wait_until(5000, |s, _, _| {
        result = s.dns_result(id);
        result.is_some()
    });
    match result {
        Some(Ok(ip)) => Ok(ip),
        Some(Err(e)) => Err(alloc::format!("DNS lookup failed: {:?}", e)),
        None => Err("DNS lookup timed out".into()),
    }
}

pub fn ping(ip: Ip, seq: u16) -> Option<u64> {
    let id = 0x4E58;
    let sent = with(|s, d, now| {
        s.pings.clear();
        s.ping(d, now, ip, id, seq);
        now
    })?;
    let mut at = None;
    wait_until(1500, |s, _, _| {
        while let Some(r) = s.pings.pop_front() {
            if r.id == id && r.seq == seq && r.from == ip {
                at = Some(r.at_ms);
                return true;
            }
        }
        false
    });
    at.map(|a| a.saturating_sub(sent))
}

pub fn tcp_connect(ip: Ip, port: u16) -> Result<u32, String> {
    let c = with(|s, d, now| s.tcp_connect(d, now, ip, port)).ok_or("no network device")?;
    wait_until(8000, |s, _, _| !matches!(s.tcp_state(c), Some(TcpState::SynSent)));
    match with(|s, _, _| (s.tcp_state(c), s.tcp_error(c))) {
        Some((Some(TcpState::Established), _)) => Ok(c),
        Some((_, Some(nexnet::TcpError::Refused))) => Err(alloc::format!("connection to {}:{} refused", ip, port)),
        _ => {
            with(|s, d, now| s.tcp_release(d, now, c));
            Err(alloc::format!("connection to {}:{} timed out", ip, port))
        }
    }
}

/// Send all of `data`, waiting for buffer space as needed.
pub fn tcp_send_all(c: u32, data: &[u8]) -> bool {
    let mut off = 0;
    let start = sched::uptime_ms();
    while off < data.len() {
        let n = with(|s, d, now| s.tcp_send(d, now, c, &data[off..])).unwrap_or(0);
        off += n;
        if n == 0 {
            if sched::uptime_ms() - start > 15_000 {
                return false;
            }
            poll();
            arch::wait_irq();
        }
    }
    true
}

pub fn tcp_close_and_release(c: u32) {
    with(|s, d, now| s.tcp_close(d, now, c));
    wait_until(3000, |s, _, _| matches!(s.tcp_state(c), Some(TcpState::Closed) | Some(TcpState::TimeWait) | None));
    with(|s, d, now| s.tcp_release(d, now, c));
}

/// Plain HTTP/1.0 GET. Returns (status line, body).
pub fn http_get(url: &str, max_body: usize) -> Result<(String, Vec<u8>), String> {
    let rest = url.strip_prefix("http://").ok_or("only http:// URLs are supported (TLS is not implemented yet)")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.split_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "bad port")?),
        None => (hostport, 80),
    };
    let ip = resolve(host)?;
    let c = tcp_connect(ip, port)?;
    let req = alloc::format!("GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: NexBitra/0.5\r\nConnection: close\r\n\r\n", path, host);
    if !tcp_send_all(c, req.as_bytes()) {
        tcp_close_and_release(c);
        return Err("send failed".into());
    }
    let mut resp: Vec<u8> = Vec::new();
    let mut last = sched::uptime_ms();
    loop {
        let got = with(|s, d, now| {
            s.poll(d, now);
            let data = s.tcp_recv(d, now, c, 8192);
            (data, s.tcp_eof(c))
        });
        let Some((data, eof)) = got else { break };
        if !data.is_empty() {
            resp.extend_from_slice(&data);
            last = sched::uptime_ms();
        }
        if eof || resp.len() > max_body + 8192 {
            break;
        }
        if sched::uptime_ms() - last > 10_000 {
            tcp_close_and_release(c);
            return Err("timed out waiting for the server".into());
        }
        if data.is_empty() {
            arch::wait_irq();
        }
    }
    tcp_close_and_release(c);
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or("malformed HTTP response")?;
    let head = String::from_utf8_lossy(&resp[..split]).to_string();
    let status = head.lines().next().unwrap_or("").to_string();
    let mut body = resp[split + 4..].to_vec();
    body.truncate(max_body);
    Ok((status, body))
}

pub fn describe() {
    match with(|s, d, _| (d.mac(), s.cfg, s.configured, s.stats)) {
        None => println!("no network device"),
        Some((mac, cfg, ok, st)) => {
            println!("eth0  MAC {}", mac);
            if ok {
                println!("      inet {}  mask {}  gw {}  dns {}", cfg.ip, cfg.mask, cfg.gw, cfg.dns);
            } else {
                println!("      not configured");
            }
            println!("      rx {} frames, tx {} frames, {} dropped, {} TCP retransmits", st.rx_frames, st.tx_frames, st.dropped, st.tcp_retransmits);
        }
    }
}
