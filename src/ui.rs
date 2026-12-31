//! The window.

use crate::clean::{self, Group, Item, Pc, Report};
use crate::look::*;
use crate::places::Places;
use crate::rules::{self, Book, Kind, RULES, Rule};
use crate::safety::{self, Measured, Refused, Target};
use crate::scan::{self, Progress, Tree};
use eframe::egui::{
    self, Align, Align2, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    WidgetInfo, accesskit::Role, pos2, vec2,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Stuffed")
            // Fits a small laptop with everything enlarged, taskbar included.
            .with_inner_size([940.0, 560.0])
            .with_min_inner_size([680.0, 420.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .unwrap_or_default(),
            ),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Stuffed",
        options,
        Box::new(|cc| {
            if !style(&cc.egui_ctx) {
                return Err("The fonts that come with Windows are missing.".into());
            }
            Ok(Box::new(App::new()))
        }),
    )
}

/// The marks this PC uses in numbers: before the decimals, and between thousands.
fn marks() -> (char, Option<char>) {
    #[cfg(all(windows, not(test)))]
    {
        static MARKS: std::sync::OnceLock<(char, Option<char>)> = std::sync::OnceLock::new();
        *MARKS.get_or_init(crate::win::number_marks)
    }
    #[cfg(not(all(windows, not(test))))]
    ('.', Some(','))
}

/// Same units as Windows Explorer.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut n = bytes as f64;
    let mut u = 0;
    while n >= 1000.0 && u < 4 {
        n /= 1024.0;
        u += 1;
    }
    let decimals = match n {
        _ if u == 0 => 0,
        n if n < 9.995 => 2,
        // From GB on, the first decimal is still a lot of space.
        n if n < 99.95 || u >= 3 => 1,
        _ => 0,
    };
    let number = format!("{n:.decimals$}").replace('.', &marks().0.to_string());
    format!("{number} {}", UNITS[u])
}

pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.extend(marks().1);
        }
        out.push(c);
    }
    out
}

fn items(n: u64) -> String {
    format!("{} {}", count(n), if n == 1 { "item" } else { "items" })
}

/// The name of an app that Stuffed can offer to close. Not for tools like Node, which may
/// be in the middle of something without showing it.
fn known_app(exe: &str) -> Option<&'static str> {
    Some(match exe {
        "chrome.exe" => "Chrome",
        "msedge.exe" => "Edge",
        "firefox.exe" => "Firefox",
        "brave.exe" => "Brave",
        "discord.exe" => "Discord",
        "slack.exe" => "Slack",
        "code.exe" => "VS Code",
        "steam.exe" | "steamwebhelper.exe" => "Steam",
        _ => return None,
    })
}

fn app_name(exe: &str) -> &str {
    known_app(exe).unwrap_or(exe.trim_end_matches(".exe"))
}

/// All programs that belong to an app.
fn programs_of(app: &str) -> Vec<&'static str> {
    let mut all: Vec<_> = RULES
        .iter()
        .filter_map(|r| r.clean.as_ref())
        .flat_map(|c| c.close_first)
        .copied()
        .filter(|e| known_app(e) == Some(app))
        .collect();
    all.dedup();
    all
}

// ---- State ------------------------------------------------------------------------

struct Disk {
    root: PathBuf,
    name: String,
    total: u64,
    free: u64,
}

impl Disk {
    fn room(&self) -> String {
        format!("{} free of {}", size(self.free), size(self.total))
    }
    fn used_part(&self) -> f32 {
        (self.total.saturating_sub(self.free) as f64 / self.total.max(1) as f64) as f32
    }
}

fn disks() -> Vec<Disk> {
    #[cfg(windows)]
    return crate::win::drives()
        .into_iter()
        .map(|d| Disk {
            name: d.root.to_string_lossy().trim_end_matches('\\').to_owned(),
            root: d.root,
            total: d.total,
            free: d.free,
        })
        .collect();
    #[cfg(not(windows))]
    vec![Disk {
        root: crate::demo::root(),
        name: "C:".into(),
        total: 511_000_000_000,
        free: 23_600_000_000,
    }]
}

struct FileRow {
    item: Item,
    rule: &'static Rule,
    /// One of the person's own files, in a place where deleting is allowed.
    can_delete: bool,
}

enum Goto {
    Folder(u32),
    File(PathBuf),
    Nowhere,
}

struct Row {
    name: String,
    bytes: u64,
    rule: Option<&'static Rule>,
    to: Goto,
}

struct Found {
    disk: usize,
    tree: Tree,
    groups: Vec<Group>,
    files: Vec<FileRow>,
}

struct View {
    found: Found,
    folder: u32,
    rows: Vec<Row>,
    outdated: bool,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Clean,
    Folders,
    Files,
}

/// The question before deleting.
#[derive(PartialEq, Clone, Copy)]
enum Ask {
    No,
    /// Recycle Bin or for good?
    How,
    /// For good. Are you sure?
    Forever,
}

struct Scan {
    progress: Arc<Progress>,
    answer: mpsc::Receiver<Option<Found>>,
    thread: Option<JoinHandle<()>>,
}

enum Job {
    None,
    Scan {
        scan: Scan,
        disk: usize,
    },
    Delete {
        forever: bool,
        done: Arc<AtomicUsize>,
        total: usize,
        stop: Arc<AtomicBool>,
        answer: mpsc::Receiver<Report>,
        thread: Option<JoinHandle<()>>,
    },
}

/// The question about apps that are in the way.
struct Closing {
    apps: Vec<&'static str>,
    /// Said yes once, and is asked if they are sure.
    sure: bool,
    /// Under way. Answers when done.
    answer: Option<mpsc::Receiver<()>>,
    /// Tried, but these apps stayed open.
    stayed: bool,
    looked: f64,
}

impl Closing {
    fn new(apps: Vec<&'static str>) -> Option<Self> {
        (!apps.is_empty()).then_some(Self {
            apps,
            sure: false,
            answer: None,
            stayed: false,
            looked: 0.0,
        })
    }
}

struct App {
    places: Arc<Places>,
    pc: Arc<dyn Pc>,
    disks: Vec<Disk>,
    job: Job,
    view: Option<View>,
    /// A quiet scan after deleting. The old list stays in use until it is done.
    refresh: Option<Scan>,
    search: String,
    tab: Tab,
    asking: Ask,
    closing: Option<Closing>,
    report: Option<Report>,
    trouble: Option<String>,
    /// Was the window in front, and when did we last look at what is running?
    focused: bool,
    looked: f64,
}

fn list_files(tree: &Tree, book: &Book, places: &Places) -> Vec<FileRow> {
    let mut files: Vec<_> = tree
        .big
        .iter()
        .map(|f| {
            let path = tree.file_path(f);
            let rule = book.explain(&path);
            let can_delete = rule.kind == Kind::Yours
                && f.modified.is_some()
                && safety::own_file_place(&path, places).is_some();
            FileRow {
                item: Item {
                    path,
                    size: Measured {
                        bytes: f.bytes,
                        files: 1,
                    },
                    target: Target::OwnFile {
                        len: f.len,
                        modified: f.modified.unwrap_or(std::time::UNIX_EPOCH),
                    },
                    ticked: false,
                },
                rule,
                can_delete,
            }
        })
        .collect();
    // What can be picked comes first. Both halves stay sorted by size.
    files.sort_by_key(|f| !f.can_delete);
    files
}

fn rows_of(tree: &Tree, folder: u32, book: &Book) -> Vec<Row> {
    let dir = &tree.dirs[folder as usize];
    let base = tree.path(folder);
    let mut rows: Vec<Row> = dir
        .kids
        .iter()
        .map(|k| {
            let d = &tree.dirs[*k as usize];
            Row {
                name: d.name.to_string_lossy().into_owned(),
                bytes: d.total,
                rule: Some(book.explain(&base.join(&d.name))),
                to: Goto::Folder(*k),
            }
        })
        .collect();
    let mut rest = dir.own;
    for f in tree.big.iter().filter(|f| f.dir == folder) {
        rest = rest.saturating_sub(f.bytes);
        let path = base.join(&f.name);
        rows.push(Row {
            name: f.name.to_string_lossy().into_owned(),
            bytes: f.bytes,
            rule: Some(book.explain(&path)),
            to: Goto::File(path),
        });
    }
    if rest > 0 {
        rows.push(Row {
            name: "Smaller files in this folder".into(),
            bytes: rest,
            rule: None,
            to: Goto::Nowhere,
        });
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.bytes));
    rows
}

