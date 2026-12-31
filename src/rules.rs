//! What Stuffed knows about folders. This file is the one to edit when Windows or
//! an app moves things around.
//!
//! Paths start with a place in %PERCENT% signs (see places.rs) and use `/`.
//! `*` stands for exactly one folder name. `**/` at the start means "anywhere",
//! and is only ever used to explain things, never to delete them.
//!
//! Only rules with `clean: Some(..)` can ever be deleted, and only what lies
//! directly inside the listed folders. The tests at the bottom keep it that way.

use crate::places::Places;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Temporary data that apps make again by themselves.
    Safe,
    /// Can often go, but through the app that owns it.
    Careful,
    /// The person's own files.
    Yours,
    /// Windows and installed programs.
    System,
    /// We don't know, and say so.
    Unknown,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Safe => "Safe to clean",
            Kind::Careful => "Be careful",
            Kind::Yours => "Yours",
            Kind::System => "Leave alone",
            Kind::Unknown => "Unknown",
        }
    }
}

pub struct Clean {
    /// Things touched more recently than this are left alone.
    pub min_age_days: u64,
    /// Programs that must be closed first.
    pub close_first: &'static [&'static str],
    /// Ticked from the start in the list?
    pub ticked: bool,
}

pub struct Rule {
    pub title: &'static str,
    pub paths: &'static [&'static str],
    pub kind: Kind,
    /// What it is, and what to do about it or what happens if it goes.
    pub text: &'static str,
    pub clean: Option<Clean>,
}

const fn safe(
    title: &'static str,
    paths: &'static [&'static str],
    text: &'static str,
    min_age_days: u64,
    close_first: &'static [&'static str],
    ticked: bool,
) -> Rule {
    Rule {
        title,
        paths,
        kind: Kind::Safe,
        text,
        clean: Some(Clean {
            min_age_days,
            close_first,
            ticked,
        }),
    }
}

const fn info(
    kind: Kind,
    title: &'static str,
    paths: &'static [&'static str],
    text: &'static str,
) -> Rule {
    Rule {
        title,
        paths,
        kind,
        text,
        clean: None,
    }
}

use Kind::{Careful, System, Yours};

