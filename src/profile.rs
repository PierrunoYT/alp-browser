// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the files that Alp keeps in the browser profile have in common.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::de::DeserializeOwned;

/// Keeps other running copies from changing the file until the result is dropped. Take it before reading
/// what is about to be changed.
pub fn lock(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let lock = File::create(with_suffix(path, ".lock"))?;
    lock.lock()?;
    Ok(lock)
}

/// Reads a file that Alp has written, or `None` if there is none. Keeps a copy of a damaged one, so that it
/// can be saved by hand after Alp has replaced it.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let json = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        json => json?,
    };
    match serde_json::from_slice(&json) {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            eprintln!("alp: {} is damaged: {error}", path.display());
            fs::write(with_suffix(path, ".damaged"), json)?;
            Ok(None)
        }
    }
}

/// Writes the whole file. The old one stays intact if Alp stops halfway, or the computer does.
pub fn replace_file(path: &Path, content: &[u8]) -> io::Result<()> {
    replace(path, content, true)
}

/// Like `replace_file`, for a file that Alp writes all the time. Waiting for the disk would hold the window up, so the
/// file can be damaged if the computer loses its power right then.
pub fn replace_file_often(path: &Path, content: &[u8]) -> io::Result<()> {
    replace(path, content, false)
}

fn replace(path: &Path, content: &[u8], wait: bool) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = with_suffix(path, ".new");
    let mut file = File::create(&new)?;
    file.write_all(content)?;
    if wait {
        // The new name could otherwise be on the disk before the content.
        file.sync_all()?;
    }
    // Windows does not rename a file that is open.
    drop(file);
    fs::rename(new, path)
}

/// A name that nothing else has, on no computer.
pub fn random_name() -> io::Result<String> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Adds a number to the name of the file if there is one with this name already.
pub fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().map(|extension| format!(".{}", extension.to_string_lossy()));
    let extension = extension.unwrap_or_default();
    let numbered = (1..).map(|number| path.with_file_name(format!("{stem} ({number}){extension}")));
    let mut names = std::iter::once(path.to_owned()).chain(numbered);
    names.find(|name| !name.exists()).expect("there is always another number")
}

/// Writes a file for the user without replacing another one. Returns its path, which may have a number.
pub fn write_new(path: &Path, content: &[u8]) -> io::Result<PathBuf> {
    loop {
        let free = free_name(path);
        match File::create_new(&free) {
            Ok(mut file) => return file.write_all(content).map(|()| free),
            // Somebody else was faster.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && free.exists() => {}
            Err(error) => return Err(error),
        }
    }
}

pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut path = path.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

/// Finds pages by words from their title or address, in any order.
pub struct Search(Vec<String>);

impl Search {
    pub fn new(query: &str) -> Self {
        Self(query.split_whitespace().map(str::to_lowercase).collect())
    }

    pub fn matches(&self, title: &str, url: &str) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let (title, url) = (title.to_lowercase(), url.to_lowercase());
        self.0.iter().all(|word| title.contains(word) || url.contains(word))
    }
}
