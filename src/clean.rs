//! Finds what can go, and moves it to the Recycle Bin or deletes it for good.

use crate::places::Places;
use crate::rules::{self, RULES};
use crate::safety::{self, Measured, Refused, Target};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// The things that touch the real PC. The tests swap in their own.
pub trait Pc: Send + Sync {
    /// Move to the Recycle Bin. Must never delete for good without asking.
    fn recycle(&self, path: &Path) -> Result<(), String>;
    /// Delete for good. Only after the person said so twice.
    fn erase(&self, path: &Path) -> Result<(), String>;
    /// `None` when we can't tell, which counts as running.
    fn running(&self, exe: &str) -> Option<bool>;
    /// Close an app, given all its programs. True if it is gone. May take a while.
    fn close(&self, exes: &[&str]) -> bool;
}

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub size: Measured,
    pub target: Target,
    pub ticked: bool,
}

pub struct Group {
    pub rule: usize,
    pub items: Vec<Item>,
    /// Found, but left alone: too recent, linked or unreadable.
    pub left_alone: usize,
    /// A program that has to be closed first.
    pub blocked_by: Option<&'static str>,
}

pub fn blocked(rule: usize, pc: &dyn Pc) -> Option<&'static str> {
    let clean = RULES[rule].clean.as_ref()?;
    clean
        .close_first
        .iter()
        .copied()
        .find(|a| pc.running(a) != Some(false))
}

/// Everything cleanable on the drive or folder that was scanned.
pub fn find(root: &Path, places: &Places, pc: &dyn Pc, stop: &AtomicBool) -> Vec<Group> {
    let now = crate::now();
    let mut groups = Vec::new();
    for (i, rule) in RULES.iter().enumerate() {
        let Some(clean) = &rule.clean else { continue };
        let mut items = Vec::new();
        let mut left_alone = 0;
        for folder in rules::folders(rule, places) {
            if !folder.starts_with(root) {
                continue;
            }
            let Ok(list) = std::fs::read_dir(&folder) else {
                continue;
            };
            for e in list.flatten() {
                if stop.load(Relaxed) {
                    return groups;
                }
                let path = e.path();
                match safety::check_junk(rule, &path, places, now) {
                    Ok(size) => items.push(Item {
                        path,
                        size,
                        target: Target::Junk { rule: i },
                        ticked: clean.ticked,
                    }),
                    Err(_) => left_alone += 1,
                }
            }
        }
        if items.iter().any(|i| i.size.bytes > 0) {
            items.sort_by_key(|i| std::cmp::Reverse(i.size.bytes));
            groups.push(Group {
                rule: i,
                items,
                left_alone,
                blocked_by: blocked(i, pc),
            });
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.items.iter().map(|i| i.size.bytes).sum::<u64>()));
    groups
}

/// Never follows links, not even one that appears while it is working.
pub fn erase(path: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(path)?.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

#[derive(Default)]
pub struct Report {
    /// Deleted for good, not moved to the Recycle Bin.
    pub forever: bool,
    pub moved: Vec<PathBuf>,
    pub bytes: u64,
    pub refused: Vec<(PathBuf, Refused)>,
}

pub fn delete(
    items: &[Item],
    forever: bool,
    places: &Places,
    pc: &dyn Pc,
    done: &AtomicUsize,
    stop: &AtomicBool,
) -> Report {
    let mut report = Report {
        forever,
        ..Report::default()
    };
    for item in items {
        let result = if stop.load(Relaxed) {
            Err(Refused::Stopped)
        } else {
            delete_one(item, forever, places, pc)
        };
        match result {
            Ok(size) => {
                report.bytes += size.bytes;
                report.moved.push(item.path.clone());
            }
            Err(why) => report.refused.push((item.path.clone(), why)),
        }
        done.fetch_add(1, Relaxed);
    }
    report
}

/// Looks again right now. The list may be minutes old.
fn check(item: &Item, places: &Places) -> Result<Measured, Refused> {
    match item.target {
        Target::Junk { rule } => safety::check_junk(&RULES[rule], &item.path, places, crate::now()),
        Target::OwnFile { len, modified } => {
            safety::check_own_file(&item.path, len, modified, places)
        }
    }
}

fn delete_one(
    item: &Item,
    forever: bool,
    places: &Places,
    pc: &dyn Pc,
) -> Result<Measured, Refused> {
    if let Target::Junk { rule } = item.target
        && let Some(app) = blocked(rule, pc)
    {
        return Err(Refused::AppRunning(app));
    }
    let size = check(item, places)?;
    if forever {
        if let Err(why) = pc.erase(&item.path) {
            // A folder can lose some files before one that is in use stops it.
            return Err(match check(item, places) {
                Ok(left) if left == size => Refused::Failed(why),
                _ => Refused::Partly,
            });
        }
    } else {
        pc.recycle(&item.path).map_err(Refused::Failed)?;
    }
    if std::fs::symlink_metadata(&item.path).is_ok() {
        return Err(Refused::Failed("Windows left it in place".into()));
    }
    Ok(size)
}