pub static RULES: &[Rule] = &[
    // ---- Can be cleaned -------------------------------------------------------
    safe(
        "Old temporary files",
        &["%LOCAL%/Temp"],
        "Leftovers from apps and installers. Only things nothing has touched for a week.",
        7,
        &[],
        true,
    ),
    safe(
        "Crash reports",
        &[
            "%LOCAL%/CrashDumps",
            "%LOCAL%/Microsoft/Windows/WER/ReportArchive",
            "%LOCAL%/Microsoft/Windows/WER/ReportQueue",
        ],
        "Snapshots saved when an app crashed. Only useful if you are chasing that crash.",
        7,
        &[],
        true,
    ),
    safe(
        "Chrome cache",
        &[
            "%LOCAL%/Google/Chrome/User Data/*/Cache",
            "%LOCAL%/Google/Chrome/User Data/*/Code Cache",
            "%LOCAL%/Google/Chrome/User Data/*/GPUCache",
        ],
        "Copies of websites you visited. Passwords, bookmarks and logins stay. Sites load a little slower the first time.",
        0,
        &["chrome.exe"],
        true,
    ),
    safe(
        "Edge cache",
        &[
            "%LOCAL%/Microsoft/Edge/User Data/*/Cache",
            "%LOCAL%/Microsoft/Edge/User Data/*/Code Cache",
            "%LOCAL%/Microsoft/Edge/User Data/*/GPUCache",
        ],
        "Copies of websites you visited. Passwords, favorites and logins stay. Sites load a little slower the first time.",
        0,
        &["msedge.exe"],
        true,
    ),
    safe(
        "Firefox cache",
        &["%LOCAL%/Mozilla/Firefox/Profiles/*/cache2"],
        "Copies of websites you visited. Passwords, bookmarks and logins stay. Sites load a little slower the first time.",
        0,
        &["firefox.exe"],
        true,
    ),
    safe(
        "Brave cache",
        &[
            "%LOCAL%/BraveSoftware/Brave-Browser/User Data/*/Cache",
            "%LOCAL%/BraveSoftware/Brave-Browser/User Data/*/Code Cache",
            "%LOCAL%/BraveSoftware/Brave-Browser/User Data/*/GPUCache",
        ],
        "Copies of websites you visited. Passwords, bookmarks and logins stay. Sites load a little slower the first time.",
        0,
        &["brave.exe"],
        true,
    ),
    safe(
        "Discord cache",
        &[
            "%ROAMING%/discord/Cache",
            "%ROAMING%/discord/Code Cache",
            "%ROAMING%/discord/GPUCache",
        ],
        "Images and videos you already scrolled past. Discord fetches them again. You stay logged in.",
        0,
        &["discord.exe"],
        true,
    ),
    safe(
        "Slack cache",
        &[
            "%ROAMING%/Slack/Cache",
            "%ROAMING%/Slack/Code Cache",
            "%ROAMING%/Slack/GPUCache",
        ],
        "Images and files Slack already showed you. It fetches them again. You stay logged in.",
        0,
        &["slack.exe"],
        true,
    ),
    safe(
        "VS Code cache",
        &[
            "%ROAMING%/Code/Cache",
            "%ROAMING%/Code/CachedData",
            "%ROAMING%/Code/Code Cache",
            "%ROAMING%/Code/GPUCache",
        ],
        "Made again the next time VS Code starts. Settings, extensions and projects stay.",
        0,
        &["code.exe"],
        true,
    ),
    safe(
        "Steam browser cache",
        &[
            "%LOCAL%/Steam/htmlcache/Cache",
            "%LOCAL%/Steam/htmlcache/Code Cache",
            "%LOCAL%/Steam/htmlcache/GPUCache",
            "%LOCAL%/Steam/htmlcache/Default/Cache",
            "%LOCAL%/Steam/htmlcache/Default/Code Cache",
            "%LOCAL%/Steam/htmlcache/Default/GPUCache",
        ],
        "Pictures from the Steam store and community. Your games and saves are not here.",
        0,
        &["steam.exe", "steamwebhelper.exe"],
        true,
    ),
    safe(
        "Graphics shader cache",
        &[
            "%LOCAL%/D3DSCache",
            "%LOCAL%/NVIDIA/DXCache",
            "%LOCAL%/NVIDIA/GLCache",
            "%LOCALLOW%/NVIDIA/PerDriverVersion/DXCache",
            "%LOCAL%/AMD/DxCache",
            "%LOCAL%/AMD/DxcCache",
            "%LOCAL%/AMD/GLCache",
            "%LOCAL%/AMD/VkCache",
        ],
        "Prepared graphics for your games. Close games first. They may stutter or load slowly until it is made again.",
        1,
        &[],
        false,
    ),
    safe(
        "npm download cache",
        &["%LOCAL%/npm-cache/_cacache"],
        "Packages npm has downloaded before. It downloads them again when a project needs them, so you must be online.",
        0,
        &["node.exe"],
        false,
    ),
    safe(
        "pip download cache",
        &["%LOCAL%/pip/Cache"],
        "Packages pip has downloaded before. It downloads them again when needed, so you must be online.",
        0,
        &["python.exe", "pip.exe"],
        false,
    ),
    safe(
        "Cargo download cache",
        &["%PROFILE%/.cargo/registry/cache"],
        "Rust packages Cargo has downloaded before. It downloads them again when needed, so you must be online.",
        0,
        &["cargo.exe", "rust-analyzer.exe"],
        false,
    ),
    // ---- Only explained ---------------------------------------------------------
    info(
        System,
        "Windows",
        &["%WINDOWS%"],
        "Windows itself. Many files in here share the same space, so the real size is usually smaller than shown.",
    ),
    info(
        System,
        "Windows components",
        &["%WINDOWS%/WinSxS"],
        "Windows' own parts store. Looks huge, but most of it is shared with the rest of Windows. Never delete it by hand.",
    ),
    info(
        System,
        "Installer files",
        &["%WINDOWS%/Installer"],
        "Needed to update and uninstall your programs. Deleting it breaks them.",
    ),
    info(
        Careful,
        "Windows Update downloads",
        &["%WINDOWS%/SoftwareDistribution"],
        "Windows clears this itself. To do it now, open Settings, System, Storage, Temporary files.",
    ),
    info(
        Careful,
        "Previous Windows version",
        &["%DRIVE%/Windows.old"],
        "Lets you go back after a big upgrade. Remove it in Settings, System, Storage, Temporary files.",
    ),
    info(
        System,
        "Memory file",
        &[
            "*/pagefile.sys",
            "*/swapfile.sys",
            "%DRIVE%/pagefile.sys",
            "%DRIVE%/swapfile.sys",
        ],
        "Windows uses this as extra memory and sets the size itself.",
    ),
    info(
        System,
        "Hibernation file",
        &["*/hiberfil.sys", "%DRIVE%/hiberfil.sys"],
        "Holds your open apps while the PC hibernates and helps it start fast. Windows manages it.",
    ),
    info(
        System,
        "Restore points",
        &[
            "*/System Volume Information",
            "%DRIVE%/System Volume Information",
        ],
        "Restore points and other Windows data. Change how much they may use under System Protection.",
    ),
    info(
        Careful,
        "Recycle Bin",
        &["*/$Recycle.Bin", "%DRIVE%/$Recycle.Bin"],
        "Things you deleted but have not emptied. Look through the Recycle Bin, then empty it.",
    ),
    info(
        System,
        "Installed programs",
        &["%PROGRAMFILES%", "%PROGRAMFILES86%"],
        "Your programs. Uninstall ones you don't use in Settings, Apps. Don't delete folders here.",
    ),
    info(
        System,
        "Shared program data",
        &["%PROGRAMDATA%"],
        "Settings and data that programs share between users. Leave it to the programs.",
    ),
    info(
        Careful,
        "Steam games",
        &["**/steamapps"],
        "Your Steam games. Uninstall ones you are done with from your Steam library.",
    ),
    info(
        Careful,
        "Epic games",
        &["%PROGRAMFILES%/Epic Games", "**/Epic Games"],
        "Uninstall ones you are done with from the Epic Games Launcher.",
    ),
    info(
        Careful,
        "Xbox games",
        &["**/XboxGames"],
        "Uninstall ones you are done with from the Xbox app or Settings, Apps.",
    ),
    info(
        Careful,
        "Riot games",
        &["**/Riot Games"],
        "Uninstall ones you are done with in Settings, Apps.",
    ),
    info(
        Yours,
        "User folders",
        &["%DRIVE%/Users"],
        "One folder for each person who uses this PC, with their files and settings.",
    ),
    info(
        Yours,
        "Your user folder",
        &["%PROFILE%"],
        "Your own files and settings. Only you know what matters here.",
    ),
    info(
        Yours,
        "Downloads",
        &["%DOWNLOADS%"],
        "Things you downloaded. Old installers and videos often hide here.",
    ),
    info(Yours, "Desktop", &["%DESKTOP%"], "What is on your desktop."),
    info(
        Yours,
        "Documents",
        &["%DOCUMENTS%"],
        "Your documents. Many games keep saves here too.",
    ),
    info(Yours, "Pictures", &["%PICTURES%"], "Your pictures."),
    info(
        Yours,
        "Videos",
        &["%VIDEOS%"],
        "Your videos. Game recordings and clips often end up here.",
    ),
    info(Yours, "Music", &["%MUSIC%"], "Your music."),
    info(
        Yours,
        "OneDrive",
        &["%ONEDRIVE%"],
        "Synced with the cloud. Deleting here deletes everywhere. Use \"Free up space\" in OneDrive instead.",
    ),
    info(
        Careful,
        "App data",
        &["%PROFILE%/AppData"],
        "Settings, saves and caches for your apps. Some is junk, some you would miss. Stuffed lists the safe parts under Clean up.",
    ),
    info(
        Careful,
        "Store apps",
        &["%LOCAL%/Packages"],
        "Data for apps from the Microsoft Store, including saves and settings. Uninstall an app to remove its data.",
    ),
    info(
        Careful,
        "Linux and Docker disks",
        &["%LOCAL%/Docker", "%LOCAL%/wsl"],
        "Virtual disks with everything inside your containers or Linux. Clean up from Docker or WSL.",
    ),
    info(
        Careful,
        "Spotify",
        &["%LOCAL%/Spotify"],
        "Streaming cache and songs saved for offline. Clear the cache in Spotify's settings.",
    ),
    info(
        Careful,
        "iPhone and iPad backups",
        &[
            "%ROAMING%/Apple Computer/MobileSync",
            "%PROFILE%/Apple/MobileSync",
        ],
        "Backups of your phone. Remove old ones in iTunes or Apple Devices, only if you have a newer backup.",
    ),
    info(
        Careful,
        "Android emulators",
        &["%PROFILE%/.android/avd"],
        "Virtual phones. Remove them in Android Studio's Device Manager.",
    ),
    info(
        Careful,
        "Developer packages",
        &[
            "%PROFILE%/.nuget",
            "%PROFILE%/.gradle",
            "%PROFILE%/.m2",
            "%PROFILE%/.cargo",
            "%PROFILE%/.rustup",
        ],
        "Tools and libraries your projects use. Clean up with the tool that owns them.",
    ),
    info(
        Careful,
        "Project packages",
        &["**/node_modules"],
        "Libraries for one project. \"npm install\" brings them back, if the project still works.",
    ),
];

