// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Updates by installing the Debian package, for which the system asks for the password of the user.

use std::{
    fs::{self, File},
    io,
    path::Path,
    process::{Command, Stdio},
};

use crate::launch;

/// Where the package puts Alp.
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
    launch::program().is_ok_and(|program| program == Path::new(PROGRAM))
        && [ASK, INSTALL, "/var/lib/dpkg/info/alp.list"].iter().all(|file| Path::new(file).exists())
}

/// Installs the package. This Alp goes on running until it closes.
pub fn prepare_update(package: &Path) -> io::Result<()> {
    // Not through a pipe. If the user closes Alp meanwhile, that would break and stop the installation halfway.
    let errors = package.with_extension("log");
    let mut install = Command::new(ASK);
    install.args([INSTALL, "install", "--yes"]).arg(package);
    install.stdin(Stdio::null()).stdout(Stdio::null()).stderr(File::create(&errors)?);
    if install.status()?.success() {
        return Ok(());
    }
    Err(io::Error::other(String::from_utf8_lossy(&fs::read(errors)?).trim().to_owned()))
}

/// Starts the new version after this one has closed.
pub fn finish_update(_package: &Path) -> io::Result<()> {
    Command::new(PROGRAM).spawn().map(drop)
}