impl View {
    fn open(&mut self, folder: u32, book: &Book) {
        self.folder = folder;
        self.rows = rows_of(&self.found.tree, folder, book);
    }

    fn picked(&self) -> impl Iterator<Item = &Item> {
        let junk = self
            .found
            .groups
            .iter()
            .filter(|g| g.blocked_by.is_none())
            .flat_map(|g| &g.items);
        let own = self
            .found
            .files
            .iter()
            .filter(|f| f.can_delete)
            .map(|f| &f.item);
        junk.chain(own).filter(|i| i.ticked)
    }

    /// Takes away what is gone, and unpicks what could not be deleted.
    fn settle(&mut self, report: &Report) {
        use std::collections::HashSet;
        let mut gone: HashSet<&Path> = report.moved.iter().map(PathBuf::as_path).collect();
        let mut stuck: HashSet<&Path> = HashSet::new();
        for (path, why) in &report.refused {
            match why {
                Refused::Gone => gone.insert(path),
                Refused::Stopped => false,
                Refused::Partly => {
                    self.outdated = true;
                    stuck.insert(path)
                }
                _ => stuck.insert(path),
            };
        }
        let junk = self.found.groups.iter_mut().flat_map(|g| &mut g.items);
        let own = self.found.files.iter_mut().map(|f| &mut f.item);
        for i in junk.chain(own) {
            i.ticked &= !stuck.contains(i.path.as_path());
        }
        for g in &mut self.found.groups {
            g.items.retain(|i| !gone.contains(i.path.as_path()));
        }
        self.found.groups.retain(|g| !g.items.is_empty());
        self.found
            .files
            .retain(|f| !f.item.path.ancestors().any(|a| gone.contains(a)));
        self.outdated |= !gone.is_empty();
    }

    /// Swaps in a new scan, but stays in the same folder with the same things picked.
    /// Whatever is new starts out unpicked.
    fn renew(&mut self, mut found: Found, book: &Book) {
        // One of the person's own files only counts as the same if it didn't change.
        let stamp = |i: &Item| match i.target {
            Target::OwnFile { len, modified } => Some((len, modified)),
            Target::Junk { .. } => None,
        };
        let old = &self.found;
        let ticked: std::collections::HashMap<_, _> = old
            .groups
            .iter()
            .flat_map(|g| &g.items)
            .chain(old.files.iter().map(|f| &f.item))
            .filter(|i| i.ticked)
            .map(|i| (i.path.clone(), stamp(i)))
            .collect();
        let junk = found.groups.iter_mut().flat_map(|g| &mut g.items);
        for i in junk.chain(found.files.iter_mut().map(|f| &mut f.item)) {
            i.ticked = ticked.get(&i.path) == Some(&stamp(i));
        }

        let mut names = Vec::new();
        let mut at = self.folder;
        while at != 0 {
            let dir = &old.tree.dirs[at as usize];
            names.push(&dir.name);
            at = dir.parent;
        }
        for name in names.iter().rev() {
            let dirs = &found.tree.dirs;
            let same = |k: &&u32| dirs[**k as usize].name == **name;
            match dirs[at as usize].kids.iter().find(same) {
                Some(k) => at = *k,
                None => break, // Gone now, so stay in the folder it was in.
            }
        }
        self.found = found;
        self.outdated = false;
        self.open(at, book);
    }
}

impl App {
    fn new() -> Self {
        #[cfg(windows)]
        let (places, pc): (_, Arc<dyn Pc>) = (Places::of_this_pc(), Arc::new(crate::ThisPc));
        #[cfg(not(windows))]
        let (places, pc): (_, Arc<dyn Pc>) = (
            Places::pretend(&crate::demo::root()),
            Arc::new(crate::demo::DemoPc),
        );
        Self::with(places, pc, disks())
    }

    fn with(places: Places, pc: Arc<dyn Pc>, disks: Vec<Disk>) -> Self {
        Self {
            places: Arc::new(places),
            pc,
            disks,
            job: Job::None,
            view: None,
            refresh: None,
            search: String::new(),
            tab: Tab::Clean,
            asking: Ask::No,
            closing: None,
            report: None,
            trouble: None,
            focused: true,
            looked: 0.0,
        }
    }

    fn start_scan(&mut self, disk: usize) {
        self.stop_refresh();
        self.view = None;
        self.report = None;
        self.trouble = None;
        self.asking = Ask::No;
        self.tab = Tab::Clean;
        self.search.clear();
        self.closing = Closing::new(self.open_apps(&self.disks[disk].root));
        let scan = self.scan(disk);
        self.job = Job::Scan { scan, disk };
    }

    fn scan(&self, disk: usize) -> Scan {
        let progress = Arc::new(Progress::default());
        let (tx, answer) = mpsc::channel();
        let (p, places, pc) = (progress.clone(), self.places.clone(), self.pc.clone());
        let root = self.disks[disk].root.clone();
        let thread = std::thread::spawn(move || {
            crate::be_polite();
            let found = scan::scan(&root, &p).and_then(|tree| {
                let groups = clean::find(&root, &places, &*pc, &p.stop);
                let files = list_files(&tree, &Book::new(&places), &places);
                (!p.stop.load(Relaxed)).then_some(Found {
                    disk,
                    tree,
                    groups,
                    files,
                })
            });
            let _ = tx.send(found);
        });
        Scan {
            progress,
            answer,
            thread: Some(thread),
        }
    }

    fn start_refresh(&mut self) {
        self.stop_refresh();
        if let Some(disk) = self.view.as_ref().map(|v| v.found.disk) {
            self.refresh = Some(self.scan(disk));
        }
    }

    fn stop_refresh(&mut self) {
        if let Some(s) = self.refresh.take() {
            s.progress.stop.store(true, Relaxed);
        }
    }

