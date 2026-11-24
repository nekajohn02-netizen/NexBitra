use crate::wire::*;
use alloc::collections::VecDeque;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub trait NetDevice {
    fn mac(&self) -> Mac;
    fn send(&mut self, frame: &[u8]);
    fn recv(&mut self) -> Option<Vec<u8>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub ip: Ip,
    pub mask: Ip,
    pub gw: Ip,
    pub dns: Ip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TcpState {
    Listen,
    SynSent,
    SynRcvd,
    Established,
    FinWait1,
    FinWait2,
    Closing,
    TimeWait,
    CloseWait,
    LastAck,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TcpError {
    Refused,
    Reset,
    Timeout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsError {
    NxDomain,
    Failure,
    Timeout,
    BadName,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PingReply {
    pub from: Ip,
    pub id: u16,
    pub seq: u16,
    pub ttl: u8,
    pub at_ms: u64,
}

const MSS: usize = 1400;
const RX_CAP: usize = 32 * 1024;
const TX_CAP: usize = 128 * 1024;
const INIT_RTO: u64 = 400;
const MAX_RTO: u64 = 4000;

fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}
fn seq_le(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) <= 0
}

struct Tcb {
    id: u32,
    state: TcpState,
    local_port: u16,
    remote: (Ip, u16),
    iss: u32,
    snd_una: u32,
    snd_nxt: u32,
    snd_wnd: u32,
    rcv_nxt: u32,
    peer_mss: usize,
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
    fin_queued: bool,
    fin_sent: bool,
    syn_pending: bool,
    rto: u64,
    deadline: Option<u64>,
    retries: u8,
    parent: Option<u32>,
    accept_q: VecDeque<u32>,
    err: Option<TcpError>,
    peer_fin: bool,
}

struct DnsQuery {
    id: u16,
    name: String,
    port: u16,
    sent_at: u64,
    tries: u8,
    result: Option<Result<Ip, DnsError>>,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum DhcpState {
    Idle,
    Discovering,
    Requesting,
    Bound,
    Failed,
}

pub struct NetStack {
    pub mac: Mac,
    pub cfg: Config,
    pub configured: bool,
    arp: Vec<(Ip, Mac, u64)>,
    pending: Vec<(Ip, Vec<u8>, u64)>,
    last_arp_req: Vec<(Ip, u64)>,
    pub pings: VecDeque<PingReply>,
    udp_rx: VecDeque<(u16, Ip, u16, Vec<u8>)>,
    udp_ports: Vec<u16>,
    tcp: Vec<Tcb>,
    next_tcp_id: u32,
    next_port: u16,
    ip_id: u16,
    isn: u32,
    dns_q: Vec<DnsQuery>,
    next_dns_id: u16,
    dhcp: DhcpState,
    dhcp_xid: u32,
    dhcp_sent: u64,
    dhcp_tries: u8,
    dhcp_offer: Option<DhcpReply>,
    pub stats: Stats,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub rx_frames: u64,
    pub tx_frames: u64,
    pub dropped: u64,
    pub tcp_retransmits: u64,
}

impl NetStack {
    pub fn new(mac: Mac) -> Self {
        NetStack {
            mac,
            cfg: Config { ip: Ip::ANY, mask: Ip::ANY, gw: Ip::ANY, dns: Ip::ANY },
            configured: false,
            arp: Vec::new(),
            pending: Vec::new(),
            last_arp_req: Vec::new(),
            pings: VecDeque::new(),
            udp_rx: VecDeque::new(),
            udp_ports: Vec::new(),
            tcp: Vec::new(),
            next_tcp_id: 1,
            next_port: 49152,
            ip_id: 1,
            isn: 0x1000_0000 ^ (mac.0[5] as u32) << 16,
            dns_q: Vec::new(),
            next_dns_id: 0x4E00,
            dhcp: DhcpState::Idle,
            dhcp_xid: 0x4E58_0000 | mac.0[5] as u32,
            dhcp_sent: 0,
            dhcp_tries: 0,
            dhcp_offer: None,
            stats: Stats::default(),
        }
    }

    pub fn set_static(&mut self, cfg: Config) {
        self.cfg = cfg;
        self.configured = true;
    }

    // ------------------------------------------------------------ transmit

    fn emit_frame(&mut self, dev: &mut dyn NetDevice, dst: Mac, ethertype: u16, payload: &[u8]) {
        let f = eth_frame(dst, self.mac, ethertype, payload);
        dev.send(&f);
        self.stats.tx_frames += 1;
    }

    fn next_hop(&self, dst: Ip) -> Ip {
        if dst == Ip::BROADCAST || dst.same_subnet(self.cfg.ip, self.cfg.mask) || self.cfg.gw == Ip::ANY {
            dst
        } else {
            self.cfg.gw
        }
    }

    fn arp_lookup(&self, ip: Ip) -> Option<Mac> {
        self.arp.iter().find(|e| e.0 == ip).map(|e| e.1)
    }

    fn arp_learn(&mut self, ip: Ip, mac: Mac, now: u64) {
        if ip == Ip::ANY {
            return;
        }
        match self.arp.iter_mut().find(|e| e.0 == ip) {
            Some(e) => {
                e.1 = mac;
                e.2 = now;
            }
            None => self.arp.push((ip, mac, now)),
        }
    }

    /// Send an IPv4 packet, resolving the next hop with ARP (queueing if needed).
    pub fn send_ip(&mut self, dev: &mut dyn NetDevice, now: u64, dst: Ip, proto: u8, payload: &[u8]) {
        self.ip_id = self.ip_id.wrapping_add(1);
        let pkt = ipv4_packet(self.cfg.ip, dst, proto, self.ip_id, payload);
        if dst == Ip::BROADCAST {
            self.emit_frame(dev, Mac::BROADCAST, ETH_IPV4, &pkt);
            return;
        }
        let hop = self.next_hop(dst);
        if let Some(mac) = self.arp_lookup(hop) {
            self.emit_frame(dev, mac, ETH_IPV4, &pkt);
            return;
        }
        if self.pending.len() >= 32 {
            self.pending.remove(0);
            self.stats.dropped += 1;
        }
        self.pending.push((hop, pkt, now));
        let due = self.last_arp_req.iter().find(|e| e.0 == hop).is_none_or(|e| now.saturating_sub(e.1) >= 500);
        if due {
            self.last_arp_req.retain(|e| e.0 != hop);
            self.last_arp_req.push((hop, now));
            let req = arp_packet(1, self.mac, self.cfg.ip, Mac([0; 6]), hop);
            self.emit_frame(dev, Mac::BROADCAST, ETH_ARP, &req);
        }
    }

    // ------------------------------------------------------------- receive

    /// Process incoming frames and run all timers. Returns the number of frames handled.
    pub fn poll(&mut self, dev: &mut dyn NetDevice, now: u64) -> usize {
        let mut n = 0;
        while let Some(f) = dev.recv() {
            n += 1;
            self.stats.rx_frames += 1;
            self.handle_frame(dev, now, &f);
            if n >= 64 {
                break;
            }
        }
        self.run_timers(dev, now);
        n
    }

    fn handle_frame(&mut self, dev: &mut dyn NetDevice, now: u64, f: &[u8]) {
        if f.len() < 14 {
            return;
        }
        let dst = Mac([f[0], f[1], f[2], f[3], f[4], f[5]]);
        if dst != self.mac && dst != Mac::BROADCAST {
            return;
        }
        let payload = &f[14..];
        match be16(f, 12) {
            ETH_ARP => self.handle_arp(dev, now, payload),
            ETH_IPV4 => self.handle_ipv4(dev, now, payload),
            _ => {}
        }
    }

    fn handle_arp(&mut self, dev: &mut dyn NetDevice, now: u64, p: &[u8]) {
        if p.len() < 28 || be16(p, 0) != 1 || be16(p, 2) != ETH_IPV4 || p[4] != 6 || p[5] != 4 {
            return;
        }
        let op = be16(p, 6);
        let sha = Mac([p[8], p[9], p[10], p[11], p[12], p[13]]);
        let spa = Ip([p[14], p[15], p[16], p[17]]);
        let tpa = Ip([p[24], p[25], p[26], p[27]]);
        let for_us = self.configured && tpa == self.cfg.ip;
        if op == 2 || for_us {
            self.arp_learn(spa, sha, now);
            // Anything waiting for this address can go now.
            let mut ready = Vec::new();
            self.pending.retain(|e| {
                if e.0 == spa {
                    ready.push(e.1.clone());
                    false
                } else {
                    true
                }
            });
            for pkt in ready {
                self.emit_frame(dev, sha, ETH_IPV4, &pkt);
            }
        }
        if op == 1 && for_us {
            let reply = arp_packet(2, self.mac, self.cfg.ip, sha, spa);
            self.emit_frame(dev, sha, ETH_ARP, &reply);
        }
    }

    fn handle_ipv4(&mut self, dev: &mut dyn NetDevice, now: u64, p: &[u8]) {
        let Some(ip) = parse_ipv4(p) else {
            self.stats.dropped += 1;
            return;
        };
        let to_us = ip.dst == self.cfg.ip && self.configured;
        let bcast = ip.dst == Ip::BROADCAST;
        if !to_us && !(bcast && ip.proto == PROTO_UDP) && !(self.dhcp != DhcpState::Idle && ip.proto == PROTO_UDP) {
            return;
        }
        match ip.proto {
            PROTO_ICMP if to_us => self.handle_icmp(dev, now, &ip),
            PROTO_UDP => self.handle_udp(dev, now, &ip),
            PROTO_TCP if to_us => self.handle_tcp(dev, now, ip.src, ip.dst, ip.payload),
            _ => {}
        }
    }

    fn handle_icmp(&mut self, dev: &mut dyn NetDevice, now: u64, ip: &Ipv4) {
        let m = ip.payload;
        if m.len() < 8 || checksum(m) != 0 {
            return;
        }
        match m[0] {
            8 => {
                let reply = icmp_echo(false, be16(m, 4), be16(m, 6), &m[8..]);
                self.send_ip(dev, now, ip.src, PROTO_ICMP, &reply);
            }
            0 => {
                if self.pings.len() < 64 {
                    self.pings.push_back(PingReply { from: ip.src, id: be16(m, 4), seq: be16(m, 6), ttl: ip.ttl, at_ms: now });
                }
            }
            _ => {}
        }
    }

    pub fn ping(&mut self, dev: &mut dyn NetDevice, now: u64, dst: Ip, id: u16, seq: u16) {
        let p = icmp_echo(true, id, seq, b"NexBitra ping payload 0123456789");
        self.send_ip(dev, now, dst, PROTO_ICMP, &p);
    }

    // ----------------------------------------------------------------- UDP

    fn handle_udp(&mut self, dev: &mut dyn NetDevice, now: u64, ip: &Ipv4) {
        let u = ip.payload;
        if u.len() < 8 {
            return;
        }
        let len = be16(u, 4) as usize;
        if len < 8 || len > u.len() {
            return;
        }
        let u = &u[..len];
        if be16(u, 6) != 0 && l4_checksum(ip.src, ip.dst, PROTO_UDP, u) != 0 {
            self.stats.dropped += 1;
            return;
        }
        let (sport, dport, data) = (be16(u, 0), be16(u, 2), &u[8..]);
        if dport == 68 && sport == 67 {
            self.handle_dhcp(dev, now, data);
            return;
        }
        if let Some(q) = self.dns_q.iter_mut().find(|q| q.port == dport && q.result.is_none()) {
            if let Some((id, rep)) = dns_parse_reply(data) {
                if id == q.id {
                    q.result = Some(match rep {
                        DnsReply::Addr(a) => Ok(a),
                        DnsReply::NxDomain => Err(DnsError::NxDomain),
                        _ => Err(DnsError::Failure),
                    });
                }
            }
            return;
        }
        if self.udp_ports.contains(&dport) && self.udp_rx.len() < 64 {
            self.udp_rx.push_back((dport, ip.src, sport, data.to_vec()));
        }
    }

    pub fn udp_bind(&mut self, port: u16) {
        if !self.udp_ports.contains(&port) {
            self.udp_ports.push(port);
        }
    }
    pub fn udp_send(&mut self, dev: &mut dyn NetDevice, now: u64, sport: u16, dst: Ip, dport: u16, data: &[u8]) {
        let d = udp_datagram(self.cfg.ip, dst, sport, dport, data);
        self.send_ip(dev, now, dst, PROTO_UDP, &d);
    }
    /// Next datagram for `port`: (source ip, source port, payload).
    pub fn udp_recv(&mut self, port: u16) -> Option<(Ip, u16, Vec<u8>)> {
        let i = self.udp_rx.iter().position(|e| e.0 == port)?;
        self.udp_rx.remove(i).map(|e| (e.1, e.2, e.3))
    }

    // ---------------------------------------------------------------- DHCP

    pub fn dhcp_start(&mut self, dev: &mut dyn NetDevice, now: u64) {
        self.configured = false;
        self.dhcp = DhcpState::Discovering;
        self.dhcp_tries = 0;
        self.dhcp_offer = None;
        self.dhcp_send_discover(dev, now);
    }
    pub fn dhcp_failed(&self) -> bool {
        self.dhcp == DhcpState::Failed
    }
    pub fn dhcp_bound(&self) -> bool {
        self.dhcp == DhcpState::Bound
    }

    fn dhcp_broadcast(&mut self, dev: &mut dyn NetDevice, payload: &[u8]) {
        let d = udp_datagram(Ip::ANY, Ip::BROADCAST, 68, 67, payload);
        let pkt = ipv4_packet(Ip::ANY, Ip::BROADCAST, PROTO_UDP, 1, &d);
        self.emit_frame(dev, Mac::BROADCAST, ETH_IPV4, &pkt);
    }

    fn dhcp_send_discover(&mut self, dev: &mut dyn NetDevice, now: u64) {
        self.dhcp_sent = now;
        self.dhcp_tries += 1;
        let m = dhcp_message(self.dhcp_xid, self.mac, 1, None, None);
        self.dhcp_broadcast(dev, &m);
    }

    fn handle_dhcp(&mut self, dev: &mut dyn NetDevice, now: u64, data: &[u8]) {
        let Some(r) = parse_dhcp(data) else { return };
        if r.xid != self.dhcp_xid {
            return;
        }
        match (self.dhcp, r.msg_type) {
            (DhcpState::Discovering, 2) => {
                self.dhcp = DhcpState::Requesting;
                self.dhcp_sent = now;
                let m = dhcp_message(self.dhcp_xid, self.mac, 3, Some(r.yiaddr), r.server);
                self.dhcp_offer = Some(r);
                self.dhcp_broadcast(dev, &m);
            }
            (DhcpState::Requesting, 5) => {
                self.cfg = Config {
                    ip: r.yiaddr,
                    mask: r.mask.unwrap_or(Ip([255, 255, 255, 0])),
                    gw: r.router.unwrap_or(Ip::ANY),
                    dns: r.dns.or(r.router).unwrap_or(Ip::ANY),
                };
                self.configured = true;
                self.dhcp = DhcpState::Bound;
            }
            (DhcpState::Requesting, 6) => self.dhcp = DhcpState::Discovering,
            _ => {}
        }
    }

    // ----------------------------------------------------------------- DNS

    pub fn dns_start(&mut self, dev: &mut dyn NetDevice, now: u64, name: &str) -> Result<u16, DnsError> {
        let id = self.next_dns_id;
        self.next_dns_id = self.next_dns_id.wrapping_add(1);
        let port = self.alloc_port();
        if dns_query(id, name).is_none() {
            return Err(DnsError::BadName);
        }
        self.dns_q.push(DnsQuery { id, name: name.to_string(), port, sent_at: now, tries: 1, result: None });
        self.dns_send(dev, now, self.dns_q.len() - 1);
        Ok(id)
    }

    fn dns_send(&mut self, dev: &mut dyn NetDevice, now: u64, i: usize) {
        let (id, port, q) = {
            let q = &self.dns_q[i];
            (q.id, q.port, dns_query(q.id, &q.name).unwrap_or_default())
        };
        let _ = id;
        let dns = self.cfg.dns;
        self.udp_send(dev, now, port, dns, 53, &q);
    }

    /// `None` while pending; the result is consumed when returned.
    pub fn dns_result(&mut self, id: u16) -> Option<Result<Ip, DnsError>> {
        let i = self.dns_q.iter().position(|q| q.id == id)?;
        if self.dns_q[i].result.is_none() {
            return None;
        }
        self.dns_q.remove(i).result
    }

    // ----------------------------------------------------------------- TCP

    fn alloc_port(&mut self) -> u16 {
        loop {
            let p = self.next_port;
            self.next_port = if self.next_port >= 65000 { 49152 } else { self.next_port + 1 };
            if !self.tcp.iter().any(|t| t.local_port == p) && !self.dns_q.iter().any(|q| q.port == p) {
                return p;
            }
        }
    }

    fn new_isn(&mut self, now: u64) -> u32 {
        self.isn = self.isn.wrapping_add(64_000).wrapping_add((now as u32).wrapping_mul(250));
        self.isn
    }

    fn new_tcb(&mut self, state: TcpState, local_port: u16, remote: (Ip, u16), now: u64) -> usize {
        let iss = self.new_isn(now);
        let id = self.next_tcp_id;
        self.next_tcp_id += 1;
        self.tcp.push(Tcb {
            id,
            state,
            local_port,
            remote,
            iss,
            snd_una: iss,
            snd_nxt: iss,
            snd_wnd: 1024,
            rcv_nxt: 0,
            peer_mss: 536,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
            fin_queued: false,
            fin_sent: false,
            syn_pending: false,
            rto: INIT_RTO,
            deadline: None,
            retries: 0,
            parent: None,
            accept_q: VecDeque::new(),
            err: None,
            peer_fin: false,
        });
        self.tcp.len() - 1
    }

    fn idx(&self, id: u32) -> Option<usize> {
        self.tcp.iter().position(|t| t.id == id)
    }

    pub fn tcp_connect(&mut self, dev: &mut dyn NetDevice, now: u64, dst: Ip, port: u16) -> u32 {
        let lp = self.alloc_port();
        let i = self.new_tcb(TcpState::SynSent, lp, (dst, port), now);
        self.tcp[i].syn_pending = true;
        let id = self.tcp[i].id;
        self.tcp_output(dev, now, i);
        id
    }

    pub fn tcp_listen(&mut self, port: u16) -> u32 {
        let i = self.new_tcb(TcpState::Listen, port, (Ip::ANY, 0), 0);
        self.tcp[i].id
    }

    /// Next established connection on a listening socket.
    pub fn tcp_accept(&mut self, listener: u32) -> Option<u32> {
        let i = self.idx(listener)?;
        self.tcp[i].accept_q.pop_front()
    }

    pub fn tcp_state(&self, id: u32) -> Option<TcpState> {
        self.idx(id).map(|i| self.tcp[i].state)
    }
    pub fn tcp_error(&self, id: u32) -> Option<TcpError> {
        self.idx(id).and_then(|i| self.tcp[i].err)
    }
    pub fn tcp_peer(&self, id: u32) -> Option<(Ip, u16)> {
        self.idx(id).map(|i| self.tcp[i].remote)
    }
    /// True once the peer has closed its side and all its data was read.
    pub fn tcp_eof(&self, id: u32) -> bool {
        self.idx(id).is_none_or(|i| self.tcp[i].rx.is_empty() && (self.tcp[i].peer_fin || self.tcp[i].state == TcpState::Closed))
    }
    pub fn tcp_readable(&self, id: u32) -> usize {
        self.idx(id).map_or(0, |i| self.tcp[i].rx.len())
    }

    /// Queue data for sending; returns how many bytes were accepted.
    pub fn tcp_send(&mut self, dev: &mut dyn NetDevice, now: u64, id: u32, data: &[u8]) -> usize {
        let Some(i) = self.idx(id) else { return 0 };
        if !matches!(self.tcp[i].state, TcpState::Established | TcpState::CloseWait | TcpState::SynSent | TcpState::SynRcvd) || self.tcp[i].fin_queued {
            return 0;
        }
        let room = TX_CAP.saturating_sub(self.tcp[i].tx.len());
        let n = data.len().min(room);
        self.tcp[i].tx.extend(&data[..n]);
        self.tcp_output(dev, now, i);
        n
    }

    pub fn tcp_recv(&mut self, dev: &mut dyn NetDevice, now: u64, id: u32, max: usize) -> Vec<u8> {
        let Some(i) = self.idx(id) else { return Vec::new() };
        let n = max.min(self.tcp[i].rx.len());
        let out: Vec<u8> = self.tcp[i].rx.drain(..n).collect();
        if n > 0 {
            // The window opened up: tell the peer.
            self.tcp_ack_now(dev, now, i);
        }
        out
    }

    pub fn tcp_close(&mut self, dev: &mut dyn NetDevice, now: u64, id: u32) {
        let Some(i) = self.idx(id) else { return };
        match self.tcp[i].state {
            TcpState::Established => {
                self.tcp[i].state = TcpState::FinWait1;
                self.tcp[i].fin_queued = true;
            }
            TcpState::CloseWait => {
                self.tcp[i].state = TcpState::LastAck;
                self.tcp[i].fin_queued = true;
            }
            TcpState::Listen | TcpState::SynSent => self.tcp[i].state = TcpState::Closed,
            _ => {}
        }
        self.tcp_output(dev, now, i);
    }

    /// Forget a connection (after it is Closed, or to abort it with RST).
    pub fn tcp_release(&mut self, dev: &mut dyn NetDevice, now: u64, id: u32) {
        let Some(i) = self.idx(id) else { return };
        if !matches!(self.tcp[i].state, TcpState::Closed | TcpState::Listen | TcpState::TimeWait) {
            let (seq, ack) = (self.tcp[i].snd_nxt, self.tcp[i].rcv_nxt);
            self.tcp_emit(dev, now, i, RST | ACK, seq, ack, &[]);
        }
        self.tcp.remove(i);
    }

    fn rcv_window(t: &Tcb) -> u16 {
        RX_CAP.saturating_sub(t.rx.len()).min(65535) as u16
    }

    #[allow(clippy::too_many_arguments)]
    fn tcp_emit(&mut self, dev: &mut dyn NetDevice, now: u64, i: usize, flags: u8, seq: u32, ack: u32, data: &[u8]) {
        let t = &self.tcp[i];
        let (dst, dport, sport, win) = (t.remote.0, t.remote.1, t.local_port, Self::rcv_window(t));
        let mss = (flags & SYN != 0).then_some(MSS as u16);
        let seg = tcp_segment(self.cfg.ip, dst, sport, dport, seq, ack, flags, win, mss, data);
        self.send_ip(dev, now, dst, PROTO_TCP, &seg);
    }

    fn tcp_ack_now(&mut self, dev: &mut dyn NetDevice, now: u64, i: usize) {
        if matches!(self.tcp[i].state, TcpState::Closed | TcpState::Listen | TcpState::SynSent | TcpState::SynRcvd) {
            return;
        }
        let (seq, ack) = (self.tcp[i].snd_nxt, self.tcp[i].rcv_nxt);
        self.tcp_emit(dev, now, i, ACK, seq, ack, &[]);
    }

    /// Send whatever the window allows (SYNs, data, FIN) and arm the timer.
    fn tcp_output(&mut self, dev: &mut dyn NetDevice, now: u64, i: usize) {
        let state = self.tcp[i].state;
        if state == TcpState::SynSent || state == TcpState::SynRcvd {
            if self.tcp[i].syn_pending {
                self.tcp[i].syn_pending = false;
                let (iss, rcv) = (self.tcp[i].iss, self.tcp[i].rcv_nxt);
                let flags = if state == TcpState::SynSent { SYN } else { SYN | ACK };
                self.tcp_emit(dev, now, i, flags, iss, if state == TcpState::SynRcvd { rcv } else { 0 }, &[]);
                self.tcp[i].snd_nxt = iss.wrapping_add(1);
                self.tcp[i].deadline = Some(now + self.tcp[i].rto);
            }
            return;
        }
        if !matches!(state, TcpState::Established | TcpState::CloseWait | TcpState::FinWait1 | TcpState::LastAck | TcpState::Closing) {
            return;
        }
        loop {
            let t = &self.tcp[i];
            let in_flight = t.snd_nxt.wrapping_sub(t.snd_una).wrapping_sub(t.fin_sent as u32) as usize;
            let unsent = t.tx.len().saturating_sub(in_flight);
            let wnd = (t.snd_wnd as usize).min(8 * MSS);
            let room = wnd.saturating_sub(in_flight);
            if unsent > 0 && room > 0 {
                let n = unsent.min(room).min(t.peer_mss.min(MSS));
                let data: Vec<u8> = t.tx.iter().skip(in_flight).take(n).copied().collect();
                let (seq, ack) = (t.snd_nxt, t.rcv_nxt);
                self.tcp_emit(dev, now, i, ACK | PSH, seq, ack, &data);
                let t = &mut self.tcp[i];
                t.snd_nxt = t.snd_nxt.wrapping_add(n as u32);
                if t.deadline.is_none() {
                    t.deadline = Some(now + t.rto);
                }
                continue;
            }
            if t.fin_queued && !t.fin_sent && unsent == 0 {
                let (seq, ack) = (t.snd_nxt, t.rcv_nxt);
                self.tcp_emit(dev, now, i, FIN | ACK, seq, ack, &[]);
                let t = &mut self.tcp[i];
                t.snd_nxt = t.snd_nxt.wrapping_add(1);
                t.fin_sent = true;
                if t.deadline.is_none() {
                    t.deadline = Some(now + t.rto);
                }
            }
            break;
        }
    }

    fn run_timers(&mut self, dev: &mut dyn NetDevice, now: u64) {
        // TCP retransmission / time-wait
        for i in 0..self.tcp.len() {
            let Some(dl) = self.tcp[i].deadline else { continue };
            if now < dl {
                continue;
            }
            let t = &mut self.tcp[i];
            if t.state == TcpState::TimeWait {
                t.state = TcpState::Closed;
                t.deadline = None;
                continue;
            }
            t.retries += 1;
            let limit = if matches!(t.state, TcpState::SynSent | TcpState::SynRcvd) { 6 } else { 10 };
            if t.retries > limit {
                t.state = TcpState::Closed;
                t.err = Some(TcpError::Timeout);
                t.deadline = None;
                continue;
            }
            t.rto = (t.rto * 2).min(MAX_RTO);
            t.deadline = Some(now + t.rto);
            self.stats.tcp_retransmits += 1;
            let t = &mut self.tcp[i];
            match t.state {
                TcpState::SynSent | TcpState::SynRcvd => {
                    t.snd_nxt = t.iss;
                    t.syn_pending = true;
                }
                _ => {
                    // Go-back-N from the first unacknowledged byte.
                    t.snd_nxt = t.snd_una;
                    t.fin_sent = false;
                }
            }
            self.tcp_output(dev, now, i);
        }
        // DNS retry
        for i in 0..self.dns_q.len() {
            let q = &mut self.dns_q[i];
            if q.result.is_none() && now.saturating_sub(q.sent_at) >= 1000 {
                if q.tries >= 3 {
                    q.result = Some(Err(DnsError::Timeout));
                } else {
                    q.tries += 1;
                    q.sent_at = now;
                    self.dns_send(dev, now, i);
                }
            }
        }
        // DHCP retry
        if matches!(self.dhcp, DhcpState::Discovering | DhcpState::Requesting) && now.saturating_sub(self.dhcp_sent) >= 2000 {
            if self.dhcp_tries >= 4 {
                self.dhcp = DhcpState::Failed;
            } else {
                self.dhcp = DhcpState::Discovering;
                self.dhcp_send_discover(dev, now);
            }
        }
        // ARP: age pending packets and cache entries
        self.pending.retain(|e| now.saturating_sub(e.2) < 5000);
        self.arp.retain(|e| now.saturating_sub(e.2) < 300_000);
    }

    fn handle_tcp(&mut self, dev: &mut dyn NetDevice, now: u64, src: Ip, dst: Ip, seg: &[u8]) {
        let Some(h) = parse_tcp(src, dst, seg) else {
            self.stats.dropped += 1;
            return;
        };
        let conn = self.tcp.iter().position(|t| t.state != TcpState::Listen && t.local_port == h.dport && t.remote == (src, h.sport));
        let Some(i) = conn else {
            let listener = self.tcp.iter().position(|t| t.state == TcpState::Listen && t.local_port == h.dport);
            match listener {
                Some(l) if h.flags & SYN != 0 && h.flags & (ACK | RST) == 0 => {
                    let c = self.new_tcb(TcpState::SynRcvd, h.dport, (src, h.sport), now);
                    let lid = self.tcp[l].id;
                    let t = &mut self.tcp[c];
                    t.rcv_nxt = h.seq.wrapping_add(1);
                    t.snd_wnd = h.win as u32;
                    t.peer_mss = h.mss.map_or(536, |m| m as usize);
                    t.syn_pending = true;
                    t.parent = Some(lid);
                    self.tcp_output(dev, now, c);
                }
                _ if h.flags & RST == 0 => self.send_rst(dev, now, src, &h),
                _ => {}
            }
            return;
        };
        self.tcp_segment_in(dev, now, i, &h);
    }

    fn send_rst(&mut self, dev: &mut dyn NetDevice, now: u64, to: Ip, h: &TcpHdr) {
        let (seq, ack, flags) = if h.flags & ACK != 0 {
            (h.ack, 0, RST)
        } else {
            let len = h.payload.len() as u32 + (h.flags & SYN != 0) as u32 + (h.flags & FIN != 0) as u32;
            (0, h.seq.wrapping_add(len), RST | ACK)
        };
        let seg = tcp_segment(self.cfg.ip, to, h.dport, h.sport, seq, ack, flags, 0, None, &[]);
        self.send_ip(dev, now, to, PROTO_TCP, &seg);
    }

    fn tcp_segment_in(&mut self, dev: &mut dyn NetDevice, now: u64, i: usize, h: &TcpHdr) {
        let state = self.tcp[i].state;
        if h.flags & RST != 0 {
            let t = &mut self.tcp[i];
            if state == TcpState::SynSent {
                if h.flags & ACK != 0 && h.ack == t.iss.wrapping_add(1) {
                    t.err = Some(TcpError::Refused);
                    t.state = TcpState::Closed;
                }
            } else if state != TcpState::Closed && seq_le(t.rcv_nxt, h.seq) {
                t.err = Some(TcpError::Reset);
                t.state = TcpState::Closed;
            }
            t.deadline = None;
            return;
        }
        match state {
            TcpState::SynSent => {
                if h.flags & SYN != 0 && h.flags & ACK != 0 && h.ack == self.tcp[i].iss.wrapping_add(1) {
                    let t = &mut self.tcp[i];
                    t.rcv_nxt = h.seq.wrapping_add(1);
                    t.snd_una = h.ack;
                    t.snd_nxt = h.ack;
                    t.snd_wnd = h.win as u32;
                    t.peer_mss = h.mss.map_or(536, |m| m as usize);
                    t.state = TcpState::Established;
                    t.deadline = None;
                    t.retries = 0;
                    t.rto = INIT_RTO;
                    self.tcp_ack_now(dev, now, i);
                    self.tcp_output(dev, now, i);
                }
                return;
            }
            TcpState::SynRcvd => {
                if h.flags & ACK != 0 && h.ack == self.tcp[i].iss.wrapping_add(1) {
                    let t = &mut self.tcp[i];
                    t.snd_una = h.ack;
                    t.snd_nxt = h.ack;
                    t.snd_wnd = h.win as u32;
                    t.state = TcpState::Established;
                    t.deadline = None;
                    t.retries = 0;
                    t.rto = INIT_RTO;
                    let (id, parent) = (t.id, t.parent);
                    if let Some(p) = parent.and_then(|p| self.idx(p)) {
                        self.tcp[p].accept_q.push_back(id);
                    }
                } else if h.flags & SYN != 0 {
                    self.tcp[i].syn_pending = true; // retransmitted SYN: answer again
                    self.tcp[i].snd_nxt = self.tcp[i].iss;
                    self.tcp_output(dev, now, i);
                    return;
                } else {
                    return;
                }
                // fall through to process any piggy-backed data below
            }
            TcpState::Listen | TcpState::Closed => return,
            _ => {}
        }

        // ---- ACK processing
        if h.flags & ACK != 0 {
            let t = &mut self.tcp[i];
            t.snd_wnd = h.win as u32;
            if seq_lt(t.snd_una, h.ack) && seq_le(h.ack, t.snd_nxt) {
                let fin_acked = t.fin_sent && h.ack == t.snd_nxt;
                let acked = h.ack.wrapping_sub(t.snd_una) as usize - fin_acked as usize;
                let n = acked.min(t.tx.len());
                t.tx.drain(..n);
                t.snd_una = h.ack;
                t.retries = 0;
                t.rto = INIT_RTO;
                t.deadline = if t.snd_una == t.snd_nxt { None } else { Some(now + t.rto) };
                if fin_acked {
                    match t.state {
                        TcpState::FinWait1 => t.state = TcpState::FinWait2,
                        TcpState::Closing => {
                            t.state = TcpState::TimeWait;
                            t.deadline = Some(now + 1500);
                        }
                        TcpState::LastAck => {
                            t.state = TcpState::Closed;
                            t.deadline = None;
                        }
                        _ => {}
                    }
                }
            }
        }

        // ---- payload (in-order only; out-of-order is dropped and re-ACKed)
        let t = &mut self.tcp[i];
        let mut need_ack = false;
        let mut fin = h.flags & FIN != 0;
        if h.flags & SYN != 0 {
            need_ack = true; // retransmitted SYN/SYN-ACK: our ACK was lost, send it again
        }
        if matches!(t.state, TcpState::Established | TcpState::FinWait1 | TcpState::FinWait2) && !h.payload.is_empty() {
            let skip = if seq_lt(h.seq, t.rcv_nxt) { t.rcv_nxt.wrapping_sub(h.seq) as usize } else { 0 };
            if seq_le(h.seq, t.rcv_nxt) && skip < h.payload.len() {
                let take = (h.payload.len() - skip).min(RX_CAP.saturating_sub(t.rx.len()));
                t.rx.extend(&h.payload[skip..skip + take]);
                t.rcv_nxt = t.rcv_nxt.wrapping_add(take as u32);
                if take < h.payload.len() - skip {
                    fin = false; // data was truncated by a full window; FIN will come again
                }
            }
            need_ack = true;
        }
        if fin {
            let fin_seq = h.seq.wrapping_add(h.payload.len() as u32);
            if fin_seq == t.rcv_nxt && !t.peer_fin {
                t.rcv_nxt = t.rcv_nxt.wrapping_add(1);
                t.peer_fin = true;
                match t.state {
                    TcpState::Established => t.state = TcpState::CloseWait,
                    TcpState::FinWait1 => t.state = TcpState::Closing,
                    TcpState::FinWait2 => {
                        t.state = TcpState::TimeWait;
                        t.deadline = Some(now + 1500);
                    }
                    _ => {}
                }
            }
            need_ack = true;
        }
        // FinWait1 -> TimeWait when our FIN was acked together with the peer's FIN
        if t.state == TcpState::Closing && t.fin_sent && t.snd_una == t.snd_nxt {
            t.state = TcpState::TimeWait;
            t.deadline = Some(now + 1500);
        }
        if need_ack {
            self.tcp_ack_now(dev, now, i);
        }
        self.tcp_output(dev, now, i);
    }
}
