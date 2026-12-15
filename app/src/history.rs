//! The last few responses of one request: kept in memory newest first, persisted as JSON
//! outside the collection, and loaded only when the request is opened.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use apix_core::{Response, Size, Timing};
use apix_format::{Document, Kind};
use serde::{Deserialize, Serialize};

use crate::transport::Reply;

/// Bigger bodies are stored cut off, so a history file stays small enough to read on open.
pub const MAX_STORED_BODY: usize = 2 * 1024 * 1024;

#[derive(Clone)]
pub struct Entry {
    pub at: u64,
    pub reply: Reply,
    /// The stored body was cut at `MAX_STORED_BODY`.
    pub truncated: bool,
}

#[derive(Default)]
pub struct History {
    /// Newest first.
    entries: Vec<Entry>,
    viewing: Option<usize>,
}

impl History {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Index of the entry the response area shows, `None` when it shows something else.
    pub fn viewing(&self) -> Option<usize> {
        self.viewing
    }

    pub fn clear_view(&mut self) {
        self.viewing = None;
    }

    pub fn show_newest(&mut self) -> Option<&Entry> {
        self.select(0)
    }

    pub fn select(&mut self, index: usize) -> Option<&Entry> {
        let entry = self.entries.get(index)?;
        self.viewing = Some(index);
        Some(entry)
    }

    /// Records a fresh response as the one on screen and drops what no longer fits.
    pub fn push(&mut self, entry: Entry, keep: usize) {
        self.entries.insert(0, entry);
        self.trim(keep);
        self.viewing = (!self.entries.is_empty()).then_some(0);
    }

    pub fn trim(&mut self, keep: usize) {
        self.entries.truncate(keep);
        if self.viewing.is_some_and(|at| at >= self.entries.len()) {
            self.viewing = self.entries.len().checked_sub(1);
        }
    }

    /// Moves the view one entry toward older (`true`) or newer responses. From a view that is
    /// not an entry (an error, say) either direction lands on the newest. `None` at the ends.
    pub fn step(&mut self, older: bool) -> Option<&Entry> {
        let target = match (self.viewing, older) {
            (None, _) => 0,
            (Some(at), true) => at + 1,
            (Some(at), false) => at.checked_sub(1)?,
        };
        self.select(target)
    }

