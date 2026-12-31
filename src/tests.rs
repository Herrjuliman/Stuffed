//! Tries hard to make Stuffed delete the wrong thing, on a pretend PC.

use crate::clean::{self, Item, Pc};
use crate::places::Places;
use crate::rules::{self, RULES};
use crate::safety::{self, Measured, Refused, Target};
use crate::scan::{self, Progress};
use crate::ui;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

struct Fake {
    root: PathBuf,
    places: Places,
    running: Mutex<Option<&'static str>>,
    blind: bool,
    refuse: bool,
}

impl Fake {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = fs::canonicalize(std::env::temp_dir()).unwrap();
        // Windows adds \\?\ here, which real known folders never have.
        let root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"));
        let root = root.join(format!(
            "stuffed-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Relaxed)
        ));
        fs::create_dir_all(root.join("pc")).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        Self {
            places: Places::pretend(&root.join("pc")),
            root,
            running: Mutex::new(None),
            blind: false,
            refuse: false,
        }
    }
    fn user(&self, p: &str) -> PathBuf {
        self.root.join("pc/Users/Sam").join(p)
    }
    fn file(&self, p: &str, len: usize) -> PathBuf {
        let p = self.user(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![7u8; len]).unwrap();
        p
    }
    fn find(&self) -> Vec<clean::Group> {
        clean::find(
            &self.root.join("pc"),
            &self.places,
            self,
            &AtomicBool::new(false),
        )
    }
    fn delete(&self, items: &[Item]) -> clean::Report {
        self.delete_how(items, false)
    }
    fn delete_how(&self, items: &[Item], forever: bool) -> clean::Report {
        clean::delete(
            items,
            forever,
            &self.places,
            self,
            &AtomicUsize::new(0),
            &AtomicBool::new(false),
        )
    }
    fn own(&self, p: &Path) -> Item {
        let m = fs::metadata(p).unwrap();
        Item {
            path: p.to_path_buf(),
            size: Measured { bytes: 0, files: 1 },
            target: Target::OwnFile {
                len: m.len(),
                modified: m.modified().unwrap(),
            },
            ticked: true,
        }
    }
    fn junk(&self, rule: &str, p: &Path) -> Item {
        Item {
            path: p.to_path_buf(),
            size: Measured { bytes: 0, files: 0 },
            target: Target::Junk {
                rule: RULES.iter().position(|r| r.title == rule).unwrap(),
            },
            ticked: true,
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Pc for Fake {
    fn recycle(&self, path: &Path) -> Result<(), String> {
        if self.refuse {
            return Err("in use".into());
        }
        let n = fs::read_dir(self.root.join("bin")).unwrap().count();
        fs::rename(path, self.root.join("bin").join(n.to_string())).map_err(|e| e.to_string())
    }
    fn erase(&self, path: &Path) -> Result<(), String> {
        if self.refuse {
            return Err("in use".into());
        }
        clean::erase(path).map_err(|e| e.to_string())
    }
    fn running(&self, exe: &str) -> Option<bool> {
        (!self.blind).then(|| *self.running.lock().unwrap() == Some(exe))
    }
    fn close(&self, _: &[&str]) -> bool {
        false
    }
}

const CHROME: &str = "AppData/Local/Google/Chrome/User Data/Default";

fn link(to: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    #[cfg(windows)]
    {
        // A junction, which needs no special rights. mklink reads "/" as an option.
        let plain = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let out = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", &plain(at), &plain(to)])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(fs::symlink_metadata(at).unwrap().is_symlink());
    }
}

/// Wine can't make junctions. Real Windows can, so there these tests always run.
fn links_work() -> bool {
    std::env::var_os("STUFFED_TESTS_IN_WINE").is_none()
}

#[test]
fn cleans_cache_and_nothing_else() {
    let pc = Fake::new();
    let cache = pc.file(&format!("{CHROME}/Cache/Cache_Data/f_1"), 5000);
    let keep = [
        pc.file(&format!("{CHROME}/Login Data"), 10),
        pc.file(&format!("{CHROME}/Bookmarks"), 10),
        pc.file(&format!("{CHROME}/Cookies"), 10),
        pc.file("AppData/Roaming/discord/Local Storage/x", 10),
        pc.file("Documents/thesis.docx", 10),
        pc.file("Documents/Cache/photo.jpg", 10),
        pc.file("AppData/Local/Temp/fresh.tmp", 10),
    ];
    let groups = pc.find();
    assert_eq!(groups.len(), 1);
    assert_eq!(RULES[groups[0].rule].title, "Chrome cache");
    assert_eq!(
        groups[0].items[0].size,
        Measured {
            bytes: 5000,
            files: 1
        }
    );
    let r = pc.delete(&groups[0].items);
    assert_eq!((r.moved.len(), r.bytes, r.refused.len()), (1, 5000, 0));
    assert!(!cache.exists());
    assert!(pc.user(&format!("{CHROME}/Cache")).exists());
    for k in keep {
        assert!(k.exists(), "{k:?}");
    }
}

#[test]
fn fresh_temp_files_stay_until_a_week_has_passed() {
    let pc = Fake::new();
    let old = pc.file("AppData/Local/Temp/setup/data.bin", 100);
    let rule = &RULES[0];
    let item = pc.user("AppData/Local/Temp/setup");
    let at = |days: u64| {
        safety::check_junk(
            rule,
            &item,
            &pc.places,
            SystemTime::now() + Duration::from_secs(days * 86_400),
        )
    };
    assert_eq!(at(0), Err(Refused::TooRecent));
    assert_eq!(at(6), Err(Refused::TooRecent));
    assert_eq!(
        at(8),
        Ok(Measured {
            bytes: 100,
            files: 1
        })
    );
    // One new file deep inside protects the whole folder.
    let f = fs::File::options().write(true).open(&old).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(5 * 86_400))
        .unwrap();
    assert_eq!(at(8), Err(Refused::TooRecent));
}

#[test]
fn a_clock_that_is_wrong_never_makes_things_old() {
    let pc = Fake::new();
    pc.file("AppData/Local/Temp/a", 1);
    let past = SystemTime::now() - Duration::from_secs(400 * 86_400);
    let got = safety::check_junk(
        &RULES[0],
        &pc.user("AppData/Local/Temp/a"),
        &pc.places,
        past,
    );
    assert_eq!(got, Err(Refused::TooRecent));
}

#[test]
fn never_follows_links() {
    if !links_work() {
        return;
    }
    let pc = Fake::new();
    let photo = pc.file("Pictures/wedding/1.jpg", 50);
    pc.file(&format!("{CHROME}/Cache/ok"), 50);
    // A link inside the cache, a link deeper down, and a cache that is itself a link.
    link(
        &pc.user("Pictures"),
        &pc.user(&format!("{CHROME}/Cache/sneaky")),
    );
    pc.file(&format!("{CHROME}/Cache/deep/a"), 50);
    link(
        &pc.user("Pictures"),
        &pc.user(&format!("{CHROME}/Cache/deep/b")),
    );
    fs::create_dir_all(pc.user("AppData/Roaming/discord")).unwrap();
    link(
        &pc.user("Pictures"),
        &pc.user("AppData/Roaming/discord/Cache"),
    );

    let groups = pc.find();
    let titles: Vec<_> = groups.iter().map(|g| RULES[g.rule].title).collect();
    assert_eq!(titles, ["Chrome cache"]);
    assert_eq!(groups[0].items.len(), 1);
    assert_eq!(groups[0].left_alone, 2);
    for bad in ["Cache/sneaky", "Cache/deep"] {
        let i = pc.junk("Chrome cache", &pc.user(&format!("{CHROME}/{bad}")));
        assert_eq!(pc.delete(&[i]).refused[0].1, Refused::Link);
    }
    let i = pc.junk(
        "Discord cache",
        &pc.user("AppData/Roaming/discord/Cache/wedding"),
    );
    assert_eq!(pc.delete(&[i]).refused[0].1, Refused::NotAllowedHere);
    assert!(photo.exists());

    let t = scan::scan(&pc.root.join("pc"), &Progress::default()).unwrap();
    assert_eq!(t.dirs[0].total, 150, "linked files are counted once");
}

#[test]
fn a_link_swapped_in_after_the_scan_is_caught() {
    if !links_work() {
        return;
    }
    let pc = Fake::new();
    let photo = pc.file("Pictures/Cache_Data/1.jpg", 50);
    pc.file(&format!("{CHROME}/Cache/Cache_Data/f"), 50);
    let items = pc.find().remove(0).items;
    fs::remove_dir_all(pc.user(&format!("{CHROME}/Cache"))).unwrap();
    link(&pc.user("Pictures"), &pc.user(&format!("{CHROME}/Cache")));
    assert!(pc.delete(&items).moved.is_empty());
    assert!(photo.exists());
}

#[test]
fn refuses_everything_outside_the_listed_folders() {
    let pc = Fake::new();
    let bad = [
        pc.file("Documents/a.txt", 5),
        pc.file(&format!("{CHROME}/Login Data"), 5),
        pc.file(&format!("{CHROME}/Cache/x/inner"), 5), // not directly inside
        pc.user(&format!("{CHROME}/Cache")),            // the folder itself
        pc.user(&format!("{CHROME}/Cache/../Login Data")),
        pc.user(&format!("{CHROME}/Cache/..")),
        pc.user("AppData"),
        pc.user(""),
        pc.root.join("pc"),
        PathBuf::from("/"),
        PathBuf::from(""),
        PathBuf::from("relative"),
    ];
    for b in &bad {
        for (i, rule) in RULES.iter().enumerate() {
            let item = Item {
                target: Target::Junk { rule: i },
                ..pc.junk("Chrome cache", b)
            };
            assert!(
                pc.delete(&[item]).moved.is_empty(),
                "{b:?} via {}",
                rule.title
            );
        }
    }
    assert!(bad[0].exists() && bad[1].exists() && bad[2].exists());
}

#[test]
fn own_files_only_from_personal_folders_and_only_if_unchanged() {
    let pc = Fake::new();
    let ok = pc.file("Downloads/game setup.exe", 100);
    assert_eq!(pc.delete(&[pc.own(&ok)]).moved.len(), 1);

    let changed = pc.file("Downloads/movie.mkv", 100);
    let item = pc.own(&changed);
    fs::write(&changed, [1; 101]).unwrap();
    assert_eq!(pc.delete(&[item]).refused[0].1, Refused::Changed);

    for p in [
        "ntuser.dat",
        "AppData/Local/app/save.dat",
        "OneDrive/Documents/a.mp4",
        "Documents/OneDrive - School/a.mp4",
        "Documents/Dropbox/a.mp4",
        "Documents/mail.pst",
        "Documents/passwords.KDBX",
        "Documents/vm.vhdx",
    ] {
        let f = pc.file(p, 10);
        assert_eq!(
            pc.delete(&[pc.own(&f)]).refused[0].1,
            Refused::NotAllowedHere,
            "{p}"
        );
        assert!(f.exists());
    }
    // Whole folders can't pass as files.
    pc.file("Videos/clips/a", 1);
    let dir = pc.user("Videos/clips");
    assert!(pc.delete(&[pc.own(&dir)]).moved.is_empty());
    // Windows itself.
    let sys = pc.root.join("pc/Windows/explorer.exe");
    fs::create_dir_all(sys.parent().unwrap()).unwrap();
    fs::write(&sys, "x").unwrap();
    assert!(pc.delete(&[pc.own(&sys)]).moved.is_empty());
}

#[cfg(unix)] // Windows can't normally create these names.
#[test]
fn odd_names_are_refused() {
    let pc = Fake::new();
    for n in ["dot.", "space ", "sta*r", "que?ry", "quo\"te"] {
        let f = pc.file(&format!("Downloads/{n}"), 5);
        assert!(pc.delete(&[pc.own(&f)]).moved.is_empty(), "{n}");
        let f = pc.file(&format!("{CHROME}/Cache/{n}"), 5);
        let r = pc.delete(&[pc.junk("Chrome cache", &f)]);
        assert_eq!(r.refused[0].1, Refused::OddName, "{n}");
    }
}

#[test]
fn open_apps_block_cleaning() {
    let mut pc = Fake::new();
    pc.file(&format!("{CHROME}/Cache/a"), 50);
    let items = pc.find().remove(0).items;
    *pc.running.lock().unwrap() = Some("chrome.exe");
    assert_eq!(pc.find()[0].blocked_by, Some("chrome.exe"));
    assert_eq!(
        pc.delete(&items).refused[0].1,
        Refused::AppRunning("chrome.exe")
    );
    // Not being able to tell counts as running.
    *pc.running.lock().unwrap() = None;
    pc.blind = true;
    assert!(pc.delete(&items).moved.is_empty());
}

#[test]
fn reports_only_what_really_moved() {
    let mut pc = Fake::new();
    pc.file(&format!("{CHROME}/Cache/a"), 50);
    let items = pc.find().remove(0).items;
    pc.refuse = true;
    let r = pc.delete(&items);
    assert_eq!((r.bytes, r.moved.len(), r.refused.len()), (0, 0, 1));
    pc.refuse = false;
    fs::remove_file(&items[0].path).unwrap();
    assert_eq!(pc.delete(&items).refused[0].1, Refused::Gone);
}

#[test]
fn forever_skips_the_bin_and_passes_the_same_checks() {
    let mut pc = Fake::new();
    let cache = pc.file(&format!("{CHROME}/Cache/Cache_Data/f_1"), 5000);
    // Read-only files are normal in caches.
    let mut rights = fs::metadata(&cache).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&cache, rights).unwrap();
    let video = pc.file("Videos/a.mp4", 100);
    let mut items = pc.find().remove(0).items;
    items.push(pc.own(&video));

    *pc.running.lock().unwrap() = Some("chrome.exe");
    let r = pc.delete_how(&items[..1], true);
    assert_eq!(r.refused[0].1, Refused::AppRunning("chrome.exe"));
    *pc.running.lock().unwrap() = None;
    pc.refuse = true;
    let r = pc.delete_how(&items, true);
    assert_eq!((r.moved.len(), r.refused.len()), (0, 2));
    assert_eq!(r.refused[1].1, Refused::Failed("in use".into()));
    assert!(cache.exists() && video.exists());
    pc.refuse = false;

    let r = pc.delete_how(&items, true);
    assert_eq!((r.moved.len(), r.bytes, r.forever), (2, 5100, true));
    assert!(!cache.exists() && !video.exists());
    assert_eq!(fs::read_dir(pc.root.join("bin")).unwrap().count(), 0);

    let login = pc.file(&format!("{CHROME}/Login Data"), 5);
    let r = pc.delete_how(&[pc.junk("Chrome cache", &login)], true);
    assert_eq!(r.refused[0].1, Refused::NotAllowedHere);
    assert!(login.exists());
}