pub static NOTHING_KNOWN: Rule = info(
    Kind::Unknown,
    "Not recognized",
    &[],
    "Stuffed doesn't know this one. Leave it unless you know what it is.",
);

fn parts(p: &Path) -> Vec<String> {
    p.to_string_lossy()
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Turns the rule paths into something quick to compare with, once per scan.
pub struct Book {
    entries: Vec<(usize, bool, Vec<String>)>,
}

impl Book {
    pub fn new(places: &Places) -> Self {
        let mut entries = Vec::new();
        for (i, rule) in RULES.iter().enumerate() {
            for pat in rule.paths {
                if let Some(rest) = pat.strip_prefix("**/") {
                    entries.push((i, true, parts(Path::new(rest))));
                } else if let Some((var, rest)) = split_place(pat) {
                    if let Some(base) = places.get(var) {
                        let mut p = parts(base);
                        p.extend(parts(Path::new(rest)));
                        entries.push((i, false, p));
                    }
                } else {
                    entries.push((i, false, parts(Path::new(pat))));
                }
            }
        }
        Self { entries }
    }

    /// The most specific thing we know about a path.
    pub fn explain(&self, path: &Path) -> &'static Rule {
        let have = parts(path);
        let fits = |want: &[String], at: usize| {
            have.len() >= at + want.len()
                && want
                    .iter()
                    .zip(&have[at..])
                    .all(|(w, h)| w == "*" || w == h)
        };
        let mut best: Option<(usize, usize)> = None;
        for (rule, anywhere, want) in &self.entries {
            let last = if *anywhere { have.len() } else { 0 };
            for at in 0..=last {
                let end = at + want.len();
                if fits(want, at) && best.is_none_or(|(b, _)| end > b) {
                    best = Some((end, *rule));
                }
            }
        }
        best.map_or(&NOTHING_KNOWN, |(_, r)| &RULES[r])
    }
}

