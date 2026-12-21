//! The last few responses of one request: kept in memory newest first, persisted as JSON
//! outside the collection, and loaded only when the request is opened.
//!
//! Entries loaded from disk keep the stored text and build their `Document` on first use, so
//! opening a request with a full history never highlights every old response.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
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
    pub truncated: bool,
    data: EntryData,
    /// Built once, shared by every clone: the strip, the menu and the response area all hold
    /// the same entry.
    document: Arc<OnceLock<Arc<Document>>>,
}

#[derive(Clone)]
enum EntryData {
    Live(Arc<Reply>),
    Stored(Arc<Stored>),
}

impl Entry {
    pub fn new(at: u64, reply: Reply, truncated: bool) -> Self {
        Self {
            at,
            truncated,
            data: EntryData::Live(Arc::new(reply)),
            document: Arc::default(),
        }
    }

    fn from_stored(stored: Stored) -> Self {
        Self {
            at: stored.at,
            truncated: stored.truncated,
            data: EntryData::Stored(Arc::new(stored)),
            document: Arc::default(),
        }
    }

    /// The entry as the response area shows it. A stored entry pays for its `Document` here,
    /// the first time it is actually looked at.
    pub fn reply(&self) -> Reply {
        match &self.data {
            EntryData::Live(reply) => reply.as_ref().clone(),
            EntryData::Stored(stored) => {
                let lines = self.document(stored);
                stored.to_reply(lines)
            }
        }
    }

    /// Builds the `Document` ahead of the first view, on whichever thread has time for it.
    pub fn warm(&self) {
        if let EntryData::Stored(stored) = &self.data {
            let _ = self.document(stored);
        }
    }

    fn document(&self, stored: &Stored) -> Arc<Document> {
        self.document
            .get_or_init(|| Arc::new(Document::from_text(kind_from(&stored.kind), &stored.body)))
            .clone()
    }

    pub fn status(&self) -> u16 {
        match &self.data {
            EntryData::Live(reply) => reply.response.status,
            EntryData::Stored(stored) => stored.status,
        }
    }

    pub fn size(&self) -> Size {
        match &self.data {
            EntryData::Live(reply) => reply.response.size,
            EntryData::Stored(stored) => Size {
                headers: stored.size[0],
                body_wire: stored.size[1],
                body_decoded: stored.size[2],
            },
        }
    }

    pub fn total(&self) -> Duration {
        match &self.data {
            EntryData::Live(reply) => reply.response.timing.total,
            EntryData::Stored(stored) => {
                Duration::from_micros(stored.timing_micros[5].unwrap_or(0))
            }
        }
    }

    fn stored(&self) -> Cow<'_, Stored> {
        match &self.data {
            EntryData::Stored(stored) => Cow::Borrowed(stored.as_ref()),
            EntryData::Live(reply) => {
                Cow::Owned(Stored::from_reply(self.at, reply, self.truncated))
            }
        }
    }
}

#[derive(Default, Clone)]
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

