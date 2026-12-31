//! The brakes. Every single deletion passes through `check` right before it happens,
//! no matter what the window showed. When in doubt, the answer is no.

use crate::places::Places;
use crate::rules::{self, Rule};
use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    NotAllowedHere,
    Link,
    Changed,
    TooRecent,
    Unreadable,
    Gone,
    AppRunning(&'static str),
    OddName,
    Failed(String),
    Partly,
    Stopped,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAllowedHere => "Stuffed never deletes from this place",
            Self::Link => "contains a link to somewhere else",
            Self::Changed => "changed since the scan",
            Self::TooRecent => "used recently",
            Self::Unreadable => "could not be read in full",
            Self::Gone => "was already gone",
            Self::AppRunning(app) => return write!(f, "{app} is running"),
            Self::OddName => "has a name or path Windows can't delete safely",
            Self::Failed(why) => why,
            Self::Partly => "only partly deleted, the rest is in use",
            Self::Stopped => "you stopped it",
        })
    }
}

/// What the person picked.
#[derive(Clone, Debug)]
pub enum Target {
    /// Something directly inside a folder that a cleaning rule covers.
    Junk { rule: usize },
    /// One of their own files, exactly as it was during the scan.
    OwnFile { len: u64, modified: SystemTime },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    pub bytes: u64,
    pub files: u64,
}

/// Files that hold a whole mailbox, password vault or virtual PC. Too easy to regret.
const PRECIOUS: &[&str] = &[
    "pst", "ost", "kdbx", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "wallet", "bak",
];

#[cfg(windows)]
fn reparse(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn reparse(_: &Metadata) -> bool {
    false
}

/// Links, junctions, and files that really live in the cloud.
fn is_link(m: &Metadata) -> bool {
    m.file_type().is_symlink() || reparse(m)
}

pub fn plain_folder(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

/// No link anywhere between `base` and `path`. `base` itself comes from Windows.
fn plain_way_down(base: &Path, path: &Path) -> Result<(), Refused> {
    let rest = path
        .strip_prefix(base)
        .map_err(|_| Refused::NotAllowedHere)?;
    let mut at = base.to_path_buf();
    let mut steps = 0;
    for c in rest.components() {
        let Component::Normal(name) = c else {
            return Err(Refused::NotAllowedHere);
        };
        at.push(name);
        steps += 1;
        let m = fs::symlink_metadata(&at).map_err(|_| Refused::Gone)?;
        if is_link(&m) {
            return Err(Refused::Link);
        }
    }
    if steps == 0 {
        return Err(Refused::NotAllowedHere);
    }
    Ok(())
}

/// The Windows shell quietly drops trailing dots and spaces, and would then act on
/// a different file. It also can't handle long paths.
fn name_is_ordinary(path: &Path) -> bool {
    let Some(full) = path.to_str() else {
        return false;
    };
    full.encode_utf16().count() < 250
        && !full.contains(['*', '?', '"', '<', '>', '|', '\0'])
        && path.components().all(|c| match c {
            Component::Normal(n) => {
                let n = n.to_string_lossy();
                !n.ends_with('.') && !n.ends_with(' ') && !(cfg!(windows) && n.contains(':'))
            }
            Component::ParentDir | Component::CurDir => false,
            _ => true,
        })
}

/// Size of a file or folder. Fails unless every part of it is readable, free of
/// links, and older than `min_age`.
fn measure(path: &Path, min_age: Duration, now: SystemTime) -> Result<Measured, Refused> {
    let mut out = Measured { bytes: 0, files: 0 };
    let mut todo: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(p) = todo.pop() {
        let m = fs::symlink_metadata(&p).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Refused::Gone,
            _ => Refused::Unreadable,
        })?;
        if is_link(&m) {
            return Err(Refused::Link);
        }
        if !min_age.is_zero() {
            // Unpacked files often keep an old "modified" date, so look at "created" too.
            let modified = m.modified().map_err(|_| Refused::Unreadable)?;
            let newest = m.created().map_or(modified, |c| c.max(modified));
            // A date in the future counts as recent.
            if now.duration_since(newest).unwrap_or_default() < min_age {
                return Err(Refused::TooRecent);
            }
        }
        if m.is_dir() {
            for e in fs::read_dir(&p).map_err(|_| Refused::Unreadable)? {
                todo.push(e.map_err(|_| Refused::Unreadable)?.path());
            }
        } else if m.is_file() {
            out.files += 1;
            out.bytes += crate::scan::size_on_disk(&p, &m);
        } else {
            return Err(Refused::NotAllowedHere);
        }
    }
    Ok(out)
}

pub fn check_junk(
    rule: &Rule,
    path: &Path,
    places: &Places,
    now: SystemTime,
) -> Result<Measured, Refused> {
    let Some(clean) = &rule.clean else {
        return Err(Refused::NotAllowedHere);
    };
    if !name_is_ordinary(path) {
        return Err(Refused::OddName);
    }
    let parent = path.parent().ok_or(Refused::NotAllowedHere)?;
    if !rules::folders(rule, places).iter().any(|f| f == parent) {
        return Err(Refused::NotAllowedHere);
    }
    let base = ["LOCAL", "LOCALLOW", "ROAMING", "PROFILE"]
        .iter()
        .filter_map(|n| places.get(n))
        .find(|b| path.starts_with(b))
        .ok_or(Refused::NotAllowedHere)?;
    plain_way_down(base, path)?;
    measure(path, Duration::from_secs(clean.min_age_days * 86_400), now)
}

/// Deleting in a synced folder deletes on every device, so Stuffed stays out.
fn is_synced(path: &Path) -> bool {
    path.components().any(|c| {
        let c = c.as_os_str().to_string_lossy().to_lowercase();
        ["onedrive", "dropbox", "google drive", "icloud"]
            .iter()
            .any(|s| c.starts_with(s))
    })
}

/// May the app offer to delete this file at all? Cheap, no disk access.
pub fn own_file_place<'a>(path: &Path, places: &'a Places) -> Option<&'a Path> {
    if places.get("ONEDRIVE").is_some_and(|o| path.starts_with(o)) || is_synced(path) {
        return None;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if PRECIOUS.contains(&ext.as_str()) || !name_is_ordinary(path) {
        return None;
    }
    places
        .personal()
        .into_iter()
        .find(|b| path.starts_with(b) && path != *b)
}

pub fn check_own_file(
    path: &Path,
    len: u64,
    modified: SystemTime,
    places: &Places,
) -> Result<Measured, Refused> {
    let base = own_file_place(path, places).ok_or(Refused::NotAllowedHere)?;
    plain_way_down(base, path)?;
    let m = fs::symlink_metadata(path).map_err(|_| Refused::Gone)?;
    if !m.is_file() {
        return Err(Refused::NotAllowedHere);
    }
    if m.len() != len || m.modified().ok() != Some(modified) {
        return Err(Refused::Changed);
    }
    Ok(Measured {
        bytes: crate::scan::size_on_disk(path, &m),
        files: 1,
    })
}
