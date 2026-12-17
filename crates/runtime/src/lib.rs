#![cfg(windows)]

//! Windows-only generated-installer runtime.

mod backup_metadata;
mod install_journal;
pub mod installer;
pub mod migration;
mod migration_registration;
pub mod model;
pub mod platform;
pub mod plugin_host;
pub mod policy;
#[cfg(test)]
mod retained_directory;
pub mod sink;
pub mod transaction;
mod uninstall_ownership;
pub mod webview;