    fn check_refresh(&mut self, ctx: &egui::Context) {
        let Some(s) = &self.refresh else { return };
        ctx.request_repaint_after(Duration::from_millis(250));
        // What a question is about must not change while it is on screen.
        if self.asking != Ask::No || !matches!(self.job, Job::None) {
            return;
        }
        let found = match s.answer.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
            Ok(found) => found,
        };
        self.refresh = None;
        if let (Some(found), Some(v)) = (found, &mut self.view) {
            v.renew(found, &Book::new(&self.places));
            self.disks = disks_keeping(std::mem::take(&mut self.disks));
            self.recheck_running();
        }
    }
    /// Apps that are open and keep their junk locked on this drive.
    fn open_apps(&self, root: &Path) -> Vec<&'static str> {
        let mut apps = Vec::new();
        for rule in RULES {
            let Some(clean) = &rule.clean else { continue };
            let names = clean.close_first.iter().filter_map(|e| known_app(e));
            if clean.close_first.is_empty()
                || !rules::folders(rule, &self.places)
                    .iter()
                    .any(|f| f.starts_with(root))
            {
                continue;
            }
            for name in names {
                if !apps.contains(&name) && self.is_open(name) {
                    apps.push(name);
                }
            }
        }
        apps
    }

    fn is_open(&self, app: &str) -> bool {
        programs_of(app)
            .iter()
            .any(|e| self.pc.running(e) != Some(false))
    }

    fn start_closing(&mut self) {
        let Some(c) = &mut self.closing else { return };
        let (tx, answer) = mpsc::channel();
        let (pc, apps) = (self.pc.clone(), c.apps.clone());
        c.answer = Some(answer);
        std::thread::spawn(move || {
            std::thread::scope(|s| {
                for app in apps {
                    let pc = &pc;
                    s.spawn(move || pc.close(&programs_of(app)));
                }
            });
            let _ = tx.send(());
        });
    }

    fn start_delete(&mut self, forever: bool) {
        let Some(view) = &self.view else { return };
        let picked: Vec<Item> = view.picked().cloned().collect();
        if picked.is_empty() {
            return;
        }
        self.stop_refresh();
        let done = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let total = picked.len();
        let (tx, answer) = mpsc::channel();
        let (d, s, places, pc) = (
            done.clone(),
            stop.clone(),
            self.places.clone(),
            self.pc.clone(),
        );
        let thread = std::thread::spawn(move || {
            let _ = tx.send(clean::delete(&picked, forever, &places, &*pc, &d, &s));
        });
        self.job = Job::Delete {
            forever,
            done,
            total,
            stop,
            answer,
            thread: Some(thread),
        };
    }

    fn check_job(&mut self, ctx: &egui::Context) {
        use mpsc::TryRecvError::{Disconnected, Empty};
        const CRASHED: &str = "Something went wrong and Stuffed stopped. Please scan again.";
        match &self.job {
            Job::None => return,
            Job::Scan { scan, .. } => match scan.answer.try_recv() {
                Err(Empty) => {}
                Ok(None) => self.job = Job::None,
                Ok(Some(found)) => {
                    self.job = Job::None;
                    self.disks = disks_keeping(std::mem::take(&mut self.disks));
                    let rows = rows_of(&found.tree, 0, &Book::new(&self.places));
                    self.view = Some(View {
                        found,
                        folder: 0,
                        rows,
                        outdated: false,
                    });
                }
                Err(Disconnected) => {
                    self.job = Job::None;
                    self.trouble = Some(CRASHED.into());
                }
            },
            Job::Delete { answer, .. } => match answer.try_recv() {
                Err(Empty) => {}
                Ok(report) => {
                    self.job = Job::None;
                    if let Some(v) = &mut self.view {
                        v.settle(&report);
                    }
                    self.report = Some(report);
                    self.disks = disks_keeping(std::mem::take(&mut self.disks));
                    self.recheck_running();
                    if self.view.as_ref().is_some_and(|v| v.outdated) {
                        self.start_refresh();
                    }
                }
                Err(Disconnected) => {
                    // We can't be sure what was moved, so don't show an old list.
                    self.job = Job::None;
                    self.view = None;
                    self.trouble = Some(CRASHED.into());
                }
            },
        }
        // Only wakes up while something is going on. Idle, Stuffed uses no processor.
        ctx.request_repaint_after(Duration::from_millis(120));
    }

    /// Notices when a program that was in the way is closed, and when the Recycle Bin
    /// was emptied, so nobody has to press a button for it.
    fn keep_fresh(&mut self, ctx: &egui::Context) {
        let (focused, time) = ctx.input(|i| (i.focused, i.time));
        let came_back = focused && !self.focused;
        self.focused = focused;
        // What a question is about must not change while it is on screen.
        if !matches!(self.job, Job::None) || self.asking != Ask::No {
            return;
        }
        if came_back {
            self.disks = disks_keeping(std::mem::take(&mut self.disks));
        }
        let Some(v) = &self.view else { return };
        let locked = v.found.groups.iter().any(|g| g.blocked_by.is_some());
        if came_back || (locked && time - self.looked >= 2.0) {
            self.looked = time;
            self.recheck_running();
        }
        if locked {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    fn recheck_running(&mut self) {
        if let Some(v) = &mut self.view {
            for g in &mut v.found.groups {
                g.blocked_by = clean::blocked(g.rule, &*self.pc);
            }
        }
    }
}

/// Fresh numbers for free space, but the same drives in the same order.
fn disks_keeping(mut old: Vec<Disk>) -> Vec<Disk> {
    for fresh in disks() {
        if let Some(d) = old.iter_mut().find(|d| d.root == fresh.root) {
            (d.total, d.free) = (fresh.total, fresh.free);
        }
    }
    old
}

// ---- Screens ----------------------------------------------------------------------

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.screens(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.stop_refresh();
        // Finish the item in hand and stop there, never halfway through one.
        let thread = match &mut self.job {
            Job::None => None,
            Job::Scan { scan, .. } => {
                scan.progress.stop.store(true, Relaxed);
                scan.thread.take()
            }
            Job::Delete { stop, thread, .. } => {
                stop.store(true, Relaxed);
                thread.take()
            }
        };
        if let Some(t) = thread {
            let _ = t.join();
        }
    }
}

