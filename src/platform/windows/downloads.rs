// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Asking about dangerous downloads, and following those of closed tabs.

use std::{
    error::Error,
    fs::File,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use tao::event_loop::EventLoopProxy;
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Deferral, ICoreWebView2DownloadOperation, ICoreWebView2SaveFileSecurityCheckStartingEventArgs,
    },
    take_pwstr,
};
use windows::{
    Win32::Foundation::{ERROR_SHARING_VIOLATION, HANDLE},
    Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
    },
    Win32::UI::Shell::{
        AssocIsDangerous, FOLDERID_Downloads, ILCreateFromPathW, ILFree, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        SHOpenFolderAndSelectItems,
    },
    core::HSTRING,
};
use wry::WebView;

use super::{Hooks, Sender, set_muted};
use crate::UserEvent;

/// A download that has not ended.
pub struct Running {
    pub url: String,
    pub path: PathBuf,
    pub operation: ICoreWebView2DownloadOperation,
}

impl Running {
    /// Whether it goes to this file, whose name may have other capital letters.
    pub fn is_for(&self, file: &Path) -> bool {
        self.path == file || self.path.to_string_lossy().to_lowercase() == file.to_string_lossy().to_lowercase()
    }
}

/// Ends the download to this file if it is one of this page. WebView2 deletes what is there already.
pub fn cancel_download(hooks: &Hooks, file: &Path) {
    let operation = |running: &Running| running.is_for(file).then(|| running.operation.clone());
    let found = hooks.downloads.borrow().iter().find_map(operation);
    // Its end changes the list.
    if let Some(operation) = found
        && let Err(error) = unsafe { operation.Cancel() }
    {
        eprintln!("alp: cannot stop a download: {error}");
    }
}

/// The files of the downloads that wait for the user.
static WAITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The question whether to keep a download that could harm the computer, such as a program. The file has another
/// name until the user has answered. Without an answer, WebView2 deletes it.
pub struct KeepRequest {
    args: ICoreWebView2SaveFileSecurityCheckStartingEventArgs,
    deferral: ICoreWebView2Deferral,
    pub path: PathBuf,
}

impl KeepRequest {
    pub fn new(
        args: ICoreWebView2SaveFileSecurityCheckStartingEventArgs,
        path: PathBuf,
    ) -> windows::core::Result<Self> {
        unsafe {
            args.SetCancelSave(true)?;
            let deferral = args.GetDeferral()?;
            waiting().push(path.clone());
            Ok(Self { args, deferral, path })
        }
    }

    /// Windows still checks the program when the user starts it, as the file is marked as one from the internet.
    pub fn keep(self) -> windows::core::Result<()> {
        unsafe {
            self.args.SetSuppressDefaultPolicy(true)?;
            self.args.SetCancelSave(false)
        }
    }
}

impl Drop for KeepRequest {
    fn drop(&mut self) {
        waiting().retain(|path| *path != self.path);
        if let Err(error) = unsafe { self.deferral.Complete() } {
            eprintln!("alp: cannot answer whether to keep a download: {error}");
        }
    }
}

/// Whether opening this type of file can run a program.
pub fn is_dangerous(file: &Path) -> bool {
    let Some(extension) = file.extension().map(|extension| extension.to_string_lossy().to_lowercase()) else {
        return false;
    };
    match &*extension {
        // Windows shows what is in them.
        "7z" | "gz" | "rar" | "tar" => false,
        // Missing in the list of Windows.
        "application" | "appinstaller" | "appx" | "appxbundle" | "diagcab" | "dll" | "jar" | "msix"
        | "msixbundle" | "py" | "pyw" | "rdp" | "search-ms" | "sys" | "xll" => true,
        _ => unsafe { AssocIsDangerous(&HSTRING::from(format!(".{extension}"))) }.as_bool(),
    }
}

/// The disk of a file and its number there, which stay the same when it gets another name.
pub fn file_id(file: &Path) -> io::Result<(u64, u64)> {
    // This also works while others use the file, and does not follow links.
    let file = File::options().access_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(file)?;
    let mut data = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut data) }?;
    let number = u64::from(data.nFileIndexHigh) << 32 | u64::from(data.nFileIndexLow);
    Ok((data.dwVolumeSerialNumber.into(), number))
}

fn waiting() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    WAITING.lock().unwrap_or_else(|error| error.into_inner())
}

/// Hides the page of a closed tab if it has running downloads. Returns whether to keep it until they end, as only
/// their page tells.
pub fn keep_for_downloads(tab: &WebView, hooks: &Hooks, proxy: &EventLoopProxy<UserEvent>) -> bool {
    if hooks.downloads.borrow().is_empty() {
        return false;
    }
    let exists = tab.set_visible(false).is_ok();
    if !exists || hooks.opening.get() {
        // A link opened the tab for a file. Some versions of WebView2 close such a page themselves, now or in a
        // moment, and then it does not tell anymore.
        for Running { url, path, .. } in &*hooks.downloads.borrow() {
            watch_download(url.clone(), path.clone(), proxy);
        }
    }
    if exists {
        // The page itself is closed for the user, so it must not go on. If it objects, it is at least quiet.
        let _ = set_muted(tab, true);
        let _ = tab.load_url("about:blank");
    }
    exists
}

/// Reports the end of a download that WebView2 does not report. Until then, nobody else can write to its file, and
/// WebView2 deletes that if the download fails.
fn watch_download(url: String, path: PathBuf, proxy: &EventLoopProxy<UserEvent>) {
    let sender = Sender(proxy.clone());
    thread::spawn(move || {
        let sender = sender;
        // WebView2 makes the file a little later than it reports the download.
        let mut end = Instant::now() + Duration::from_secs(5);
        let success = loop {
            if waiting().contains(&path) {
                end = Instant::now() + Duration::from_secs(5);
            }
            match File::options().write(true).open(&path) {
                Ok(_) => break true,
                Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => {
                    end = Instant::now() + Duration::from_secs(1);
                }
                // While Windows deletes a file, it denies access to it.
                Err(error) if Instant::now() > end => break error.kind() != io::ErrorKind::NotFound,
                Err(_) => {}
            }
            thread::sleep(Duration::from_millis(200));
        };
        let _ = sender.0.send_event(UserEvent::Downloaded { url, path: Some(path), success });
    });
}

pub fn show_in_folder(file: &Path) -> Result<(), Box<dyn Error>> {
    unsafe {
        let item = ILCreateFromPathW(&HSTRING::from(file));
        if item.is_null() {
            return Err("Windows does not find the file".into());
        }
        let shown = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
        Ok(shown?)
    }
}

pub fn downloads_dir() -> Option<PathBuf> {
    let folder = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) }.ok()?;
    Some(take_pwstr(folder).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_about_files_that_can_run() {
        for name in ["a.exe", "a.EXE", "a.pdf.msi", "a.bat", "a.ps1", "a.js", "a.lnk", "a.iso", "a.jar", "a.msix"] {
            assert!(is_dangerous(Path::new(name)), "{name}");
        }
        for name in ["a", "a.bin", "a.zip", "a.7z", "a.pdf", "a.png", "exe", "a.exe.txt"] {
            assert!(!is_dangerous(Path::new(name)), "{name}");
        }
    }
}
