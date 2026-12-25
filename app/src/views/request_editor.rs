//! Request editor: tabs for headers, auth and body. Every field is a real text input and the
//! draft is the source of truth for both sending and autosave.

use rune::{El, KeyEvent, Span, TextEdit, TextStyle, Tx, col, el, icon, row, text, text_input};
use rune_kit::{SegmentedControl, Select, glyphs};

use crate::code_edit;
use crate::commands;
use crate::effects;
use crate::request_editor::{AuthKind, BodyMode, Field, Tab};
use crate::state::{Action, FindSource, State};
use crate::text_nav;
use crate::theme::{Theme, alpha, request_editor as size};

use super::{body_viewer, hairline, icons, tab_row};

pub fn view(s: &State, pane_height: f32, pane_width: f32) -> El {
    let t = &s.theme;
    col()
        .key("request-editor")
        .h(pane_height)
        .shrink()
        .w_full()
        .min_h(0.0)
        .child(tabs(s))
        .child(hairline(t))
        .child(match s.request_tab {
            Tab::Params => params(s),
            Tab::Headers => headers(s),
            Tab::Auth => auth(s),
            Tab::Body => body(s, pane_height, pane_width),
        })
}

/// The pane's height this frame: content-sized, never past the user's dragged maximum or 40% of
/// the window, and never squeezing the response below its minimum. A dragged height may use the
/// whole available height: the fixed `MAX_HEIGHT` only bounds what is stored.
pub fn height(s: &State, window_height: f32, pane_width: f32) -> f32 {
    let available = (window_height
        - size::TAB_STRIP_HEIGHT
        - crate::theme::layout::TITLEBAR
        - size::HAIRLINE_HEIGHT
        - size::RESIZE_GRIP_HEIGHT
        - crate::theme::response::MIN_HEIGHT)
        .max(0.0);
    let content = size::TAB_BAR_HEIGHT + size::HAIRLINE_HEIGHT + content_height(s, pane_width);
    let desired = match s.request_editor_height {
        // A dragged height is the user's own choice: honour it even when the content is
        // shorter, so pulling the divider down actually enlarges the pane. The editor scrolls
        // inside when the content outgrows it.
        Some(dragged) => dragged.clamp(size::MIN_HEIGHT, available.max(size::MIN_HEIGHT)),
        // Content-sized height never takes more than this share of the window.
        None => content.clamp(
            size::AUTO_MIN_HEIGHT,
            (window_height * size::AUTO_MAX_FRACTION).max(size::MIN_HEIGHT),
        ),
    };
    desired.min(available)
}

/// How tall the active request tab's rows are, so auto mode hugs them.
fn content_height(s: &State, pane_width: f32) -> f32 {
    let t = &s.theme;
    let padding = t.spacing.small * 2.0;
    let gap = t.spacing.x_small;
    if s.request_tab == Tab::Body {
        return body_content_height(s, padding, gap, pane_width);
    }
    let mut blocks: Vec<f32> = Vec::new();
    match s.request_tab {
        Tab::Headers => {
            blocks.extend(std::iter::repeat_n(size::ROW_HEIGHT, s.draft.headers.len()));
            blocks.push(size::INPUT_HEIGHT);
        }
        Tab::Params => {
            blocks.push(size::TEXT_LINE_HEIGHT);
            blocks.extend(std::iter::repeat_n(
                size::ROW_HEIGHT,
                s.draft.path_params.len(),
            ));
            if s.draft.path_params.is_empty() {
                blocks.push(size::TEXT_LINE_HEIGHT);
            }
            blocks.push(size::TEXT_LINE_HEIGHT);
            blocks.extend(std::iter::repeat_n(size::ROW_HEIGHT, s.draft.params.len()));
            blocks.push(size::INPUT_HEIGHT);
        }
        Tab::Auth => {
            blocks.push(size::INPUT_HEIGHT);
            let draft = &s.draft.auth;
            match draft.kind {
                AuthKind::None => blocks.push(size::TEXT_LINE_HEIGHT),
                AuthKind::Bearer => blocks.push(size::ROW_HEIGHT),
                AuthKind::Basic | AuthKind::Digest => {
                    blocks.extend([size::ROW_HEIGHT; 2]);
                    if draft.kind == AuthKind::Digest {
                        blocks.push(size::TEXT_LINE_HEIGHT);
                    }
                }
                AuthKind::Jwt => {
                    blocks.extend([size::ROW_HEIGHT; 4]);
                    if !draft
                        .jwt_algorithm
                        .text
                        .trim()
                        .eq_ignore_ascii_case("HS256")
                    {
                        blocks.push(size::TEXT_LINE_HEIGHT);
                    }
                }
                AuthKind::Cookie => {
                    blocks.push(size::ROW_HEIGHT);
                    blocks.push(size::TEXT_LINE_HEIGHT);
                }
                AuthKind::ApiKey => {
                    blocks.extend([size::ROW_HEIGHT; 2]);
                    blocks.push(size::INPUT_HEIGHT);
                }
            }
        }
        Tab::Body => unreachable!("handled above"),
    }
    let gaps = gap * blocks.len().saturating_sub(1) as f32;
    padding + blocks.iter().sum::<f32>() + gaps
}

fn body_content_height(s: &State, padding: f32, gap: f32, pane_width: f32) -> f32 {
    let t = &s.theme;
    let mut blocks = vec![size::INPUT_HEIGHT];
    match s.draft.body.mode {
        BodyMode::None => blocks.push(size::TEXT_LINE_HEIGHT),
        BodyMode::Raw => {
            let rows = line_count(&s.draft.body.raw.text).max(size::RAW_BODY_MIN_ROWS) as f32;
            blocks.push(t.spacing.medium * 2.0 + rows * size::RAW_BODY_LINE_HEIGHT);
        }
        BodyMode::Graphql => {
            let editor = graphql_editor_height(s);
            blocks.push(size::TEXT_LINE_HEIGHT + editor);
            if !graphql_side_by_side(t, pane_width) {
                blocks.push(size::TEXT_LINE_HEIGHT + editor);
            }
        }
        BodyMode::Form => {
            blocks.extend(std::iter::repeat_n(
                size::ROW_HEIGHT,
                s.draft.body.form.len(),
            ));
            blocks.push(size::INPUT_HEIGHT);
        }
        BodyMode::Multipart => {
            blocks.extend(std::iter::repeat_n(
                size::ROW_HEIGHT,
                s.draft.body.parts.len(),
            ));
            blocks.push(size::INPUT_HEIGHT);
        }
        BodyMode::Binary => {
            blocks.extend([size::INPUT_HEIGHT; 2]);
        }
    }
    let gaps = gap * blocks.len().saturating_sub(1) as f32;
    padding + blocks.iter().sum::<f32>() + gaps
}