impl App {
    fn screens(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.check_job(&ctx);
        self.check_refresh(&ctx);
        self.keep_fresh(&ctx);
        if self.view.is_some() {
            self.header(ui);
            self.footer(ui);
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ui, |ui| match (&self.job, &self.view) {
                (Job::Scan { .. }, _) => self.scanning(ui),
                (_, None) => self.welcome(ui),
                _ => match self.tab {
                    Tab::Clean => self.clean_tab(ui),
                    Tab::Folders => self.folders_tab(ui),
                    Tab::Files => self.files_tab(ui),
                },
            });
        if matches!(self.job, Job::Delete { .. }) {
            self.deleting(&ctx);
        } else if self.closing.is_some() {
            self.ask_to_close(&ctx);
        } else if self.asking != Ask::No {
            self.ask(&ctx);
        } else if self.report.is_some() {
            self.show_report(&ctx);
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let mut scan = None;
        ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(36.0);
            let stuffed = self
                .disks
                .iter()
                .any(|d| d.free as f64 / (d.total as f64) < 0.15);
            let title = if stuffed {
                "Your disk is stuffed. Here's why."
            } else {
                "Not stuffed yet. Take a look inside."
            };
            ui.label(RichText::new(title).font(bold(30.0)));
            ui.label(soft("Pick a drive to see what is taking the space.").size(16.0));
            ui.add_space(20.0);
            if let Some(t) = &self.trouble {
                ui.label(RichText::new(t).color(PINK));
                ui.add_space(8.0);
            }
            if self.disks.is_empty() {
                ui.label("Stuffed could not find any drives.");
            }
            for (i, d) in self.disks.iter().enumerate() {
                card(ui, Margin::same(18), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&d.name).font(bold(22.0)));
                        ui.label(soft(d.room()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if filled(ui, true, format!("Scan {}", d.name), BLUE) {
                                scan = Some(i);
                            }
                        });
                    });
                    ui.add_space(6.0);
                    gauge(ui, d.used_part());
                });
                ui.add_space(6.0);
            }
            ui.add_space(12.0);
            ui.label(
                soft("Scanning only looks. Nothing is deleted until you pick it and confirm.")
                    .small(),
            );
            let repo = env!("CARGO_PKG_REPOSITORY");
            if !repo.is_empty() {
                let link = ui
                    .link("Check for updates")
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    #[cfg(windows)]
                    crate::win::open_page(&format!("{repo}/releases/latest"));
                }
            }
            ui.label(soft(concat!("Version ", env!("CARGO_PKG_VERSION"))).small());
        });
        if let Some(i) = scan {
            self.start_scan(i);
        }
    }

    fn scanning(&self, ui: &mut Ui) {
        let Job::Scan { scan, disk } = &self.job else {
            return;
        };
        let progress = &scan.progress;
        let d = &self.disks[*disk];
        let used = d.total.saturating_sub(d.free).max(1);
        let seen = progress.bytes.load(Relaxed);
        ui.add_space(36.0);
        ui.label(RichText::new(format!("Looking through {}", d.name)).font(bold(28.0)));
        ui.add_space(14.0);
        bar(ui, (seen as f32 / used as f32).min(0.99), 8.0, BLUE);
        ui.add_space(6.0);
        ui.label(soft(format!(
            "{} files, {} so far",
            count(progress.files.load(Relaxed)),
            size(seen)
        )));
        ui.add_space(14.0);
        if progress.stop.load(Relaxed) {
            ui.label(soft("Stopping…"));
        } else if ui.button("Stop").clicked() {
            progress.stop.store(true, Relaxed);
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let mut rescan = None;
        let margin = Margin {
            left: 24,
            right: 24,
            top: 14,
            bottom: 0,
        };
        egui::Panel::top("header")
            .frame(Frame::new().fill(BG).inner_margin(margin))
            .show(ui, |ui| {
                let Some(v) = &self.view else { return };
                let d = &self.disks[v.found.disk];
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.name).font(bold(24.0)));
                    ui.label(soft(d.room()));
                    if self.refresh.is_some() {
                        ui.label(RichText::new("Updating…").color(BLUE));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Scan again").clicked() {
                            rescan = Some(v.found.disk);
                        }
                        for (i, o) in self.disks.iter().enumerate().rev() {
                            if i != v.found.disk && ui.button(format!("Scan {}", o.name)).clicked()
                            {
                                rescan = Some(i);
                            }
                        }
                    });
                });
                ui.add_space(2.0);
                gauge(ui, d.used_part());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 26.0;
                    for (tab, name) in [
                        (Tab::Clean, "Clean up"),
                        (Tab::Folders, "What's using space"),
                        (Tab::Files, "Biggest files"),
                    ] {
                        if tab_button(ui, name, self.tab == tab) {
                            self.tab = tab;
                        }
                    }
                });
            });
        if let Some(i) = rescan {
            self.start_scan(i);
        }
    }

    fn footer(&mut self, ui: &mut Ui) {
        let Some(v) = &self.view else { return };
        let (n, bytes) = v
            .picked()
            .fold((0u64, 0u64), |(n, b), i| (n + 1, b + i.size.bytes));
        let mut ask = false;
        egui::Panel::bottom("footer")
            .frame(
                Frame::new()
                    .fill(CARD)
                    .inner_margin(Margin::symmetric(24, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if n == 0 {
                        ui.label(soft("Nothing picked"));
                    } else {
                        ui.label(RichText::new(size(bytes)).font(bold(20.0)));
                        ui.label(soft(format!("picked, {}", items(n))));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ask = filled(ui, n > 0, "Delete", PINK);
                    });
                });
            });
        if ask {
            // A program may have been opened since the list was made.
            self.recheck_running();
            if self.view.as_ref().is_some_and(|v| v.picked().count() > 0) {
                self.asking = Ask::How;
            }
        }
    }

    fn clean_tab(&mut self, ui: &mut Ui) {
        let mut show = None;
        let mut close = None;
        let Some(v) = &mut self.view else { return };
        ScrollArea::vertical()
            .id_salt("clean")
            .auto_shrink(false)
            .show(ui, |ui| {
                if v.found.groups.is_empty() {
                    ui.add_space(24.0);
                    ui.label(RichText::new("Nothing to clean here.").font(bold(22.0)));
                    ui.label(soft("The other two tabs show what is taking the space."));
                    return;
                }
                ui.label(soft("Safe to delete. Apps make these again by themselves."));
                for g in &mut v.found.groups {
                    if group_card(ui, g, &mut show) {
                        close = g.blocked_by.and_then(known_app);
                    }
                }
            });
        if let Some(app) = close {
            self.closing = Closing::new(vec![app]);
        }
        reveal(show);
    }

    fn files_tab(&mut self, ui: &mut Ui) {
        let mut show = None;
        let Some(v) = &mut self.view else { return };
        if v.found.files.is_empty() {
            ui.label("No single file here is bigger than 20 MB.");
            return;
        }
        ui.label(soft(
            "Pick your own files if you don't need them. The locked ones belong to Windows or an app.",
        ));
        ui.horizontal(|ui| {
            let clear = 96.0 + ui.spacing().item_spacing.x;
            let room = if self.search.is_empty() { 0.0 } else { clear };
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search by name or folder")
                    .margin(Margin::symmetric(12, 8))
                    .desired_width(ui.available_width() - room),
            );
            if !self.search.is_empty() && plain(ui, "Clear") {
                self.search.clear();
            }
        });
        let words = self.search.to_lowercase();
        let hits: Vec<usize> = (0..v.found.files.len())
            .filter(|i| {
                let path = shown(&v.found.files[*i].item.path).to_lowercase();
                words.split_whitespace().all(|w| path.contains(w))
            })
            .collect();
        if hits.is_empty() {
            ui.add_space(8.0);
            ui.label("No big file matches that.");
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        ScrollArea::vertical()
            // A new search starts at the top.
            .id_salt(("files", &self.search))
            .auto_shrink(false)
            .show_rows(ui, FILE_ROW, hits.len(), |ui, range| {
                for i in &hits[range] {
                    file_row(ui, &mut v.found.files[*i], &mut show);
                }
            });
        reveal(show);
    }

    fn folders_tab(&mut self, ui: &mut Ui) {
        let mut open = None;
        let mut show = None;
        let Some(v) = &self.view else { return };
        let tree = &v.found.tree;
        let here = &tree.dirs[v.folder as usize];
        ui.horizontal_wrapped(|ui| {
            let mut trail = vec![v.folder];
            while let Some(&id) = trail.last()
                && id != 0
            {
                trail.push(tree.dirs[id as usize].parent);
            }
            for (n, id) in trail.iter().rev().enumerate() {
                if n > 0 {
                    ui.label(soft("›"));
                }
                let name = if *id == 0 {
                    self.disks[v.found.disk].name.clone()
                } else {
                    tree.dirs[*id as usize].name.to_string_lossy().into_owned()
                };
                if *id == v.folder {
                    ui.label(RichText::new(name).font(bold(15.0)));
                } else if ui.link(name).clicked() {
                    open = Some(*id);
                }
            }
            ui.label(soft(format!(
                "{} in {} files",
                size(here.total),
                count(here.files)
            )));
        });
        if v.outdated && self.refresh.is_none() {
            ui.label(
                RichText::new("Sizes are from before you deleted. Scan again to update them.")
                    .small()
                    .color(AMBER),
            );
        }
        if v.folder == 0 {
            let d = &self.disks[v.found.disk];
            let used = d.total.saturating_sub(d.free);
            let unseen = used.saturating_sub(here.total);
            if tree.closed > 0 {
                let mut t = format!(
                    "Windows keeps {} {} closed to apps",
                    count(tree.closed),
                    if tree.closed == 1 {
                        "folder"
                    } else {
                        "folders"
                    }
                );
                if unseen > scan::BIG && !v.outdated {
                    t += &format!(", so about {} is not shown", size(unseen));
                }
                ui.label(soft(t + ".").small());
            }
        }
        ui.add_space(4.0);
        let top = v.rows.first().map_or(1, |r| r.bytes).max(1);
        ScrollArea::vertical()
            .id_salt(v.folder)
            .auto_shrink(false)
            .show_rows(ui, FOLDER_ROW, v.rows.len(), |ui, range| {
                for line in &v.rows[range] {
                    if folder_row(ui, line, top) {
                        match &line.to {
                            Goto::Folder(id) => open = Some(*id),
                            Goto::File(p) => show = Some(p.clone()),
                            Goto::Nowhere => {}
                        }
                    }
                }
            });
        if let Some(id) = open {
            let book = Book::new(&self.places);
            if let Some(v) = &mut self.view {
                v.open(id, &book);
            }
        }
        reveal(show);
    }

    fn ask_to_close(&mut self, ctx: &egui::Context) {
        let time = ctx.input(|i| i.time);
        let Some(mut c) = self.closing.take() else {
            return;
        };
        let done = c
            .answer
            .as_ref()
            .is_some_and(|a| a.try_recv() != Err(mpsc::TryRecvError::Empty));
        // Apps the person closes themselves disappear from the list.
        if done || time - c.looked >= 1.0 {
            c.looked = time;
            c.apps.retain(|a| self.is_open(a));
            if c.apps.is_empty() {
                self.recheck_running();
                return;
            }
        }
        if done {
            (c.answer, c.sure, c.stayed) = (None, false, true);
        }
        ctx.request_repaint_after(Duration::from_millis(250));

        let busy = c.answer.is_some();
        let (mut cancel, mut next) = (false, false);
        let answer = modal(ctx, "close").show(ctx, |ui| {
            ui.set_width(440.0);
            let (title, text) = if busy {
                ("Closing…", "This can take a few seconds.")
            } else if c.sure {
                ("Are you sure?", "Save what you are doing in these apps first.")
            } else if c.stayed {
                (
                    "Still open",
                    "They may be asking you something. Answer there, or close them yourself.",
                )
            } else {
                (
                    "Close these apps?",
                    "Their junk can't be deleted while they are open. You can also close them yourself.",
                )
            };
            ui.label(RichText::new(title).font(bold(22.0)));
            ui.label(soft(text));
            ui.add_space(6.0);
            for app in &c.apps {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, AMBER);
                    ui.label(RichText::new(*app).font(bold(16.0)));
                });
            }
            ui.add_space(10.0);
            if busy {
                return;
            }
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if c.sure {
                        // The other way around, so a double click never closes anything.
                        cancel = ui
                            .add(egui::Button::new("Cancel").min_size(vec2(170.0, 36.0)))
                            .clicked();
                        next = filled(ui, true, "Yes, close them", PINK);
                    } else {
                        let text = if c.stayed { "Try again" } else { "Close them for me" };
                        next = filled(ui, true, text, BLUE);
                        cancel = plain(ui, "Cancel");
                    }
                });
            });
        });
        if !busy && (cancel || answer.should_close()) {
            return;
        }
        let go = next && c.sure;
        c.sure |= next;
        self.closing = Some(c);
        if go {
            self.start_closing();
        }
    }

    fn ask(&mut self, ctx: &egui::Context) {
        let Some(v) = &self.view else {
            self.asking = Ask::No;
            return;
        };
        let sure = self.asking == Ask::Forever;
        let (mut bin, mut forever, mut close) = (false, false, false);
        let answer = modal(ctx, "ask").show(ctx, |ui| {
            ui.set_width(440.0);
            let total: u64 = v.picked().map(|i| i.size.bytes).sum();
            let title = if sure {
                format!("Delete {} forever?", size(total))
            } else {
                format!("Delete {}?", size(total))
            };
            ui.label(RichText::new(title).font(bold(22.0)));
            ui.add_space(4.0);
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for g in v.found.groups.iter().filter(|g| g.blocked_by.is_none()) {
                    let (n, b) = g
                        .items
                        .iter()
                        .filter(|i| i.ticked)
                        .fold((0u64, 0u64), |(n, b), i| (n + 1, b + i.size.bytes));
                    if n > 0 {
                        two(ui, RULES[g.rule].title, &size(b));
                    }
                }
                let own: Vec<_> = v
                    .found
                    .files
                    .iter()
                    .filter(|f| f.can_delete && f.item.ticked)
                    .collect();
                if !own.is_empty() {
                    ui.add_space(6.0);
                    let text = if own.len() == 1 {
                        "Your own file:".into()
                    } else {
                        format!("Your own {} files:", own.len())
                    };
                    ui.label(RichText::new(text).font(bold(15.0)).color(PINK));
                    for f in own {
                        two(ui, &file_name(&f.item.path), &size(f.item.size.bytes));
                    }
                }
            });
            ui.add_space(6.0);
            if sure {
                let text = "You can't get it back. It does not go to the Recycle Bin.";
                ui.label(RichText::new(text).color(PINK));
            } else {
                ui.label(soft("From the Recycle Bin you can still get it back."));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if sure {
                        // Stays right of where "Delete forever" was, so a double click
                        // there lands on Cancel.
                        forever = filled(ui, true, "Yes, delete", PINK);
                        close = ui
                            .add(egui::Button::new("Cancel").min_size(vec2(220.0, 36.0)))
                            .clicked();
                    } else {
                        bin = filled(ui, true, "Move to Recycle Bin", BLUE);
                        forever = plain(ui, "Delete forever");
                        close = plain(ui, "Cancel");
                    }
                });
            });
        });
        if forever && !sure {
            self.asking = Ask::Forever;
        } else if bin || forever {
            self.asking = Ask::No;
            self.start_delete(forever);
        } else if close || answer.should_close() {
            self.asking = Ask::No;
        }
    }

    fn deleting(&self, ctx: &egui::Context) {
        let Job::Delete {
            forever,
            done,
            total,
            stop,
            ..
        } = &self.job
        else {
            return;
        };
        modal(ctx, "deleting").show(ctx, |ui| {
            ui.set_width(380.0);
            let n = done.load(Relaxed);
            let title = if *forever {
                "Deleting forever"
            } else {
                "Moving to the Recycle Bin"
            };
            ui.label(RichText::new(title).font(bold(20.0)));
            ui.add_space(4.0);
            bar(ui, n as f32 / *total as f32, 8.0, BLUE);
            ui.label(soft(format!("{n} of {total}")));
            if stop.load(Relaxed) {
                ui.label("Stopping after this one…");
            } else if ui.button("Stop").clicked() {
                stop.store(true, Relaxed);
            }
        });
    }

    fn show_report(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.report else { return };
        let mut close = false;
        let answer = modal(ctx, "report").show(ctx, |ui| {
            ui.set_width(440.0);
            let title = if r.moved.is_empty() {
                if r.refused.iter().any(|x| x.1 == Refused::Partly) {
                    "Only partly deleted".into()
                } else {
                    "Nothing was deleted".into()
                }
            } else if r.forever {
                format!("{} deleted forever", size(r.bytes))
            } else {
                format!("{} moved to the Recycle Bin", size(r.bytes))
            };
            ui.label(RichText::new(title).font(bold(22.0)));
            let in_bin = !r.moved.is_empty() && !r.forever;
            if in_bin {
                ui.label(soft("Empty the bin to get the space back."));
            }
            if !r.refused.is_empty() {
                ui.add_space(6.0);
                let text = format!("{} not deleted:", items(r.refused.len() as u64));
                ui.label(RichText::new(text).color(AMBER));
                ScrollArea::vertical().max_height(180.0).show_rows(
                    ui,
                    ui.spacing().interact_size.y,
                    r.refused.len(),
                    |ui, range| {
                        for (p, why) in &r.refused[range] {
                            two(ui, &file_name(p), &why.to_string());
                        }
                    },
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if in_bin && filled(ui, true, "Open Recycle Bin", BLUE) {
                        #[cfg(windows)]
                        crate::win::open_recycle_bin();
                    }
                    close = plain(ui, "Done");
                });
            });
        });
        if close || answer.should_close() {
            self.report = None;
        }
    }
}

