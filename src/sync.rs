// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Keeps several devices alike through a folder that the user shares between them. Each device only writes a file
//! of its own there, so that two never change the same one.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use argon2::Argon2;
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a file starts with. It also tells the version of the format.
const MAGIC: &[u8] = b"Alp sync 1\n";
const SALT: usize = 16;
const NONCE: usize = 24;
/// How far the clock of another device may be ahead, in seconds.
const MAX_AHEAD: u64 = 24 * 60 * 60;

/// Something that devices share, such as a bookmark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// When it changed last, in seconds since 1970.
    pub time: u64,
    /// Nothing if the user has deleted it. Other devices have to know that.
    pub value: Option<Value>,
}

impl Record {
    /// Decides the same on each device, also if two changes came in the same second.
    fn is_newer_than(&self, other: &Self) -> bool {
        let text = |record: &Self| record.value.as_ref().map(Value::to_string);
        (self.time, text(self)) > (other.time, text(other))
    }
}

/// All that devices share, by a name such as `bookmark https://example.com/`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Records(BTreeMap<String, Record>);

/// What this device has instead of the records with these names, or nothing, as it could not take them over. The user has
/// not made this difference, so the other devices must not get it.
pub type Behind = BTreeMap<String, Option<Value>>;

impl Records {
    /// Notes what the user has changed on this device since the last time. Returns whether there was anything.
    pub fn note(&mut self, current: &BTreeMap<String, Value>, behind: &mut Behind, now: u64) -> bool {
        // The user has changed the others since.
        behind.retain(|name, local| current.get(name) == local.as_ref());
        let mut has_changed = false;
        for (name, value) in current {
            let known = self.0.get(name);
            if known.and_then(|record| record.value.as_ref()) != Some(value) && !behind.contains_key(name) {
                // A change here comes after the one that it replaces, even if a clock is wrong.
                let time = known.map_or(now, |record| now.max(record.time + 1));
                self.0.insert(name.clone(), Record { time, value: Some(value.clone()) });
                has_changed = true;
            }
        }
        for (name, record) in &mut self.0 {
            if record.value.is_some() && !current.contains_key(name) && !behind.contains_key(name) {
                *record = Record { time: now.max(record.time + 1), value: None };
                has_changed = true;
            }
        }
        has_changed
    }

    /// Takes over what is newer on another device, which this device is then behind. Adds the names of that to
    /// `changed`. Returns whether there was anything newer, even if only the time or a deletion of something that was
    /// never here. Other devices may only hear of it from this one.
    pub fn merge(&mut self, other: Self, behind: &mut Behind, changed: &mut BTreeSet<String>, now: u64) -> bool {
        let mut has_changed = false;
        for (name, record) in other.0 {
            // It would win over all changes until then.
            if record.time > now + MAX_AHEAD {
                continue;
            }
            let known = self.0.get(&name);
            if known.is_none_or(|known| record.is_newer_than(known)) {
                let before = known.and_then(|known| known.value.as_ref());
                if before != record.value.as_ref() {
                    behind.entry(name.clone()).or_insert_with(|| before.cloned());
                    changed.insert(name.clone());
                }
                self.0.insert(name, record);
                has_changed = true;
            }
        }
        has_changed
    }

    /// When `merge` takes the next record that it leaves out for now, as its time is too far in the future.
    pub fn next_due(&self, now: u64) -> Option<u64> {
        self.0.values().map(|record| record.time).filter(|time| *time > now + MAX_AHEAD).min().map(|time| time - MAX_AHEAD)
    }

    /// Takes note that this device has lost everything of some kinds, rather than that the user has deleted it.
    pub fn restore(&self, kinds: &[&str], current: &BTreeMap<String, Value>, behind: &mut Behind) {
        for (name, record) in &self.0 {
            let is_lost = kinds.iter().any(|kind| name.starts_with(kind));
            if is_lost && record.value.as_ref() != current.get(name) {
                behind.insert(name.clone(), current.get(name).cloned());
            }
        }
    }

