// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Updates by installing the Debian package, for which the system asks for the password of the user.

use std::{env, fs::File, io, path::Path, process::Command};

/// Where the package puts Alp. The path of the running program changes once that is replaced.
const PROGRAM: &str = "/usr/bin/alp";
/// What lets the user run something as administrator.
const ASK: &str = "/usr/bin/pkexec";
const INSTALL: &str = "/usr/bin/apt-get";

/// The SHA-256 of a file in lowercase.
pub fn sha256_of_file(file: &Path) -> io::Result<String> {
    let output = Command::new("sha256sum").stdin(File::open(file)?).output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).chars().take(64).collect())
}

/// Whether this Alp comes from the package.
pub fn can_update() -> bool {
    env::current_exe().is_ok_and(|program| program == Path::new(PROGRAM))
        && [ASK, INSTALL, "/var/lib/dpkg/info/alp.list"].iter().all(|file| Path::new(file).exists())
}

/// Installs the package. This Alp goes on running until it closes.
pub fn prepare_update(package: &Path) -> io::Result<()> {
    let output = Command::new(ASK).args([INSTALL, "install", "--yes"]).arg(package).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
}

/// Starts the new version after this one has closed.
pub fn finish_update(_package: &Path) -> io::Result<()> {
    Command::new(PROGRAM).spawn().map(drop)
}