fn tabs(s: &State) -> El {
    let t = &s.theme;
    let spec = |key: &str, label: &str, count: usize, which: Tab| tab_row::TabSpec {
        key: key.to_string(),
        label: label.to_string(),
        count,
        active: s.request_tab == which,
        action: Action::SelectRequestTab(which),
    };
    tab_row::bar(
        t,
        "request-tabs",
        vec![
            spec(
                "req-tab-headers",
                "Headers",
                s.draft.header_count(),
                Tab::Headers,
            ),
            spec(
                "req-tab-params",
                "Params",
                s.draft.param_count(),
                Tab::Params,
            ),
            spec("req-tab-auth", "Auth", 0, Tab::Auth),
            spec("req-tab-body", "Body", 0, Tab::Body),
        ],
        Some(
            row()
                .gap(t.spacing.x_small)
                .center_y()
                .child(copy_curl_button(s))
                .child(environment_chip(s)),
        ),
    )
}

/// Copy the whole request as a (redacted) cURL command. It belongs to the request, so it sits in
/// the request tab row and is there even before a response exists.
fn copy_curl_button(s: &State) -> El {
    let t = &s.theme;
    let id = commands::CommandId::CopyAsCurl;
    let label = "Copy request as cURL (redacted)";
    let chord = commands::chord_labels(id)
        .first()
        .cloned()
        .unwrap_or_default();
    row()
        .key("copy-curl")
        .role("button")
        .label(label)
        .help(format!("{label} ({chord})"))
        .size(size::ICON_BUTTON, size::ICON_BUTTON)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(icon(&icons::TERMINAL, size::TAB_ACTION_ICON).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}

fn environment_chip(s: &State) -> El {
    let label = s.environments.active.as_deref().unwrap_or("No environment");
    Select::new("environment-select", &[] as &[&str])
        .current(Some(label))
        .label("Environment")
        .on_toggle(|s: &mut State| {
            let _ = crate::state::apply(s, Action::EnvironmentMenuToggle);
        })
        .trigger(&s.kit)
}

fn params(s: &State) -> El {
    let t = &s.theme;
    let mut rows: Vec<El> = Vec::new();
    rows.push(
        text("Path parameters")
            .font(t.fonts.small_medium)
            .color(t.text_muted),
    );
    rows.extend(s.draft.path_params.iter().enumerate().map(|(i, param)| {
        row()
            .key(format!("path-param-row-{i}"))
            .w_full()
            .h(size::ROW_HEIGHT)
            .gap(t.spacing.x_small)
            .center_y()
            .hover_group()
            .opacity(if param.enabled {
                1.0
            } else {
                size::DISABLED_OPACITY
            })
            .child(toggle(
                t,
                format!("path-param-enabled-{i}"),
                param.enabled,
                move |s, tx| effects::dispatch(s, Action::TogglePathParam(i), tx),
            ))
            .child(
                // A fixed-height lane centres the label on the value field's text baseline.
                row()
                    .h(size::INPUT_HEIGHT)
                    .w(size::FIELD_NAME_WIDTH)
                    .center_y()
                    .child(
                        text(param.name.text.clone())
                            .font(t.fonts.mono)
                            .color(t.text_muted)
                            .min_w(0.0)
                            .truncate(),
                    ),
            )
            .child(
                field_input(
                    t,
                    format!("path-param-value-{i}"),
                    &param.value,
                    "Value",
                    t.fonts.mono,
                    move |s: &mut State| &mut s.draft.path_params[i].value,
                )
                .grow(1.0),
            )
            .child(
                button(
                    t,
                    format!("remove-path-param-{i}"),
                    "Remove path parameter",
                    "×",
                    Action::RemovePathParam(i),
                )
                .group_opacity(size::ROW_ACTION_REST_OPACITY, 1.0),
            )
    }));
    if s.draft.path_params.is_empty() {
        rows.push(
            text("Use :name or {name} in a URL path to add a path parameter.")
                .font(t.fonts.small)
                .color(t.text_faint),
        );
    }
    rows.push(
        text("Query parameters")
            .font(t.fonts.small_medium)
            .color(t.text_muted),
    );
    rows.extend(s.draft.params.iter().enumerate().map(|(i, param)| {
        row()
            .key(format!("param-row-{i}"))
            .w_full()
            .h(size::ROW_HEIGHT)
            .gap(t.spacing.x_small)
            .center_y()
            .hover_group()
            .opacity(if param.enabled {
                1.0
            } else {
                size::DISABLED_OPACITY
            })
            .child(toggle(
                t,
                format!("param-enabled-{i}"),
                param.enabled,
                move |s, tx| effects::dispatch(s, Action::ToggleParam(i), tx),
            ))
            .child(
                field_input(
                    t,
                    format!("param-name-{i}"),
                    &param.name,
                    "Parameter",
                    t.fonts.mono,
                    move |s: &mut State| &mut s.draft.params[i].name,
                )
                .w(size::FIELD_NAME_WIDTH)
                .shrink(),
            )
            .child(
                field_input(
                    t,
                    format!("param-value-{i}"),
                    &param.value,
                    "Value",
                    t.fonts.mono,
                    move |s: &mut State| &mut s.draft.params[i].value,
                )
                .grow(1.0),
            )
            .child(
                button(
                    t,
                    format!("remove-param-{i}"),
                    "Remove parameter",
                    "×",
                    Action::RemoveParam(i),
                )
                .group_opacity(size::ROW_ACTION_REST_OPACITY, 1.0),
            )
    }));
    rows.push(add_row(t, "add-param", "Add parameter", Action::AddParam));
    col()
        .key("request-params")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(t.spacing.large)
        .py(t.spacing.small)
        .gap(t.spacing.x_small)
        .children(rows)
}

fn button(
    t: &Theme,
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static str,
    action: Action,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .size(size::ICON_BUTTON, size::ICON_BUTTON)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(text(glyph).font(t.fonts.ui_medium).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}

/// Wraps an edit accessor so any edit through it bumps the state revision that the per-frame
/// caches (autosave, body highlighting) key on.
fn edited(
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
) -> impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static {
    move |s: &mut State| {
        s.touch();
        accessor(s)
    }
}

/// The raw body edit: drops the folded view's document when the text really changed (Rune also
/// reports focus changes here), so folds never point at moved lines and request find results
/// are never shown against a different body.
fn edited_body(s: &mut State) -> &mut TextEdit {
    s.touch();
    match s.draft.body.fold.refresh(&s.draft.body.raw.text) {
        // The text changed: the folded document is gone and stale find hits must go too.
        Some(true) => {
            if s.find.source == FindSource::Request {
                s.find.invalidate_hits();
            }
        }
        // The cached text is unchanged: this is a focus sync, not an edit.
        Some(false) => {}
        // Nothing cached to compare with; a real edit still invalidates the find results, but
        // handing focus to the find field must not.
        None => {
            if s.find.source == FindSource::Request && !s.find.query.focused {
                s.find.invalidate_hits();
            }
        }
    }
    &mut s.draft.body.raw
}

fn field_input(
    t: &Theme,
    key: impl Into<String>,
    edit: &TextEdit,
    placeholder: &'static str,
    style: TextStyle,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    row()
        .h(size::INPUT_HEIGHT)
        // A long value must clip inside the field instead of widening its row.
        .min_w(0.0)
        .px(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(t.metrics.hairline_border_width, t.border)
        .focus_within_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text_input(edit, style)
                .color(t.text)
                .caret(t.text, t.selection)
                .key(key)
                .label(placeholder)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .placeholder(placeholder, t.text_faint)
                .on_edit(edited(accessor))
                .on_input_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    text_nav::handle(accessor(s), ev) || commands::dispatch(s, ev, tx)
                }),
        )
}

