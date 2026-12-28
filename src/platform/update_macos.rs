// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Updates by replacing the app with the one in the disk image. All programs used here are a part of macOS.

use std::{
    env,
    ffi::{CString, c_char, c_int, c_uint},
    fs::{self, File},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::profile::random_name;

/// How the name of the new app starts until it takes the place of this one.
const NEW: &str = ".Alp-update-";
/// How the name of the folder starts where the disk image is open.
const MOUNTED: &str = "alp-update-";

/// Lets two files or folders swap their places.
const RENAME_SWAP: c_uint = 2;

unsafe extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
}

/// Runs a program to its end. It is an error if it fails.
fn run(command: &mut Command) -> io::Result<Output> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(output);
    }
    let program = command.get_program().to_string_lossy().into_owned();
    Err(io::Error::other(format!("{program}: {}", String::from_utf8_lossy(&output.stderr).trim())))
}

/// The SHA-256 of a file in lowercase.
pub fn sha256_of_file(file: &Path) -> io::Result<String> {
    let output = run(Command::new("/usr/bin/shasum").args(["-a", "256"]).stdin(File::open(file)?))?;
    Ok(String::from_utf8_lossy(&output.stdout).chars().take(64).collect())
}

/// The app that this program is in, if it is where the user has installed it.
fn installed_app() -> Option<PathBuf> {
    let program = env::current_exe().ok()?;
    let app = program.ancestors().find(|path| path.extension().is_some_and(|extension| extension == "app"))?;
    // macOS runs downloaded apps that nobody has moved from a place that cannot be changed.
    let is_elsewhere = ["/private/var/folders", "/Volumes"].iter().any(|place| app.starts_with(place));
    (!is_elsewhere).then(|| app.to_owned())
}

/// Who has signed the app, as the ID that Apple gives to developers.
fn team_of(app: &Path) -> Option<String> {
    let output = run(Command::new("/usr/bin/codesign").args(["--display", "--verbose=2"]).arg(app)).ok()?;
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    let team = text.lines().find_map(|line| line.strip_prefix("TeamIdentifier="))?;
    // Without a certificate, this is "not set".
    (team.len() == 10 && team.bytes().all(|byte| byte.is_ascii_alphanumeric())).then(|| team.to_owned())
}

/// Whether Alp can tell that a new app comes from the same people.
pub fn can_update() -> bool {
    installed_app().and_then(|app| team_of(&app)).is_some()
}

/// Puts the new app in the place of this one, which goes on running until Alp closes.
pub fn prepare_update(image: &Path) -> io::Result<()> {
    let app = installed_app().ok_or_else(|| io::Error::other("this is no installed app"))?;
    let team = team_of(&app).ok_or_else(|| io::Error::other("this app is not signed"))?;
    // Programs of an update that was interrupted may still use the last names.
    let name = random_name()?;
    // Not next to the image, whose folder nobody could delete as long as this is open.
    let mounted = env::temp_dir().join(format!("{MOUNTED}{name}"));
    fs::create_dir(&mounted)?;
    let opened = run(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mounted)
        .arg(image));
    let new = app.with_file_name(format!("{NEW}{name}.app"));
    let replaced = opened.and_then(|_| replace(&app, &mounted.join("Alp.app"), &new, &team));
    close_image(&mounted);
    replaced
}

/// Puts a copy of the app in the source in the place of this one. The copy is `new` until then.
fn replace(app: &Path, source: &Path, new: &Path, team: &str) -> io::Result<()> {
    let replaced = (|| {
        run(Command::new("/usr/bin/ditto").arg(source).arg(new))?;
        // Checks the copy, as nobody can change that by changing the image.
        let signed = format!("-R=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
        run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", &signed]).arg(new))?;
        // The computer may lose its power right after the swap.
        wait_for_disk(new)?;
        // In one step, so that there is a whole app whenever something interrupts this.
        swap(new, app)
    })();
    // By now, this is the old app if everything went well.
    delete_app(new);
    replaced
}

fn swap(one: &Path, other: &Path) -> io::Result<()> {
    let (one, other) = (CString::new(one.as_os_str().as_bytes())?, CString::new(other.as_os_str().as_bytes())?);
    match unsafe { renamex_np(one.as_ptr(), other.as_ptr(), RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Waits until all files in a folder are on the disk.
fn wait_for_disk(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            wait_for_disk(&entry.path())?;
        } else if kind.is_file() {
            File::open(entry.path())?.sync_all()?;
        }
    }
    Ok(())
}

fn delete_app(app: &Path) {
    if let Err(error) = fs::remove_dir_all(app)
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("alp: cannot delete {}: {error}", app.display());
    }
}

/// Closes the disk image in this folder, if there is one, and deletes the folder.
fn close_image(mounted: &Path) {
    // This fails as long as the image is open.
    if fs::remove_dir(mounted).is_ok() {
        return;
    }
    if let Err(error) = run(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(mounted)) {
        eprintln!("alp: cannot close the disk image: {error}");
    }
    let _ = fs::remove_dir(mounted);
}

/// Deletes what an update has left that was interrupted.
pub fn delete_left_update() {
    let Some(app) = installed_app() else { return };
    let left = |folder: &Path, start: &str| -> Vec<PathBuf> {
        let files = fs::read_dir(folder).into_iter().flatten().flatten();
        files.filter(|file| file.file_name().to_string_lossy().starts_with(start)).map(|file| file.path()).collect()
    };
    left(&env::temp_dir(), MOUNTED).iter().for_each(|mounted| close_image(mounted));
    if let Some(folder) = app.parent() {
        left(folder, NEW).iter().for_each(|app| delete_app(app));
    }
}

/// Starts the new app after this one has closed. Without `-n`, macOS would look for the one that is closing.
pub fn finish_update(_image: &Path) -> io::Result<()> {
    let app = installed_app().ok_or_else(|| io::Error::other("the app is gone"))?;
    run(Command::new("/usr/bin/open").arg("-n").arg(app)).map(drop)
}
