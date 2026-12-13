// SPDX-FileCopyrightText: 2026 Patrick Gaskin
// SPDX-License-Identifier: GPL-3.0-or-later

//! The certificate pinned for each address, as a file in the state
//! directory: the same file and format the existing Linux client uses, so a
//! server reached through either is one pin rather than two.
//!
//! A remote desktop server's certificate is one it made for itself on first
//! start, and no authority vouches for it, so the identity is the key: a
//! fingerprint is pinned against the address the first time the user accepts
//! it and asks to remember it, a connection is silent while it matches, and
//! loud when it does not.
//!
//! What a pin means (the key an address is filed under, how fingerprints
//! compare, and when an answer is pinned) is `api::trust`; this module is
//! where the desktop keeps the pins, as a [`trust::Store`]. The file is a
//! line per address, `<address> <fingerprint>`, with `#` comments;
//! whitespace, control characters and `\` inside either are written as
//! `\xHH`. A line that does not read as an entry is kept as it was the next
//! time the file is written, so a hand edit gone wrong costs that entry and
//! nothing else. It is replaced whole, so a crash leaves the old one or the
//! new one, never half of either, and it is private to this user.

use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use api::trust;

/// One line of a store file.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Entry {
        key: String,
        value: String,
    },
    /// A comment, a blank line, or a line that does not parse: kept as it
    /// was read.
    Other(Vec<u8>),
}

/// A store file's lines, in order: what is read, changed and written back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Table {
    lines: Vec<Line>,
}

impl Table {
    /// Never fails: what is not an entry is kept as a line of something else.
    fn parse(bytes: &[u8]) -> Table {
        let mut lines: Vec<Line> = bytes.split(|&b| b == b'\n').map(parse_line).collect();
        // The newline that ends the last line is not a line after it.
        if bytes.is_empty() || bytes.ends_with(b"\n") {
            lines.pop();
        }
        Table { lines }
    }

    /// What `key` maps to: the first entry for it, as SSH reads its file.
    fn get(&self, key: &str) -> Option<&str> {
        self.entries().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Every entry, in file order.
    fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lines.iter().filter_map(|line| match line {
            Line::Entry { key, value } => Some((key.as_str(), value.as_str())),
            Line::Other(_) => None,
        })
    }

    /// `key` maps to `value` from now on: the first entry for it changed in
    /// place, any later ones dropped, and a new one at the end if there was
    /// none.
    fn set(&mut self, key: &str, value: &str) {
        let mut found = false;
        self.lines.retain_mut(|line| match line {
            Line::Entry { key: k, value: v } if k == key => {
                if found {
                    return false;
                }
                found = true;
                *v = value.to_string();
                true
            }
            _ => true,
        });
        if !found {
            self.lines.push(Line::Entry {
                key: key.to_string(),
                value: value.to_string(),
            });
        }
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for line in &self.lines {
            match line {
                Line::Entry { key, value } => {
                    out.extend_from_slice(escape(key).as_bytes());
                    out.push(b' ');
                    out.extend_from_slice(escape(value).as_bytes());
                }
                Line::Other(raw) => out.extend_from_slice(raw),
            }
            out.push(b'\n');
        }
        out
    }
}

fn parse_line(raw: &[u8]) -> Line {
    let other = || Line::Other(raw.to_vec());
    let Ok(text) = std::str::from_utf8(raw) else {
        return other();
    };
    let text = text.trim_ascii();
    if text.is_empty() || text.starts_with('#') {
        return other();
    }
    let mut tokens = text.split_ascii_whitespace();
    let (Some(key), Some(value), None) = (tokens.next(), tokens.next(), tokens.next()) else {
        return other();
    };
    match (unescape(key), unescape(value)) {
        (Some(key), Some(value)) => Line::Entry { key, value },
        _ => other(),
    }
}

