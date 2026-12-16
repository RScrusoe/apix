//! Response headers and cookies, as rune-kit tables.

use std::borrow::Cow;

use rune::{Color, El, PointerPress, Tx, col, el, text};
use rune_kit::{
    Cell, MenuItem, Table, TableColumn, TableStyle, context_menu as build_context_menu,
};

use crate::effects;
use crate::state::{Action, ResponseTableKind, ResponseTableMenu, State, parse_response_cookies};
use crate::theme::response;

/// Longest cell text handed to the shaper. A server can send a header value of megabytes (a
/// data URL, a signed token, a misbehaving proxy) and text is shaped in full before any
/// clipping, so the cap is what keeps a pathological response from stalling the UI. Real
/// headers stay far below it.
pub(crate) const MAX_CELL_CHARS: usize = 8_192;

/// `text` cut to `max_chars` chars with a "… N more" suffix. The cut falls on a char boundary
/// and the text is returned untouched when it already fits.
pub(crate) fn capped(text: &str, max_chars: usize) -> Cow<'_, str> {
    let Some((at, _)) = text.char_indices().nth(max_chars) else {
        return Cow::Borrowed(text);
    };
    let remaining = text[at..].chars().count();
    Cow::Owned(format!("{}… {remaining} more", &text[..at]))
}

/// One table column: its id (also the cell key prefix), flex weight and narrowest width.
struct Column {
    id: &'static str,
    flex: f32,
    min: f32,
}

const HEADER_COLUMNS: [Column; 2] = [
    Column {
        id: "name",
        flex: 1.0,
        min: response::TABLE_NAME_MIN,
    },
    Column {
        id: "value",
        flex: 3.0,
        min: response::TABLE_VALUE_MIN,
    },
];

const COOKIE_COLUMNS: [Column; 5] = [
    Column {
        id: "name",
        flex: 1.0,
        min: response::TABLE_NAME_MIN,
    },
    Column {
        id: "value",
        flex: 2.0,
        min: response::TABLE_VALUE_MIN,
    },
    Column {
        id: "domain",
        flex: 1.0,
        min: response::TABLE_DOMAIN_MIN,
    },
    Column {
        id: "path",
        flex: 1.0,
        min: response::TABLE_PATH_MIN,
    },
    Column {
        id: "expires",
        flex: 1.5,
        min: response::TABLE_EXPIRES_MIN,
    },
];

fn columns(kind: ResponseTableKind) -> &'static [Column] {
    match kind {
        ResponseTableKind::Headers => &HEADER_COLUMNS,
        ResponseTableKind::Cookies => &COOKIE_COLUMNS,
    }
}

pub fn view(s: &State) -> El {
    if s.shown_reply()
        .is_none_or(|reply| reply.response.headers.is_empty())
    {
        return empty_state(s, "headers-empty", "No response headers");
    }
    Table::new(
        |s: &State| &s.response_headers_table,
        |s: &mut State| &mut s.response_headers_table,
        |s: &State| {
            s.shown_reply()
                .map_or(0, |reply| ResponseTableKind::Headers.len(reply))
        },
        |_, index| Cow::Owned(format!("row-{index}")),
    )
    .column(table_column(ResponseTableKind::Headers, 0))
    .column(table_column(ResponseTableKind::Headers, 1))
    .cell(|s: &State, row, id| {
        let column = column_index(ResponseTableKind::Headers, id);
        cell(s, ResponseTableKind::Headers, row, column)
    })
    .style(table_style(s))
    .build(s, &s.kit)
    .grow(1.0)
    .min_h(0.0)
}

pub fn cookies(s: &State) -> El {
    let has_cookies = s
        .shown_reply()
        .is_some_and(|reply| !parse_response_cookies(&reply.response.headers).is_empty());
    if !has_cookies {
        return empty_state(s, "cookies-empty", "No response cookies");
    }
    Table::new(
        |s: &State| &s.response_cookies_table,
        |s: &mut State| &mut s.response_cookies_table,
        |s: &State| {
            s.shown_reply()
                .map_or(0, |reply| ResponseTableKind::Cookies.len(reply))
        },
        |_, index| Cow::Owned(format!("row-{index}")),
    )
    .column(table_column(ResponseTableKind::Cookies, 0))
    .column(table_column(ResponseTableKind::Cookies, 1))
    .column(table_column(ResponseTableKind::Cookies, 2))
    .column(table_column(ResponseTableKind::Cookies, 3))
    .column(table_column(ResponseTableKind::Cookies, 4))
    .cell(|s: &State, row, id| {
        let column = column_index(ResponseTableKind::Cookies, id);
        cell(s, ResponseTableKind::Cookies, row, column)
    })
    .style(table_style(s))
    .build(s, &s.kit)
    .grow(1.0)
    .min_h(0.0)
}

