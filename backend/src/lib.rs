//! AMT Control: self-hosted Intel AMT management (WS-Man, KVM, SOL, USB-R).
// SQL row tuples and protocol entry points are clearer inline than behind type aliases/structs.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]
pub mod amt;
pub mod api;
pub mod app;
pub mod audit;
pub mod auth;
pub mod bulk;
pub mod config;
pub mod db;
pub mod devices;
pub mod discovery;
pub mod error;
pub mod mcp;
pub mod media;
pub mod monitoring;
pub mod notify;
pub mod pxe;
pub mod redirection;
pub mod scheduler;
pub mod security;
pub mod sessions;
pub mod settings;
