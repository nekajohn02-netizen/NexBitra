//! # nexnet — NexBitra network stack
//!
//! Polled and allocation-based: the owner calls [`NetStack::poll`] regularly
//! (the kernel does so from its blocking helpers) and drives sockets through
//! the `tcp_*`, `udp_*`, `dns_*`, `ping_*` methods. It has no global state, so
//! the same code runs in the kernel and in host tests (two stacks wired
//! together, with optional packet loss).
#![no_std]
extern crate alloc;

pub mod stack;
pub mod wire;

pub use stack::{Config, DnsError, NetDevice, NetStack, PingReply, TcpError, TcpState};
pub use wire::{Ip, Mac};
