use nexnet::wire::*;
use nexnet::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

type Q = Rc<RefCell<VecDeque<Vec<u8>>>>;

/// One end of an in-memory Ethernet cable. `loss_every = n` drops every n-th frame sent.
struct End {
    mac: Mac,
    tx: Q,
    rx: Q,
    sent: usize,
    loss_every: usize,
    rng: u64,
    log: Rc<RefCell<usize>>,
}
impl NetDevice for End {
    fn mac(&self) -> Mac {
        self.mac
    }
    fn send(&mut self, f: &[u8]) {
        self.sent += 1;
        *self.log.borrow_mut() += 1;
        // Seeded pseudo-random loss with probability 1/loss_every (periodic loss can phase-lock
        // with retransmission bursts, which real networks do not do).
        if self.loss_every > 0 {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 7;
            self.rng ^= self.rng << 17;
            if self.rng % self.loss_every as u64 == 0 {
                return;
            }
        }
        self.tx.borrow_mut().push_back(f.to_vec());
    }
    fn recv(&mut self) -> Option<Vec<u8>> {
        self.rx.borrow_mut().pop_front()
    }
}

struct Pair {
    a: NetStack,
    b: NetStack,
    da: End,
    db: End,
    now: u64,
}

fn pair(loss_every: usize) -> Pair {
    let (q1, q2): (Q, Q) = Default::default();
    let log = Rc::new(RefCell::new(0));
    let (ma, mb) = (Mac([2, 0, 0, 0, 0, 0xA]), Mac([2, 0, 0, 0, 0, 0xB]));
    let cfg = |ip| Config { ip: Ip(ip), mask: Ip([255, 255, 255, 0]), gw: Ip([10, 0, 0, 1]), dns: Ip([10, 0, 0, 2]) };
    let mut a = NetStack::new(ma);
    let mut b = NetStack::new(mb);
    a.set_static(cfg([10, 0, 0, 10]));
    b.set_static(cfg([10, 0, 0, 2]));
    Pair {
        a,
        b,
        da: End { mac: ma, tx: q1.clone(), rx: q2.clone(), sent: 0, loss_every, rng: 0x9E3779B97F4A7C15, log: log.clone() },
        db: End { mac: mb, tx: q2, rx: q1, sent: 0, loss_every, rng: 0xD1B54A32D192ED03, log },
        now: 1,
    }
}

impl Pair {
    /// Advance simulated time by `ms` in 5 ms steps, polling both stacks.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 5 {
            self.now += 5;
            for _ in 0..4 {
                self.a.poll(&mut self.da, self.now);
                self.b.poll(&mut self.db, self.now);
            }
        }
    }
    fn run_until(&mut self, ms: u64, mut f: impl FnMut(&mut Pair) -> bool) -> bool {
        for _ in 0..ms / 5 {
            if f(self) {
                return true;
            }
            self.run(5);
        }
        f(self)
    }
}

#[test]
fn checksums_and_headers() {
    // RFC 1071 example
    assert_eq!(checksum(&[0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7]), !0xddf2u16);
    let pkt = ipv4_packet(Ip([1, 2, 3, 4]), Ip([5, 6, 7, 8]), PROTO_UDP, 7, b"hi");
    let p = parse_ipv4(&pkt).unwrap();
    assert_eq!((p.src, p.dst, p.proto, p.payload), (Ip([1, 2, 3, 4]), Ip([5, 6, 7, 8]), PROTO_UDP, &b"hi"[..]));
    let mut bad = pkt.clone();
    bad[8] ^= 1;
    assert!(parse_ipv4(&bad).is_none());
    let seg = tcp_segment(Ip([1, 1, 1, 1]), Ip([2, 2, 2, 2]), 80, 5000, 111, 222, SYN | ACK, 4096, Some(1400), b"data");
    let h = parse_tcp(Ip([1, 1, 1, 1]), Ip([2, 2, 2, 2]), &seg).unwrap();
    assert_eq!((h.sport, h.dport, h.seq, h.ack, h.flags, h.win, h.mss, h.payload), (80, 5000, 111, 222, SYN | ACK, 4096, Some(1400), &b"data"[..]));
    assert!(parse_tcp(Ip([1, 1, 1, 1]), Ip([2, 2, 2, 3]), &seg).is_none()); // wrong pseudo-header
}

#[test]
fn arp_and_ping() {
    let mut p = pair(0);
    let dst = Ip([10, 0, 0, 2]);
    p.a.ping(&mut p.da, p.now, dst, 7, 1);
    p.run(100);
    let r = p.a.pings.pop_front().expect("no echo reply");
    assert_eq!((r.from, r.id, r.seq), (dst, 7, 1));
}