fn toggle(
    t: &Theme,
    key: impl Into<String>,
    on: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let color = if on { t.success } else { t.text_faint };
    row()
        .key(key)
        .role("checkbox")
        .label(if on { "Enabled" } else { "Disabled" })
        .size(size::CHECKBOX, size::CHECKBOX)
        .center()
        .radius(t.radii.small)
        .border(t.metrics.hairline_border_width, color)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(if on { "✓" } else { "" })
                .font(t.fonts.small_medium)
                .color(color),
        )
        .on_press_tx(move |s, tx| action(s, tx))
}

fn headers(s: &State) -> El {
    let t = &s.theme;
    let mut rows: Vec<El> = s
        .draft
        .headers
        .iter()
        .enumerate()
        .map(|(i, header)| {
            let suggests_content_type = header.name.text.eq_ignore_ascii_case("content-type");
            let row = row()
                .key(format!("header-row-{i}"))
                .w_full()
                .h(size::ROW_HEIGHT)
                .gap(t.spacing.x_small)
                .center_y()
                .hover_group()
                .opacity(if header.enabled {
                    1.0
                } else {
                    size::DISABLED_OPACITY
                })
                .child(toggle(
                    t,
                    format!("header-enabled-{i}"),
                    header.enabled,
                    move |s, tx| effects::dispatch(s, Action::ToggleHeader(i), tx),
                ))
                .child(
                    field_input(
                        t,
                        format!("header-name-{i}"),
                        &header.name,
                        "Header",
                        t.fonts.mono,
                        move |s: &mut State| &mut s.draft.headers[i].name,
                    )
                    .w(size::FIELD_NAME_WIDTH)
                    .shrink(),
                );
            // The adornment lane is reserved on every row, so a suggestion never changes the
            // value field's x or width.
            let mut value = field_input(
                t,
                format!("header-value-{i}"),
                &header.value,
                "Value",
                t.fonts.mono,
                move |s: &mut State| &mut s.draft.headers[i].value,
            )
            .grow(1.0)
            .gap(t.spacing.x_small);
            value = value.child(if suggests_content_type {
                button(
                    t,
                    format!("header-content-type-suggest-{i}"),
                    "Suggest Content-Type",
                    "⌄",
                    Action::ContentTypeHeaderMenu(if s.content_type_header_menu == Some(i) {
                        None
                    } else {
                        Some(i)
                    }),
                )
            } else {
                el().size(size::ICON_BUTTON, size::ICON_BUTTON)
            });
            row.child(value).child(
                button(
                    t,
                    format!("remove-header-{i}"),
                    "Remove header",
                    "×",
                    Action::RemoveHeader(i),
                )
                // Faint at rest so keyboard focus lands on something visible; the slot keeps
                // its width, so the row does not shift when hovered.
                .group_opacity(size::ROW_ACTION_REST_OPACITY, 1.0),
            )
        })
        .collect();
    rows.push(add_row(t, "add-header", "Add header", Action::AddHeader));
    col()
        .key("request-headers")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(t.spacing.large)
        .py(t.spacing.small)
        .gap(t.spacing.x_small)
        .children(rows)
}

