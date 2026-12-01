#![cfg_attr(
    all(windows, any(not(debug_assertions), feature = "ui-fixture")),
    windows_subsystem = "windows"
)]

mod bootstrap;

fn main() {
    bootstrap::run();
}
