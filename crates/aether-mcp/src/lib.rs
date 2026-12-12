//! Model Context Protocol (MCP) stdio gateway for Desqlo Aether.
//!
//! Exposes a JSON-RPC 2.0 server ([`AetherMcpServer`]) backed by an end-to-end
//! encrypted [`DesqloClient`] session over the Desqlo WebSocket relay. Every agent
//! observation (`Channel::Semantic`), leased action (`Channel::Action`), interactive shell
//! command (`Channel::Shell`), and file operation (`Channel::Files`) uses the same
//! X25519 + Ed25519 + HKDF-SHA256 + AES-256-GCM transport as the browser client.

pub mod client;
mod fleet;
pub use fleet::FleetPolicy;
pub mod tools;

pub use client::{ClientConfig, DesqloClient, DeviceSummary};
pub use tools::{AetherMcpServer, tool_definitions};
