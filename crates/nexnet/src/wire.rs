//! Addresses, checksums and (de)serialisation of packet headers.
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Ip(pub [u8; 4]);
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Mac(pub [u8; 6]);

impl Ip {
    pub const ANY: Ip = Ip([0; 4]);
    pub const BROADCAST: Ip = Ip([255; 4]);
    pub fn to_u32(self) -> u32 {
        u32::from_be_bytes(self.0)
    }
    pub fn from_u32(v: u32) -> Ip {
        Ip(v.to_be_bytes())
    }
    pub fn parse(s: &str) -> Option<Ip> {
        let mut out = [0u8; 4];
        let mut it = s.split('.');
        for o in out.iter_mut() {
            *o = it.next()?.parse().ok()?;
        }
        if it.next().is_some() {
            return None;
        }
        Some(Ip(out))
    }
    pub fn same_subnet(self, other: Ip, mask: Ip) -> bool {
        self.to_u32() & mask.to_u32() == other.to_u32() & mask.to_u32()
    }
}
impl fmt::Display for Ip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}.{}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}
impl Mac {
    pub const BROADCAST: Mac = Mac([0xFF; 6]);
}
impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.0;
        write!(f, "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])
    }
}

pub fn be16(b: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([b[o], b[o + 1]])
}
pub fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

pub fn csum_add(mut sum: u32, data: &[u8]) -> u32 {
    let mut i = 0;
    while i + 1 < data.len() {
        sum += ((data[i] as u32) << 8) | data[i + 1] as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    sum
}
pub fn csum_fin(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}
pub fn checksum(data: &[u8]) -> u16 {
    csum_fin(csum_add(0, data))
}
/// TCP/UDP checksum including the IPv4 pseudo-header.
pub fn l4_checksum(src: Ip, dst: Ip, proto: u8, seg: &[u8]) -> u16 {
    let mut s = csum_add(0, &src.0);
    s = csum_add(s, &dst.0);
    s += proto as u32 + seg.len() as u32;
    csum_fin(csum_add(s, seg))
}

pub const ETH_IPV4: u16 = 0x0800;
pub const ETH_ARP: u16 = 0x0806;
pub const PROTO_ICMP: u8 = 1;
pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

pub fn eth_frame(dst: Mac, src: Mac, ethertype: u16, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(14 + payload.len());
    f.extend_from_slice(&dst.0);
    f.extend_from_slice(&src.0);
    f.extend_from_slice(&ethertype.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

pub fn arp_packet(op: u16, sha: Mac, spa: Ip, tha: Mac, tpa: Ip) -> Vec<u8> {
    let mut p = Vec::with_capacity(28);
    p.extend_from_slice(&1u16.to_be_bytes());
    p.extend_from_slice(&ETH_IPV4.to_be_bytes());
    p.extend_from_slice(&[6, 4]);
    p.extend_from_slice(&op.to_be_bytes());
    p.extend_from_slice(&sha.0);
    p.extend_from_slice(&spa.0);
    p.extend_from_slice(&tha.0);
    p.extend_from_slice(&tpa.0);
    p
}

pub fn ipv4_packet(src: Ip, dst: Ip, proto: u8, id: u16, payload: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(20 + payload.len());
    p.extend_from_slice(&[0x45, 0]);
    p.extend_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&0x4000u16.to_be_bytes()); // don't fragment
    p.extend_from_slice(&[64, proto, 0, 0]);
    p.extend_from_slice(&src.0);
    p.extend_from_slice(&dst.0);
    let c = checksum(&p[..20]);
    p[10..12].copy_from_slice(&c.to_be_bytes());
    p.extend_from_slice(payload);
    p
}

pub struct Ipv4<'a> {
    pub src: Ip,
    pub dst: Ip,
    pub proto: u8,
    pub ttl: u8,
    pub payload: &'a [u8],
}

pub fn parse_ipv4(p: &[u8]) -> Option<Ipv4<'_>> {
    if p.len() < 20 || p[0] >> 4 != 4 {
        return None;
    }
    let ihl = (p[0] & 15) as usize * 4;
    let total = be16(p, 2) as usize;
    if ihl < 20 || total < ihl || total > p.len() || checksum(&p[..ihl]) != 0 {
        return None;
    }
    if be16(p, 6) & 0x3FFF != 0 {
        return None; // fragments are not supported
    }
    Some(Ipv4 { src: Ip([p[12], p[13], p[14], p[15]]), dst: Ip([p[16], p[17], p[18], p[19]]), proto: p[9], ttl: p[8], payload: &p[ihl..total] })
}