// ---- Rows -------------------------------------------------------------------------

const FILE_ROW: f32 = 54.0;
const FOLDER_ROW: f32 = 66.0;
const ITEM_ROW: f32 = 36.0;

fn plain(ui: &mut Ui, text: &str) -> bool {
    ui.add(egui::Button::new(text).min_size(vec2(96.0, 36.0)))
        .clicked()
}

fn tab_button(ui: &mut Ui, name: &str, on: bool) -> bool {
    let color = if on { INK } else { SOFT };
    let text = ui.painter().layout_no_wrap(name.into(), bold(15.0), color);
    let (rect, r) = ui.allocate_exact_size(vec2(text.size().x, 40.0), Sense::click());
    let color = if r.hovered() || r.has_focus() {
        INK
    } else {
        color
    };
    let at = pos2(rect.left(), rect.center().y - text.size().y / 2.0);
    ui.painter()
        .galley_with_override_text_color(at, text, color);
    if on {
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max);
        ui.painter().rect_filled(line, 1.5, BLUE);
    }
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// One kind of junk. A click anywhere on it picks or unpicks all of it. Returns true if it
/// is locked and the person wants to close the app that locks it.
fn group_card(ui: &mut Ui, g: &mut Group, show: &mut Option<PathBuf>) -> bool {
    let mut unlock = false;
    let rule = &RULES[g.rule];
    let locked = g.blocked_by.is_some();
    let total: u64 = g.items.iter().map(|i| i.size.bytes).sum();
    let ticked = g.items.iter().filter(|i| i.ticked).count();
    let state = match ticked {
        _ if locked => Tick::Locked(AMBER),
        0 => Tick::Off,
        n if n == g.items.len() => Tick::On,
        _ => Tick::Some,
    };
    let open_id = egui::Id::unique(("open", rule.title));
    let mut open = ui.data(|d| d.get_temp(open_id).unwrap_or(false));

    card(ui, Margin::same(1), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let text_width = ui.available_width() - 56.0 - 140.0;
        let wrap = |t: String, color| ui.painter().layout(t, normal(13.5), color, text_width);
        let text = wrap(rule.text.into(), SOFT);
        let can_close = g.blocked_by.is_some_and(|a| known_app(a).is_some());
        let note = g.blocked_by.map(|app| {
            let app = app_name(app);
            let text = if can_close {
                format!("{app} is open. Click here to close it.")
            } else {
                format!("{app} is running. This unlocks when it is done.")
            };
            wrap(text, AMBER)
        });
        let note_height = note.as_ref().map_or(0.0, |n| n.size().y + 4.0);
        let height = (14.0 + 25.0 + text.size().y + note_height + 14.0).max(76.0);

        let (rect, r) = row(ui, height, !locked || can_close);
        r.widget_info(|| {
            WidgetInfo::selected(Role::CheckBox, !locked, state == Tick::On, rule.title)
        });
        tick(ui, pos2(rect.left() + 28.0, rect.top() + 27.0), state);
        let mut at = pos2(rect.left() + 56.0, rect.top() + 14.0);
        ui.painter()
            .text(at, Align2::LEFT_TOP, rule.title, bold(17.0), INK);
        at.y += 25.0;
        let next = at.y + text.size().y + 4.0;
        ui.painter().galley(at, text, SOFT);
        if let Some(n) = note {
            ui.painter().galley(pos2(at.x, next), n, AMBER);
        }
        let right = pos2(rect.right() - 16.0, rect.top() + 27.0);
        let ink = if locked { SOFT } else { INK };
        text_right(ui, right, &size(total), bold(19.0), ink);

        // Opens the list. Drawn after the row, so it gets its own clicks.
        let more = Rect::from_min_max(
            pos2(rect.right() - 136.0, rect.top() + 42.0),
            pos2(rect.right() - 8.0, rect.top() + 70.0),
        );
        let m = ui.interact(more, open_id.with("more"), Sense::click());
        m.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Show items"));
        let color = if m.hovered() || m.has_focus() {
            BLUE
        } else {
            SOFT
        };
        let y = more.center().y;
        chevron(ui, pos2(right.x - 4.0, y), open, color);
        let label = items(g.items.len() as u64);
        text_right(ui, pos2(right.x - 14.0, y), &label, normal(13.0), color);
        let m = m.on_hover_cursor(egui::CursorIcon::PointingHand);
        if m.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(open_id, open));
        } else if r.clicked() && locked {
            unlock = true;
        } else if r.clicked() {
            let to = ticked < g.items.len();
            g.items.iter_mut().for_each(|i| i.ticked = to);
        }

        if open {
            ui.painter()
                .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, LINE));
            ui.add_space(4.0);
            ScrollArea::vertical()
                .id_salt(rule.title)
                .max_height(ITEM_ROW * 7.0)
                // Or it shrinks to what is left of the window.
                .min_scrolled_height(ITEM_ROW * 7.0)
                .auto_shrink([false, true])
                .show_rows(ui, ITEM_ROW, g.items.len(), |ui, range| {
                    for i in &mut g.items[range] {
                        item_row(ui, i, locked, show);
                    }
                });
            if g.left_alone > 0 {
                let text = format!(
                    "{} left alone because in use, recent or linked",
                    count(g.left_alone as u64)
                );
                let (rect, _) = row(ui, 28.0, false);
                let at = pos2(rect.left() + 56.0, rect.center().y);
                ui.painter()
                    .text(at, Align2::LEFT_CENTER, text, normal(13.0), SOFT);
            }
            ui.add_space(4.0);
        }
    });
    unlock
}