/// What would split a token or start a comment, as `\xHH`; `\` itself too,
/// so that `\xHH` is the only escape there is.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        if c.is_ascii_control() || c == ' ' || c == '\\' || (i == 0 && c == '#') {
            out.push_str(&format!("\\x{:02x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn unescape(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let hex = bytes
                .get(i + 2..i + 4)
                .filter(|h| bytes[i + 1] == b'x' && h.iter().all(u8::is_ascii_hexdigit))?;
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A store file on disk, read afresh for every question so that an edit to
/// it counts from the next connection.
#[derive(Clone, Debug)]
struct Store {
    path: PathBuf,
}

impl Store {
    fn new(path: PathBuf) -> Store {
        Store { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// The file as it is; a file that is not there is an empty one.
    fn read(&self) -> io::Result<Table> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Table::parse(&bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Table::default()),
            Err(e) => Err(e),
        }
    }

    /// The file as it is, or as empty where it cannot be read, which is
    /// logged, since every question asked of an unreadable store has the
    /// answer a missing one has.
    fn read_or_empty(&self) -> Table {
        self.read().unwrap_or_else(|e| {
            log::warn!("{}: {e}; treated as empty", self.path.display());
            Table::default()
        })
    }

    /// `key` set to `value`, on disk. Read first, so that what another
    /// process wrote in the meantime is kept; a file that is there and cannot
    /// be read is left alone rather than replaced by one with a single line.
    fn set(&self, key: &str, value: &str) -> io::Result<()> {
        let mut table = self.read()?;
        if table.get(key) == Some(value) {
            return Ok(());
        }
        table.set(key, value);
        self.write(&table)
    }

    /// Replaces the file with `table`: written beside it, flushed, and
    /// renamed over it, private to this user.
    fn write(&self, table: &Table) -> io::Result<()> {
        let dir = self.path.parent().unwrap_or(Path::new("."));
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("store");
        let temp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        let written = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&temp)?;
            // A file left from an earlier crash keeps the mode it was made
            // with, which is not necessarily this one.
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            file.write_all(&table.to_bytes())?;
            file.sync_all()?;
            std::fs::rename(&temp, &self.path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        written
    }
}

/// The pin store: `api::trust`'s [`Store`](trust::Store) over the shared
/// `known_hosts` file.
#[derive(Clone, Debug)]
pub struct KnownHosts {
    store: Store,
}

impl KnownHosts {
    /// `known_hosts` in `config`, which is `Dirs::config`.
    pub fn in_dir(config: &Path) -> KnownHosts {
        KnownHosts {
            store: Store::new(config.join("known_hosts")),
        }
    }

    pub fn path(&self) -> &Path {
        self.store.path()
    }
}

impl trust::Store for KnownHosts {
    /// Read afresh for every question, so that an edit to the file counts
    /// from the next connection.
    fn pins(&self) -> Vec<(String, String)> {
        let table = self.store.read_or_empty();
        table
            .entries()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn put(&self, key: &str, fingerprint: &str) -> Result<(), String> {
        self.store
            .set(key, fingerprint)
            .map_err(|e| format!("{}: {e}", self.path().display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::events::Identity;
    use api::trust::{Decision, Pinned, Store as _};

    const FP: &str = "66:cc:ed:01:02:03:04:05:06:07:08:09:0a:0b:0c:0d";

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vento-known-hosts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_pin_survives_a_fresh_store_and_matches_case_and_spelling() {
        let dir = temp_dir("pin");
        let hosts = KnownHosts::in_dir(&dir);
        let host = Pinned {
            key: "host:3389".into(),
            first_sight_silent: false,
        };
        assert!(matches!(
            trust::decide(&hosts, &host, FP),
            Decision::Ask { .. }
        ));
        assert!(trust::answered(&hosts, &host, FP, true, true));
        let again = KnownHosts::in_dir(&dir);
        assert_eq!(
            trust::decide(&again, &host, &FP.to_uppercase()),
            Decision::Matches
        );
        assert_eq!(
            trust::decide(&again, &host, "00:11"),
            Decision::Ask {
                identity: Identity::Changed,
                matching_address: String::new()
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comments_and_other_lines_are_kept_when_a_pin_is_written() {
        let dir = temp_dir("comments");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("known_hosts"), "# keep me\n\nnot an entry\n").unwrap();
        let hosts = KnownHosts::in_dir(&dir);
        hosts.put("host:5900", FP).unwrap();
        // `put` takes the already-folded key, as `api::trust` passes it.
        let text = std::fs::read_to_string(dir.join("known_hosts")).unwrap();
        assert!(text.contains("# keep me"));
        assert!(text.contains("not an entry"));
        assert!(text.contains(&format!("host:5900 {FP}")));
        assert_eq!(
            hosts.pins(),
            vec![("host:5900".to_string(), FP.to_string())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
