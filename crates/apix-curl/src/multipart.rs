//! `-F name=value;type=..;filename=..` field syntax, both directions.

use std::path::PathBuf;

use apix_core::{Part, PartValue};

use crate::codec::shell_quote;

const PARAM_KEYS: [&str; 4] = ["type", "filename", "headers", "encoder"];

/// `interpret_special` is false for `--form-string`, where `@`, `<` and `;` mean nothing.
/// Returns `None` for fields that cannot be represented; the reason goes to `notes`.
pub fn parse_field(raw: &str, interpret_special: bool, notes: &mut Vec<String>) -> Option<Part> {
    let Some((name, rest)) = raw.split_once('=') else {
        notes.push(format!("form field `{raw}` has no `=` and was ignored"));
        return None;
    };
    let part = |value| {
        Some(Part {
            name: name.to_string(),
            value,
            enabled: true,
        })
    };
    if !interpret_special {
        return part(PartValue::Text(rest.to_string()));
    }
    if rest.starts_with('<') {
        notes.push(format!(
            "form field `{name}` reads its content from a file and was ignored"
        ));
        return None;
    }
    let is_file = rest.starts_with('@');
    let (content, params) = split_content_and_params(rest.strip_prefix('@').unwrap_or(rest));
    let param = |key: &str| {
        params
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.clone())
    };
    if is_file {
        return part(PartValue::File {
            path: PathBuf::from(content),
            filename: param("filename"),
            content_type: param("type"),
        });
    }
    if param("type").is_some() {
        notes.push(format!("content type of text field `{name}` was ignored"));
    }
    part(PartValue::Text(content))
}

/// The `-F`/`--form-string` argument for one part; text that curl would misread as a file,
/// quoted string or parameter list goes through `--form-string`.
pub fn export_field(part: &Part) -> String {
    match &part.value {
        PartValue::Text(text) => {
            let needs_literal_mode =
                text.starts_with(['@', '<', '"']) || find_param_start(text) < text.len();
            let flag = if needs_literal_mode {
                "--form-string"
            } else {
                "-F"
            };
            format!("{flag} {}", shell_quote(&format!("{}={text}", part.name)))
        }
        PartValue::File {
            path,
            filename,
            content_type,
        } => {
            let mut spec = format!(
                "{}=@{}",
                part.name,
                quote_if_needed(&path.to_string_lossy())
            );
            if let Some(content_type) = content_type {
                spec.push_str(&format!(";type={}", quote_if_needed(content_type)));
            }
            if let Some(filename) = filename {
                spec.push_str(&format!(";filename={}", quote_if_needed(filename)));
            }
            format!("-F {}", shell_quote(&spec))
        }
    }
}

fn quote_if_needed(value: &str) -> String {
    if value.contains([';', '"']) {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

fn find_param_start(text: &str) -> usize {
    text.match_indices(';')
        .find(|(index, _)| {
            let after = text[index + 1..].to_ascii_lowercase();
            PARAM_KEYS
                .iter()
                .any(|key| after.starts_with(&format!("{key}=")))
        })
        .map_or(text.len(), |(index, _)| index)
}

fn split_content_and_params(text: &str) -> (String, Vec<(String, String)>) {
    let (content, remainder) = if text.starts_with('"') {
        read_quoted(text)
    } else {
        let split_at = find_param_start(text);
        (text[..split_at].to_string(), text[split_at..].to_string())
    };
    let params = split_outside_quotes(remainder.trim_start_matches(';'), ';')
        .into_iter()
        .filter_map(|segment| {
            let (key, value) = segment.split_once('=')?;
            let value = if value.starts_with('"') {
                read_quoted(value).0
            } else {
                value.to_string()
            };
            Some((key.trim().to_string(), value))
        })
        .collect();
    (content, params)
}

/// Reads a leading `"..."` with `\"` and `\\` escapes; returns the content and what follows.
fn read_quoted(text: &str) -> (String, String) {
    let mut content = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return (content, text[index + 1..].to_string()),
            '\\' => match chars.next() {
                Some((_, escaped @ ('"' | '\\'))) => content.push(escaped),
                Some((_, other)) => {
                    content.push('\\');
                    content.push(other);
                }
                None => content.push('\\'),
            },
            _ => content.push(ch),
        }
    }
    (content, String::new())
}