    pub fn can_step(&self, older: bool) -> bool {
        match (self.viewing, older) {
            (None, _) => !self.entries.is_empty(),
            (Some(at), true) => at + 1 < self.entries.len(),
            (Some(at), false) => at > 0,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    at: u64,
    secure: bool,
    status: u16,
    reason: String,
    http_version: String,
    headers: Vec<(String, String)>,
    kind: String,
    body: String,
    body_truncated: bool,
    truncated: bool,
    timing_micros: [Option<u64>; 6],
    size: [u64; 3],
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Json => "json",
        Kind::Xml => "xml",
        Kind::Html => "html",
        Kind::Text | Kind::Binary => "text",
    }
}

fn kind_from(name: &str) -> Kind {
    match name {
        "json" => Kind::Json,
        "xml" => Kind::Xml,
        "html" => Kind::Html,
        _ => Kind::Text,
    }
}

fn cut_at_char_boundary(text: &str, limit: usize) -> &str {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

impl Stored {
    fn from_entry(entry: &Entry) -> Self {
        let response = &entry.reply.response;
        let text = entry.reply.lines.text();
        let cut = cut_at_char_boundary(text, MAX_STORED_BODY);
        let timing = &response.timing;
        Self {
            at: entry.at,
            secure: entry.reply.secure,
            status: response.status,
            reason: response.reason.clone(),
            http_version: response.http_version.clone(),
            headers: response.headers.clone(),
            kind: kind_name(entry.reply.lines.kind()).into(),
            body: cut.to_string(),
            body_truncated: response.body_truncated,
            truncated: entry.truncated || cut.len() < text.len(),
            timing_micros: [
                timing.dns.map(micros),
                timing.connect.map(micros),
                timing.tls.map(micros),
                Some(micros(timing.ttfb)),
                Some(micros(timing.download)),
                Some(micros(timing.total)),
            ],
            size: [
                response.size.headers,
                response.size.body_wire,
                response.size.body_decoded,
            ],
        }
    }

    fn into_entry(self) -> Entry {
        let [dns, connect, tls, ttfb, download, total] = self.timing_micros;
        let duration = |value: Option<u64>| value.map(Duration::from_micros);
        let response = Response {
            status: self.status,
            reason: self.reason,
            http_version: self.http_version,
            headers: self.headers,
            body: Vec::new(),
            body_truncated: self.body_truncated || self.truncated,
            timing: Timing {
                dns: duration(dns),
                connect: duration(connect),
                tls: duration(tls),
                ttfb: duration(ttfb).unwrap_or_default(),
                download: duration(download).unwrap_or_default(),
                total: duration(total).unwrap_or_default(),
            },
            size: Size {
                headers: self.size[0],
                body_wire: self.size[1],
                body_decoded: self.size[2],
            },
        };
        let lines = Document::from_text(kind_from(&self.kind), &self.body);
        Entry {
            at: self.at,
            truncated: self.truncated,
            reply: Reply {
                response,
                secure: self.secure,
                lines: Arc::new(lines),
            },
        }
    }
}

/// A missing or damaged file is an empty history: losing old responses must never block
/// opening a request.
pub fn load(path: &Path) -> History {
    let entries = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<Stored>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .map(Stored::into_entry)
        .collect();
    History {
        entries,
        viewing: None,
    }
}

pub fn save(path: &Path, history: &History) -> io::Result<()> {
    if history.is_empty() {
        return remove(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let stored: Vec<Stored> = history.entries.iter().map(Stored::from_entry).collect();
    fs::write(path, serde_json::to_vec(&stored).map_err(io::Error::other)?)
}

pub fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Applies a smaller limit to every stored history under `root`.
pub fn trim_all(root: &Path, keep: usize) {
    let Ok(listing) = fs::read_dir(root) else {
        return;
    };
    for entry in listing.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            trim_all(&path, keep);
        } else if path.extension().is_some_and(|ext| ext == "json") {
            let mut history = load(&path);
            if history.len() > keep {
                history.trim(keep);
                let _ = save(&path, &history);
            }
        }
    }
}

/// Moves a request's history to follow a rename. Nothing to move is fine.
pub fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes;

    fn entry(at: u64, body: &str) -> Entry {
        Entry {
            at,
            reply: scenes::reply_with_body(body),
            truncated: false,
        }
    }

    fn times(history: &History) -> Vec<u64> {
        history.entries().iter().map(|e| e.at).collect()
    }

    #[test]
    fn pushing_keeps_newest_first_and_trims_to_the_limit() {
        let mut history = History::default();
        for at in 1..=4 {
            history.push(entry(at, "{}"), 3);
        }
        assert_eq!(times(&history), vec![4, 3, 2]);
        assert_eq!(history.viewing(), Some(0));
    }

    #[test]
    fn a_limit_of_zero_keeps_nothing() {
        let mut history = History::default();
        history.push(entry(1, "{}"), 0);
        assert!(history.is_empty());
        assert_eq!(history.viewing(), None);
    }

    #[test]
    fn trimming_pulls_the_view_back_onto_a_surviving_entry() {
        let mut history = History::default();
        for at in 1..=5 {
            history.push(entry(at, "{}"), 5);
        }
        history.select(4);
        history.trim(2);
        assert_eq!(times(&history), vec![5, 4]);
        assert_eq!(history.viewing(), Some(1));
    }

    #[test]
    fn stepping_walks_older_and_newer_and_stops_at_the_ends() {
        let mut history = History::default();
        for at in 1..=3 {
            history.push(entry(at, "{}"), 5);
        }
        assert_eq!(history.step(true).map(|e| e.at), Some(2));
        assert_eq!(history.step(true).map(|e| e.at), Some(1));
        assert!(history.step(true).is_none());
        assert!(!history.can_step(true));
        assert_eq!(history.step(false).map(|e| e.at), Some(2));
        assert_eq!(history.step(false).map(|e| e.at), Some(3));
        assert!(history.step(false).is_none());
    }

    #[test]
    fn stepping_from_a_non_entry_view_lands_on_the_newest() {
        let mut history = History::default();
        history.push(entry(1, "{}"), 5);
        history.push(entry(2, "{}"), 5);
        history.clear_view();
        assert_eq!(history.step(true).map(|e| e.at), Some(2));
    }

    #[test]
    fn entries_survive_a_save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("h").join("r.json");
        let mut history = History::default();
        history.push(entry(10, r#"{"a":1}"#), 5);
        history.push(entry(20, r#"{"a":2}"#), 5);
        save(&file, &history).unwrap();

        let loaded = load(&file);
        assert_eq!(times(&loaded), vec![20, 10]);
        let reply = &loaded.entries()[0].reply;
        assert_eq!(reply.response.status, 200);
        assert_eq!(reply.response.timing.total, Duration::from_millis(170));
        assert_eq!(reply.response.timing.dns, Some(Duration::from_millis(8)));
        assert!(reply.secure);
        assert!(reply.lines.text().contains("\"a\": 2"));
        assert_eq!(loaded.viewing(), None, "loading does not pick a view");
    }

    #[test]
    fn bodies_over_the_cap_are_stored_cut_and_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let mut history = History::default();
        let big = "é".repeat(MAX_STORED_BODY);
        history.push(
            Entry {
                at: 1,
                reply: Reply {
                    lines: Arc::new(Document::from_text(Kind::Text, &big)),
                    ..scenes::reply_with_body("")
                },
                truncated: false,
            },
            5,
        );
        save(&file, &history).unwrap();
        let loaded = load(&file);
        let stored = &loaded.entries()[0];
        assert!(stored.truncated);
        assert!(stored.reply.lines.text().len() <= MAX_STORED_BODY);
        assert!(stored.reply.lines.text().len() > MAX_STORED_BODY - 4);
    }

    #[test]
    fn a_damaged_file_loads_as_empty_and_an_empty_save_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        fs::write(&file, "not json").unwrap();
        assert!(load(&file).is_empty());
        save(&file, &History::default()).unwrap();
        assert!(!file.exists());
        assert!(load(&file).is_empty());
    }

    #[test]
    fn selecting_out_of_range_changes_nothing() {
        let mut history = History::default();
        history.push(entry(1, "{}"), 5);
        history.select(0);
        assert!(history.select(9).is_none());
        assert_eq!(history.viewing(), Some(0));
        history.clear_view();
        assert_eq!(history.viewing(), None);
        assert!(history.show_newest().is_some());
        assert_eq!(history.viewing(), Some(0));
    }

    #[test]
    fn can_step_at_the_ends_and_with_no_entries() {
        let history = History::default();
        assert!(!history.can_step(true));
        assert!(!history.can_step(false));
        let mut history = History::default();
        history.push(entry(1, "{}"), 5);
        assert!(!history.can_step(true), "only one entry");
        assert!(!history.can_step(false), "newest is the newest");
    }

    #[test]
    fn pushing_a_new_response_moves_the_view_back_to_it() {
        let mut history = History::default();
        history.push(entry(1, "{}"), 5);
        history.push(entry(2, "{}"), 5);
        history.step(true).unwrap();
        assert_eq!(history.viewing(), Some(1));
        history.push(entry(3, "{}"), 5);
        assert_eq!(history.viewing(), Some(0));
        assert_eq!(times(&history), vec![3, 2, 1]);
    }

    #[test]
    fn response_metadata_round_trips_through_storage() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let mut history = History::default();
        history.push(entry(1, "hello"), 5);
        save(&file, &history).unwrap();
        let loaded = load(&file);
        let response = &loaded.entries()[0].reply.response;
        assert_eq!(
            response.headers,
            history.entries()[0].reply.response.headers
        );
        assert_eq!(response.size, history.entries()[0].reply.response.size);
        assert_eq!(
            response.http_version,
            history.entries()[0].reply.response.http_version
        );
    }

    #[test]
    fn trim_all_walks_nested_files_and_respects_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a/b.json");
        let mut history = History::default();
        for at in 1..=4 {
            history.push(entry(at, "{}"), 4);
        }
        save(&nested, &history).unwrap();
        trim_all(dir.path(), 2);
        assert_eq!(times(&load(&nested)), vec![4, 3]);
        trim_all(&dir.path().join("missing"), 2);
    }

    #[test]
    fn removing_a_missing_file_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        remove(&dir.path().join("nope.json")).unwrap();
    }

    #[test]
    fn relocating_follows_a_rename_and_tolerates_nothing_to_move() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (
            dir.path().join("a.json"),
            dir.path().join("sub").join("b.json"),
        );
        relocate(&from, &to).unwrap();
        fs::write(&from, "[]").unwrap();
        relocate(&from, &to).unwrap();
        assert!(to.exists() && !from.exists());
    }
}