pub fn icmp_echo(request: bool, id: u16, seq: u16, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(8 + data.len());
    p.extend_from_slice(&[if request { 8 } else { 0 }, 0, 0, 0]);
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(data);
    let c = checksum(&p);
    p[2..4].copy_from_slice(&c.to_be_bytes());
    p
}

pub fn udp_datagram(src: Ip, dst: Ip, sport: u16, dport: u16, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(8 + data.len());
    p.extend_from_slice(&sport.to_be_bytes());
    p.extend_from_slice(&dport.to_be_bytes());
    p.extend_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0]);
    p.extend_from_slice(data);
    let mut c = l4_checksum(src, dst, PROTO_UDP, &p);
    if c == 0 {
        c = 0xFFFF;
    }
    p[6..8].copy_from_slice(&c.to_be_bytes());
    p
}

pub const FIN: u8 = 0x01;
pub const SYN: u8 = 0x02;
pub const RST: u8 = 0x04;
pub const PSH: u8 = 0x08;
pub const ACK: u8 = 0x10;

#[allow(clippy::too_many_arguments)]
pub fn tcp_segment(src: Ip, dst: Ip, sport: u16, dport: u16, seq: u32, ack: u32, flags: u8, win: u16, mss: Option<u16>, data: &[u8]) -> Vec<u8> {
    let hlen = if mss.is_some() { 24 } else { 20 };
    let mut p = Vec::with_capacity(hlen + data.len());
    p.extend_from_slice(&sport.to_be_bytes());
    p.extend_from_slice(&dport.to_be_bytes());
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&ack.to_be_bytes());
    p.push((hlen as u8 / 4) << 4);
    p.push(flags);
    p.extend_from_slice(&win.to_be_bytes());
    p.extend_from_slice(&[0, 0, 0, 0]);
    if let Some(m) = mss {
        p.extend_from_slice(&[2, 4]);
        p.extend_from_slice(&m.to_be_bytes());
    }
    p.extend_from_slice(data);
    let c = l4_checksum(src, dst, PROTO_TCP, &p);
    p[16..18].copy_from_slice(&c.to_be_bytes());
    p
}

pub struct TcpHdr<'a> {
    pub sport: u16,
    pub dport: u16,
    pub seq: u32,
    pub ack: u32,
    pub flags: u8,
    pub win: u16,
    pub mss: Option<u16>,
    pub payload: &'a [u8],
}

pub fn parse_tcp<'a>(src: Ip, dst: Ip, s: &'a [u8]) -> Option<TcpHdr<'a>> {
    if s.len() < 20 || l4_checksum(src, dst, PROTO_TCP, s) != 0 {
        return None;
    }
    let off = (s[12] >> 4) as usize * 4;
    if off < 20 || off > s.len() {
        return None;
    }
    let mut mss = None;
    let mut o = 20;
    while o < off {
        match s[o] {
            0 => break,
            1 => o += 1,
            k => {
                let l = *s.get(o + 1)? as usize;
                if l < 2 || o + l > off {
                    return None;
                }
                if k == 2 && l == 4 {
                    mss = Some(be16(s, o + 2));
                }
                o += l;
            }
        }
    }
    Some(TcpHdr { sport: be16(s, 0), dport: be16(s, 2), seq: be32(s, 4), ack: be32(s, 8), flags: s[13], win: be16(s, 14), mss, payload: &s[off..] })
}

// ---------------- DNS ----------------

pub fn dns_query(id: u16, name: &str) -> Option<Vec<u8>> {
    let mut p = Vec::new();
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&0x0100u16.to_be_bytes()); // recursion desired
    p.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        p.push(label.len() as u8);
        p.extend_from_slice(label.as_bytes());
    }
    p.push(0);
    p.extend_from_slice(&[0, 1, 0, 1]); // A, IN
    Some(p)
}

