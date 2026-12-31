#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), forbid(unsafe_code))]

mod clean;
#[cfg(not(windows))]
mod demo;
mod look;
mod places;
mod rules;
mod safety;
mod scan;
#[cfg(test)]
mod tests;
mod ui;
#[cfg(windows)]
mod win;

use std::time::SystemTime;

/// Lets everything else on the PC go first.
pub fn be_polite() {
    #[cfg(windows)]
    win::lower_priority();
}

pub fn now() -> SystemTime {
    #[cfg(not(windows))]
    return demo::now();
    #[cfg(windows)]
    SystemTime::now()
}

#[cfg(windows)]
struct ThisPc;
#[cfg(windows)]
impl clean::Pc for ThisPc {
    fn recycle(&self, path: &std::path::Path) -> Result<(), String> {
        win::recycle(path)
    }
    fn erase(&self, path: &std::path::Path) -> Result<(), String> {
        clean::erase(path).map_err(|_| "in use, or Windows won't let it go".into())
    }
    fn running(&self, exe: &str) -> Option<bool> {
        win::is_running(exe)
    }
    fn close(&self, exes: &[&str]) -> bool {
        win::close_app(exes)
    }
}

fn main() {
    // Used by the automatic build to see that the finished file starts at all.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("Stuffed {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = ui::run() {
        let text = format!(
            "Stuffed could not open its window. Updating your graphics driver usually fixes this.\n\n{e}"
        );
        #[cfg(windows)]
        win::error_box(&text);
        #[cfg(not(windows))]
        eprintln!("{text}");
    }
}