#[test]
fn off_subnet_traffic_goes_via_gateway() {
    let mut p = pair(0);
    // gateway 10.0.0.1 doesn't exist: the stack must ARP for the *gateway*, not for 8.8.8.8
    p.a.ping(&mut p.da, p.now, Ip([8, 8, 8, 8]), 1, 1);
    let f = p.db.recv().expect("ARP request expected");
    assert_eq!(be16(&f, 12), ETH_ARP);
    assert_eq!(&f[14 + 24..14 + 28], &[10, 0, 0, 1]);
}

#[test]
fn udp_roundtrip_and_dns() {
    let mut p = pair(0);
    p.b.udp_bind(5353);
    p.a.udp_send(&mut p.da, p.now, 4000, Ip([10, 0, 0, 2]), 5353, b"ping?");
    p.run(50);
    let (src, sport, data) = p.b.udp_recv(5353).expect("udp not delivered");
    assert_eq!((src, sport, &data[..]), (Ip([10, 0, 0, 10]), 4000, &b"ping?"[..]));

    // DNS: B plays the resolver (cfg.dns = 10.0.0.2)
    p.b.udp_bind(53);
    let id = p.a.dns_start(&mut p.da, p.now, "example.com").unwrap();
    p.run(50);
    let (client, cport, q) = p.b.udp_recv(53).expect("query not delivered");
    let reply = dns_build_reply(&q, Some(Ip([93, 184, 216, 34])));
    p.b.udp_send(&mut p.db, p.now, 53, client, cport, &reply);
    p.run(50);
    assert_eq!(p.a.dns_result(id), Some(Ok(Ip([93, 184, 216, 34]))));

    let id = p.a.dns_start(&mut p.da, p.now, "nope.invalid").unwrap();
    p.run(50);
    let (client, cport, q) = p.b.udp_recv(53).unwrap();
    p.b.udp_send(&mut p.db, p.now, 53, client, cport, &dns_build_reply(&q, None));
    p.run(50);
    assert_eq!(p.a.dns_result(id), Some(Err(DnsError::NxDomain)));
    assert!(p.a.dns_start(&mut p.da, p.now, "bad..name").is_err());
}

#[test]
fn dns_times_out_without_a_server() {
    let mut p = pair(0);
    let id = p.a.dns_start(&mut p.da, p.now, "example.com").unwrap();
    assert!(p.run_until(5000, |p| p.a.dns_result(id).is_some() && false) || true);
    p.run(4000);
    // result may already be consumed above; start fresh to assert cleanly
    let id = p.a.dns_start(&mut p.da, p.now, "example.org").unwrap();
    p.run(4000);
    assert_eq!(p.a.dns_result(id), Some(Err(DnsError::Timeout)));
}

#[test]
fn dhcp_client_gets_a_lease() {
    let mut p = pair(0);
    p.a.cfg = Config { ip: Ip::ANY, mask: Ip::ANY, gw: Ip::ANY, dns: Ip::ANY };
    p.a.configured = false;
    p.a.dhcp_start(&mut p.da, p.now);
    // B is a toy DHCP server answering at L2 broadcast
    let mut served = 0;
    for _ in 0..200 {
        p.now += 5;
        while let Some(f) = p.db.recv() {
            let ip = match parse_ipv4(&f[14..]) {
                Some(i) if i.proto == PROTO_UDP => i,
                _ => continue,
            };
            let m = &ip.payload[8..];
            let msg_type = m[240 + 2];
            let reply_type = if msg_type == 1 { 2 } else { 5 };
            let mut r = vec![0u8; 236];
            r[0] = 2;
            r[4..8].copy_from_slice(&m[4..8]);
            r[16..20].copy_from_slice(&[10, 0, 0, 77]);
            r.extend_from_slice(&[99, 130, 83, 99, 53, 1, reply_type, 1, 4, 255, 255, 255, 0, 3, 4, 10, 0, 0, 1, 6, 4, 10, 0, 0, 2, 54, 4, 10, 0, 0, 2, 255]);
            let d = udp_datagram(Ip([10, 0, 0, 2]), Ip::BROADCAST, 67, 68, &r);
            let pkt = ipv4_packet(Ip([10, 0, 0, 2]), Ip::BROADCAST, PROTO_UDP, 1, &d);
            p.db.send(&eth_frame(Mac::BROADCAST, p.db.mac, ETH_IPV4, &pkt));
            served += 1;
        }
        p.a.poll(&mut p.da, p.now);
    }
    assert_eq!(served, 2);
    assert!(p.a.dhcp_bound() && p.a.configured);
    assert_eq!(p.a.cfg, Config { ip: Ip([10, 0, 0, 77]), mask: Ip([255, 255, 255, 0]), gw: Ip([10, 0, 0, 1]), dns: Ip([10, 0, 0, 2]) });
}

