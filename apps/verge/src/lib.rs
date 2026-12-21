mod appearance;
pub mod application;
mod assets;
pub mod cli;
pub mod config;
pub mod daemon;
pub mod domain;
mod format;
mod gui;
mod i18n;
pub mod identity;
pub mod ipc;
mod kubai_icons;
pub mod mcp;
pub mod mihomo;
pub mod optimization;
mod pages;
pub mod platform;
pub mod script;
pub mod ui;
mod view;

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--core-watch") {
        if let Err(error) = mihomo::core_watch_main() {
            eprintln!("Core lease ended: {error}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--script-worker") {
        script::worker_main();
        return;
    }
    if args.get(1).map(String::as_str) == Some("cli") {
        std::process::exit(cli::run_main(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("mcp") {
        std::process::exit(mcp::run_main(&args[2..]));
    }
    gui::run();
}
