// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Updates with the installer, which closes the other windows and starts Alp again.

use std::{env, fs, io, path::Path, process::Command};

use super::sha256;

/// The SHA-256 of a file in lowercase.
pub fn sha256_of_file(file: &Path) -> io::Result<String> {
    sha256(&fs::read(file)?)
}

/// Whether the installer has put this Alp here. Another one, such as one that somebody has built, would stay as it is.
pub fn can_update() -> bool {
    env::current_exe().is_ok_and(|program| program.with_file_name("unins000.exe").is_file())
}

/// Windows cannot replace a program that runs, so there is nothing to do before Alp closes.
pub fn prepare_update(_installer: &Path) -> io::Result<()> {
    Ok(())
}

/// Goes on after Alp has closed. The installer shows its progress and errors, but asks nothing.
pub fn finish_update(installer: &Path) -> io::Result<()> {
    Command::new(installer).args(["/SILENT", "/NORESTART", "/RELAUNCH"]).spawn().map(drop)
}
