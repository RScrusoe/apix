//! getopt-style option scanning with curl's long/short names normalised to one canonical name.

use crate::ParseError;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Support {
    /// Affects the imported request; reported to the caller.
    Used,
    /// Irrelevant to a request definition (verbosity, timeouts, output files); dropped silently.
    Silent,
    /// Changes what is sent but cannot be represented; dropped with a user-visible note.
    Noted,
}

struct Spec {
    name: &'static str,
    short: Option<char>,
    takes_value: bool,
    support: Support,
}

const fn spec(
    name: &'static str,
    short: Option<char>,
    takes_value: bool,
    support: Support,
) -> Spec {
    Spec {
        name,
        short,
        takes_value,
        support,
    }
}

const fn used(name: &'static str, short: Option<char>, takes_value: bool) -> Spec {
    spec(name, short, takes_value, Support::Used)
}

const fn silent_flag(name: &'static str, short: Option<char>) -> Spec {
    spec(name, short, false, Support::Silent)
}

const fn silent_value(name: &'static str, short: Option<char>) -> Spec {
    spec(name, short, true, Support::Silent)
}

const fn noted_flag(name: &'static str) -> Spec {
    spec(name, None, false, Support::Noted)
}

const fn noted_value(name: &'static str, short: Option<char>) -> Spec {
    spec(name, short, true, Support::Noted)
}

const LONG_ALIASES: &[(&str, &str)] = &[("data-ascii", "data")];

const SPECS: &[Spec] = &[
    used("request", Some('X'), true),
    used("header", Some('H'), true),
    used("data", Some('d'), true),
    used("data-raw", None, true),
    used("data-binary", None, true),
    used("data-urlencode", None, true),
    used("json", None, true),
    used("form", Some('F'), true),
    used("form-string", None, true),
    used("user", Some('u'), true),
    used("oauth2-bearer", None, true),
    used("cookie", Some('b'), true),
    used("user-agent", Some('A'), true),
    used("referer", Some('e'), true),
    used("url", None, true),
    used("head", Some('I'), false),
    used("get", Some('G'), false),
    used("next", None, false),
    silent_value("output", Some('o')),
    silent_value("cookie-jar", Some('c')),
    silent_value("dump-header", Some('D')),
    silent_value("write-out", Some('w')),
    silent_value("max-time", Some('m')),
    silent_value("connect-timeout", None),
    silent_value("retry", None),
    silent_value("retry-delay", None),
    silent_value("retry-max-time", None),
    silent_value("max-redirs", None),
    silent_value("max-filesize", None),
    silent_value("cacert", None),
    silent_value("capath", None),
    silent_value("crlfile", None),
    silent_value("cert", Some('E')),
    silent_value("cert-type", None),
    silent_value("key", None),
    silent_value("key-type", None),
    silent_value("ciphers", None),
    silent_value("tls-max", None),
    silent_value("limit-rate", None),
    silent_value("keepalive-time", None),
    silent_value("interface", None),
    silent_value("local-port", None),
    silent_value("speed-limit", Some('Y')),
    silent_value("speed-time", Some('y')),
    silent_value("trace", None),
    silent_value("trace-ascii", None),
    silent_value("stderr", None),
    silent_value("expect100-timeout", None),
    silent_value("happy-eyeballs-timeout-ms", None),
    silent_flag("compressed", None),
    silent_flag("compressed-ssh", None),
    silent_flag("insecure", Some('k')),
    silent_flag("location", Some('L')),
    silent_flag("location-trusted", None),
    silent_flag("silent", Some('s')),
    silent_flag("show-error", Some('S')),
    silent_flag("verbose", Some('v')),
    silent_flag("include", Some('i')),
    silent_flag("fail", Some('f')),
    silent_flag("fail-with-body", None),
    silent_flag("fail-early", None),
    silent_flag("no-buffer", Some('N')),
    silent_flag("no-keepalive", None),
    silent_flag("no-progress-meter", None),
    silent_flag("progress-bar", Some('#')),
    silent_flag("globoff", Some('g')),
    silent_flag("http0.9", None),
    silent_flag("http1.0", Some('0')),
    silent_flag("http1.1", None),
    silent_flag("http2", None),
    silent_flag("http2-prior-knowledge", None),
    silent_flag("http3", None),
    silent_flag("ipv4", Some('4')),
    silent_flag("ipv6", Some('6')),
    silent_flag("tcp-nodelay", None),
    silent_flag("path-as-is", None),
    silent_flag("raw", None),
    silent_flag("remote-name", Some('O')),
    silent_flag("remote-header-name", Some('J')),
    silent_flag("remote-time", Some('R')),
    silent_flag("tr-encoding", None),
    silent_flag("junk-session-cookies", Some('j')),
    silent_flag("retry-connrefused", None),
    silent_flag("retry-all-errors", None),
    silent_flag("ssl-reqd", None),
    silent_flag("ssl-no-revoke", None),
    silent_flag("proxy-insecure", None),
    silent_flag("tlsv1", Some('1')),
    silent_flag("tlsv1.0", None),
    silent_flag("tlsv1.1", None),
    silent_flag("tlsv1.2", None),
    silent_flag("tlsv1.3", None),
    silent_flag("sslv2", Some('2')),
    silent_flag("sslv3", Some('3')),
    silent_flag("basic", None),
    silent_flag("disable", Some('q')),
    silent_flag("parallel", Some('Z')),
    silent_flag("netrc", Some('n')),
    silent_flag("trace-time", None),
    silent_flag("create-dirs", None),
    silent_flag("no-clobber", None),
    silent_flag("styled-output", None),
    silent_flag("use-ascii", Some('B')),
    silent_flag("ignore-content-length", None),
    silent_flag("suppress-connect-headers", None),
    noted_flag("digest"),
    noted_flag("ntlm"),
    noted_flag("negotiate"),
    noted_flag("anyauth"),
    noted_value("proxy", Some('x')),
    noted_value("proxy-user", Some('U')),
    noted_value("proxy-header", None),
    noted_value("preproxy", None),
    noted_value("noproxy", None),
    noted_value("resolve", None),
    noted_value("connect-to", None),
    noted_value("unix-socket", None),
    noted_value("upload-file", Some('T')),
    noted_value("aws-sigv4", None),
    noted_value("range", Some('r')),
    noted_value("continue-at", Some('C')),
    noted_value("config", Some('K')),
    noted_value("pinnedpubkey", None),
];

