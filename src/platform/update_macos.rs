// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Updates by replacing the app with the one in the disk image. All programs used here are a part of macOS.

use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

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
    let mounted = image.with_extension("mounted");
    fs::create_dir_all(&mounted)?;
    run(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mounted)
        .arg(image))?;
    let replaced = replace(&app, &mounted.join("Alp.app"), &team);
    if let Err(error) = run(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mounted)) {
        eprintln!("alp: cannot close the disk image: {error}");
    }
    replaced
}

fn replace(app: &Path, source: &Path, team: &str) -> io::Result<()> {
    let (new, old) = (app.with_file_name(".Alp-new.app"), app.with_file_name(".Alp-old.app"));
    remove(&new)?;
    remove(&old)?;
    let replaced = (|| {
        run(Command::new("/usr/bin/ditto").arg(source).arg(&new))?;
        // Checks the copy, as nobody can change that by changing the image.
        let signed = format!("-R=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
        run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", &signed]).arg(&new))?;
        fs::rename(app, &old)?;
        fs::rename(&new, app).inspect_err(|_| {
            if let Err(error) = fs::rename(&old, app) {
                eprintln!("alp: cannot put the app back: {error}");
            }
        })
    })();
    let left = if replaced.is_ok() { &old } else { &new };
    if let Err(error) = remove(left) {
        eprintln!("alp: cannot delete {}: {error}", left.display());
    }
    replaced
}

fn remove(app: &Path) -> io::Result<()> {
    match fs::remove_dir_all(app) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Starts the new app after this one has closed. Without `-n`, macOS would look for the one that is closing.
pub fn finish_update(_image: &Path) -> io::Result<()> {
    let app = installed_app().ok_or_else(|| io::Error::other("the app is gone"))?;
    run(Command::new("/usr/bin/open").arg("-n").arg(app)).map(drop)
}