fn auth(s: &State) -> El {
    let t = &s.theme;
    let draft = &s.draft.auth;
    let selected = AuthKind::ALL
        .iter()
        .position(|kind| *kind == draft.kind)
        .unwrap_or(0);
    let labels: Vec<&str> = AuthKind::ALL.iter().map(|kind| kind.label()).collect();
    let mut rows = vec![
        row().key("auth-kinds").w_full().child(
            SegmentedControl::new(&labels, Some(selected))
                .label("Auth kind")
                .fit()
                .on_pick(|s: &mut State, picked, tx| {
                    effects::dispatch(s, Action::SetAuthKind(AuthKind::ALL[picked]), tx)
                })
                .build(&s.kit),
        ),
    ];

    match draft.kind {
        AuthKind::None => rows.push(
            text("No credentials are sent with this request")
                .key("auth-none")
                .font(t.fonts.small)
                .color(t.text_faint),
        ),
        AuthKind::Bearer => rows.push(labeled_secret(
            t,
            "Token",
            "auth-token",
            &draft.token,
            draft.revealed,
            |s: &mut State| &mut s.draft.auth.token,
        )),
        AuthKind::Basic => {
            rows.push(labeled(
                t,
                "Username",
                "auth-username",
                &draft.username,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.username,
            ));
            rows.push(labeled_secret(
                t,
                "Password",
                "auth-password",
                &draft.password,
                draft.revealed,
                |s: &mut State| &mut s.draft.auth.password,
            ));
        }
        AuthKind::Jwt => {
            rows.push(labeled(
                t,
                "Algorithm",
                "auth-jwt-algorithm",
                &draft.jwt_algorithm,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.jwt_algorithm,
            ));
            rows.push(labeled_secret(
                t,
                "Secret",
                "auth-jwt-secret",
                &draft.jwt_secret,
                draft.revealed,
                |s: &mut State| &mut s.draft.auth.jwt_secret,
            ));
            rows.push(labeled(
                t,
                "Header",
                "auth-jwt-header",
                &draft.jwt_header,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.jwt_header,
            ));
            rows.push(labeled(
                t,
                "Payload",
                "auth-jwt-payload",
                &draft.jwt_payload,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.jwt_payload,
            ));
            if !draft
                .jwt_algorithm
                .text
                .trim()
                .eq_ignore_ascii_case("HS256")
            {
                rows.push(
                    text("Only HS256 is supported; no Authorization header is sent.")
                        .key("auth-jwt-unsupported")
                        .font(t.fonts.small)
                        .color(t.text_faint),
                );
            }
        }
        AuthKind::Cookie => {
            rows.push(labeled(
                t,
                "Cookie",
                "auth-cookie",
                &draft.cookie,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.cookie,
            ));
            rows.push(
                text("Sent verbatim as the Cookie header, for example session=abc; theme=dark")
                    .key("auth-cookie-hint")
                    .font(t.fonts.small)
                    .color(t.text_faint),
            );
        }
        AuthKind::Digest => {
            rows.push(labeled(
                t,
                "Username",
                "auth-digest-username",
                &draft.username,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.username,
            ));
            rows.push(labeled_secret(
                t,
                "Password",
                "auth-digest-password",
                &draft.password,
                draft.revealed,
                |s: &mut State| &mut s.draft.auth.password,
            ));
            rows.push(
                text("The header is negotiated after the server sends a 401 Digest challenge (MD5 or SHA-256).")
                    .key("auth-digest-hint")
                    .font(t.fonts.small)
                    .color(t.text_faint),
            );
        }
        AuthKind::ApiKey => {
            rows.push(labeled(
                t,
                "Key",
                "auth-key",
                &draft.key,
                t.fonts.mono,
                |s: &mut State| &mut s.draft.auth.key,
            ));
            rows.push(labeled_secret(
                t,
                "Value",
                "auth-value",
                &draft.value,
                draft.revealed,
                |s: &mut State| &mut s.draft.auth.value,
            ));
            rows.push(
                row()
                    .key("auth-location")
                    .role("button")
                    .label("API key location")
                    .h(size::INPUT_HEIGHT)
                    .gap(t.spacing.small)
                    .px(t.spacing.small)
                    .center_y()
                    .hover(t.hover)
                    .focusable(true)
                    .focus_ring(
                        t.metrics.focus_ring_width,
                        t.metrics.focus_ring_gap,
                        t.focus_ring,
                    )
                    .child(
                        text(if draft.in_query {
                            "In query"
                        } else {
                            "In header"
                        })
                        .font(t.fonts.small)
                        .color(t.text),
                    )
                    .on_press_tx(|s, tx| effects::dispatch(s, Action::ToggleApiKeyLocation, tx)),
            );
        }
    }
    col()
        .key("request-auth")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(t.spacing.large)
        .py(t.spacing.small)
        .gap(t.spacing.x_small)
        .children(rows)
}

fn labeled(
    t: &Theme,
    label: &'static str,
    key: &'static str,
    edit: &TextEdit,
    style: TextStyle,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    row()
        .w_full()
        .h(size::ROW_HEIGHT)
        .gap(t.spacing.small)
        .center_y()
        .child(
            text(label)
                .font(t.fonts.small)
                .color(t.text_muted)
                .w(size::LABEL_WIDTH)
                .shrink(),
        )
        .child(field_input(t, key, edit, "", style, accessor).grow(1.0))
}

/// A labeled row whose field is masked until its eye button reveals it.
fn labeled_secret(
    t: &Theme,
    label: &'static str,
    key: &'static str,
    edit: &TextEdit,
    revealed: bool,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    row()
        .w_full()
        .h(size::ROW_HEIGHT)
        .gap(t.spacing.small)
        .center_y()
        .child(
            text(label)
                .font(t.fonts.small)
                .color(t.text_muted)
                .w(size::LABEL_WIDTH)
                .shrink(),
        )
        .child(secret_input(t, label, key, edit, revealed, accessor).grow(1.0))
}

/// The masked field itself: a secure `TextInput` plus the eye that toggles the reveal. Rune's
/// secure input keeps its text out of the element tree whether it is revealed or not, so the
/// clear value is only ever painted, never exposed to accessibility or snapshots.
fn secret_input(
    t: &Theme,
    label: &'static str,
    key: &'static str,
    edit: &TextEdit,
    revealed: bool,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    row()
        .h(size::INPUT_HEIGHT)
        .min_w(0.0)
        .px(t.spacing.small)
        .gap(t.spacing.x_small)
        .center_y()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(t.metrics.hairline_border_width, t.border)
        .focus_within_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text_input(edit, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key(key)
                .label(label)
                .single_line()
                .secure()
                .revealed(revealed)
                .grow(1.0)
                .min_w(0.0)
                .placeholder(label, t.text_faint)
                .on_edit(edited(accessor))
                .on_input_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    text_nav::handle(accessor(s), ev) || commands::dispatch(s, ev, tx)
                }),
        )
        .child(
            row()
                .key(format!("{key}-reveal"))
                .role("button")
                .label(format!(
                    "{} {}",
                    if revealed { "Hide" } else { "Show" },
                    label.to_lowercase()
                ))
                .size(size::ICON_BUTTON, size::ICON_BUTTON)
                .center()
                .radius(t.radii.small)
                .hover(t.hover)
                .focusable(true)
                .focus_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(
                    icon(
                        if revealed {
                            &glyphs::EYE_OFF
                        } else {
                            &glyphs::EYE
                        },
                        size::REVEAL_ICON,
                    )
                    .color(t.text_muted),
                )
                .on_press_tx(|s, tx| effects::dispatch(s, Action::ToggleAuthReveal, tx)),
        )
}