    /// Takes note of which of these names this device has taken over. `failed` are those that it could not save.
    pub fn settle(
        &self,
        names: &BTreeSet<String>,
        failed: &BTreeSet<String>,
        current: &BTreeMap<String, Value>,
        behind: &mut Behind,
    ) {
        for name in names {
            let (new, local) = (self.get(name), current.get(name));
            // This device still uses a space that another one has deleted. It comes back there.
            let is_kept = new.is_none() && !failed.contains(name);
            if new == local || is_kept {
                behind.remove(name);
            } else {
                behind.insert(name.clone(), local.cloned());
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)?.value.as_ref()
    }
}

fn cipher(password: &str, salt: &[u8]) -> io::Result<XChaCha20Poly1305> {
    let mut key = [0; 32];
    // The defaults of the crate are those that OWASP recommends for Argon2id.
    let made = Argon2::default().hash_password_into(password.as_bytes(), salt, &mut key);
    made.map_err(|error| io::Error::other(error.to_string()))?;
    Ok(XChaCha20Poly1305::new(&key.into()))
}

/// Makes the content of a file that only those with the password can read or change.
pub fn seal(records: &Records, password: &str) -> io::Result<Vec<u8>> {
    let mut random = [0; SALT + NONCE];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let (salt, nonce) = random.split_at(SALT);
    let nonce: [u8; NONCE] = nonce.try_into().expect("it has this length");
    let text = serde_json::to_vec(records)?;
    let payload = Payload { msg: &text, aad: MAGIC };
    let sealed = cipher(password, salt)?.encrypt(&XNonce::from(nonce), payload);
    let sealed = sealed.map_err(|_| io::Error::other("cannot encrypt"))?;
    Ok([MAGIC, &random, &sealed].concat())
}

/// Reads the file of a device. Returns `None` if the password is another one, or the file is damaged.
pub fn open(file: &[u8], password: &str) -> io::Result<Option<Records>> {
    let Some((random, sealed)) = file.strip_prefix(MAGIC).and_then(|rest| rest.split_at_checked(SALT + NONCE)) else {
        return Ok(None);
    };
    let (salt, nonce) = random.split_at(SALT);
    let nonce: [u8; NONCE] = nonce.try_into().expect("it has this length");
    let payload = Payload { msg: sealed, aad: MAGIC };
    let Ok(text) = cipher(password, salt)?.decrypt(&XNonce::from(nonce), payload) else { return Ok(None) };
    Ok(Some(serde_json::from_slice(&text)?))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn state(entries: &[(&str, &str)]) -> BTreeMap<String, Value> {
        entries.iter().map(|(name, value)| ((*name).to_owned(), json!(value))).collect()
    }

    fn note(records: &mut Records, entries: &[(&str, &str)], now: u64) {
        records.note(&state(entries), &mut Behind::new(), now);
    }

    /// Returns the names of what is different now.
    fn merge(records: &mut Records, other: Records, now: u64) -> Vec<String> {
        let mut changed = BTreeSet::new();
        records.merge(other, &mut Behind::new(), &mut changed, now);
        changed.into_iter().collect()
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn what_a_device_cannot_take_over_is_no_change_by_the_user() {
        let old = [("changed", "old"), ("deleted", "old"), ("same", "1")];
        let mut one = Records::default();
        note(&mut one, &old, 100);
        let mut two = one.clone();
        note(&mut two, &[("changed", "new"), ("new", "new"), ("same", "1")], 200);

        let (mut behind, mut changed) = (Behind::new(), BTreeSet::new());
        assert!(one.merge(two.clone(), &mut behind, &mut changed, 200));
        assert_eq!(changed, names(&["changed", "deleted", "new"]));
        // Alp has stopped before it could save anything of that.
        assert!(!one.note(&state(&old), &mut behind, 300));
        assert_eq!(one, two);
        // Nothing can be saved.
        one.settle(&changed, &changed, &state(&old), &mut behind);
        assert!(!one.note(&state(&old), &mut behind, 300));
        assert_eq!(one, two);
        // Only one cannot be used here.
        let taken = state(&[("changed", "new"), ("same", "1")]);
        one.settle(&changed, &BTreeSet::new(), &taken, &mut behind);
        assert_eq!(behind, Behind::from([("new".to_owned(), None)]));
        assert!(!one.note(&taken, &mut behind, 300));
        assert_eq!(one, two);
        // The user can still change it.
        assert!(one.note(&state(&[("changed", "new"), ("same", "1"), ("new", "own")]), &mut behind, 300));
        assert_eq!((one.get("new"), behind.len()), (Some(&json!("own")), 0));
    }

    #[test]
    fn what_a_device_still_uses_comes_back_on_the_others() {
        let mut one = Records::default();
        note(&mut one, &[("space", "1")], 100);
        let mut two = one.clone();
        note(&mut two, &[], 200);
        let (mut behind, mut changed) = (Behind::new(), BTreeSet::new());
        one.merge(two, &mut behind, &mut changed, 200);
        one.settle(&changed, &BTreeSet::new(), &state(&[("space", "1")]), &mut behind);
        assert!(one.note(&state(&[("space", "1")]), &mut behind, 300));
        assert_eq!(one.get("space"), Some(&json!("1")));
    }

    #[test]
    fn a_lost_file_deletes_nothing_and_an_empty_one_does() {
        let mut records = Records::default();
        note(&mut records, &[("space main", "Work"), ("space b", "1"), ("tab b x", "1"), ("search s", "1")], 100);
        let before = records.clone();
        // What Alp starts with if there is no file.
        let current = state(&[("space main", "Main")]);
        let mut behind = Behind::new();
        records.restore(&["space ", "tab "], &current, &mut behind);
        assert_eq!(behind.keys().cloned().collect::<BTreeSet<_>>(), names(&["space b", "space main", "tab b x"]));
        assert!(records.note(&current, &mut behind, 200));
        for name in ["space main", "space b", "tab b x"] {
            assert_eq!(records.get(name), before.get(name), "{name}");
        }
        assert_eq!(records.get("search s"), None);
    }

    #[test]
    fn devices_pass_on_what_changes_nothing_for_them() {
        let mut one = Records::default();
        note(&mut one, &[("a", "1"), ("b", "1")], 100);
        note(&mut one, &[("b", "1")], 200);
        let mut two = Records::default();
        note(&mut two, &[("b", "1")], 50);
        let (mut behind, mut changed) = (Behind::new(), BTreeSet::new());
        // One was never here, and the other one is the same.
        assert!(two.merge(one.clone(), &mut behind, &mut changed, 200));
        assert!(behind.is_empty() && changed.is_empty());
        assert_eq!(one, two);
        assert!(!two.merge(one, &mut behind, &mut changed, 200));
    }

    #[test]
    fn devices_become_alike() {
        let (mut one, mut two) = (Records::default(), Records::default());
        note(&mut one, &[("a", "1"), ("b", "1")], 100);
        note(&mut two, &[("c", "1")], 100);
        assert_eq!(merge(&mut two, one.clone(), 100), ["a", "b"]);
        assert_eq!(merge(&mut one, two.clone(), 100), ["c"]);
        assert_eq!(one, two);
        // Nothing has changed since.
        note(&mut one, &[("a", "1"), ("b", "1"), ("c", "1")], 200);
        assert_eq!(one, two);
        assert!(merge(&mut two, one, 200).is_empty());
    }

    #[test]
    fn deleted_things_stay_deleted() {
        let mut one = Records::default();
        note(&mut one, &[("a", "1")], 100);
        let mut two = one.clone();
        note(&mut one, &[], 200);
        assert_eq!(one.get("a"), None);
        // The other device still has it.
        assert!(merge(&mut one, two.clone(), 200).is_empty());
        assert_eq!(merge(&mut two, one.clone(), 200), ["a"]);
        assert_eq!(two.get("a"), None);
        // Adding it again counts.
        note(&mut two, &[("a", "2")], 300);
        merge(&mut one, two, 300);
        assert_eq!(one.get("a"), Some(&json!("2")));
    }

    #[test]
    fn the_last_change_wins_on_all_devices() {
        let mut one = Records::default();
        note(&mut one, &[("a", "old")], 100);
        let mut two = one.clone();
        note(&mut one, &[("a", "one")], 200);
        note(&mut two, &[("a", "two")], 200);
        let before = one.clone();
        merge(&mut one, two.clone(), 200);
        merge(&mut two, before, 200);
        assert_eq!(one, two);
        // This clock is behind, but the user has seen the other value.
        note(&mut one, &[("a", "three")], 50);
        merge(&mut two, one, 200);
        assert_eq!(two.get("a"), Some(&json!("three")));
    }

    #[test]
    fn a_clock_in_the_future_does_not_win_forever() {
        let (mut one, mut two) = (Records::default(), Records::default());
        note(&mut one, &[("a", "1")], 100);
        note(&mut two, &[("a", "2")], 100 + 2 * MAX_AHEAD);
        assert!(merge(&mut one, two, 100).is_empty());
        assert_eq!(one.get("a"), Some(&json!("1")));
    }

    #[test]
    fn only_the_password_opens_a_file() {
        let mut records = Records::default();
        note(&mut records, &[("bookmark https://secret.test/", "Secret")], 100);
        let mut file = seal(&records, "ferret").unwrap();
        assert!(!String::from_utf8_lossy(&file).contains("secret"));
        assert_ne!(file, seal(&records, "ferret").unwrap());
        assert_eq!(open(&file, "ferret").unwrap(), Some(records));
        assert_eq!(open(&file, "Ferret").unwrap(), None);
        *file.last_mut().unwrap() ^= 1;
        assert_eq!(open(&file, "ferret").unwrap(), None);
        for damaged in [&b""[..], b"Alp sync 1\nshort", b"something else"] {
            assert_eq!(open(damaged, "ferret").unwrap(), None);
        }
    }
}
