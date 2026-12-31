//! Walks a drive and adds up sizes. Reads names and sizes only, never file contents.

use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::SystemTime;

/// Files at least this big are listed one by one.
pub const BIG: u64 = 20 * 1024 * 1024;

pub struct Dir {
    pub name: OsString,
    pub parent: u32,
    pub kids: Vec<u32>,
    /// Size of files directly in here.
    pub own: u64,
    /// Everything in here, subfolders included.
    pub total: u64,
    pub files: u64,
}

pub struct BigFile {
    pub dir: u32,
    pub name: OsString,
    /// Space it takes on the disk.
    pub bytes: u64,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Default)]
pub struct Tree {
    pub dirs: Vec<Dir>,
    pub big: Vec<BigFile>,
    /// Folders Windows would not let us look into.
    pub closed: u64,
}

impl Tree {
    pub fn path(&self, id: u32) -> PathBuf {
        let mut names = Vec::new();
        let mut at = id;
        while at != 0 {
            let d = &self.dirs[at as usize];
            names.push(&d.name);
            at = d.parent;
        }
        let mut p = PathBuf::from(&self.dirs[0].name);
        p.extend(names.iter().rev());
        p
    }

    pub fn file_path(&self, f: &BigFile) -> PathBuf {
        self.path(f.dir).join(&f.name)
    }
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub stop: AtomicBool,
}

#[cfg(windows)]
pub fn size_on_disk(path: &Path, m: &Metadata) -> u64 {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_ACCESS: u32 = 0x40_0000;
    const SPARSE: u32 = 0x200;
    const COMPRESSED: u32 = 0x800;
    let a = m.file_attributes();
    if a & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_ACCESS) != 0 {
        return 0; // Lives in the cloud, takes no real space here.
    }
    if a & (SPARSE | COMPRESSED) != 0 {
        return crate::win::compressed_size(path).unwrap_or(m.len());
    }
    m.len()
}
#[cfg(not(windows))]
pub fn size_on_disk(_: &Path, m: &Metadata) -> u64 {
    m.len()
}

struct Queue {
    todo: Vec<(u32, PathBuf)>,
    busy: usize,
}

/// Keeps the count of busy workers right even if one of them panics.
struct Busy<'a>(&'a Mutex<Queue>, &'a Condvar);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        if let Ok(mut q) = self.0.lock() {
            q.busy -= 1;
        }
        self.1.notify_all();
    }
}

/// Returns `None` if stopped.
pub fn scan(root: &Path, progress: &Progress) -> Option<Tree> {
    let tree = Mutex::new(Tree {
        dirs: vec![Dir {
            name: root.as_os_str().to_owned(),
            parent: 0,
            kids: vec![],
            own: 0,
            total: 0,
            files: 0,
        }],
        ..Tree::default()
    });
    let queue = Mutex::new(Queue {
        todo: vec![(0, root.to_path_buf())],
        busy: 0,
    });
    let wake = Condvar::new();

    // Half the processor at most, so the rest of the PC stays usable.
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, 4);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                crate::be_polite();
                worker(&tree, &queue, &wake, progress);
            });
        }
    });
    if progress.stop.load(Relaxed) {
        return None;
    }

    let mut tree = tree.into_inner().ok()?;
    // Children always come after their parent, so one pass backwards adds it all up.
    for i in (1..tree.dirs.len()).rev() {
        let (total, files, parent) = {
            let d = &tree.dirs[i];
            (d.total, d.files, d.parent as usize)
        };
        tree.dirs[parent].total += total;
        tree.dirs[parent].files += files;
        tree.dirs[parent].kids.push(i as u32);
    }
    tree.big.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    Some(tree)
}

fn worker(tree: &Mutex<Tree>, queue: &Mutex<Queue>, wake: &Condvar, progress: &Progress) {
    loop {
        let (id, path) = {
            let mut q = queue.lock().unwrap();
            loop {
                if progress.stop.load(Relaxed) {
                    return;
                }
                if let Some(job) = q.todo.pop() {
                    q.busy += 1;
                    break job;
                }
                if q.busy == 0 {
                    return;
                }
                q = wake.wait(q).unwrap();
            }
        };
        let _busy = Busy(queue, wake);

        let mut subs = Vec::new();
        let mut big = Vec::new();
        let (mut bytes, mut files, mut closed) = (0u64, 0u64, 0u64);
        match fs::read_dir(&path) {
            Err(_) => closed += 1,
            Ok(list) => {
                for e in list {
                    if progress.stop.load(Relaxed) {
                        return;
                    }
                    // On Windows this comes along with the listing and costs nothing extra.
                    let Ok(e) = e else {
                        closed += 1;
                        continue;
                    };
                    let Ok(m) = e.metadata() else {
                        continue;
                    };
                    if m.file_type().is_symlink() {
                        continue; // Links and junctions point at things counted elsewhere.
                    }
                    if m.is_dir() {
                        subs.push(e.file_name());
                    } else {
                        let size = size_on_disk(&e.path(), &m);
                        bytes += size;
                        files += 1;
                        if size >= BIG {
                            big.push(BigFile {
                                dir: id,
                                name: e.file_name(),
                                bytes: size,
                                len: m.len(),
                                modified: m.modified().ok(),
                            });
                        }
                    }
                }
            }
        }
        progress.files.fetch_add(files, Relaxed);
        progress.bytes.fetch_add(bytes, Relaxed);

        let mut more = Vec::with_capacity(subs.len());
        {
            let mut t = tree.lock().unwrap();
            let d = &mut t.dirs[id as usize];
            d.own = bytes;
            d.total = bytes;
            d.files = files;
            t.closed += closed;
            t.big.append(&mut big);
            for name in subs {
                more.push((t.dirs.len() as u32, path.join(&name)));
                t.dirs.push(Dir {
                    name,
                    parent: id,
                    kids: vec![],
                    own: 0,
                    total: 0,
                    files: 0,
                });
            }
        }
        queue.lock().unwrap().todo.append(&mut more);
    }
}