fn split_outside_quotes(text: &str, separator: char) -> Vec<String> {
    let mut segments = vec![String::new()];
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in text.chars() {
        if ch == separator && !in_quotes {
            segments.push(String::new());
            continue;
        }
        if ch == '"' && !escaped {
            in_quotes = !in_quotes;
        }
        escaped = ch == '\\' && !escaped;
        if let Some(last) = segments.last_mut() {
            last.push(ch);
        }
    }
    segments
        .into_iter()
        .filter(|segment| !segment.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Option<Part> {
        parse_field(raw, true, &mut Vec::new())
    }

    fn file(path: &str, filename: Option<&str>, content_type: Option<&str>) -> PartValue {
        PartValue::File {
            path: PathBuf::from(path),
            filename: filename.map(str::to_string),
            content_type: content_type.map(str::to_string),
        }
    }

    #[test]
    fn text_field() {
        assert_eq!(parse("a=b c").unwrap().value, PartValue::Text("b c".into()));
    }

    #[test]
    fn file_field_with_type_and_filename() {
        let part = parse("up=@/tmp/a.png;type=image/png;filename=x.png").unwrap();
        assert_eq!(part.name, "up");
        assert_eq!(
            part.value,
            file("/tmp/a.png", Some("x.png"), Some("image/png"))
        );
    }

    #[test]
    fn quoted_path_and_filename_may_contain_semicolons() {
        let part = parse(r#"f=@"/tmp/a;b.txt";filename="x;\"y\".txt""#).unwrap();
        assert_eq!(part.value, file("/tmp/a;b.txt", Some(r#"x;"y".txt"#), None));
    }

    #[test]
    fn semicolon_without_known_param_stays_in_content() {
        assert_eq!(parse("a=x;y").unwrap().value, PartValue::Text("x;y".into()));
        assert_eq!(
            parse("f=@/tmp/a;b").unwrap().value,
            file("/tmp/a;b", None, None)
        );
    }

    #[test]
    fn quoted_text_value_is_unquoted() {
        assert_eq!(
            parse(r#"a="x;y""#).unwrap().value,
            PartValue::Text("x;y".into())
        );
    }

    #[test]
    fn text_type_is_dropped_with_a_note() {
        let mut notes = Vec::new();
        let part = parse_field("a=1;type=text/plain", true, &mut notes).unwrap();
        assert_eq!(part.value, PartValue::Text("1".into()));
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn form_string_is_literal() {
        let part = parse_field("a=@x;type=y", false, &mut Vec::new()).unwrap();
        assert_eq!(part.value, PartValue::Text("@x;type=y".into()));
    }

    #[test]
    fn content_from_file_and_malformed_fields_are_noted() {
        let mut notes = Vec::new();
        assert!(parse_field("a=<file", true, &mut notes).is_none());
        assert!(parse_field("nofield", true, &mut notes).is_none());
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn export_round_trips_through_parse() {
        let parts = [
            Part {
                name: "a".into(),
                value: PartValue::Text("plain".into()),
                enabled: true,
            },
            Part {
                name: "b".into(),
                value: PartValue::Text("@looks;type=like-file".into()),
                enabled: true,
            },
            Part {
                name: "c".into(),
                value: file("/p/a;b.txt", Some("n\"q.txt"), Some("text/plain")),
                enabled: true,
            },
            Part {
                name: "d".into(),
                value: file("/p/plain", None, None),
                enabled: true,
            },
        ];
        for part in parts {
            let exported = export_field(&part);
            let (flag, quoted) = exported.split_once(' ').unwrap();
            let raw = crate::tokenizer::tokenize(quoted).unwrap().remove(0);
            assert_eq!(parse_field(&raw, flag == "-F", &mut Vec::new()), Some(part));
        }
    }

    #[test]
    fn export_picks_form_string_only_when_needed() {
        let text = |value: &str| Part {
            name: "n".into(),
            value: PartValue::Text(value.into()),
            enabled: true,
        };
        assert_eq!(export_field(&text("v")), "-F 'n=v'");
        assert_eq!(export_field(&text("@v")), "--form-string 'n=@v'");
    }
}