#[test]
fn erasing_a_folder_never_reaches_through_a_link() {
    if !links_work() {
        return;
    }
    let pc = Fake::new();
    let photo = pc.file("Pictures/1.jpg", 50);
    pc.file("Downloads/x/a", 50);
    link(&pc.user("Pictures"), &pc.user("Downloads/x/b"));
    // Straight to the deleting itself, past the check that already refuses links.
    clean::erase(&pc.user("Downloads/x")).unwrap();
    assert!(!pc.user("Downloads/x").exists() && photo.exists());
}

#[test]
fn stop_really_stops() {
    let pc = Fake::new();
    let f = pc.file("Downloads/a", 5);
    let stop = AtomicBool::new(true);
    let r = clean::delete(
        &[pc.own(&f)],
        true,
        &pc.places,
        &pc,
        &AtomicUsize::new(0),
        &stop,
    );
    assert_eq!(r.refused[0].1, Refused::Stopped);
    assert!(f.exists());
    let p = Progress::default();
    p.stop.store(true, Relaxed);
    assert!(scan::scan(&pc.root, &p).is_none());
}

#[test]
fn sizes_add_up() {
    let pc = Fake::new();
    let mut want = 0;
    for i in 0..300usize {
        pc.file(&format!("Music/{}/{}/{i}", i % 7, i % 3), i * 11);
        want += i as u64 * 11;
    }
    let big = pc.file("Videos/big.mp4", scan::BIG as usize);
    want += scan::BIG;
    let t = scan::scan(&pc.root.join("pc"), &Progress::default()).unwrap();
    assert_eq!((t.dirs[0].total, t.dirs[0].files), (want, 301));
    for d in &t.dirs {
        let kids: u64 = d.kids.iter().map(|k| t.dirs[*k as usize].total).sum();
        assert_eq!(d.total, d.own + kids);
    }
    assert_eq!(t.big.len(), 1);
    assert_eq!(t.file_path(&t.big[0]), big);
}