fn find_long(name: &str) -> Option<&'static Spec> {
    let canonical = LONG_ALIASES
        .iter()
        .find_map(|(alias, canonical)| (*alias == name).then_some(*canonical))
        .unwrap_or(name);
    SPECS.iter().find(|spec| spec.name == canonical)
}

fn find_short(ch: char) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.short == Some(ch))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub name: &'static str,
    pub value: Option<String>,
}

#[derive(Debug, Default)]
pub struct Args {
    pub occurrences: Vec<Occurrence>,
    pub positionals: Vec<String>,
    pub stopped_at_next: bool,
}

pub fn parse_args(tokens: &[String], notes: &mut Vec<String>) -> Result<Args, ParseError> {
    let mut args = Args::default();
    let mut cursor = 0;
    let mut options_ended = false;

    while cursor < tokens.len() {
        let token = &tokens[cursor];
        cursor += 1;
        if options_ended || token == "-" || !token.starts_with('-') {
            args.positionals.push(token.clone());
        } else if token == "--" {
            options_ended = true;
        } else if let Some(long) = token.strip_prefix("--") {
            let (name, inline_value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            match find_long(name) {
                Some(spec) => {
                    let value = spec
                        .takes_value
                        .then(|| take_value(spec, inline_value, tokens, &mut cursor))
                        .transpose()?;
                    record(spec, value, &mut args, notes);
                }
                None => note_unknown(&format!("--{name}"), notes),
            }
        } else {
            scan_short_bundle(&token[1..], tokens, &mut cursor, &mut args, notes)?;
        }
        if args.stopped_at_next {
            break;
        }
    }
    Ok(args)
}

fn scan_short_bundle(
    bundle: &str,
    tokens: &[String],
    cursor: &mut usize,
    args: &mut Args,
    notes: &mut Vec<String>,
) -> Result<(), ParseError> {
    for (offset, flag) in bundle.char_indices() {
        let Some(spec) = find_short(flag) else {
            note_unknown(&format!("-{flag}"), notes);
            continue;
        };
        if !spec.takes_value {
            record(spec, None, args, notes);
            continue;
        }
        let attached = &bundle[offset + flag.len_utf8()..];
        let inline_value = (!attached.is_empty()).then(|| attached.to_string());
        let value = take_value(spec, inline_value, tokens, cursor)?;
        record(spec, Some(value), args, notes);
        break;
    }
    Ok(())
}

fn take_value(
    spec: &Spec,
    inline_value: Option<String>,
    tokens: &[String],
    cursor: &mut usize,
) -> Result<String, ParseError> {
    if let Some(value) = inline_value {
        return Ok(value);
    }
    let value = tokens
        .get(*cursor)
        .cloned()
        .ok_or_else(|| ParseError::MissingOptionValue(format!("--{}", spec.name)))?;
    *cursor += 1;
    Ok(value)
}

fn record(spec: &Spec, value: Option<String>, args: &mut Args, notes: &mut Vec<String>) {
    match spec.support {
        Support::Used if spec.name == "next" => args.stopped_at_next = true,
        Support::Used => args.occurrences.push(Occurrence {
            name: spec.name,
            value,
        }),
        Support::Silent => {}
        Support::Noted => push_note(
            notes,
            format!("`--{}` is not supported and was ignored", spec.name),
        ),
    }
}

fn note_unknown(flag: &str, notes: &mut Vec<String>) {
    push_note(notes, format!("unknown option `{flag}` was ignored"));
}

fn push_note(notes: &mut Vec<String>, note: String) {
    if !notes.contains(&note) {
        notes.push(note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(line: &str) -> (Args, Vec<String>) {
        let tokens: Vec<String> = line.split(' ').map(str::to_string).collect();
        let mut notes = Vec::new();
        let args = parse_args(&tokens, &mut notes).unwrap();
        (args, notes)
    }

    fn pairs(args: &Args) -> Vec<(&'static str, Option<&str>)> {
        args.occurrences
            .iter()
            .map(|o| (o.name, o.value.as_deref()))
            .collect()
    }

    #[test]
    fn long_short_and_alias_names_normalise() {
        let (args, _) = scan("--request GET -X PUT --data-ascii a -d b");
        assert_eq!(
            pairs(&args),
            [
                ("request", Some("GET")),
                ("request", Some("PUT")),
                ("data", Some("a")),
                ("data", Some("b"))
            ]
        );
    }

    #[test]
    fn bundled_short_flags_with_trailing_value_option() {
        let (args, notes) = scan("-sSLXPOST url");
        assert_eq!(pairs(&args), [("request", Some("POST"))]);
        assert_eq!(args.positionals, ["url"]);
        assert!(notes.is_empty());
    }

    #[test]
    fn bundled_value_option_takes_next_token_when_nothing_attached() {
        let (args, _) = scan("-sH Accept:x url");
        assert_eq!(pairs(&args), [("header", Some("Accept:x"))]);
    }

    #[test]
    fn attached_and_equals_values() {
        let (args, _) = scan("-XPOST -HAccept:x --header=A:b --data=k=v");
        assert_eq!(
            pairs(&args),
            [
                ("request", Some("POST")),
                ("header", Some("Accept:x")),
                ("header", Some("A:b")),
                ("data", Some("k=v"))
            ]
        );
    }

    #[test]
    fn flags_ignore_inline_values_and_are_silent() {
        let (args, notes) = scan("--compressed=yes -k -L url");
        assert!(args.occurrences.is_empty());
        assert!(notes.is_empty());
    }

    #[test]
    fn silent_value_options_consume_their_value() {
        let (args, notes) = scan("-o out.txt --max-time 5 --connect-timeout=2 url");
        assert_eq!(args.positionals, ["url"]);
        assert!(notes.is_empty());
    }

    #[test]
    fn noted_options_produce_one_note_each() {
        let (args, notes) = scan("--digest --digest -x proxy:80 url");
        assert_eq!(args.positionals, ["url"]);
        assert_eq!(notes.len(), 2);
        assert!(notes[0].contains("--digest"));
        assert!(notes[1].contains("--proxy"));
    }

    #[test]
    fn unknown_options_are_noted_not_fatal() {
        let (args, notes) = scan("--frobnicate -@ url");
        assert_eq!(args.positionals, ["url"]);
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn double_dash_ends_options() {
        let (args, _) = scan("-s -- -weird url");
        assert_eq!(args.positionals, ["-weird", "url"]);
    }

    #[test]
    fn lone_dash_is_positional() {
        let (args, _) = scan("-");
        assert_eq!(args.positionals, ["-"]);
    }

    #[test]
    fn next_stops_scanning() {
        let (args, _) = scan("a --next b");
        assert!(args.stopped_at_next);
        assert_eq!(args.positionals, ["a"]);
    }

    #[test]
    fn missing_value_is_an_error() {
        let tokens = vec!["-H".to_string()];
        assert_eq!(
            parse_args(&tokens, &mut Vec::new()).unwrap_err(),
            ParseError::MissingOptionValue("--header".into())
        );
    }
}
