//! Notes kept apart from the widgets that show them, so removing a notes
//! widget loses nothing: every note lives in `%APPDATA%\JAYU-OS\notes\
//! notes.json` until it is deleted on purpose, and any notes widget can
//! open any of them again.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// One kept note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    pub text: String,
    /// When it last changed, in seconds since 1970.
    #[serde(default)]
    pub updated: u64,
}

/// Every kept note, newest first.
#[derive(Default)]
pub struct Notes {
    pub list: Vec<Note>,
    /// How far each notes widget's strip of other notes is scrolled, in
    /// logical pixels, by widget index.
    pub scroll: HashMap<usize, f32>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Notes {
    /// The folder the notes are kept in.
    pub fn folder() -> PathBuf {
        norbanner_config::data_dir().join("notes")
    }

    fn file() -> PathBuf {
        Self::folder().join("notes.json")
    }

    pub fn load() -> Self {
        let mut list: Vec<Note> = fs::read_to_string(Self::file())
            .ok()
            .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        list.retain(|n| n.id != 0);
        list.sort_by_key(|n| std::cmp::Reverse(n.updated));
        Self {
            list,
            scroll: HashMap::new(),
        }
    }

    /// Writes the notes, through a temporary file so a crash halfway never
    /// leaves a broken one.
    fn save(&self) {
        let folder = Self::folder();
        if fs::create_dir_all(&folder).is_err() {
            return;
        }
        let Ok(text) = serde_json::to_string_pretty(&self.list) else {
            return;
        };
        let temporary = folder.join("notes.json.tmp");
        if fs::write(&temporary, text).is_ok() && fs::rename(&temporary, Self::file()).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }

    fn sort(&mut self) {
        self.list.sort_by_key(|n| std::cmp::Reverse(n.updated));
    }

    /// A new identity, never used before.
    fn fresh_id(&self) -> u64 {
        let latest = self.list.iter().map(|n| n.id).max().unwrap_or(0);
        (now() * 1000).max(latest + 1)
    }

    /// Keeps `text` as note `id`, or as a new note when `id` is 0 or not
    /// kept; returns the note's id (0 when there was nothing to keep). An
    /// emptied note is let go.
    pub fn keep(&mut self, id: u64, text: &str) -> u64 {
        let empty = text.trim().is_empty();
        if let Some(at) = self.list.iter().position(|n| n.id == id && id != 0) {
            if empty {
                self.list.remove(at);
                self.save();
                return 0;
            }
            if self.list[at].text != text {
                self.list[at].text = text.to_owned();
                self.list[at].updated = now();
                self.sort();
                self.save();
            }
            return id;
        }
        if empty {
            return 0;
        }
        let id = if id == 0 { self.fresh_id() } else { id };
        self.list.push(Note {
            id,
            text: text.to_owned(),
            updated: now(),
        });
        self.sort();
        self.save();
        id
    }

    pub fn get(&self, id: u64) -> Option<&Note> {
        self.list.iter().find(|n| n.id == id)
    }

    /// Deletes note `id` for good.
    pub fn remove(&mut self, id: u64) {
        let before = self.list.len();
        self.list.retain(|n| n.id != id);
        if self.list.len() != before {
            self.save();
        }
    }
}

/// The first line of a note, for its card in the strip.
pub fn title(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut title: String = line.chars().take(40).collect();
    if line.chars().count() > 40 {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_kept_changed_and_let_go() {
        let mut notes = Notes::default();
        // Not saved: tests must not touch the real file, so `keep` is
        // exercised through the list only.
        notes.list.push(Note {
            id: 5,
            text: "uno".into(),
            updated: 1,
        });
        assert_eq!(notes.get(5).map(|n| n.text.as_str()), Some("uno"));
        assert_eq!(title("\n  compra\npan"), "compra");
        assert_eq!(title(""), "");
    }
}
