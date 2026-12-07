#![cfg(windows)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    appwrap_lib::run();
}