fn split_place(pat: &str) -> Option<(&str, &str)> {
    let (var, rest) = pat.strip_prefix('%')?.split_once('%')?;
    Some((var, rest.trim_start_matches('/')))
}

/// The real folders on disk that a cleanable rule covers. Links are never followed.
pub fn folders(rule: &Rule, places: &Places) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if rule.clean.is_none() {
        return out;
    }
    for pat in rule.paths {
        let Some((var, rest)) = split_place(pat) else {
            continue;
        };
        let Some(base) = places.get(var) else {
            continue;
        };
        let mut found = vec![base.to_path_buf()];
        for part in rest.split('/') {
            let mut next = Vec::new();
            for dir in found {
                if part == "*" {
                    let Ok(rd) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    next.extend(rd.flatten().map(|e| e.path()));
                } else {
                    next.push(dir.join(part));
                }
            }
            next.retain(|p| crate::safety::plain_folder(p));
            found = next;
        }
        out.extend(found);
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cleanable_path_is_deep_inside_app_data() {
        for r in RULES.iter().filter(|r| r.clean.is_some()) {
            assert_eq!(r.kind, Kind::Safe, "{}", r.title);
            assert!(!r.paths.is_empty());
            for p in r.paths {
                let (var, rest) = split_place(p).expect("cleanable paths start with a place");
                assert!(
                    matches!(var, "LOCAL" | "LOCALLOW" | "ROAMING")
                        || p.starts_with("%PROFILE%/.cargo/registry/"),
                    "{p}"
                );
                assert!(!rest.is_empty() && !rest.contains(".."), "{p}");
                assert!(!rest.starts_with('*') && !rest.ends_with('*'), "{p}");
                let last = rest.rsplit('/').next().unwrap().to_lowercase();
                assert!(
                    ["cache", "temp", "dump", "report", "cacheddata"]
                        .iter()
                        .any(|w| last.contains(w)),
                    "{p} doesn't look like a cache"
                );
            }
        }
    }

    #[test]
    fn only_cleanable_rules_say_safe() {
        for r in RULES {
            assert_eq!(r.kind == Kind::Safe, r.clean.is_some(), "{}", r.title);
        }
    }

    #[test]
    fn programs_to_close_are_lowercase_exe_names() {
        for r in RULES.iter().filter_map(|r| r.clean.as_ref()) {
            for a in r.close_first {
                assert!(a.ends_with(".exe") && *a == a.to_lowercase(), "{a}");
            }
        }
    }

    #[test]
    fn most_specific_explanation_wins() {
        let root = std::env::temp_dir().join("pc");
        let places = Places::pretend(&root);
        let book = Book::new(&places);
        let t = |p: &str| book.explain(&root.join(p)).title;
        assert_eq!(t("Windows/System32"), "Windows");
        assert_eq!(t("Windows/WinSxS/x"), "Windows components");
        assert_eq!(t("Users/Sam"), "Your user folder");
        assert_eq!(t("Users/Sam/downloads/a.zip"), "Downloads");
        assert_eq!(t("Users/Sam/AppData/Local/Unheard Of"), "App data");
        assert_eq!(
            t("Program Files (x86)/Steam/steamapps/common"),
            "Steam games"
        );
        assert_eq!(t("Users/Sam/AppData/Local/Temp/x"), "Old temporary files");
        assert_eq!(
            t("Users/Sam/AppData/Local/Google/Chrome/User Data/Profile 1/Cache/f"),
            "Chrome cache"
        );
        assert_eq!(
            t("Users/Sam/AppData/Local/Google/Chrome/User Data/Default/Login Data"),
            "App data"
        );
        assert_eq!(t("Something"), "Not recognized");
        assert_eq!(t("Users/Someone Else"), "User folders");
        assert_eq!(
            book.explain(Path::new(r"D:\pagefile.sys")).title,
            "Memory file"
        );
        assert_eq!(
            book.explain(Path::new(r"D:\SteamLibrary\steamapps")).title,
            "Steam games"
        );
    }
}
