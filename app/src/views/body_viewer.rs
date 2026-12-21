//! Virtualized, token-colored body with a line-number gutter.

use std::borrow::Cow;
use std::sync::Arc;

use apix_format::Document;
use rune::{Cursor, El, Span, TextHighlight, col, row, text};

use crate::effects;
use crate::fold;
use crate::state::{Action, FindSource, State};
use crate::theme::{Theme, alpha};

pub const ROW_HEIGHT: f32 = 18.0;

/// Which body a viewer draws: the response or the folded request body. It picks the fold
/// state, the find results and the element keys, so the two viewers never collide.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    Response,
    Request,
}

impl Viewer {
    fn source(self) -> FindSource {
        match self {
            Self::Response => FindSource::Response,
            Self::Request => FindSource::Request,
        }
    }

    fn row_key(self, index: usize) -> String {
        match self {
            Self::Response => format!("l{index}"),
            Self::Request => format!("request-l{index}"),
        }
    }

    fn fold_key(self, line: usize) -> String {
        match self {
            Self::Response => format!("fold-{line}"),
            Self::Request => format!("request-fold-{line}"),
        }
    }

    fn scroll_key(self) -> &'static str {
        match self {
            Self::Response => "body",
            Self::Request => "request-body-view",
        }
    }

    fn rows_key(self) -> &'static str {
        match self {
            Self::Response => "body-rows",
            Self::Request => "request-body-rows",
        }
    }

    fn fold_action(self, line: usize) -> Action {
        match self {
            Self::Response => Action::ToggleFold(line),
            Self::Request => Action::ToggleRequestFold(line),
        }
    }
}
const MAX_ROW_WIDTH: f32 = 60_000.0;
/// Longest line shaped in a row. Text is shaped in full before any clipping, so one
/// pathological line (a base64 blob, a minified body served as text/plain) would stall the
/// frame; capping keeps a row's cost bounded and the whole body stays one scroll away.
const MAX_LINE_CHARS: usize = 20_000;
/// Room for the "… N more" suffix past the cap, so the row's scroll extent shows it whole.
const CAP_SUFFIX_CHARS: usize = 16;
/// The fold chevron lane in front of the line numbers: a fixed column so every chevron
/// lines up whatever the line number's digit count.
const FOLD_LANE: f32 = 12.0;

fn gutter_width(t: &Theme, mono_size: f32, count: usize) -> f32 {
    let digits = count.max(1).to_string().len() as f32;
    FOLD_LANE + digits * mono_size * 0.6 + t.spacing.medium
}

/// The chevron that closes or reopens a block; an empty lane for lines that open nothing.
fn fold_marker(t: &Theme, viewer: Viewer, line: usize, foldable: bool, closed: bool) -> El {
    let lane = row().w(FOLD_LANE).shrink().center().a11y_hidden();
    if !foldable {
        return lane;
    }
    lane.key(viewer.fold_key(line))
        .role("button")
        .label(if closed {
            "Expand block"
        } else {
            "Collapse block"
        })
        .cursor(Cursor::Pointer)
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(t.metrics.focus_ring_width, 0.0, t.focus_ring)
        .child(
            text(if closed { "▸" } else { "▾" })
                .font(t.fonts.small)
                .color(t.text_faint),
        )
        .on_press_tx(move |s, tx| effects::dispatch(s, viewer.fold_action(line), tx))
}

/// The row's text and, when it was cut, the byte length of the prefix it shows.
fn shown_line(line: &str) -> (Cow<'_, str>, Option<usize>) {
    let Some((at, _)) = line.char_indices().nth(MAX_LINE_CHARS) else {
        return (Cow::Borrowed(line), None);
    };
    let hidden = line[at..].chars().count();
    (
        Cow::Owned(format!("{}… {hidden} more", &line[..at])),
        Some(at),
    )
}

fn content_chars(document: &Document) -> usize {
    let longest = document.max_line_chars();
    if longest > MAX_LINE_CHARS {
        MAX_LINE_CHARS + CAP_SUFFIX_CHARS
    } else {
        longest
    }
}

fn line_spans(theme: &Theme, document: &Document, index: usize, cap: Option<usize>) -> Vec<Span> {
    let spans = match cap {
        Some(at) => document.spans_bounded(index, at).0,
        None => document.spans(index),
    };
    spans
        .into_iter()
        .map(|span| Span {
            start: span.range.start as u32,
            end: span.range.end as u32,
            color: Some(theme.token_color(span.token)),
            ..Default::default()
        })
        .collect()
}

pub fn view(s: &State, document: &Arc<Document>) -> El {
    view_with(s, document, Viewer::Response)
}

/// The folded request body, drawn read-only with the response's folding and find machinery.
pub fn request_view(s: &State, document: &Arc<Document>) -> El {
    view_with(s, document, Viewer::Request)
}