#[derive(Clone, Serialize, Deserialize)]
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
    fn from_reply(at: u64, reply: &Reply, truncated: bool) -> Self {
        let response = &reply.response;
        let text = reply.lines.text();
        let cut = cut_at_char_boundary(text, MAX_STORED_BODY);
        let timing = &response.timing;
        Self {
            at,
            secure: reply.secure,
            status: response.status,
            reason: response.reason.clone(),
            http_version: response.http_version.clone(),
            headers: response.headers.clone(),
            kind: kind_name(reply.lines.kind()).into(),
            body: cut.to_string(),
            body_truncated: response.body_truncated,
            truncated: truncated || cut.len() < text.len(),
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

    fn to_reply(&self, lines: Arc<Document>) -> Reply {
        let [dns, connect, tls, ttfb, download, total] = self.timing_micros;
        let duration = |value: Option<u64>| value.map(Duration::from_micros);
        Reply {
            response: Response {
                status: self.status,
                reason: self.reason.clone(),
                http_version: self.http_version.clone(),
                headers: self.headers.clone(),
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
            },
            secure: self.secure,
            lines,
        }
    }
}

/// Orders writes to one history file. A slow write of an old snapshot must never land on top
/// of a newer one, whichever thread finishes first.
pub struct SaveTicket {
    latest: Arc<Mutex<u64>>,
    writing: Arc<Mutex<()>>,
    seq: u64,
}

#[derive(Clone, Default)]
struct Gate {
    latest: Arc<Mutex<u64>>,
    writing: Arc<Mutex<()>>,
}

fn gate_for(path: &Path) -> Gate {
    static GATES: OnceLock<Mutex<HashMap<PathBuf, Gate>>> = OnceLock::new();
    let mut gates = GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    gates.entry(path.to_path_buf()).or_default().clone()
}

/// Claims the next write of `path`: cheap, safe to call on the UI thread.
pub fn claim(path: &Path) -> SaveTicket {
    let gate = gate_for(path);
    let seq = {
        let mut latest = gate
            .latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *latest += 1;
        *latest
    };
    SaveTicket {
        latest: gate.latest,
        writing: gate.writing,
        seq,
    }
}

/// The UI-thread part of persisting a history: a cheap snapshot plus the right to write it.
pub fn stage(path: &Path, history: &History) -> (Vec<Entry>, SaveTicket) {
    (history.entries.clone(), claim(path))
}

/// A missing or damaged file is an empty history: losing old responses must never block
/// opening a request. Building the documents waits until an entry is shown.
pub fn load(path: &Path) -> History {
    let entries = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<Stored>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .map(Entry::from_stored)
        .collect();
    History {
        entries,
        viewing: None,
    }
}

/// Writes one history atomically, replacing the file only once the new content is complete.
pub fn save(path: &Path, history: &History) -> io::Result<()> {
    save_entries(path, &history.entries)
}

pub fn save_entries(path: &Path, entries: &[Entry]) -> io::Result<()> {
    save_ticketed(path, entries, claim(path))
}

/// The worker half: serializes and writes only if no newer write claimed the file meanwhile.
pub fn save_ticketed(path: &Path, entries: &[Entry], ticket: SaveTicket) -> io::Result<()> {
    let _writing = ticket
        .writing
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if *ticket
        .latest
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        != ticket.seq
    {
        return Ok(());
    }
    if entries.is_empty() {
        return remove(path);
    }
    let stored: Vec<Cow<'_, Stored>> = entries.iter().map(Entry::stored).collect();
    write_atomic(
        path,
        &serde_json::to_vec(&stored).map_err(io::Error::other)?,
    )
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path)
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

/// Moves a request's history to follow a rename. Nothing to move is fine. Any queued write of
/// the old path is invalidated first, so it can never resurrect the file after the rename.
pub fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    let gate = gate_for(from);
    let _writing = gate
        .writing
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    *gate
        .latest
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) += 1;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes;
    use std::time::Instant;

    fn entry(at: u64, body: &str) -> Entry {
        Entry::new(at, scenes::reply_with_body(body), false)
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
        let reply = loaded.entries()[0].reply();
        assert_eq!(reply.response.status, 200);
        assert_eq!(reply.response.timing.total, Duration::from_millis(170));
        assert_eq!(reply.response.timing.dns, Some(Duration::from_millis(8)));
        assert!(reply.secure);
        assert!(reply.lines.text().contains("\"a\": 2"));
        assert_eq!(loaded.viewing(), None, "loading does not pick a view");
    }

    #[test]
    fn loading_keeps_entries_raw_and_builds_a_document_only_when_shown() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let mut history = History::default();
        history.push(entry(1, r#"{"a":1}"#), 5);
        save(&file, &history).unwrap();

        let loaded = load(&file);
        let stored = &loaded.entries()[0];
        assert!(
            stored.document.get().is_none(),
            "opening a request must not build every stored document"
        );
        assert_eq!(stored.status(), 200);
        assert_eq!(stored.size().body_decoded, 7);
        assert!(stored.total() >= Duration::from_millis(170));
        let shown = stored.reply();
        assert_eq!(shown.response.http_version, "HTTP/2");
        assert!(!shown.response.body_truncated);
        assert_eq!(shown.response.headers.len(), 4);
        let first = stored.reply().lines;
        assert!(stored.document.get().is_some(), "showing builds it once");
        let second = stored.reply().lines;
        assert!(Arc::ptr_eq(&first, &second), "and every view shares it");
    }

    #[test]
    fn bodies_over_the_cap_are_stored_cut_and_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let mut history = History::default();
        let big = "é".repeat(MAX_STORED_BODY);
        history.push(
            Entry::new(
                1,
                Reply {
                    lines: Arc::new(Document::from_text(Kind::Text, &big)),
                    ..scenes::reply_with_body("")
                },
                false,
            ),
            5,
        );
        save(&file, &history).unwrap();
        let loaded = load(&file);
        let stored = &loaded.entries()[0];
        assert!(stored.truncated);
        let text = stored.reply().lines.text().to_string();
        assert!(text.len() <= MAX_STORED_BODY);
        assert!(text.len() > MAX_STORED_BODY - 4);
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
        let entry = &loaded.entries()[0];
        let shown = entry.reply();
        assert_eq!(
            shown.response.headers,
            history.entries()[0].reply().response.headers
        );
        assert_eq!(shown.response.size, history.entries()[0].size());
        assert_eq!(
            shown.response.http_version,
            history.entries()[0].reply().response.http_version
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

    #[test]
    fn an_older_write_never_lands_on_top_of_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let mut old = History::default();
        old.push(entry(1, r#"{"old":true}"#), 5);
        let mut new = History::default();
        new.push(entry(2, r#"{"new":true}"#), 5);
        let old_ticket = claim(&file);
        let new_ticket = claim(&file);
        // The old write runs last, as a slow worker could.
        save_ticketed(&file, &new.entries, new_ticket).unwrap();
        save_ticketed(&file, &old.entries, old_ticket).unwrap();
        assert_eq!(times(&load(&file)), vec![2]);
    }

    #[test]
    fn a_save_replaces_the_file_atomically_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let mut history = History::default();
        history.push(entry(1, "{}"), 5);
        save(&file, &history).unwrap();
        assert!(!dir.path().join("r.json.tmp").exists());
        assert_eq!(times(&load(&file)), vec![1]);
    }

    /// Loading five 2 MB entries must not build their documents: that is what makes opening
    /// a request with a full history cheap. Run with
    /// `cargo test -p apix --release -- --ignored history_load`.
    #[test]
    #[ignore]
    fn history_load_of_five_large_entries_builds_no_documents() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let body = "x".repeat(MAX_STORED_BODY);
        let mut history = History::default();
        for at in 1..=5 {
            history.push(entry(at, &body), 5);
        }
        save(&file, &history).unwrap();
        let started = Instant::now();
        let loaded = load(&file);
        let elapsed = started.elapsed();
        println!("history::load of 5x2MB took {elapsed:?}");
        assert_eq!(loaded.len(), 5);
        assert!(loaded.entries().iter().all(|e| e.document.get().is_none()));
        // What the old eager load paid up front, for comparison.
        let started = Instant::now();
        for entry in loaded.entries() {
            entry.warm();
        }
        println!("warming all 5 documents took {:?}", started.elapsed());
    }

    /// Stages a write of five 2 MB entries: the cost that lands on the UI thread per response
    /// must stay tiny. Run with `cargo test -p apix --release -- --ignored history_`.
    #[test]
    #[ignore]
    fn history_save_staging_stays_under_five_milliseconds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let body = "x".repeat(MAX_STORED_BODY);
        let mut history = History::default();
        for at in 1..=5 {
            history.push(entry(at, &body), 5);
        }
        let started = Instant::now();
        let (entries, ticket) = stage(&file, &history);
        let elapsed = started.elapsed();
        println!("history::stage of 5x2MB took {elapsed:?}");
        assert_eq!(entries.len(), 5);
        assert!(
            elapsed < Duration::from_millis(5),
            "staging took {elapsed:?}"
        );
        save_ticketed(&file, &entries, ticket).unwrap();
        assert_eq!(load(&file).len(), 5);
    }

    /// The whole write of five 2 MB entries off the UI thread.
    #[test]
    #[ignore]
    fn history_save_of_five_large_entries_completes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.json");
        let body = "x".repeat(MAX_STORED_BODY);
        let mut history = History::default();
        for at in 1..=5 {
            history.push(entry(at, &body), 5);
        }
        let (entries, ticket) = stage(&file, &history);
        let started = Instant::now();
        save_ticketed(&file, &entries, ticket).unwrap();
        println!("save of 5x2MB took {:?}", started.elapsed());
        assert_eq!(load(&file).len(), 5);
    }
}