/// Skip a (possibly compressed) name; returns the offset after it.
fn dns_skip_name(m: &[u8], mut o: usize) -> Option<usize> {
    loop {
        let l = *m.get(o)? as usize;
        if l == 0 {
            return Some(o + 1);
        }
        if l & 0xC0 == 0xC0 {
            return Some(o + 2);
        }
        o += 1 + l;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsReply {
    Addr(Ip),
    NxDomain,
    Failure(u8),
    NoAddress,
}

/// Parse a response; returns (query id, result).
pub fn dns_parse_reply(m: &[u8]) -> Option<(u16, DnsReply)> {
    if m.len() < 12 || m[2] & 0x80 == 0 {
        return None;
    }
    let id = be16(m, 0);
    let rcode = m[3] & 15;
    if rcode == 3 {
        return Some((id, DnsReply::NxDomain));
    }
    if rcode != 0 {
        return Some((id, DnsReply::Failure(rcode)));
    }
    let (qd, an) = (be16(m, 4) as usize, be16(m, 6) as usize);
    let mut o = 12;
    for _ in 0..qd {
        o = dns_skip_name(m, o)? + 4;
    }
    for _ in 0..an {
        o = dns_skip_name(m, o)?;
        if o + 10 > m.len() {
            return None;
        }
        let (ty, class, rdlen) = (be16(m, o), be16(m, o + 2), be16(m, o + 8) as usize);
        o += 10;
        if o + rdlen > m.len() {
            return None;
        }
        if ty == 1 && class == 1 && rdlen == 4 {
            return Some((id, DnsReply::Addr(Ip([m[o], m[o + 1], m[o + 2], m[o + 3]]))));
        }
        o += rdlen; // CNAME etc: keep scanning for the A record
    }
    Some((id, DnsReply::NoAddress))
}

/// Build a response (used by tests and by NexServer's resolver service).
pub fn dns_build_reply(query: &[u8], addr: Option<Ip>) -> Vec<u8> {
    let mut r = query.to_vec();
    r[2] = 0x81;
    r[3] = if addr.is_some() { 0x80 } else { 0x83 };
    if let Some(a) = addr {
        r[6..8].copy_from_slice(&1u16.to_be_bytes());
        r.extend_from_slice(&[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        r.extend_from_slice(&a.0);
    }
    r
}

// ---------------- DHCP ----------------

pub fn dhcp_message(xid: u32, mac: Mac, msg_type: u8, requested: Option<Ip>, server: Option<Ip>) -> Vec<u8> {
    let mut p = vec![0u8; 236];
    p[0] = 1; // BOOTREQUEST
    p[1] = 1;
    p[2] = 6;
    p[4..8].copy_from_slice(&xid.to_be_bytes());
    p[10..12].copy_from_slice(&0x8000u16.to_be_bytes()); // ask for broadcast replies
    p[28..34].copy_from_slice(&mac.0);
    p.extend_from_slice(&[99, 130, 83, 99]);
    p.extend_from_slice(&[53, 1, msg_type]);
    if let Some(r) = requested {
        p.extend_from_slice(&[50, 4]);
        p.extend_from_slice(&r.0);
    }
    if let Some(s) = server {
        p.extend_from_slice(&[54, 4]);
        p.extend_from_slice(&s.0);
    }
    p.extend_from_slice(&[55, 3, 1, 3, 6]); // want: mask, router, dns
    p.push(255);
    p
}

#[derive(Debug, Clone, Default)]
pub struct DhcpReply {
    pub xid: u32,
    pub msg_type: u8,
    pub yiaddr: Ip,
    pub mask: Option<Ip>,
    pub router: Option<Ip>,
    pub dns: Option<Ip>,
    pub server: Option<Ip>,
}

pub fn parse_dhcp(m: &[u8]) -> Option<DhcpReply> {
    if m.len() < 240 || m[0] != 2 || m[236..240] != [99, 130, 83, 99] {
        return None;
    }
    let mut r = DhcpReply { xid: be32(m, 4), yiaddr: Ip([m[16], m[17], m[18], m[19]]), ..Default::default() };
    let mut o = 240;
    while o < m.len() {
        match m[o] {
            255 => break,
            0 => o += 1,
            code => {
                let l = *m.get(o + 1)? as usize;
                let v = m.get(o + 2..o + 2 + l)?;
                let ip = |v: &[u8]| (v.len() >= 4).then(|| Ip([v[0], v[1], v[2], v[3]]));
                match code {
                    53 => r.msg_type = *v.first()?,
                    1 => r.mask = ip(v),
                    3 => r.router = ip(v),
                    6 => r.dns = ip(v),
                    54 => r.server = ip(v),
                    _ => {}
                }
                o += 2 + l;
            }
        }
    }
    Some(r)
}

pub fn hex_preview(b: &[u8], n: usize) -> String {
    use core::fmt::Write;
    let mut s = String::new();
    for x in b.iter().take(n) {
        let _ = write!(s, "{:02x}", x);
    }
    s
}
