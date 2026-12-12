use std::time::{Duration, Instant};

use apix_format::{Document, Kind};

const TARGET_BYTES: usize = 50 * 1024 * 1024;

fn minified_json_of_size(target_bytes: usize) -> String {
    let mut json = String::with_capacity(target_bytes + 1024);
    json.push('[');
    let mut id = 0u64;
    while json.len() < target_bytes {
        if id > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            r#"{{"id":{id},"name":"user \"{id}\" é 日本","score":{}.{:02}e-3,"active":{},"tags":["a","b",{{"deep":[1,2,3,null]}}],"empty":{{}},"none":[]}}"#,
            id * 7919,
            id % 100,
            id & 1 == 0,
        ));
        id += 1;
    }
    json.push(']');
    json
}

#[test]
#[ignore = "perf: run with `cargo test -p apix-format --release -- --ignored --nocapture`"]
fn formats_fifty_megabytes_of_json_in_under_a_second() {
    let body = minified_json_of_size(TARGET_BYTES);
    assert!(body.len() >= TARGET_BYTES);

    let started = Instant::now();
    let document = Document::prepare(Some("application/json"), body.as_bytes());
    let elapsed = started.elapsed();

    println!(
        "prepared {} MB into {} lines in {elapsed:?}",
        body.len() / (1024 * 1024),
        document.line_count()
    );
    assert_eq!(document.kind(), Kind::Json);
    assert!(
        document.line_count() > 1_000_000,
        "should have been pretty printed"
    );
    assert_eq!(document.line(0), "[");
    assert!(!document.spans(5).is_empty());
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
}