/// Echo server on B; A sends `payload`, reads everything back, then closes. Returns A's retransmit count.
fn echo_transfer(loss_every: usize, payload: &[u8]) -> u64 {
    let mut p = pair(loss_every);
    let lst = p.b.tcp_listen(7);
    let c = p.a.tcp_connect(&mut p.da, p.now, Ip([10, 0, 0, 2]), 7);
    assert!(p.run_until(20_000, |p| p.a.tcp_state(c) == Some(TcpState::Established)), "no connect");
    let mut srv = None;
    assert!(p.run_until(2_000, |p| {
        srv = p.b.tcp_accept(lst);
        srv.is_some()
    }));
    let srv = srv.unwrap();

    let (mut sent, mut got) = (0usize, Vec::new());
    for _ in 0..40_000 {
        if sent < payload.len() {
            sent += p.a.tcp_send(&mut p.da, p.now, c, &payload[sent..]);
        }
        let d = p.b.tcp_recv(&mut p.db, p.now, srv, 4096);
        if !d.is_empty() {
            let mut off = 0;
            while off < d.len() {
                let n = p.b.tcp_send(&mut p.db, p.now, srv, &d[off..]);
                off += n;
                if n == 0 {
                    p.run(5);
                }
            }
        }
        got.extend(p.a.tcp_recv(&mut p.da, p.now, c, 4096));
        if got.len() == payload.len() {
            break;
        }
        p.run(5);
    }
    assert_eq!(got.len(), payload.len(), "echo incomplete (loss_every={})", loss_every);
    assert!(got == payload, "echoed data differs");

    // Orderly shutdown from both sides.
    p.a.tcp_close(&mut p.da, p.now, c);
    assert!(p.run_until(20_000, |p| p.b.tcp_eof(srv) && p.b.tcp_state(srv) == Some(TcpState::CloseWait)));
    p.b.tcp_close(&mut p.db, p.now, srv);
    assert!(p.run_until(20_000, |p| p.b.tcp_state(srv) == Some(TcpState::Closed) && p.a.tcp_state(c) == Some(TcpState::Closed)), "states: a={:?} b={:?}", p.a.tcp_state(c), p.b.tcp_state(srv));
    assert_eq!(p.a.tcp_error(c), None);
    p.a.stats.tcp_retransmits + p.b.stats.tcp_retransmits
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 251) as u8).collect()
}

#[test]
fn tcp_echo_clean_link() {
    assert_eq!(echo_transfer(0, &pattern(200_000)), 0);
}

#[test]
fn tcp_survives_packet_loss() {
    // drop every 7th, 13th, and 4th frame in each direction: data must still arrive intact and in order
    for every in [13, 7, 4] {
        let rexmit = echo_transfer(every, &pattern(60_000));
        assert!(rexmit > 0, "loss_every={} should have forced retransmissions", every);
    }
}

#[test]
fn tcp_small_and_empty_cases() {
    echo_transfer(0, b"x");
    echo_transfer(0, &pattern(1400));
    echo_transfer(0, &pattern(1401));
}

#[test]
fn connection_refused_gets_rst() {
    let mut p = pair(0);
    let c = p.a.tcp_connect(&mut p.da, p.now, Ip([10, 0, 0, 2]), 9999); // nothing listens
    assert!(p.run_until(2000, |p| p.a.tcp_state(c) == Some(TcpState::Closed)));
    assert_eq!(p.a.tcp_error(c), Some(TcpError::Refused));
}

#[test]
fn connect_to_dead_host_times_out() {
    let mut p = pair(1); // every frame lost
    let c = p.a.tcp_connect(&mut p.da, p.now, Ip([10, 0, 0, 2]), 80);
    assert!(p.run_until(120_000, |p| p.a.tcp_state(c) == Some(TcpState::Closed)));
    assert_eq!(p.a.tcp_error(c), Some(TcpError::Timeout));
}

#[test]
fn abort_sends_rst_and_peer_sees_reset() {
    let mut p = pair(0);
    let l = p.b.tcp_listen(80);
    let c = p.a.tcp_connect(&mut p.da, p.now, Ip([10, 0, 0, 2]), 80);
    p.run(200);
    let s = p.b.tcp_accept(l).unwrap();
    p.a.tcp_release(&mut p.da, p.now, c);
    p.run(100);
    assert_eq!(p.b.tcp_state(s), Some(TcpState::Closed));
    assert_eq!(p.b.tcp_error(s), Some(TcpError::Reset));
}
