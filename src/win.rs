//! All calls into Windows, and the only `unsafe` code in Stuffed.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::GUID;

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn from_wide(s: &[u16]) -> OsString {
    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    OsString::from_wide(&s[..end])
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut out: *mut u16 = std::ptr::null_mut();
    // SAFETY: `out` receives a zero-ended string that we copy and then free, as
    // documented, also when the call fails.
    unsafe {
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut out);
        let path = (hr >= 0 && !out.is_null()).then(|| {
            let len = (0..).take_while(|i| *out.add(*i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(out, len)))
        });
        CoTaskMemFree(out.cast());
        path.filter(|p| !p.as_os_str().is_empty())
    }
}

/// The decimal mark and the thousands mark from the person's region settings.
pub fn number_marks() -> (char, Option<char>) {
    use windows_sys::Win32::Globalization::*;
    let ask = |what: u32| {
        let mut out = [0u16; 8];
        // SAFETY: the buffer is as long as we say. No name means the person's own region.
        let n =
            unsafe { GetLocaleInfoEx(std::ptr::null(), what, out.as_mut_ptr(), out.len() as i32) };
        let text = from_wide(&out).to_string_lossy().into_owned();
        // Not every font has the narrow spaces some regions use.
        let plain = |c: char| if c.is_whitespace() { '\u{a0}' } else { c };
        (n > 0).then(|| text.chars().next().map(plain)).flatten()
    };
    (ask(LOCALE_SDECIMAL).unwrap_or('.'), ask(LOCALE_STHOUSAND))
}

pub fn fonts_folder() -> Option<PathBuf> {
    known_folder(&FOLDERID_Fonts)
}

pub fn compressed_size(path: &Path) -> Option<u64> {
    let w = wide(path.as_os_str());
    let mut high = 0u32;
    // SAFETY: `w` is zero-ended and both pointers outlive the call.
    unsafe {
        let low = GetCompressedFileSizeW(w.as_ptr(), &mut high);
        if low == INVALID_FILE_SIZE && GetLastError() != NO_ERROR {
            return None;
        }
        Some(u64::from(high) << 32 | u64::from(low))
    }
}

pub struct Drive {
    pub root: PathBuf,
    pub total: u64,
    pub free: u64,
}

pub fn drives() -> Vec<Drive> {
    // SAFETY: plain query without arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .filter_map(|i| {
            let root = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
            let w = wide(root.as_os_str());
            let (mut total, mut free) = (0u64, 0u64);
            // SAFETY: `w` is zero-ended and the pointers outlive the calls.
            let ok = unsafe {
                matches!(GetDriveTypeW(w.as_ptr()), DRIVE_FIXED | DRIVE_REMOVABLE)
                    && GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut total, &mut free)
                        != 0
            };
            (ok && total > 0).then_some(Drive { root, total, free })
        })
        .collect()
}

pub fn lower_priority() {
    // SAFETY: only affects the calling thread. Failing is harmless.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// The ids of all running programs with one of these file names. `None` if Windows
/// won't tell us what is running.
fn running_ids(exes: &[&str]) -> Option<Vec<u32>> {
    // SAFETY: the structure is zeroed and given its size, as documented, and the
    // handle is closed on every way out.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        let mut ids = more.then(Vec::new);
        while more {
            let name = from_wide(&e.szExeFile);
            let name = name.to_string_lossy();
            if let Some(ids) = &mut ids
                && exes.iter().any(|x| name.eq_ignore_ascii_case(x))
            {
                ids.push(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
        ids
    }
}

pub fn is_running(exe: &str) -> Option<bool> {
    running_ids(&[exe]).map(|ids| !ids.is_empty())
}

/// The windows on screen, minimized ones too, that belong to these programs.
fn windows_of(ids: &[u32]) -> Vec<HWND> {
    unsafe extern "system" fn each(window: HWND, all: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `all` is the Vec below, which outlives EnumWindows.
        unsafe { (*(all as *mut Vec<HWND>)).push(window) };
        1
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call.
    unsafe { EnumWindows(Some(each), &raw mut all as LPARAM) };
    all.retain(|w| {
        let mut id = 0;
        // SAFETY: a window that is gone by now just gives zero.
        let shown =
            unsafe { IsWindowVisible(*w) != 0 && GetWindowThreadProcessId(*w, &mut id) != 0 };
        shown && ids.contains(&id)
    });
    all
}

/// Closes an app the way its own X does, then ends what stays behind without a window,
/// such as an icon by the clock. An app that still shows a window, perhaps to ask about
/// unsaved work, is left alone. Returns true if it is gone.
pub fn close_app(exes: &[&str]) -> bool {
    const PATIENCE: Duration = Duration::from_secs(12);
    const GRACE: Duration = Duration::from_secs(3);
    for w in windows_of(&running_ids(exes).unwrap_or_default()) {
        // SAFETY: only asks. The app decides what to do.
        unsafe { PostMessageW(w, WM_CLOSE, 0, 0) };
    }
    let start = Instant::now();
    let mut hidden_since = None;
    while start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(200));
        let Some(ids) = running_ids(exes) else {
            return false;
        };
        if ids.is_empty() {
            return true;
        }
        if !windows_of(&ids).is_empty() {
            hidden_since = None;
        } else if hidden_since.get_or_insert_with(Instant::now).elapsed() > GRACE {
            for id in ids {
                // SAFETY: the handle is checked and closed.
                unsafe {
                    let program = OpenProcess(PROCESS_TERMINATE, 0, id);
                    if !program.is_null() {
                        TerminateProcess(program, 0);
                        CloseHandle(program);
                    }
                }
            }
        }
    }
    false
}

/// Moves one file or folder to the Recycle Bin. If the drive has no bin, or the
/// thing is too big for it, Windows itself asks before deleting for good.
pub fn recycle(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("not a full path".into());
    }
    let mut from = wide(path.as_os_str());
    from.push(0); // The list ends with two zeros.
    // SAFETY: `from` is double-zero-ended and outlives the call. COM is set up and
    // taken down on this same thread.
    unsafe {
        let com = CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags =
            (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT)
                as u16;
        let code = SHFileOperationW(&mut op);
        let aborted = op.fAnyOperationsAborted != 0;
        if com >= 0 {
            CoUninitialize();
        }
        match (code, aborted) {
            (0, false) => Ok(()),
            (0, true) => Err("was cancelled".into()),
            _ => Err("in use, or Windows won't let it go".into()),
        }
    }
}

fn explorer(arg: &str) {
    // The full path, so a file called explorer.exe elsewhere can't take its place.
    if let Some(w) = known_folder(&FOLDERID_Windows) {
        let _ = std::process::Command::new(w.join("explorer.exe"))
            .raw_arg(arg)
            .spawn();
    }
}

pub fn show_in_explorer(path: &Path) {
    // Windows doesn't allow quotes in names, but never rely on that.
    let p = path.to_string_lossy();
    if !p.contains('"') {
        explorer(&format!("/select,\"{p}\""));
    }
}

pub fn open_recycle_bin() {
    explorer("shell:RecycleBinFolder");
}

/// Opens a web page in the person's own browser.
pub fn open_page(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    let (open, url) = (wide("open".as_ref()), wide(url.as_ref()));
    // SAFETY: both strings are zero-ended and outlive the call.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            open.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}
pub fn error_box(text: &str) {
    let t = wide(text.as_ref());
    let c = wide("Stuffed".as_ref());
    // SAFETY: both strings are zero-ended and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            t.as_ptr(),
            c.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
