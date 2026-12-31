//! Where Windows keeps things on this PC.
//!
//! The locations come from Windows itself (known folders), not from environment
//! variables, so a strange shell or a renamed folder can't point us somewhere wrong.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Places {
    vars: Vec<(&'static str, PathBuf)>,
}

impl Places {
    pub fn get(&self, name: &str) -> Option<&Path> {
        self.vars
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, p)| p.as_path())
    }

    /// The folders that hold the person's own files.
    pub fn personal(&self) -> Vec<&Path> {
        [
            "DOWNLOADS",
            "DESKTOP",
            "DOCUMENTS",
            "PICTURES",
            "VIDEOS",
            "MUSIC",
        ]
        .iter()
        .filter_map(|n| self.get(n))
        .collect()
    }

    fn put(&mut self, name: &'static str, path: Option<PathBuf>) {
        // A relative or root path would make every rule below it far too wide.
        if let Some(p) = path
            && p.is_absolute()
            && (p.parent().is_some() || name == "DRIVE")
        {
            self.vars.push((name, p));
        }
    }

    #[cfg(windows)]
    pub fn of_this_pc() -> Self {
        use crate::win::known_folder as kf;
        use windows_sys::Win32::UI::Shell::*;
        let mut p = Self::default();
        p.put("LOCAL", kf(&FOLDERID_LocalAppData));
        p.put("LOCALLOW", kf(&FOLDERID_LocalAppDataLow));
        p.put("ROAMING", kf(&FOLDERID_RoamingAppData));
        p.put("PROFILE", kf(&FOLDERID_Profile));
        p.put("DOWNLOADS", kf(&FOLDERID_Downloads));
        p.put("DESKTOP", kf(&FOLDERID_Desktop));
        p.put("DOCUMENTS", kf(&FOLDERID_Documents));
        p.put("PICTURES", kf(&FOLDERID_Pictures));
        p.put("VIDEOS", kf(&FOLDERID_Videos));
        p.put("MUSIC", kf(&FOLDERID_Music));
        p.put("ONEDRIVE", kf(&FOLDERID_SkyDrive));
        p.put("PROGRAMFILES", kf(&FOLDERID_ProgramFiles));
        p.put("PROGRAMFILES86", kf(&FOLDERID_ProgramFilesX86));
        p.put("PROGRAMDATA", kf(&FOLDERID_ProgramData));
        let windows = kf(&FOLDERID_Windows);
        let drive = windows
            .as_deref()
            .and_then(|w| w.ancestors().last())
            .map(Path::to_path_buf);
        p.put("WINDOWS", windows);
        p.put("DRIVE", drive);
        p
    }

    /// A pretend PC inside one folder. Used by the tests and for screenshots.
    #[cfg(any(test, not(windows)))]
    pub fn pretend(root: &Path) -> Self {
        let user = root.join("Users").join("Sam");
        let mut p = Self::default();
        p.put("DRIVE", Some(root.to_path_buf()));
        p.put("WINDOWS", Some(root.join("Windows")));
        p.put("PROGRAMFILES", Some(root.join("Program Files")));
        p.put("PROGRAMFILES86", Some(root.join("Program Files (x86)")));
        p.put("PROGRAMDATA", Some(root.join("ProgramData")));
        p.put("LOCAL", Some(user.join("AppData").join("Local")));
        p.put("LOCALLOW", Some(user.join("AppData").join("LocalLow")));
        p.put("ROAMING", Some(user.join("AppData").join("Roaming")));
        p.put("DOWNLOADS", Some(user.join("Downloads")));
        p.put("DESKTOP", Some(user.join("Desktop")));
        p.put("DOCUMENTS", Some(user.join("Documents")));
        p.put("PICTURES", Some(user.join("Pictures")));
        p.put("VIDEOS", Some(user.join("Videos")));
        p.put("MUSIC", Some(user.join("Music")));
        p.put("ONEDRIVE", Some(user.join("OneDrive")));
        p.put("PROFILE", Some(user));
        p
    }
}