#[test]
fn missing_places_mean_nothing_to_clean() {
    let nowhere = Places::default();
    for r in RULES {
        assert!(rules::folders(r, &nowhere).is_empty());
    }
    assert!(safety::own_file_place(Path::new("/x/Downloads/a"), &nowhere).is_none());
}

#[test]
fn numbers_read_like_explorer() {
    assert_eq!(ui::size(0), "0 bytes");
    assert_eq!(ui::size(999), "999 bytes");
    assert_eq!(ui::size(1024), "1.00 KB");
    assert_eq!(ui::size(1536 * 1024 * 1024), "1.50 GB");
    assert_eq!(ui::size(1023 * 1024 * 1024), "1.00 GB");
    assert_eq!(ui::size(500 * 1024 * 1024), "500 MB");
    assert_eq!(ui::size(161_279_000_000 * 1049 / 1000), "157.6 GB");
    assert_eq!(ui::size(237 << 30), "237.0 GB");
    assert_eq!(ui::size(8 << 30), "8.00 GB");
    assert_eq!(ui::count(1234567), "1,234,567");
    assert_eq!(ui::count(12), "12");
}

#[cfg(windows)]
mod on_windows {
    use super::*;
    use crate::win;

    #[test]
    fn recycles_for_real() {
        let pc = Fake::new();
        let f = pc.file("Downloads/bl\u{e5}b\u{e6}r \u{1f600}.bin", 5000);
        let other = pc.file("Downloads/bl\u{e5}b\u{e6}r.bin", 5000);
        win::recycle(&f).unwrap();
        assert!(!f.exists() && other.exists());
        let folder = pc.user("Downloads");
        win::recycle(&folder).unwrap();
        assert!(!folder.exists());
        assert!(win::recycle(&folder).is_err());
        assert!(win::recycle(Path::new("relative")).is_err());
    }