fn body(s: &State, editor_height: f32, pane_width: f32) -> El {
    let t = &s.theme;
    let json = crate::body_fold::is_json(&s.draft.body.content_type.text);
    let folded = s.draft.body.mode == BodyMode::Raw && s.draft.body.fold.open && json;
    let mut toolbar = row()
        .key("body-toolbar")
        .w_full()
        .gap(t.spacing.small)
        .center_y()
        .child(
            select_button(
                t,
                "body-mode-select",
                s.draft.body.mode.label(),
                Action::BodyModeMenu(!s.body_mode_menu),
            )
            .w(size::MODE_SELECT_WIDTH)
            .shrink(),
        );
    if s.draft.body.mode == BodyMode::Raw {
        toolbar = toolbar
            .child(
                select_button(
                    t,
                    "body-content-type-select",
                    &s.draft.body.content_type.text,
                    Action::ContentTypeMenu(!s.content_type_menu),
                )
                .w(size::CONTENT_TYPE_SELECT_WIDTH)
                .shrink(),
            )
            .child(el().grow(1.0));
        if json {
            toolbar = toolbar.child(fold_toggle(s));
        }
    }
    let mut rows = vec![toolbar];

    if folded {
        rows.push(fold_controls(s));
        if let Some(document) = s
            .draft
            .body
            .fold
            .document(&s.draft.body.content_type.text, &s.draft.body.raw.text)
        {
            rows.push(
                row()
                    .key("request-body-folded")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(body_viewer::request_view(s, &document)),
            );
        }
        return col()
            .key("request-body")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .px(t.spacing.large)
            .py(t.spacing.small)
            .gap(t.spacing.x_small)
            .children(rows);
    }

    match s.draft.body.mode {
        BodyMode::None => rows.push(
            text("This request has no body")
                .key("body-none")
                .font(t.fonts.small)
                .color(t.text_faint),
        ),
        BodyMode::Raw => {
            // Exactly the pane's leftover height: the editor scrolls inside instead of
            // overflowing its pane (which clipped its focus ring and sat over the resize grip).
            let field_height = (editor_height
                - size::TAB_BAR_HEIGHT
                - size::HAIRLINE_HEIGHT
                - t.spacing.small * 2.0
                - size::INPUT_HEIGHT
                - t.spacing.x_small)
                .max(size::RAW_BODY_LINE_HEIGHT);
            let inner_height =
                (field_height - t.spacing.small * 2.0).max(size::RAW_BODY_LINE_HEIGHT);
            rows.push(
                row()
                    .key("body-raw-field")
                    .w_full()
                    .h(field_height)
                    .radius(t.radii.small)
                    .fill(t.surface)
                    .border(t.metrics.hairline_border_width, t.border)
                    .focus_within_ring(
                        t.metrics.focus_ring_width,
                        t.metrics.focus_ring_gap,
                        t.focus_ring,
                    )
                    .child(
                        col()
                            .key("body-raw-scroll")
                            .grow(1.0)
                            .h_full()
                            .min_h(0.0)
                            .px(t.spacing.small)
                            .py(t.spacing.small)
                            .scroll(rune::ScrollSpec {
                                stick_bottom: false,
                            })
                            .child(
                                text_input(&s.draft.body.raw, t.fonts.mono)
                                    .key("body-raw-input")
                                    .w_full()
                                    // At least the visible area, so a click anywhere in
                                    // the box focuses it; taller text grows and scrolls.
                                    .min_h(inner_height)
                                    .color(t.text)
                                    .caret(t.text, t.selection)
                                    .spans(request_body_spans(s))
                                    .placeholder("Request body", t.text_faint)
                                    .on_edit(edited_body)
                                    .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                                        code_edit::handle(&mut s.draft.body.raw, ev)
                                            || text_nav::handle(&mut s.draft.body.raw, ev)
                                            || commands::dispatch(s, ev, tx)
                                    }),
                            ),
                    ),
            );
        }
        BodyMode::Graphql => {
            let query = graphql_editor(
                s,
                GraphqlField {
                    label: "GraphQL query",
                    key: "graphql-query-field",
                },
                &s.draft.body.graphql_query,
                |s: &mut State| &mut s.draft.body.graphql_query,
                None,
            );
            let variables = graphql_editor(
                s,
                GraphqlField {
                    label: "Variables (JSON)",
                    key: "graphql-variables-field",
                },
                &s.draft.body.graphql_variables,
                |s: &mut State| &mut s.draft.body.graphql_variables,
                Some(&s.draft.body.graphql_variables.text),
            );
            if graphql_side_by_side(t, pane_width) {
                rows.push(
                    row()
                        .key("graphql-editors")
                        .w_full()
                        .gap(t.spacing.small)
                        .child(query.grow(6.0))
                        .child(variables.grow(4.0)),
                );
            } else {
                rows.push(query);
                rows.push(variables);
            }
        }
        BodyMode::Form => {
            for (i, field) in s.draft.body.form.iter().enumerate() {
                rows.push(field_row(
                    t,
                    (
                        format!("form-row-{i}"),
                        format!("form-name-{i}"),
                        format!("form-value-{i}"),
                        format!("remove-form-{i}"),
                    ),
                    &field.name,
                    &field.value,
                    move |s: &mut State| &mut s.draft.body.form[i],
                    Action::RemoveFormField(i),
                ));
            }
            rows.push(add_row(
                t,
                "add-form-field",
                "Add form field",
                Action::AddFormField,
            ));
        }
        BodyMode::Multipart => {
            for (i, part) in s.draft.body.parts.iter().enumerate() {
                rows.push(
                    row()
                        .key(format!("part-row-{i}"))
                        .w_full()
                        .h(size::ROW_HEIGHT)
                        .gap(t.spacing.x_small)
                        .center_y()
                        .child(toggle(
                            t,
                            format!("part-enabled-{i}"),
                            part.enabled,
                            move |s, tx| effects::dispatch(s, Action::TogglePart(i), tx),
                        ))
                        .child(
                            field_input(
                                t,
                                format!("part-name-{i}"),
                                &part.name,
                                "Name",
                                t.fonts.mono,
                                move |s: &mut State| &mut s.draft.body.parts[i].name,
                            )
                            .w(size::PART_NAME_WIDTH)
                            .shrink(),
                        )
                        .child(part_kind(t, i, part.file))
                        .child(if part.file {
                            select_button(
                                t,
                                format!("part-file-{i}"),
                                &part_file_name(&part.value),
                                Action::ChoosePartFile(i),
                            )
                            .grow(1.0)
                        } else {
                            field_input(
                                t,
                                format!("part-value-{i}"),
                                &part.value,
                                "Value",
                                t.fonts.mono,
                                move |s: &mut State| &mut s.draft.body.parts[i].value,
                            )
                            .grow(1.0)
                        })
                        .child(button(
                            t,
                            format!("remove-part-{i}"),
                            "Remove part",
                            "×",
                            Action::RemovePart(i),
                        )),
                );
            }
            rows.push(add_row(t, "add-part", "Add part", Action::AddPart));
        }
        BodyMode::Binary => {
            let filename = std::path::Path::new(&s.draft.body.binary_path.text)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Choose a file…");
            rows.push(
                row()
                    .key("binary-file-row")
                    .w_full()
                    .h(size::INPUT_HEIGHT)
                    .gap(t.spacing.small)
                    .center_y()
                    .child(
                        text("File")
                            .font(t.fonts.small)
                            .color(t.text_muted)
                            .w(size::LABEL_WIDTH)
                            .shrink(),
                    )
                    .child(
                        select_button(t, "binary-file-select", filename, Action::ChooseBinaryFile)
                            .grow(1.0),
                    ),
            );
            rows.push(
                row()
                    .w_full()
                    .h(size::INPUT_HEIGHT)
                    .gap(t.spacing.small)
                    .center_y()
                    .child(
                        text("Type")
                            .font(t.fonts.small)
                            .color(t.text_muted)
                            .w(size::LABEL_WIDTH)
                            .shrink(),
                    )
                    .child(
                        select_button(
                            t,
                            "body-content-type-select",
                            &s.draft.body.binary_type.text,
                            Action::ContentTypeMenu(!s.content_type_menu),
                        )
                        .grow(1.0),
                    ),
            );
        }
    }
    col()
        .key("request-body")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(t.spacing.large)
        .py(t.spacing.small)
        .gap(t.spacing.x_small)
        .children(rows)
}

