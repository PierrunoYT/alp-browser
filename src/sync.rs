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

impl Records {
    /// Notes what the user has changed on this device since the last time. The names in `left_out` are not here for
    /// another reason than that the user has deleted them.
    pub fn note(&mut self, current: &BTreeMap<String, Value>, left_out: &BTreeSet<String>, now: u64) {
        for (name, value) in current {
            let known = self.0.get(name);
            if known.and_then(|record| record.value.as_ref()) != Some(value) {
                // A change here comes after the one that it replaces, even if a clock is wrong.
                let time = known.map_or(now, |record| now.max(record.time + 1));
                self.0.insert(name.clone(), Record { time, value: Some(value.clone()) });
            }
        }
        for (name, record) in &mut self.0 {
            if record.value.is_some() && !current.contains_key(name) && !left_out.contains(name) {
                *record = Record { time: now.max(record.time + 1), value: None };
            }
        }
    }

    /// Takes over what is newer on another device. Returns the names of what is different now.
    pub fn merge(&mut self, other: Self, now: u64) -> Vec<String> {
        let mut changed = Vec::new();
        for (name, record) in other.0 {
            // It would win over all changes until then.
            if record.time > now + MAX_AHEAD {
                continue;
            }
            let known = self.0.get(&name);
            if known.is_none_or(|known| record.is_newer_than(known)) {
                if known.and_then(|known| known.value.as_ref()) != record.value.as_ref() {
                    changed.push(name.clone());
                }
                self.0.insert(name, record);
            }
        }
        changed
    }

    /// The names of everything that is not deleted.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.0.iter().filter(|(_, record)| record.value.is_some()).map(|(name, _)| name)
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

    fn note(records: &mut Records, entries: &[(&str, &str)], now: u64) {
        let current = entries.iter().map(|(name, value)| ((*name).to_owned(), json!(value))).collect();
        records.note(&current, &BTreeSet::new(), now);
    }

    #[test]
    fn what_a_device_cannot_use_is_not_deleted() {
        let mut one = Records::default();
        note(&mut one, &[("a", "1")], 100);
        one.note(&BTreeMap::new(), &BTreeSet::from(["a".to_owned()]), 200);
        assert_eq!(one.get("a"), Some(&json!("1")));
    }

    #[test]
    fn devices_become_alike() {
        let (mut one, mut two) = (Records::default(), Records::default());
        note(&mut one, &[("a", "1"), ("b", "1")], 100);
        note(&mut two, &[("c", "1")], 100);
        assert_eq!(two.merge(one.clone(), 100), ["a", "b"]);
        assert_eq!(one.merge(two.clone(), 100), ["c"]);
        assert_eq!(one, two);
        // Nothing has changed since.
        note(&mut one, &[("a", "1"), ("b", "1"), ("c", "1")], 200);
        assert_eq!(one, two);
        assert!(two.merge(one, 200).is_empty());
    }

    #[test]
    fn deleted_things_stay_deleted() {
        let mut one = Records::default();
        note(&mut one, &[("a", "1")], 100);
        let mut two = one.clone();
        note(&mut one, &[], 200);
        assert_eq!(one.get("a"), None);
        // The other device still has it.
        assert!(one.merge(two.clone(), 200).is_empty());
        assert_eq!(two.merge(one.clone(), 200), ["a"]);
        assert_eq!(two.get("a"), None);
        // Adding it again counts.
        note(&mut two, &[("a", "2")], 300);
        one.merge(two, 300);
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
        one.merge(two.clone(), 200);
        two.merge(before, 200);
        assert_eq!(one, two);
        // This clock is behind, but the user has seen the other value.
        note(&mut one, &[("a", "three")], 50);
        two.merge(one, 200);
        assert_eq!(two.get("a"), Some(&json!("three")));
    }

    #[test]
    fn a_clock_in_the_future_does_not_win_forever() {
        let (mut one, mut two) = (Records::default(), Records::default());
        note(&mut one, &[("a", "1")], 100);
        note(&mut two, &[("a", "2")], 100 + 2 * MAX_AHEAD);
        assert!(one.merge(two, 100).is_empty());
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
