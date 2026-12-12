#![cfg(windows)]

//! Windows-only generated-installer runtime.

mod automatic_image;
mod backup_metadata;
mod install_journal;
pub mod installer;
mod manual_rollback;
pub mod migration;
pub mod model;
pub mod platform;
pub mod plugin_host;
pub mod policy;
mod registered_image;
mod shortcut_rollback;
pub mod sink;
pub mod transaction;
mod uninstall_ownership;
mod version_backups;
pub mod webview;