    #[test]
    fn a_folder_with_a_file_in_use_is_not_called_deleted() {
        use std::os::windows::fs::OpenOptionsExt;
        let pc = Fake::new();
        pc.file(&format!("{CHROME}/Cache/x/a"), 50);
        let busy = pc.file(&format!("{CHROME}/Cache/x/b"), 50);
        pc.file(&format!("{CHROME}/Cache/x/c"), 50);
        let items = pc.find().remove(0).items;
        let open = fs::File::options()
            .read(true)
            .share_mode(1) // Others may read, not delete.
            .open(&busy)
            .unwrap();
        let r = pc.delete_how(&items, true);
        assert!(r.moved.is_empty() && busy.exists());
        assert_eq!(r.refused[0].1, Refused::Partly);
        drop(open);
        assert_eq!(pc.delete_how(&items, true).moved.len(), 1);
    }

    /// A program without a window, like an app that hides by the clock.
    #[test]
    fn closes_only_the_app_it_is_asked_to() {
        use std::os::windows::process::CommandExt;
        let pc = Fake::new();
        let start = |name: String| {
            let exe = pc.root.join(&name);
            let windows = pc_windows();
            fs::copy(windows.join("System32").join("ping.exe"), &exe).unwrap();
            let child = std::process::Command::new(&exe)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .creation_flags(0x0800_0000) // No window.
                .spawn()
                .unwrap();
            (name, child)
        };
        let (close, mut closed) = start(format!("stuffed-close-{}.exe", std::process::id()));
        let (_, mut other) = start(format!("stuffed-other-{}.exe", std::process::id()));
        assert_eq!(win::is_running(&close), Some(true));
        assert!(win::close_app(&[&close]));
        assert_eq!(win::is_running(&close), Some(false));
        let still_there = other.try_wait().unwrap().is_none();
        let _ = other.kill();
        let _ = (other.wait(), closed.wait());
        assert!(still_there);
    }

