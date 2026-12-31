//! Lets the window run on Linux against a pretend PC, for development and
//! screenshots: `STUFFED_DEMO=/some/folder cargo run`. Not part of the Windows app.

use crate::clean::Pc;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub fn root() -> PathBuf {
    std::env::var_os("STUFFED_DEMO").map_or_else(|| "/nonexistent".into(), PathBuf::from)
}

pub fn now() -> SystemTime {
    let days = std::env::var("STUFFED_DEMO_DAYS")
        .ok()
        .and_then(|d| d.parse().ok())
        .unwrap_or(0);
    SystemTime::now() + Duration::from_secs(days * 86_400)
}

pub struct DemoPc;
impl Pc for DemoPc {
    fn recycle(&self, path: &Path) -> Result<(), String> {
        let bin = root().with_extension("bin");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        let n = std::fs::read_dir(&bin).map_or(0, Iterator::count);
        std::fs::rename(path, bin.join(n.to_string())).map_err(|e| e.to_string())
    }
    fn erase(&self, path: &Path) -> Result<(), String> {
        crate::clean::erase(path).map_err(|e| e.to_string())
    }
    fn running(&self, exe: &str) -> Option<bool> {
        Some(std::env::var("STUFFED_DEMO_RUNNING").is_ok_and(|r| r == exe))
    }
    fn close(&self, _: &[&str]) -> bool {
        false
    }
}

pub fn shown(p: &Path) -> String {
    let rest = p.strip_prefix(root()).unwrap_or(p).to_string_lossy();
    format!("C:\\{}", rest.replace('/', "\\"))
}
