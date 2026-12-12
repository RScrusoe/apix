//! Virtualized, token-colored body with a line-number gutter.

use std::borrow::Cow;
use std::sync::Arc;

use apix_format::Document;
use rune::{El, Span, col, row, text};

use crate::state::State;
use crate::theme::{Theme, font, space};

pub const ROW_HEIGHT: f32 = 18.0;
const MAX_ROW_WIDTH: f32 = 60_000.0;

fn gutter_width(count: usize) -> f32 {
    let digits = count.max(1).to_string().len().max(3) as f32;
    digits * font::MONO_ADVANCE + space::LG
}

fn line_spans(theme: &Theme, document: &Document, index: usize) -> Vec<Span> {
    document
        .spans(index)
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
    let count = document.line_count();
    let gutter = gutter_width(count);
    let wrap = s.wrap;
    let content_width =
        (gutter + document.max_line_chars() as f32 * font::MONO_ADVANCE + space::XL)
            .min(MAX_ROW_WIDTH);
    let shared = document.clone();
    let theme = s.theme;

    let rows = col()
        .key("body-rows")
        .w_full()
        .virtual_rows(
            count,
            ROW_HEIGHT,
            |_: &State, i: usize| Cow::Owned(format!("l{i}")),
            move |_: &State, i: usize| {
                let line = shared.line(i);
                let number = row().w(gutter).shrink().justify_end().pr(space::MD).child(
                    text((i + 1).to_string())
                        .font(font::MONO)
                        .color(theme.text_faint)
                        .selectable(false),
                );
                let mut body = text(line.to_string())
                    .font(font::MONO)
                    .color(theme.syntax.plain)
                    .spans(line_spans(&theme, shared.as_ref(), i));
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
        .virtual_rows_version(s.next_request_id * 2 + u64::from(wrap));

    let scroller = if wrap {
        col().scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
    } else {
        col().scroll_xy()
    };
    scroller
        .key("body")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(rows)
}