struct GraphqlField {
    label: &'static str,
    key: &'static str,
}

/// The one-click switch between editing the body and reading it folded. Reversible, and the
/// folded view itself says it is read-only and offers Edit, so editing is never lost.
fn fold_toggle(s: &State) -> El {
    let t = &s.theme;
    let open = s.draft.body.fold.open;
    row()
        .key("body-fold-toggle")
        .role("button")
        .label(if open { "Edit body" } else { "Fold body" })
        .help(if open {
            "Back to the editable body"
        } else {
            "Read the body with collapsible blocks"
        })
        .size(size::ICON_BUTTON, size::ICON_BUTTON)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            icon(
                if open {
                    &glyphs::CURSOR_TEXT
                } else {
                    &glyphs::TRIANGLE_DOWN
                },
                size::TAB_ACTION_ICON,
            )
            .color(t.text_muted),
        )
        .on_press_tx(|s, tx| effects::dispatch(s, Action::ToggleBodyFold, tx))
}

/// The folded view's own row: what it is, and the same fold controls the response has.
fn fold_controls(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("body-fold-controls")
        .w_full()
        .gap(t.spacing.small)
        .center_y()
        .child(
            text("Folded view · read-only")
                .key("body-fold-hint")
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .child(
            text("Folds reset when the body changes")
                .font(t.fonts.small)
                .color(t.text_faint),
        )
        .child(el().grow(1.0))
        .child(fold_button(
            t,
            "body-fold-all",
            "Fold all",
            Action::RequestFoldAll,
        ))
        .child(fold_button(
            t,
            "body-unfold-all",
            "Unfold all",
            Action::RequestFoldUnfoldAll,
        ))
        .child(fold_button(
            t,
            "body-fold-edit",
            "Edit",
            Action::ToggleBodyFold,
        ))
}

fn fold_button(t: &Theme, key: &'static str, label: &'static str, action: Action) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(size::ICON_BUTTON)
        .px(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(text(label).font(t.fonts.small).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}

fn graphql_editor(
    s: &State,
    field: GraphqlField,
    edit: &TextEdit,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
    highlighted_json: Option<&str>,
) -> El {
    let t = &s.theme;
    let spans = highlighted_json.map(|source| request_text_spans(s, source, "application/json"));
    col()
        .key(format!("{}-container", field.key))
        .min_w(0.0)
        .gap(t.spacing.x_small)
        .child(text(field.label).font(t.fonts.small).color(t.text_muted))
        .child(
            row()
                .key(field.key)
                .w_full()
                .min_w(0.0)
                .px(t.spacing.small)
                .py(t.spacing.x_small)
                .radius(t.radii.small)
                .fill(t.surface)
                .border(t.metrics.hairline_border_width, t.border)
                .focus_within_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(rune::auto_grow(
                    text_input(edit, t.fonts.mono)
                        .key(format!("{}-input", field.key))
                        .color(t.text)
                        .caret(t.text, t.selection)
                        .grow(1.0)
                        .min_w(0.0)
                        .spans(spans.unwrap_or_default())
                        .placeholder(field.label, t.text_faint)
                        .on_edit(edited(accessor))
                        .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                            text_nav::handle(accessor(s), ev) || commands::dispatch(s, ev, tx)
                        }),
                    size::GRAPHQL_MIN_ROWS,
                    size::GRAPHQL_MAX_ROWS,
                )),
        )
}

/// How tall one GraphQL editor is: at least the minimum rows, growing with the longer text.
fn graphql_editor_height(s: &State) -> f32 {
    let rows = line_count(&s.draft.body.graphql_query.text)
        .max(line_count(&s.draft.body.graphql_variables.text))
        .clamp(size::GRAPHQL_MIN_ROWS, size::GRAPHQL_MAX_ROWS);
    s.theme.spacing.medium * 2.0 + rows as f32 * size::RAW_BODY_LINE_HEIGHT
}

