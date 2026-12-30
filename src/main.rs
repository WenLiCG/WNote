#![windows_subsystem = "windows"]
mod app;
mod backup;
mod files;
mod platform;
mod store;
fn main() {
    app::start()
}
