//! The global log of sent requests with a compact copy of each response: newest first,
//! bounded, persisted as one JSON file beside the workspace.

use std::fs;
use std::io;
use std::path::Path;

use apix_core::Request;
use serde::{Deserialize, Serialize};

/// Bigger response bodies are stored cut off, so the history file stays small enough to
/// load at startup.
pub const MAX_STORED_BODY: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds when the request was sent.
    pub at: u64,
    pub request: Request,
    pub status: u16,
    pub response_headers: Vec<(String, String)>,
    /// Response body text, cut at `MAX_STORED_BODY`.
    pub response_body: String,
    /// The original body was longer than the stored one.
    pub body_truncated: bool,
    /// Whole exchange time, in milliseconds.
    pub timing_ms: u64,
}

impl Entry {
    pub fn new(
        at: u64,
        request: Request,
        status: u16,
        response_headers: Vec<(String, String)>,
        response_body: String,
        timing_ms: u64,
    ) -> Self {
        let stored = cut_at_char_boundary(&response_body, MAX_STORED_BODY);
        Self {
            at,
            request,
            status,
            response_headers,
            body_truncated: stored.len() < response_body.len(),
            response_body: stored.to_string(),
            timing_ms,
        }
    }
}

fn cut_at_char_boundary(text: &str, limit: usize) -> &str {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestHistory {
    /// Newest first.
    entries: Vec<Entry>,
}

impl RequestHistory {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, entry: Entry, keep: usize) {
        self.entries.insert(0, entry);
        self.entries.truncate(keep);
    }

    /// Drops the oldest entries past `keep`.
    pub fn trim(&mut self, keep: usize) {
        self.entries.truncate(keep);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// A missing or damaged file is an empty history: losing old entries must never block
/// the app from starting.
pub fn load(path: &Path) -> RequestHistory {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, history: &RequestHistory) -> io::Result<()> {
    if history.is_empty() {
        return remove(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec(history).map_err(io::Error::other)?)
}

pub fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use apix_core::{Auth, Body, KeyValue, Method, Request};

    use super::*;

    fn entry(at: u64, body: &str) -> Entry {
        Entry::new(
            at,
            Request {
                name: format!("Request {at}"),
                method: Method::Post,
                url: format!("https://example.test/{at}"),
                headers: vec![KeyValue::new("Accept", "application/json")],
                auth: Auth::Bearer {
                    token: "{{token}}".into(),
                },
                body: Body::Raw {
                    text: r#"{"at":1}"#.into(),
                    content_type: "application/json".into(),
                },
            },
            201,
            vec![("content-type".into(), "application/json".into())],
            body.to_string(),
            42,
        )
    }

    #[test]
    fn pushing_keeps_newest_first_and_trims_to_the_limit() {
        let mut history = RequestHistory::default();
        for at in 1..=4 {
            history.push(entry(at, "{}"), 3);
        }
        let times: Vec<u64> = history.entries().iter().map(|e| e.at).collect();
        assert_eq!(times, vec![4, 3, 2]);
    }

    #[test]
    fn a_limit_of_zero_keeps_nothing() {
        let mut history = RequestHistory::default();
        history.push(entry(1, "{}"), 0);
        assert!(history.is_empty());
    }

    #[test]
    fn entries_survive_a_save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("request-history.json");
        let mut history = RequestHistory::default();
        history.push(entry(20, r#"{"a":2}"#), 5);
        history.push(entry(10, r#"{"a":1}"#), 5);
        save(&file, &history).unwrap();

        let loaded = load(&file);
        assert_eq!(loaded, history);
        let newest = &loaded.entries()[0];
        assert_eq!(newest.request.method, Method::Post);
        assert_eq!(newest.status, 201);
        assert_eq!(newest.timing_ms, 42);
    }

    #[test]
    fn bodies_over_the_cap_are_stored_cut_at_a_char_boundary_and_flagged() {
        let big = "é".repeat(MAX_STORED_BODY);
        let stored = entry(1, &big);
        assert!(stored.body_truncated);
        assert!(stored.response_body.len() <= MAX_STORED_BODY);
        assert!(stored.response_body.len() > MAX_STORED_BODY - 4);
        assert!(stored.response_body.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_body_under_the_cap_is_kept_whole() {
        let stored = entry(1, "hello");
        assert!(!stored.body_truncated);
        assert_eq!(stored.response_body, "hello");
    }

    #[test]
    fn a_damaged_file_loads_as_empty_and_an_empty_save_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("request-history.json");
        fs::write(&file, "not json").unwrap();
        assert!(load(&file).is_empty());

        save(&file, &RequestHistory::default()).unwrap();
        assert!(!file.exists());
        assert!(load(&file).is_empty());
    }

    #[test]
    fn trim_drops_only_the_oldest_entries() {
        let mut history = RequestHistory::default();
        for at in 1..=4 {
            history.push(entry(at, "{}"), 4);
        }
        history.trim(2);
        let times: Vec<u64> = history.entries().iter().map(|e| e.at).collect();
        assert_eq!(times, vec![4, 3]);
        assert_eq!(history.len(), 2);
        history.trim(10);
        assert_eq!(history.len(), 2, "trimming above the length is a no-op");
    }

    #[test]
    fn saving_creates_missing_directories() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested/deeper/history.json");
        let mut history = RequestHistory::default();
        history.push(entry(1, "{}"), 5);
        save(&file, &history).unwrap();
        assert_eq!(load(&file), history);
    }

    #[test]
    fn removing_a_missing_file_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        remove(&dir.path().join("nope.json")).unwrap();
    }

    #[test]
    fn the_whole_request_survives_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("history.json");
        let mut history = RequestHistory::default();
        history.push(entry(1, "{}"), 5);
        save(&file, &history).unwrap();
        let loaded = load(&file);
        let request = &loaded.entries()[0].request;
        assert_eq!(request.url, "https://example.test/1");
        assert_eq!(request.auth, entry(1, "").request.auth);
        assert_eq!(request.body, entry(1, "").request.body);
    }

    #[test]
    fn clear_empties_the_list_and_removes_the_stored_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("request-history.json");
        let mut history = RequestHistory::default();
        history.push(entry(1, "{}"), 5);
        save(&file, &history).unwrap();
        assert!(file.exists());

        history.clear();
        save(&file, &history).unwrap();
        assert!(history.is_empty());
        assert!(!file.exists());
    }
}
