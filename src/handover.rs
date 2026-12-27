// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Hands addresses over to the main window, such as those of a new Alp when the user clicks a link in another program,
//! or of a tab in another window. They go through a folder in the browser profile, which only the user can write to.

use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use crate::profile::{random_name, replace_file};

/// How long the running Alp may take, which may be busy or an older version that does not know this.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long it may take to open the addresses once it has taken them.
const OPENING: Duration = Duration::from_secs(15);
/// When nobody can be waiting anymore for a file to be taken.
const LIFETIME: Duration = Duration::from_secs(60);

/// The ending of a file while it waits for a running Alp, of one that this has taken, and of one that it could not open.
/// Once the addresses are open, the file is gone.
const WAITING: &str = "txt";
const TAKEN: &str = "taken";
const FAILED: &str = "failed";

/// Where the running Alp has to look.
pub fn folder(profile: &Path) -> PathBuf {
    profile.join("open")
}

/// Waits until the running Alp has renamed or deleted a file. If it does not do that in time, this deletes the file and
/// returns `false`.
fn wait_for_answer(file: &Path, patience: Duration) -> io::Result<bool> {
    let end = Instant::now() + patience;
    // Without an answer, the file may still be there.
    while file.try_exists().unwrap_or(true) {
        if Instant::now() > end {
            return match fs::remove_file(file) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
                deleted => deleted.map(|()| false),
            };
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}

/// Returns whether the running Alp has opened the addresses, or `false` if it did not take them. An error can also mean
/// that it has taken them, but could not open all.
pub fn send(profile: &Path, addresses: &[String]) -> io::Result<bool> {
    // A window can send several at once.
    let file = folder(profile).join(random_name()?).with_extension(WAITING);
    let lines: Vec<String> = addresses.iter().map(|address| address.replace(['\r', '\n'], " ")).collect();
    replace_file(&file, lines.join("\n").as_bytes())?;
    if !wait_for_answer(&file, PATIENCE)? {
        return Ok(false);
    }
    if !wait_for_answer(&file.with_extension(TAKEN), OPENING)? {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "the main window does not say whether the page is open"));
    }
    match fs::remove_file(file.with_extension(FAILED)) {
        Ok(()) => Err(io::Error::other("the main window could not open the page")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

/// Addresses that somebody else has sent, who waits for `answer`.
pub struct Handed {
    pub addresses: Vec<String>,
    file: PathBuf,
}

impl Handed {
    /// Tells the sender whether all addresses are open.
    pub fn answer(self, is_open: bool) {
        let told = if is_open {
            fs::remove_file(&self.file)
        } else {
            fs::rename(&self.file, self.file.with_extension(FAILED))
        };
        // The sender may have given up.
        if let Err(error) = told
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("alp: cannot tell another window whether a page is open: {error}");
        }
    }
}

/// Takes the addresses that others have sent.
pub fn receive(profile: &Path) -> Vec<Handed> {
    let files = fs::read_dir(folder(profile)).into_iter().flatten().flatten().map(|file| file.path());
    let mut handed = Vec::new();
    for file in files {
        let Ok(modified) = fs::metadata(&file).and_then(|file| file.modified()) else { continue };
        if modified.elapsed().unwrap_or_default() > LIFETIME {
            // One that crashed while it waited may have left an old file.
            let _ = fs::remove_file(&file);
            continue;
        }
        if file.extension().is_none_or(|extension| extension != WAITING) {
            continue;
        }
        let taken = file.with_extension(TAKEN);
        if let Ok(text) = fs::read_to_string(&file)
            && fs::rename(&file, &taken).is_ok()
        {
            handed.push(Handed { addresses: text.lines().map(str::to_owned).collect(), file: taken });
        }
    }
    handed
}

#[cfg(test)]
mod tests {
    use std::process;

    use super::*;

    /// Takes what others have sent and opens it.
    fn open(profile: &Path) -> Vec<String> {
        let answer = |handed: Handed| {
            let addresses = handed.addresses.clone();
            handed.answer(true);
            addresses
        };
        receive(profile).into_iter().flat_map(answer).collect()
    }

    #[test]
    #[cfg(windows)]
    fn addresses_that_nobody_can_take_are_not_lost() {
        use std::os::windows::fs::OpenOptionsExt;

        let profile = std::env::temp_dir().join(format!("alp-handover-kept-{}", process::id()));
        fs::create_dir_all(folder(&profile)).unwrap();
        let sender = thread::spawn({
            let profile = profile.clone();
            move || send(&profile, &["https://a.test/".to_owned()])
        });
        // Another program, such as a virus scanner, lets others only read the file.
        let open = || {
            let mut files = fs::read_dir(folder(&profile)).unwrap().map(|file| file.unwrap().path());
            let file = files.find(|file| file.extension().is_some_and(|extension| extension == "txt"))?;
            fs::File::options().read(true).share_mode(1).open(file).ok()
        };
        let scanner = loop {
            if let Some(scanner) = open() {
                break scanner;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert!(receive(&profile).is_empty());
        assert!(sender.join().unwrap().is_err());
        drop(scanner);
        fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn either_the_sender_or_the_receiver_opens_the_addresses() {
        let profile = std::env::temp_dir().join(format!("alp-handover-{}", process::id()));
        let addresses = ["https://a.test/?x=1&y".to_owned(), "two\nlines".to_owned()];
        // Nobody is there.
        assert!(!send(&profile, &addresses).unwrap());
        assert!(open(&profile).is_empty());

        let sender = thread::spawn({
            let profile = profile.clone();
            move || send(&profile, &addresses).unwrap()
        });
        let received = loop {
            let received = open(&profile);
            if !received.is_empty() {
                break received;
            }
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(received, ["https://a.test/?x=1&y", "two lines"]);
        assert!(sender.join().unwrap());

        // The user moves two tabs, one right after the other.
        let senders = ["https://c.test/", "https://d.test/"].map(|address| {
            let profile = profile.clone();
            thread::spawn(move || send(&profile, &[address.to_owned()]).unwrap())
        });
        let mut received = Vec::new();
        while received.len() < 2 {
            received.extend(open(&profile));
            thread::sleep(Duration::from_millis(5));
        }
        received.sort();
        assert_eq!(received, ["https://c.test/", "https://d.test/"]);
        assert!(senders.into_iter().all(|sender| sender.join().unwrap()));

        for name in ["1.txt", "2.taken"] {
            let old = folder(&profile).join(name);
            fs::write(&old, "https://old.test/").unwrap();
            let file = fs::File::options().write(true).open(&old).unwrap();
            file.set_modified(std::time::SystemTime::now() - 2 * LIFETIME).unwrap();
            drop(file);
            assert!(receive(&profile).is_empty() && !old.exists());
        }
        fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn the_sender_waits_until_the_addresses_are_open() {
        let profile = std::env::temp_dir().join(format!("alp-handover-answer-{}", process::id()));
        for is_open in [true, false] {
            let sender = thread::spawn({
                let profile = profile.clone();
                move || send(&profile, &["https://a.test/".to_owned()])
            });
            let handed = loop {
                if let Some(handed) = receive(&profile).pop() {
                    break handed;
                }
                thread::sleep(Duration::from_millis(5));
            };
            thread::sleep(Duration::from_millis(200));
            assert!(!sender.is_finished() && receive(&profile).is_empty());
            handed.answer(is_open);
            assert_eq!(sender.join().unwrap().is_ok(), is_open);
            assert_eq!(fs::read_dir(folder(&profile)).unwrap().count(), 0);
        }
        fs::remove_dir_all(profile).unwrap();
    }
}