fn item_row(ui: &mut Ui, i: &mut Item, locked: bool, show: &mut Option<PathBuf>) {
    let (rect, r) = row(ui, ITEM_ROW, !locked);
    let name = file_name(&i.path);
    let state = match (locked, i.ticked) {
        (true, _) => Tick::Locked(SOFT),
        (_, true) => Tick::On,
        _ => Tick::Off,
    };
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, !locked, i.ticked, &name));
    let y = rect.center().y;
    tick(ui, pos2(rect.left() + 28.0, y), state);
    let x = show_button(ui, rect, &i.path, show);
    let x = text_right(ui, pos2(x - 12.0, y), &size(i.size.bytes), bold(14.0), INK);
    let left = rect.left() + 56.0;
    let text = one_line(ui, &name, normal(14.0), INK, x - left - 12.0);
    ui.painter()
        .galley(pos2(left, y - text.size().y / 2.0), text, INK);
    if r.on_hover_text(shown(&i.path)).clicked() {
        i.ticked = !i.ticked;
    }
}

fn file_row(ui: &mut Ui, f: &mut FileRow, show: &mut Option<PathBuf>) {
    let (rect, r) = row(ui, FILE_ROW, f.can_delete);
    let path = &f.item.path;
    let name = file_name(path);
    let state = match (f.can_delete, f.item.ticked) {
        (false, _) => Tick::Locked(LINE),
        (_, true) => Tick::On,
        _ => Tick::Off,
    };
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, f.can_delete, f.item.ticked, &name));
    let y = rect.center().y;
    tick(ui, pos2(rect.left() + 24.0, y), state);
    let x = show_button(ui, rect, path, show);
    let bytes = size(f.item.size.bytes);
    let x = text_right(ui, pos2(x - 12.0, y), &bytes, bold(15.0), INK);
    let x = chip(ui, pos2(x.min(rect.right() - 160.0) - 12.0, y), f.rule.kind);
    let left = rect.left() + 50.0;
    let width = x - left - 12.0;
    let text = one_line(ui, &name, bold(15.0), INK, width);
    ui.painter().galley(pos2(left, rect.top() + 6.0), text, INK);
    let folder = path.parent().map(shown).unwrap_or_default();
    let text = one_line(ui, &folder, normal(13.0), SOFT, width);
    ui.painter()
        .galley(pos2(left, rect.top() + 28.0), text, SOFT);
    let why = if f.can_delete {
        shown(path)
    } else {
        format!("Can't be deleted from Stuffed. {}", f.rule.text)
    };
    if r.on_hover_text(why).clicked() {
        f.item.ticked = !f.item.ticked;
    }
}

/// Returns true when clicked.
fn folder_row(ui: &mut Ui, line: &Row, top: u64) -> bool {
    let can_open = !matches!(line.to, Goto::Nowhere);
    let (rect, r) = row(ui, FOLDER_ROW, can_open);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, can_open, &line.name));
    let kind = line.rule.map_or(Kind::Unknown, |r| r.kind);
    let color = color_of(kind);
    let y = rect.top() + 18.0;
    let is_folder = matches!(line.to, Goto::Folder(_));
    icon(ui, pos2(rect.left() + 22.0, y), is_folder, color);
    let right = rect.right() - 12.0;
    let mut x = text_right(ui, pos2(right, y), &size(line.bytes), bold(15.0), INK);
    if line.rule.is_some() {
        x = chip(ui, pos2(x.min(right - 72.0) - 12.0, y), kind);
    }
    let left = rect.left() + 44.0;
    let text = one_line(ui, &line.name, bold(15.0), INK, x - left - 12.0);
    ui.painter()
        .galley(pos2(left, y - text.size().y / 2.0), text, INK);
    let track = Rect::from_min_max(
        pos2(left, rect.top() + 33.0),
        pos2(right, rect.top() + 37.0),
    );
    paint_bar(ui, track, (line.bytes as f64 / top as f64) as f32, color);
    let Some(rule) = line.rule else {
        return false;
    };
    let text = one_line(ui, rule.text, normal(13.0), SOFT, right - left);
    ui.painter()
        .galley(pos2(left, rect.top() + 42.0), text, SOFT);
    r.on_hover_text(rule.text).clicked()
}

/// Shows the file in File Explorer. Returns where the button starts.
fn show_button(ui: &mut Ui, row: Rect, path: &Path, show: &mut Option<PathBuf>) -> f32 {
    let size = vec2(64.0, 26.0);
    let center = pos2(row.right() - 10.0 - size.x / 2.0, row.center().y);
    let rect = Rect::from_center_size(center, size);
    let button = egui::Button::new(RichText::new("Show").font(normal(13.0)))
        .small()
        .wrap_mode(egui::TextWrapMode::Extend);
    // In a layer of its own, or it would move the next row up.
    let mut own = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    if own
        .put(rect, button.min_size(size))
        .on_hover_text("Show it in File Explorer")
        .clicked()
    {
        *show = Some(path.to_path_buf());
    }
    rect.left()
}

fn shown(p: &Path) -> String {
    #[cfg(not(windows))]
    return crate::demo::shown(p);
    #[cfg(windows)]
    p.to_string_lossy().into_owned()
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Something on the left, cut off if long, and something on the right.
fn two(ui: &mut Ui, left: &str, right: &str) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(soft(right));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(left).truncate())
                    .on_hover_text(left);
            });
        });
    });
}

fn reveal(path: Option<PathBuf>) {
    #[cfg(windows)]
    if let Some(p) = path {
        crate::win::show_in_explorer(&p);
    }
    #[cfg(not(windows))]
    let _ = path;
}

// ---- Tests ------------------------------------------------------------------------

