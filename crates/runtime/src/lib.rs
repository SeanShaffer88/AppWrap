#![cfg(windows)]

//! Windows-only generated-installer runtime.

pub mod installer;
pub mod migration;
pub mod model;
pub mod platform;
pub mod plugin_host;
pub mod policy;
pub mod sink;
pub mod transaction;
mod uninstall_ownership;
pub mod webview;