#[cfg(test)]
thread_local! {
    /// Height is computed once per frame; tests count the body scans that prove it.
    static ROW_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn line_count(text: &str) -> usize {
    #[cfg(test)]
    ROW_SCANS.with(|scans| scans.set(scans.get() + 1));
    text.lines().count()
}

/// Whether the body pane leaves each GraphQL editor room to sit side by side.
fn graphql_side_by_side(t: &Theme, pane_width: f32) -> bool {
    pane_width - 2.0 * t.spacing.large >= size::GRAPHQL_SIDE_BY_SIDE_WIDTH
}

fn select_button(t: &Theme, key: impl Into<String>, value: &str, action: Action) -> El {
    row()
        .key(key)
        .role("button")
        .label(value.to_owned())
        .h(size::INPUT_HEIGHT)
        .px(t.spacing.small)
        .gap(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(t.metrics.hairline_border_width, t.border)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(value.to_owned())
                .font(t.fonts.mono)
                .color(t.text)
                .grow(1.0),
        )
        .child(text("⌄").font(t.fonts.small_medium).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}

fn request_body_spans(s: &State) -> Vec<Span> {
    let mut spans = request_text_spans(s, &s.draft.body.raw.text, &s.draft.body.content_type.text);
    spans.extend(request_match_spans(s));
    spans
}

/// The find hits painted over the syntax spans, the selected one in the accent.
fn request_match_spans(s: &State) -> Vec<Span> {
    let showing = s.find.open
        && s.find.source == FindSource::Request
        && s.find.results_query.as_deref() == Some(s.find.query.text.as_str());
    if !showing {
        return Vec::new();
    }
    let t = &s.theme;
    s.find
        .request_hits
        .iter()
        .enumerate()
        .map(|(index, range)| {
            let selected = index == s.find.selected;
            Span {
                start: range.start as u32,
                end: range.end as u32,
                color: Some(if selected { t.on_accent } else { t.text }),
                bg: Some(if selected {
                    t.accent.alpha(alpha::MATCH)
                } else {
                    t.selection
                }),
                bg_pad: t.metrics.hairline_border_width,
                ..Default::default()
            }
        })
        .collect()
}

fn request_text_spans(s: &State, source: &str, content_type: &str) -> Vec<Span> {
    let revision = s.revision;
    let theme = &s.theme;
    s.body_spans.borrow_mut().get(revision, content_type, || {
        body_spans(theme, source, content_type)
    })
}

#[cfg(test)]
thread_local! {
    /// Tokenizer runs per body revision; tests count it to prove frames reuse the cache.
    static TOKENIZER_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The highlighted spans of a body: empty past the size cap or for a type we don't highlight.
fn body_spans(theme: &Theme, source: &str, content_type: &str) -> Vec<Span> {
    #[cfg(test)]
    TOKENIZER_CALLS.with(|calls| calls.set(calls.get() + 1));
    if source.len() > size::MAX_BODY_FORMAT_BYTES {
        return Vec::new();
    }
    let content_type = content_type.to_ascii_lowercase();
    let kind = if content_type.contains("json") {
        apix_format::Kind::Json
    } else if content_type.contains("html") {
        apix_format::Kind::Html
    } else if content_type.contains("xml") {
        apix_format::Kind::Xml
    } else {
        return Vec::new();
    };
    let document = apix_format::Document::from_text(kind, source);
    let mut spans = Vec::new();
    let mut offset = 0;
    for line in 0..document.line_count() {
        for token in document.spans(line) {
            spans.push(Span {
                start: (offset + token.range.start) as u32,
                end: (offset + token.range.end) as u32,
                color: Some(theme.token_color(token.token)),
                ..Default::default()
            });
        }
        offset += document.line(line).len() + 1;
    }
    spans
}

/// The text/file choice of one multipart row. Rune's SegmentedControl hard-codes its segment
/// keys, so two rows would share keys; these keyed chips keep each row addressable.
fn part_kind(t: &Theme, index: usize, file: bool) -> El {
    let option = |key: String, label: &'static str, active: bool, file: bool| {
        row()
            .key(key)
            .role("radio")
            .label(label)
            .h(size::INPUT_HEIGHT)
            .px(t.spacing.small)
            .center()
            .radius(t.radii.small)
            .border(
                t.metrics.hairline_border_width,
                if active { t.accent } else { t.border },
            )
            .fill(if active {
                t.selection
            } else {
                t.bg.alpha(alpha::TRANSPARENT)
            })
            .hover(t.hover)
            .focusable(true)
            .focus_ring(
                t.metrics.focus_ring_width,
                t.metrics.focus_ring_gap,
                t.focus_ring,
            )
            .child(text(label).font(t.fonts.small_medium).color(if active {
                t.text
            } else {
                t.text_muted
            }))
            .on_press_tx(move |s, tx| effects::dispatch(s, Action::SetPartFile { index, file }, tx))
    };
    row().gap(t.spacing.x_small).children([
        option(format!("part-kind-text-{index}"), "Text", !file, false),
        option(format!("part-kind-file-{index}"), "File", file, true),
    ])
}

/// The file part shows its chosen file's name, not the whole path.
fn part_file_name(value: &TextEdit) -> String {
    std::path::Path::new(&value.text)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| "Choose file…".into())
}

fn field_row(
    t: &Theme,
    keys: (String, String, String, String),
    name: &TextEdit,
    value: &TextEdit,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut Field + Copy + 'static,
    remove: Action,
) -> El {
    let (row_key, name_key, value_key, remove_key) = keys;
    row()
        .key(row_key)
        .w_full()
        .h(size::ROW_HEIGHT)
        .gap(t.spacing.x_small)
        .center_y()
        .child(
            field_input(
                t,
                name_key,
                name,
                "Name",
                t.fonts.mono,
                move |s: &mut State| &mut accessor(s).name,
            )
            .w(size::FIELD_NAME_WIDTH)
            .shrink(),
        )
        .child(
            field_input(
                t,
                value_key,
                value,
                "Value",
                t.fonts.mono,
                move |s: &mut State| &mut accessor(s).value,
            )
            .grow(1.0),
        )
        .child(button(t, remove_key, "Remove row", "×", remove))
}

fn add_row(t: &Theme, key: &'static str, label: &'static str, action: Action) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(size::INPUT_HEIGHT)
        .px(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(format!("+ {label}"))
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Instant;

    use super::*;

    fn raw_state(body: &str, content_type: &str) -> State {
        let mut s = State {
            request_tab: Tab::Body,
            ..State::default()
        };
        s.draft.body.mode = BodyMode::Raw;
        s.draft.body.raw = TextEdit::new(body);
        s.draft.body.content_type = TextEdit::new(content_type);
        s
    }

    fn one_megabyte_of_json() -> String {
        let mut json = String::from("[");
        let mut id = 0u64;
        // Stay under the 1 MiB highlight cap: the editor drops spans past it.
        while json.len() < 1024 * 1024 - 1024 {
            if id > 0 {
                json.push(',');
            }
            json.push_str(&format!(
                r#"{{"id":{id},"name":"user {id}","active":{},"tags":["a","b"]}}"#,
                id.is_multiple_of(2)
            ));
            id += 1;
        }
        json.push(']');
        json
    }

    #[test]
    fn a_dragged_pane_uses_the_window_not_the_stored_ceiling() {
        let mut s = raw_state("one\ntwo", "application/json");
        s.request_editor_height = Some(crate::theme::request_editor::MAX_HEIGHT);
        let available = 1200.0
            - crate::theme::request_editor::TAB_STRIP_HEIGHT
            - crate::theme::layout::TITLEBAR
            - crate::theme::request_editor::HAIRLINE_HEIGHT
            - crate::theme::request_editor::RESIZE_GRIP_HEIGHT
            - crate::theme::response::MIN_HEIGHT;
        let tall = height(&s, 1200.0, 1200.0);
        assert!(tall > 520.0, "the old fixed cap no longer limits: {tall}");
        assert!((tall - available).abs() < 0.5, "{tall} vs {available}");

        let short = height(&s, 560.0, 1200.0);
        assert!(
            short >= crate::theme::request_editor::MIN_HEIGHT,
            "the pane keeps its minimum: {short}"
        );
    }

    #[test]
    fn the_body_height_scans_the_body_once_per_frame() {
        let s = raw_state("one\ntwo\nthree", "application/json");
        ROW_SCANS.with(|scans| scans.set(0));
        let pane_height = height(&s, 900.0, 1200.0);
        let _ = view(&s, pane_height, 1200.0);
        assert_eq!(
            ROW_SCANS.with(Cell::get),
            1,
            "the pane and the grip share one height"
        );
    }

    #[test]
    fn the_graphql_height_scans_each_editor_once_per_frame() {
        let mut s = raw_state("", "application/json");
        s.draft.body.mode = BodyMode::Graphql;
        s.draft.body.graphql_query = TextEdit::new("query { id }\n");
        s.draft.body.graphql_variables = TextEdit::new("{}");
        ROW_SCANS.with(|scans| scans.set(0));
        let pane_height = height(&s, 900.0, 1200.0);
        let _ = view(&s, pane_height, 1200.0);
        assert_eq!(ROW_SCANS.with(Cell::get), 2);
    }

    #[test]
    fn request_find_matches_paint_over_the_body_spans() {
        let mut s = raw_state("Ada x Ada", "application/json");
        s.find.open = true;
        s.find.source = FindSource::Request;
        s.find.query = TextEdit::new("Ada");
        s.find.results_query = Some("Ada".into());
        s.find.request_hits = std::sync::Arc::new(vec![0..3, 6..9]);
        s.find.selected = 1;

        let matches: Vec<Span> = request_body_spans(&s)
            .into_iter()
            .filter(|span| span.bg.is_some())
            .collect();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].bg, Some(s.theme.selection));
        assert_eq!(matches[1].bg, Some(s.theme.accent.alpha(alpha::MATCH)));
        assert_eq!((matches[1].start, matches[1].end), (6, 9));

        s.find.source = FindSource::Response;
        assert!(
            request_body_spans(&s).iter().all(|span| span.bg.is_none()),
            "response hits never paint on the request"
        );
    }

    #[test]
    fn cached_body_spans_match_a_fresh_tokenization_after_edits_and_type_changes() {
        let mut s = raw_state(r#"{"a":[1,2],"b":"x"}"#, "application/json");
        s.touch();
        let fresh = |s: &State, content_type: &str| {
            body_spans(&s.theme, &s.draft.body.raw.text, content_type)
        };
        assert_eq!(request_body_spans(&s), fresh(&s, "application/json"));

        s.draft.body.raw = TextEdit::new(r#"{"a":[1,2,3],"b":"xy","c":null}"#);
        s.touch();
        assert_eq!(request_body_spans(&s), fresh(&s, "application/json"));

        // The content type is part of the cache key, so a change invalidates without a revision.
        s.draft.body.content_type = TextEdit::new("text/html");
        assert_eq!(request_body_spans(&s), fresh(&s, "text/html"));
        assert_eq!(
            request_body_spans(&s),
            fresh(&s, "text/html"),
            "a second call reuses the same spans"
        );
    }

    #[test]
    fn delivering_a_pretty_printed_body_invalidates_cached_spans() {
        let mut s = raw_state(r#"{"a":1,"b":[2,3]}"#, "application/json");
        let _ = request_body_spans(&s);
        let stale = s.body_spans.borrow().cached_revision();

        s.open = Some(crate::sidebar::OpenRequest {
            collection: "Scratch".into(),
            rel: "items.toml".into(),
            saved: apix_core::Request::default(),
        });
        s.open_generation = 1;
        let baseline_body = s.draft.body.clone();
        let mut draft = crate::request_editor::Draft::default();
        draft.body.mode = BodyMode::Raw;
        draft.body.content_type = TextEdit::new("application/json");
        draft.body.raw = TextEdit::new("{\n  \"a\": 1,\n  \"b\": [\n    2,\n    3\n  ]\n}");
        let loaded = crate::sidebar::LoadedRequest {
            generation: 1,
            draft,
            baseline_body,
            environments: crate::environment::EnvironmentSet::default(),
            environment_path: None,
            history: crate::history::History::default(),
        };

        assert!(crate::state::deliver_request_loaded(&mut s, loaded));
        assert_ne!(
            s.revision,
            stale.expect("the first tokenization cached its revision"),
            "the replaced body must not reuse the old spans"
        );
        assert_eq!(
            request_body_spans(&s),
            body_spans(&s.theme, &s.draft.body.raw.text, "application/json"),
            "what is painted matches a fresh tokenization of the delivered text"
        );
    }

    /// Run with `cargo test -p apix --release --bin apix -- --ignored --nocapture`.
    #[test]
    #[ignore = "perf: run with `cargo test -p apix --release --bin apix -- --ignored --nocapture`"]
    fn one_megabyte_body_tokenizes_once_per_revision() {
        let s = raw_state(&one_megabyte_of_json(), "application/json");
        TOKENIZER_CALLS.with(|calls| calls.set(0));
        let started = Instant::now();
        for _ in 0..100 {
            assert!(!request_body_spans(&s).is_empty());
        }
        let per_call = started.elapsed() / 100;
        println!("cached 1 MB JSON body: {per_call:?} per call");
        assert_eq!(
            TOKENIZER_CALLS.with(Cell::get),
            1,
            "one tokenization per revision"
        );
    }
}