/// Clicks on the real screens, without opening a window.
#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;
    use std::sync::Mutex;

    /// Remembers what it was asked to delete, and deletes it.
    #[derive(Default)]
    struct FakePc {
        running: Mutex<Option<&'static str>>,
        refuse: AtomicBool,
        closed: Mutex<Vec<String>>,
        binned: AtomicUsize,
    }
    impl Pc for FakePc {
        fn recycle(&self, path: &Path) -> Result<(), String> {
            if self.refuse.load(Relaxed) {
                return Err("in use".into());
            }
            self.binned.fetch_add(1, Relaxed);
            clean::erase(path).map_err(|e| e.to_string())
        }
        fn erase(&self, path: &Path) -> Result<(), String> {
            if self.refuse.load(Relaxed) {
                return Err("in use".into());
            }
            clean::erase(path).map_err(|e| e.to_string())
        }
        fn running(&self, exe: &str) -> Option<bool> {
            Some(*self.running.lock().unwrap() == Some(exe))
        }
        fn close(&self, exes: &[&str]) -> bool {
            self.closed
                .lock()
                .unwrap()
                .extend(exes.iter().map(|e| e.to_string()));
            let mut running = self.running.lock().unwrap();
            if !self.refuse.load(Relaxed) && running.is_some_and(|r| exes.contains(&r)) {
                *running = None;
            }
            running.is_none()
        }
    }

    struct Window {
        ctx: egui::Context,
        app: App,
        pc: Arc<FakePc>,
        root: PathBuf,
        time: f64,
        texts: Vec<(String, Rect)>,
    }

    const CACHE: &str = "Users/Sam/AppData/Roaming/discord/Cache";
    const WIDTH: f32 = 960.0;

    impl Window {
        /// A scanned pretend PC with two Discord files, one Slack file and one big video.
        fn new(name: &str) -> Self {
            let tmp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
            let tmp = PathBuf::from(tmp.to_string_lossy().trim_start_matches(r"\\?\"));
            let root = tmp.join(format!("stuffed-ui-{}-{name}", std::process::id()));
            let file = |p: &str, len: usize| {
                let p = root.join(p);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, vec![1u8; len]).unwrap();
            };
            file(&format!("{CACHE}/one"), 6000);
            file(&format!("{CACHE}/two"), 5000);
            file("Users/Sam/AppData/Roaming/Slack/Cache/three", 3000);
            file("Users/Sam/Videos/holiday.mp4", scan::BIG as usize);
            file("Windows/big.dll", scan::BIG as usize + 1);
            let pc = Arc::new(FakePc::default());
            let disks = vec![Disk {
                root: root.clone(),
                name: "C:".into(),
                total: 1 << 40,
                free: 1 << 36,
            }];
            let ctx = egui::Context::default();
            assert!(style(&ctx));
            let mut w = Self {
                app: App::with(Places::pretend(&root), pc.clone(), disks),
                ctx,
                pc,
                root,
                time: 0.0,
                texts: vec![],
            };
            w.frame(vec![]);
            w.click("Scan C:");
            w.wait();
            w
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 700.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| app.screens(ui));
            out.textures_delta.clear();
            self.texts.clear();
            for s in &out.shapes {
                collect(&s.shape, s.clip_rect, &mut self.texts);
            }
        }

        fn wait(&mut self) {
            while !matches!(self.app.job, Job::None) {
                std::thread::sleep(Duration::from_millis(5));
                self.frame(vec![]);
            }
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn wait_for_refresh(&mut self) {
            self.wait();
            while self.app.refresh.is_some() {
                std::thread::sleep(Duration::from_millis(5));
                self.frame(vec![]);
            }
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn write(&mut self, text: &str) {
            self.frame(vec![egui::Event::Text(text.into())]);
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn add_file(&self, p: &str, len: u64) {
            std::fs::File::create(self.root.join(p))
                .and_then(|f| f.set_len(len))
                .unwrap();
        }

        fn find(&self, text: &str) -> Rect {
            self.texts
                .iter()
                .rev()
                .find(|(t, _)| t == text)
                .unwrap_or_else(|| panic!("{text:?} is not on screen: {:?}", self.texts))
                .1
        }

        fn sees(&self, text: &str) -> bool {
            self.texts.iter().any(|(t, _)| t.contains(text))
        }

        fn click_at(&mut self, at: Pos2) {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            // Two more, so that what the click changed is on screen.
            self.frame(vec![]);
            self.frame(vec![]);
            self.time += 1.0; // Not a double click.
        }

        fn click(&mut self, text: &str) {
            let at = self.find(text).center();
            self.click_at(at);
        }

        fn picked(&self) -> Vec<String> {
            let v = self.app.view.as_ref().unwrap();
            let mut names: Vec<_> = v.picked().map(|i| file_name(&i.path)).collect();
            names.sort();
            names
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn collect(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                let rect = t.visual_bounding_rect();
                if clip.intersects(rect) {
                    out.push((t.galley.text().to_owned(), rect));
                }
            }
            egui::Shape::Vec(all) => all.iter().for_each(|s| collect(s, clip, out)),
            _ => {}
        }
    }

    #[test]
    fn a_click_anywhere_on_a_card_turns_it_off_and_on() {
        let mut w = Window::new("card");
        let all = ["one", "three", "two"];
        assert_eq!(w.picked(), all);
        let title = w.find("Discord cache");
        let spots = [
            title.center(),
            pos2(title.left() - 28.0, title.center().y), // the box
            pos2(WIDTH / 2.0, title.center().y),         // empty space
            title.center() + vec2(60.0, 24.0),           // the explanation
            w.find("10.7 KB").center(),                  // the size
        ];
        for at in spots {
            w.click_at(at);
            assert_eq!(w.picked(), ["three"], "off at {at:?}");
            w.click_at(at);
            assert_eq!(w.picked(), all, "on at {at:?}");
        }
    }

    /// The very top and bottom of a row belong to that row, not to its neighbor.
    #[test]
    fn rows_do_not_overlap() {
        let mut w = Window::new("rows");
        w.click("2 items");
        let (one, two) = (w.find("one").center(), w.find("two").center());
        // Letters differ a little in height.
        assert!((two.y - one.y - ITEM_ROW).abs() < 3.0);
        for edge in [-ITEM_ROW / 2.0 + 4.0, ITEM_ROW / 2.0 - 4.0] {
            w.click_at(one + vec2(0.0, edge));
            assert_eq!(w.picked(), ["three", "two"]);
            w.click_at(one + vec2(0.0, edge));
        }
        w.click("Biggest files");
        let gap = w.find("big.dll").top() - w.find("holiday.mp4").top();
        assert!((gap - FILE_ROW - 2.0).abs() < 3.0, "{gap}");
    }

    #[test]
    fn single_items_go_off_and_on() {
        let mut w = Window::new("item");
        w.click("2 items");
        assert_eq!(w.picked().len(), 3, "opening the list picks nothing");
        w.click("two");
        assert_eq!(w.picked(), ["one", "three"]);
        // A half-picked card is picked in full first, then not at all.
        w.click("Discord cache");
        assert_eq!(w.picked().len(), 3);
        w.click("Discord cache");
        assert_eq!(w.picked(), ["three"]);
        w.click("one");
        assert_eq!(w.picked(), ["one", "three"]);
        w.click("2 items");
        assert!(!w.sees("two"));
    }

    #[test]
    fn an_open_app_locks_its_card_until_it_is_closed() {
        let mut w = Window::new("lock");
        *w.pc.running.lock().unwrap() = Some("discord.exe");
        // Found out at the last moment: the button leaves Discord out.
        w.click("Delete");
        assert!(w.sees("Discord is open"));
        assert_eq!(w.picked(), ["three"]);
        w.click("Cancel");
        w.click("Discord cache");
        assert_eq!(w.picked(), ["three"]);
        *w.pc.running.lock().unwrap() = None;
        w.time += 3.0;
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(!w.sees("Discord is open"));
        assert_eq!(w.picked().len(), 3);
    }

    /// Scans again with Discord open.
    fn with_discord_open(name: &str) -> Window {
        let mut w = Window::new(name);
        *w.pc.running.lock().unwrap() = Some("discord.exe");
        w.click("Scan again");
        w.wait();
        assert!(w.sees("Close these apps?") && w.sees("Discord"));
        assert!(!w.sees("Chrome"), "only apps that are open");
        w
    }

    #[test]
    fn apps_are_closed_only_after_two_different_clicks() {
        let mut w = with_discord_open("close");
        // A double click in one place ends up on Cancel.
        let at = w.find("Close them for me").center();
        w.click_at(at);
        assert!(w.sees("Are you sure?"));
        w.click_at(at);
        assert!(w.app.closing.is_none());
        assert!(w.pc.closed.lock().unwrap().is_empty());
        assert!(w.sees("Discord is open"));

        // The locked card asks again, and now we mean it.
        w.click("Discord cache");
        w.click("Close them for me");
        assert!(w.pc.closed.lock().unwrap().is_empty());
        w.click("Yes, close them");
        while w.app.closing.is_some() {
            std::thread::sleep(Duration::from_millis(5));
            w.frame(vec![]);
        }
        w.frame(vec![]);
        assert_eq!(*w.pc.closed.lock().unwrap(), ["discord.exe"]);
        assert!(!w.sees("Discord is open"));
        assert_eq!(w.picked().len(), 3);
    }

    #[test]
    fn closing_the_app_yourself_is_noticed() {
        let mut w = with_discord_open("self");
        *w.pc.running.lock().unwrap() = None;
        w.time += 2.0;
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(w.app.closing.is_none() && w.pc.closed.lock().unwrap().is_empty());
        assert_eq!(w.picked().len(), 3);
    }

    #[test]
    fn an_app_that_stays_open_is_said() {
        let mut w = with_discord_open("stays");
        w.pc.refuse.store(true, Relaxed);
        w.click("Close them for me");
        w.click("Yes, close them");
        while w.app.closing.as_ref().is_some_and(|c| c.answer.is_some()) {
            std::thread::sleep(Duration::from_millis(5));
            w.frame(vec![]);
        }
        w.frame(vec![]);
        assert!(w.sees("Still open"));
        w.click("Cancel");
        assert_eq!(w.picked(), ["three"]);
    }

    #[test]
    fn deletes_exactly_what_was_picked() {
        let mut w = Window::new("delete");
        w.click("2 items");
        w.click("two");
        w.click("Biggest files");
        w.click("holiday.mp4");
        w.click("big.dll"); // Windows' own, can't be picked.
        assert_eq!(w.picked(), ["holiday.mp4", "one", "three"]);
        w.click("Delete");
        w.click("Cancel");
        assert!(w.root.join(CACHE).join("one").exists());

        w.click("Delete");
        w.click("Move to Recycle Bin");
        w.wait();
        assert!(w.sees("moved to the Recycle Bin"));
        assert_eq!(w.pc.binned.load(Relaxed), 3);
        let there = |p: &str| w.root.join(p).exists();
        assert!(!there(&format!("{CACHE}/one")));
        assert!(there(&format!("{CACHE}/two")));
        assert!(!there("Users/Sam/AppData/Roaming/Slack/Cache/three"));
        assert!(!there("Users/Sam/Videos/holiday.mp4"));
        assert!(there("Windows/big.dll"));
        w.click("Done");
        assert!(w.app.report.is_none());
        assert!(!w.sees("holiday.mp4") && w.sees("big.dll"));
        assert!(w.sees("Nothing picked"));
    }

    #[test]
    fn forever_needs_two_different_clicks() {
        let mut w = Window::new("forever");
        let one = w.root.join(CACHE).join("one");
        w.click("Delete");
        let button = w.find("Delete forever");
        // Anywhere on the button, a double click in one place ends up on Cancel.
        for x in [button.left() - 8.0, button.center().x, button.right() + 8.0] {
            let at = pos2(x, button.center().y);
            w.click_at(at);
            assert!(w.sees("forever?") && w.sees("You can't get it back"));
            w.click_at(at);
            assert!(w.app.asking == Ask::No && one.exists());
            w.click("Delete");
        }
        // Said no: the next time starts from the beginning.
        w.click("Delete forever");
        w.click("Cancel");
        w.click("Delete");
        assert!(w.sees("Move to Recycle Bin"));

        w.click("Delete forever");
        w.click("Yes, delete");
        w.wait();
        assert!(w.sees("deleted forever") && !w.sees("Recycle Bin"));
        assert!(!one.exists() && w.root.join("Users/Sam/Videos/holiday.mp4").exists());
        assert_eq!(w.pc.binned.load(Relaxed), 0);
        w.click("Done");
        assert!(w.sees("Nothing picked"));
    }

    #[test]
    fn what_can_be_picked_comes_first() {
        let mut w = Window::new("order");
        w.click("Biggest files");
        // The locked one is bigger, but still comes last.
        assert!(w.find("holiday.mp4").top() < w.find("big.dll").top());
    }

    #[test]
    fn search_finds_names_and_folders() {
        let mut w = Window::new("search");
        w.click("Biggest files");
        w.click("Search by name or folder");
        w.write("HOLI");
        assert!(w.sees("holiday.mp4") && !w.sees("big.dll"));
        // The row that is on screen is the one that gets picked.
        w.click("holiday.mp4");
        assert_eq!(w.picked(), ["holiday.mp4", "one", "three", "two"]);
        w.click("Clear");
        assert!(w.sees("holiday.mp4") && w.sees("big.dll"));
        w.click("Search by name or folder");
        w.write("dll windows");
        assert!(!w.sees("holiday.mp4") && w.sees("big.dll"));
        w.write(" nope");
        assert!(w.sees("No big file matches that.") && !w.sees("big.dll"));
        assert_eq!(w.picked().len(), 4, "searching unpicks nothing");
    }

    #[test]
    fn everything_updates_by_itself_after_deleting() {
        let mut w = Window::new("refresh");
        w.add_file("Users/Sam/Videos/new.mp4", scan::BIG + 5);
        w.add_file(&format!("{CACHE}/fresh"), 9000);
        w.click("2 items");
        w.click("two"); // Stays.
        w.click("What's using space");
        w.click("Users");
        w.click("Sam");
        w.click("Delete");
        w.click("Move to Recycle Bin");
        w.wait_for_refresh();
        w.click("Done");
        // Still in the same folder, with the new sizes.
        assert_eq!(w.app.view.as_ref().unwrap().folder, {
            let dirs = &w.app.view.as_ref().unwrap().found.tree.dirs;
            dirs.iter().position(|d| d.name == "Sam").unwrap() as u32
        });
        assert!(w.sees("Videos") && !w.sees("Scan again to update"));
        assert!(w.sees("40.0 MB in 4 files"));
        assert!(w.picked().is_empty(), "what is new is not picked");
        w.click("Biggest files");
        w.click("new.mp4");
        w.click("Clean up");
        assert!(w.sees("fresh") && w.sees("two") && !w.sees("one"));
        w.click("two");
        assert_eq!(w.picked(), ["new.mp4", "two"]);

        // Picks stay, except for an own file that is not the same anymore.
        w.app.start_refresh();
        w.wait_for_refresh();
        assert_eq!(w.picked(), ["new.mp4", "two"]);
        w.add_file("Users/Sam/Videos/new.mp4", scan::BIG + 6);
        w.app.start_refresh();
        w.wait_for_refresh();
        assert_eq!(w.picked(), ["two"]);
    }

    #[test]
    fn an_update_never_changes_an_open_question() {
        let mut w = Window::new("hold");
        w.add_file(&format!("{CACHE}/fresh"), 9000);
        // The question first, or the update could be done before it is asked.
        w.click("Delete");
        w.app.start_refresh();
        std::thread::sleep(Duration::from_millis(300));
        for _ in 0..5 {
            w.frame(vec![]);
        }
        assert!(w.app.refresh.is_some() && w.sees("Move to Recycle Bin"));
        w.click("Cancel");
        w.wait_for_refresh();
        assert!(w.sees("3 items"));
        assert_eq!(w.picked().len(), 3);
    }

    #[test]
    fn what_could_not_be_deleted_is_said_and_unpicked() {
        let mut w = Window::new("refuse");
        w.pc.refuse.store(true, Relaxed);
        w.click("Delete");
        w.click("Move to Recycle Bin");
        w.wait();
        assert!(w.sees("Nothing was deleted") && w.sees("in use"));
        let r = w.app.report.as_ref().unwrap();
        assert!(r.refused.iter().all(|x| matches!(x.1, Refused::Failed(_))));
        w.click("Done");
        assert!(w.sees("Discord cache") && w.sees("Nothing picked"));
    }

    #[test]
    fn folders_open_and_go_back() {
        let mut w = Window::new("folders");
        w.click("What's using space");
        w.click("Users");
        assert!(w.sees("Sam") && !w.sees("Windows"));
        w.click("Sam");
        assert!(w.sees("Videos") && w.sees("AppData"));
        w.click("Users");
        w.click_at(w.find("Users").left_center() - vec2(28.0, 0.0)); // "C:"
        assert!(w.sees("Windows"));
        w.click("Scan again");
        w.wait();
        assert!(w.sees("Discord cache"));
    }

    /// At the smallest and a large window, nothing may be drawn outside it.
    #[test]
    fn nothing_sticks_out() {
        let mut w = Window::new("width");
        for tab in ["Clean up", "What's using space", "Biggest files"] {
            w.click(tab);
            if tab == "Clean up" {
                w.click("2 items");
            }
            for (text, r) in &w.texts {
                assert!(r.left() >= 0.0 && r.right() <= WIDTH, "{text:?} {r:?}");
                assert!(text != "Show" || r.height() < 20.0, "on two lines");
            }
        }
    }
}