    fn pc_windows() -> PathBuf {
        Places::of_this_pc().get("WINDOWS").unwrap().to_path_buf()
    }

    #[test]
    fn asks_windows_the_right_way() {
        let p = Places::of_this_pc();
        for n in [
            "LOCAL",
            "ROAMING",
            "PROFILE",
            "DOWNLOADS",
            "WINDOWS",
            "DRIVE",
        ] {
            assert!(p.get(n).is_some_and(Path::is_dir), "{n}");
        }
        let (decimal, thousand) = win::number_marks();
        assert!(!decimal.is_alphanumeric() && Some(decimal) != thousand);
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_string_lossy().to_uppercase();
        assert_eq!(win::is_running(&me), Some(true));
        assert_eq!(win::is_running("no such program.exe"), Some(false));
        assert!(
            win::drives()
                .iter()
                .any(|d| d.total >= d.free && d.total > 0)
        );
        let pc = Fake::new();
        let f = pc.file("a", 5000);
        assert!(win::compressed_size(&f).is_some_and(|n| n > 0));
        assert_eq!(win::compressed_size(Path::new("C:\\nope\\nope")), None);
    }
}

/// `STUFFED_SCAN=/usr cargo test --release -- --ignored --nocapture`
#[cfg(target_os = "linux")]
#[test]
#[ignore = "slow, for checking accuracy and memory by hand"]
fn scan_something_big_many_times() {
    let root = PathBuf::from(std::env::var_os("STUFFED_SCAN").expect("STUFFED_SCAN"));
    let memory = || {
        let s = fs::read_to_string("/proc/self/status").unwrap();
        s.lines()
            .find(|l| l.starts_with("VmRSS"))
            .unwrap()
            .to_owned()
    };
    for i in 1..=30 {
        let start = std::time::Instant::now();
        let t = scan::scan(&root, &Progress::default()).unwrap();
        let (bytes, files) = (t.dirs[0].total, t.dirs[0].files);
        drop(t);
        if i % 10 == 0 || i == 1 {
            println!(
                "{i}: {bytes} bytes, {files} files, {:?}, {}",
                start.elapsed(),
                memory()
            );
        }
    }
}
