#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bootstrap;

fn main() {
    bootstrap::run();
}
