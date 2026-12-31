#![windows_subsystem = "windows"]
mod app;
mod backup;
mod editor;
mod files;
mod library;
mod online;
mod platform;
mod remote;
mod store;
mod winc;
fn main() {
    app::start()
}