fn view_with(s: &State, document: &Arc<Document>, viewer: Viewer) -> El {
    let count = document.line_count();
    let t = &s.theme;
    let mono = s.mono_font();
    let gutter = gutter_width(t, mono.size, count);
    let wrap = s.wrap;
    let longest = content_chars(document) as f32 * mono.size * 0.6;
    let content_width = (gutter + longest + t.spacing.x_large).min(MAX_ROW_WIDTH);
    let shared = document.clone();
    let theme = s.theme;
    let matches = if s.find.open
        && s.find.source == viewer.source()
        && s.find.results_query.as_deref() == Some(s.find.query.text.as_str())
    {
        s.find.hits.clone()
    } else {
        Arc::new(Vec::new())
    };
    let selected = s.find.selected as u64;
    let find_generation = s.find.generation;
    let folds = match viewer {
        Viewer::Response => s.folds.snapshot_for(document),
        Viewer::Request => s.draft.body.fold.snapshot(document),
    };
    let visible = count - folds.hidden();
    let fold_version = folds.version();

    let rows = col()
        .key(viewer.rows_key())
        .w_full()
        .selection_group(true)
        .virtual_rows(
            visible,
            ROW_HEIGHT,
            move |_: &State, i: usize| Cow::Owned(viewer.row_key(i)),
            move |_: &State, i: usize| {
                let line = folds.source_line(i);
                let closed = folds.get(line);
                let (shown, cap) = shown_line(shared.line(line));
                let shown = match closed {
                    Some(end) => format!("{shown} … {}", shared.line(end).trim()),
                    None => shown.into_owned(),
                };
                let foldable = fold::is_foldable(shared.line(line));
                let number = row()
                    .w(gutter)
                    .shrink()
                    .pr(theme.spacing.medium)
                    .child(fold_marker(
                        &theme,
                        viewer,
                        line,
                        foldable,
                        closed.is_some(),
                    ))
                    .child(
                        row().grow(1.0).justify_end().child(
                            text((line + 1).to_string())
                                .font(mono)
                                .color(theme.text_faint)
                                .selectable(false),
                        ),
                    );
                let mut body = text(shown)
                    .font(mono)
                    .color(theme.syntax.plain)
                    .selectable(true)
                    .selection_color(theme.selection)
                    .spans(line_spans(&theme, shared.as_ref(), line, cap))
                    .text_highlights({
                        let start = matches.partition_point(|(hit, _)| *hit < line);
                        matches[start..]
                            .iter()
                            .take_while(|(hit, _)| *hit == line)
                            .enumerate()
                            .filter_map(move |(offset, (_, range))| {
                                let end = cap.map_or(range.end, |at| range.end.min(at));
                                if range.start >= end {
                                    return None;
                                }
                                let index = start + offset;
                                Some(if index == selected as usize {
                                    TextHighlight::new(
                                        range.start..end,
                                        theme.accent.alpha(alpha::MATCH),
                                    )
                                    .color(theme.on_accent)
                                    .ring(theme.focus_ring, theme.metrics.focus_ring_width)
                                } else {
                                    TextHighlight::new(range.start..end, theme.selection)
                                        .color(theme.text)
                                })
                            })
                    });
                body = if wrap { body.wrap().grow(1.0) } else { body };
                let mut line_row = row()
                    .min_h(ROW_HEIGHT)
                    .items_start()
                    .child(number)
                    .child(body);
                if !wrap {
                    line_row = line_row.w(content_width);
                }
                line_row
            },
        )
        .growth(rune::GrowthSpec::default())
        .virtual_rows_version(
            match viewer {
                Viewer::Response => s.next_request_id.wrapping_mul(2),
                Viewer::Request => s.revision.rotate_left(7),
            } ^ u64::from(wrap)
                ^ selected.rotate_left(11)
                ^ find_generation.rotate_left(23)
                ^ fold_version.rotate_left(29),
        );

    let scroller = if wrap {
        col().scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
    } else {
        col().scroll_xy()
    };
    scroller
        .key(viewer.scroll_key())
        // A focus target for find to hand focus back to, and for Tab to scroll with.
        .focusable(true)
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(rows)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use apix_format::Kind;

    use super::*;

    fn many_lines(count: usize) -> Document {
        let mut text = String::with_capacity(count * 16);
        for i in 0..count {
            text.push_str(&format!("  \"key{i}\": {i},\n"));
        }
        Document::from_text(Kind::Json, &text)
    }

    /// Where a huge body's cost goes: preparation is linear, but a frame only touches the rows
    /// in the window. Run with `cargo test -p apix --release --bin apix -- --ignored --nocapture`.
    #[test]
    #[ignore = "perf: run with `cargo test -p apix --release --bin apix -- --ignored --nocapture`"]
    fn bench_visible_rows_of_a_huge_document() {
        let prepared = Instant::now();
        let document = many_lines(200_000);
        let prepare = prepared.elapsed();
        let theme = Theme::dark();
        let visible = 60;
        let frames = 100;

        let started = Instant::now();
        let mut touched = 0;
        for frame in 0..frames {
            let first = (frame * 977) % (document.line_count() - visible);
            for row in 0..visible {
                let line = document.line(first + row);
                touched += line.len() + line_spans(&theme, &document, first + row, None).len();
            }
        }
        let elapsed = started.elapsed();
        println!(
            "{} lines prepared in {prepare:?}; {frames} frames x {visible} rows touched \
             {touched} in {elapsed:?} ({:?}/frame)",
            document.line_count(),
            elapsed / frames as u32
        );

        // Fold all of a 200k-line document with thousands of outermost blocks, then time the
        // per-frame row loop: the old algorithm cloned the map, summed and hashed it and
        // scanned it per row; the new one clones a handle and binary-searches the prefix index.
        let mut text = String::with_capacity(200_000 * 8);
        for _ in 0..200_000 / 4 {
            text.push_str("{\n  \"a\": 1,\n  \"b\": 2\n}\n");
        }
        let folded = Document::from_text_exact(Kind::Json, &text);
        let mut folds = crate::fold::FoldState::default();
        folds.fold_all(&folded);
        let snapshot = folds.snapshot_for(&folded);
        assert_eq!(folded.line_count(), 200_000);
        let collapsed = snapshot.collapsed().clone();
        let rows = folded.line_count() - snapshot.hidden();
        let frames = 100;
        let window = 60;

        fn old_hidden(collapsed: &std::collections::BTreeMap<usize, usize>) -> usize {
            collapsed
                .iter()
                .map(|(start, end)| end - start)
                .sum::<usize>()
        }
        fn old_source_line(
            index: usize,
            collapsed: &std::collections::BTreeMap<usize, usize>,
        ) -> usize {
            let mut line = index;
            for (start, end) in collapsed {
                if line > *start {
                    line += end - start;
                } else {
                    break;
                }
            }
            line
        }

        let started = Instant::now();
        let mut checksum = 0usize;
        for frame in 0..frames {
            let first = (frame * 977) % (rows - window);
            let map = collapsed.clone();
            checksum += old_hidden(&map);
            checksum += map
                .keys()
                .fold(0u64, |hash, line| hash.wrapping_mul(31) ^ *line as u64)
                as usize;
            for row in 0..window {
                let line = old_source_line(first + row, &map);
                checksum += line + map.get(&line).copied().unwrap_or(0);
            }
        }
        let before = started.elapsed();

        let started = Instant::now();
        for frame in 0..frames {
            let first = (frame * 977) % (rows - window);
            let view = folds.snapshot_for(&folded);
            checksum += view.hidden() + view.version() as usize;
            for row in 0..window {
                let line = view.source_line(first + row);
                checksum += line + view.get(line).unwrap_or(0);
            }
        }
        let after = started.elapsed();
        println!(
            "fold all: {} blocks over {} rows; {frames} frames x {window} rows before \
             {before:?} ({:?}/frame), after {after:?} ({:?}/frame), checksum {checksum}",
            snapshot.len(),
            rows,
            before / frames as u32,
            after / frames as u32
        );

        let giant = Document::from_text(
            Kind::Json,
            &format!("{{\"blob\":\"{}\"}}", "x".repeat(10 * 1024 * 1024)),
        );
        let line = giant.line(1).len();
        let started = Instant::now();
        let (bounded, hidden) = giant.spans_bounded(1, MAX_LINE_CHARS);
        let bounded = bounded.len();
        let bounded_at = started.elapsed();
        let started = Instant::now();
        let full = giant.spans(1).len();
        println!(
            "one {line} char line: {bounded} bounded spans (hidden: {hidden}) in {bounded_at:?}; \
             {full} full spans in {:?}",
            started.elapsed()
        );
        assert!(touched > 0);
    }

    #[test]
    fn a_short_line_is_shown_whole() {
        let (shown, cap) = shown_line("hello");
        assert_eq!(shown, "hello");
        assert_eq!(cap, None);
    }

    #[test]
    fn exactly_the_cap_is_shown_whole() {
        let line = "x".repeat(MAX_LINE_CHARS);
        let (shown, cap) = shown_line(&line);
        assert_eq!(shown, line);
        assert_eq!(cap, None);
    }

    #[test]
    fn a_pathological_line_is_cut_with_the_hidden_count() {
        let line = "x".repeat(MAX_LINE_CHARS + 25);
        let (shown, cap) = shown_line(&line);
        assert_eq!(cap, Some(MAX_LINE_CHARS));
        assert_eq!(shown, format!("{}… 25 more", "x".repeat(MAX_LINE_CHARS)));
    }

    #[test]
    fn the_cut_lands_on_a_char_boundary() {
        let line = "é".repeat(MAX_LINE_CHARS + 1);
        let (shown, cap) = shown_line(&line);
        let at = cap.unwrap();
        assert!(line.is_char_boundary(at));
        assert_eq!(at, MAX_LINE_CHARS * 2);
        assert!(shown.ends_with("… 1 more"));
    }
}