fn table_column(kind: ResponseTableKind, index: usize) -> TableColumn {
    let column = &columns(kind)[index];
    TableColumn::new(column.id, kind.columns()[index])
        .flex(column.flex)
        .min(column.min)
}

fn column_index(kind: ResponseTableKind, id: &str) -> usize {
    columns(kind)
        .iter()
        .position(|column| column.id == id)
        .unwrap_or(0)
}

fn table_style(s: &State) -> TableStyle {
    TableStyle {
        cell_pad: s.theme.spacing.large,
        ..TableStyle::from_kit(&s.kit)
    }
}

/// One selectable cell. A right press opens the row menu on this row and column.
fn cell(s: &State, kind: ResponseTableKind, row: usize, column: usize) -> Cell {
    let t = &s.theme;
    let Some(reply) = s.shown_reply() else {
        return Cell::text("");
    };
    let Some(cells) = kind.row(reply, row) else {
        return Cell::text("");
    };
    let value = cells.get(column).cloned().unwrap_or_default();
    let missing_attribute = kind == ResponseTableKind::Cookies && column >= 2 && value.is_empty();
    let shown = if missing_attribute {
        "—".to_string()
    } else {
        capped(&value, MAX_CELL_CHARS).into_owned()
    };
    let color = cell_color(s, kind, column);
    Cell::el(
        text(shown)
            .key(format!(
                "{}-{}-{row}",
                kind_key(kind),
                columns(kind)[column].id
            ))
            .font(t.fonts.mono)
            .color(color)
            .selectable(true)
            .truncate()
            .min_w(0.0)
            .on_secondary_press(move |s: &mut State, point: PointerPress, _tx: &mut Tx| {
                s.response_table_menu = Some(ResponseTableMenu {
                    kind,
                    row,
                    column,
                    point,
                });
            }),
    )
}

fn cell_color(s: &State, kind: ResponseTableKind, column: usize) -> Color {
    let t = &s.theme;
    if column == 0 {
        return t.syntax.key;
    }
    if kind == ResponseTableKind::Cookies && column >= 2 {
        return t.text_muted;
    }
    t.text
}

fn kind_key(kind: ResponseTableKind) -> &'static str {
    match kind {
        ResponseTableKind::Headers => "header",
        ResponseTableKind::Cookies => "cookie",
    }
}

fn empty_state(s: &State, key: &str, hint: &str) -> El {
    let t = &s.theme;
    col().key(key).grow(1.0).min_h(0.0).w_full().center().child(
        text(hint.to_string())
            .font(t.fonts.ui_medium)
            .color(t.text_muted),
    )
}

/// The row menu of either table, as an overlay at the pointer.
pub fn menu_layer(s: &State, layers: &mut Vec<El>) {
    let Some(menu) = s.response_table_menu else {
        return;
    };
    let (kind, row, column) = (menu.kind, menu.row, menu.column);
    let column_title = kind.columns()[column].to_lowercase();
    let trigger = build_context_menu(
        "response-table-context",
        el().size(0.0, 0.0),
        Some(menu.point),
    )
    .item(
        MenuItem::new(format!("Copy {column_title}")).on_select_tx(move |s: &mut State, tx| {
            effects::dispatch(s, Action::CopyResponseCell { kind, row, column }, tx)
        }),
    )
    .item(
        MenuItem::new("Copy row").on_select_tx(move |s: &mut State, tx| {
            effects::dispatch(s, Action::CopyResponseRow { kind, row }, tx)
        }),
    )
    .on_close(|s: &mut State| s.response_table_menu = None)
    .build(&s.kit, layers);
    layers.push(trigger);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_borrowed_untouched() {
        assert_eq!(
            capped("content-type", MAX_CELL_CHARS).as_ref(),
            "content-type"
        );
    }

    #[test]
    fn text_at_the_cap_is_untouched() {
        let exact = "x".repeat(MAX_CELL_CHARS);
        assert_eq!(capped(&exact, MAX_CELL_CHARS).as_ref(), exact);
    }

    #[test]
    fn long_text_is_cut_with_the_remaining_count() {
        let long = "x".repeat(MAX_CELL_CHARS + 25);
        assert_eq!(
            capped(&long, MAX_CELL_CHARS).as_ref(),
            format!("{}… 25 more", "x".repeat(MAX_CELL_CHARS))
        );
    }

    #[test]
    fn the_cut_lands_on_a_char_boundary_and_counts_chars() {
        let text = "aé日😀z";
        assert_eq!(capped(text, 3).as_ref(), "aé日… 2 more");
        assert_eq!(capped(text, 4).as_ref(), "aé日😀… 1 more");
        assert_eq!(capped(text, 5).as_ref(), text);
    }

    #[test]
    fn a_zero_cap_keeps_only_the_suffix() {
        assert_eq!(capped("abc", 0).as_ref(), "… 3 more");
    }
}
