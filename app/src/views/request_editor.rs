//! Request editor: tabs for headers, auth and body. Every field is a real text input and the
//! draft is the source of truth for both sending and autosave.

use rune::{El, KeyEvent, Span, TextEdit, TextStyle, Tx, col, el, row, text, text_input};
use rune_kit::TextArea;

use crate::commands::{self, CommandId};
use crate::effects;
use crate::request_editor::{AuthKind, BodyMode, Field, Tab};
use crate::state::{Action, State};
use crate::text_nav;
use crate::theme::{Theme, request_editor as size};

use super::hairline;

pub fn view(s: &State, window_height: f32) -> El {
    let t = &s.theme;
    // Never let the editor squeeze the response pane away: at the minimum window height the
    // saved height would otherwise leave nothing below the divider.
    let response_reserve = 160.0;
    let height = s.request_editor_height.min(
        (window_height - 60.0 - 1.0 - size::TAB_STRIP_HEIGHT - 6.0 - response_reserve).max(160.0),
    );
    col()
        .key("request-editor")
        .h(height)
        .shrink()
        .w_full()
        .min_h(0.0)
        .child(tabs(s))
        .child(hairline(t))
        .child(match s.request_tab {
            Tab::Params => params(s),
            Tab::Headers => headers(s),
            Tab::Auth => auth(s),
            Tab::Body => body(s),
        })
}

fn tabs(s: &State) -> El {
    let t = &s.theme;
    let tab = |key: &'static str, label: &'static str, which: Tab| {
        let active = s.request_tab == which;
        row()
            .key(key)
            .role("tab")
            .label(label)
            .h(size::TAB_HEIGHT)
            .px(t.spacing.medium)
            .center()
            .radius(t.radii.small)
            .hover(t.hover)
            .focusable(true)
            .focus_ring(
                t.metrics.focus_ring_width,
                t.metrics.focus_ring_gap,
                t.focus_ring,
            )
            .child(text(label).font(t.fonts.ui_medium).color(if active {
                t.text
            } else {
                t.text_muted
            }))
            .on_press_tx(move |s, tx| effects::dispatch(s, Action::SelectRequestTab(which), tx))
    };
    row()
        .key("request-tabs")
        .w_full()
        .h(size::TAB_BAR_HEIGHT)
        .gap(t.spacing.x_small)
        .px(t.spacing.medium)
        .center_y()
        .child(tab("req-tab-headers", "Headers", Tab::Headers))
        .child(tab("req-tab-params", "Params", Tab::Params))
        .child(tab("req-tab-auth", "Auth", Tab::Auth))
        .child(tab("req-tab-body", "Body", Tab::Body))
        .child(el().grow(1.0))
        .child(environment_chip(s))
        .child(
            text("Request")
                .key("request-editor-label")
                .font(t.fonts.small)
                .color(t.text_faint),
        )
}

fn environment_chip(s: &State) -> El {
    let t = &s.theme;
    let label = s.environments.active.as_deref().unwrap_or("No environment");
    row()
        .key("environment-chip")
        .role("button")
        .label("Environments")
        .h(24.0)
        .px(t.spacing.small)
        .gap(t.spacing.x_small)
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
            text(format!("Env: {label}"))
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .on_press_tx(|s, tx| effects::dispatch(s, Action::Run(CommandId::Environments), tx))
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
            .child(toggle(
                t,
                format!("path-param-enabled-{i}"),
                param.enabled,
                move |s, tx| effects::dispatch(s, Action::TogglePathParam(i), tx),
            ))
            .child(
                text(param.name.text.clone())
                    .font(t.fonts.mono)
                    .color(t.text_muted)
                    .w(size::FIELD_NAME_WIDTH),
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
            .child(button(
                t,
                format!("remove-path-param-{i}"),
                "Remove path parameter",
                "×",
                Action::RemovePathParam(i),
            ))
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
            .child(button(
                t,
                format!("remove-param-{i}"),
                "Remove parameter",
                "×",
                Action::RemoveParam(i),
            ))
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
                .placeholder(placeholder, t.text_faint)
                .on_edit(accessor)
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
            let mut row = row()
                .key(format!("header-row-{i}"))
                .w_full()
                .h(size::ROW_HEIGHT)
                .gap(t.spacing.x_small)
                .center_y()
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
                )
                .child(
                    field_input(
                        t,
                        format!("header-value-{i}"),
                        &header.value,
                        "Value",
                        t.fonts.mono,
                        move |s: &mut State| &mut s.draft.headers[i].value,
                    )
                    .grow(1.0),
                );
            if header.name.text.eq_ignore_ascii_case("content-type") {
                row = row.child(button(
                    t,
                    format!("header-content-type-suggest-{i}"),
                    "Suggest Content-Type",
                    "⌄",
                    Action::ContentTypeHeaderMenu(if s.content_type_header_menu == Some(i) {
                        None
                    } else {
                        Some(i)
                    }),
                ));
            }
            row.child(button(
                t,
                format!("remove-header-{i}"),
                "Remove header",
                "×",
                Action::RemoveHeader(i),
            ))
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
    let kind = |which: AuthKind| {
        let active = s.draft.auth.kind == which;
        row()
            .key(format!("auth-kind-{which:?}"))
            .role("radio")
            .label(which.label())
            .h(size::INPUT_HEIGHT)
            .px(t.spacing.small)
            .center()
            .radius(t.radii.small)
            .border(
                t.metrics.hairline_border_width,
                if active { t.accent } else { t.border },
            )
            .fill(if active { t.selection } else { t.bg.alpha(0.0) })
            .hover(t.hover)
            .focusable(true)
            .focus_ring(
                t.metrics.focus_ring_width,
                t.metrics.focus_ring_gap,
                t.focus_ring,
            )
            .child(
                text(which.label())
                    .font(t.fonts.small_medium)
                    .color(if active { t.text } else { t.text_muted }),
            )
            .on_press_tx(move |s, tx| effects::dispatch(s, Action::SetAuthKind(which), tx))
    };
    let draft = &s.draft.auth;
    let mut rows = vec![
        row()
            .key("auth-kinds")
            .w_full()
            .gap(t.spacing.x_small)
            .children(AuthKind::ALL.into_iter().map(kind).collect::<Vec<_>>()),
    ];

    match draft.kind {
        AuthKind::None => rows.push(
            text("No credentials are sent with this request")
                .key("auth-none")
                .font(t.fonts.small)
                .color(t.text_faint),
        ),
        AuthKind::Bearer => rows.push(labeled(
            t,
            "Token",
            "auth-token",
            &draft.token,
            t.fonts.mono,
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
            rows.push(labeled(
                t,
                "Password",
                "auth-password",
                &draft.password,
                t.fonts.mono,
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
            rows.push(labeled(
                t,
                "Secret",
                "auth-jwt-secret",
                &draft.jwt_secret,
                t.fonts.mono,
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
            rows.push(labeled(
                t,
                "Password",
                "auth-digest-password",
                &draft.password,
                t.fonts.mono,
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
            rows.push(labeled(
                t,
                "Value",
                "auth-value",
                &draft.value,
                t.fonts.mono,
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

fn body(s: &State) -> El {
    let t = &s.theme;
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
        toolbar = toolbar.child(
            select_button(
                t,
                "body-content-type-select",
                &s.draft.body.content_type.text,
                Action::ContentTypeMenu(!s.content_type_menu),
            )
            .w(size::CONTENT_TYPE_SELECT_WIDTH)
            .shrink(),
        );
    }
    let mut rows = vec![toolbar];

    match s.draft.body.mode {
        BodyMode::None => rows.push(
            text("This request has no body")
                .key("body-none")
                .font(t.fonts.small)
                .color(t.text_faint),
        ),
        BodyMode::Raw => {
            let field_height = (s.request_editor_height
                - size::TAB_BAR_HEIGHT
                - size::INPUT_HEIGHT
                - t.spacing.medium * 3.0)
                .max(size::RAW_BODY_HEIGHT);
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
                        TextArea::new(&s.draft.body.raw)
                            .label("Request body")
                            .width(None)
                            .rows(
                                ((field_height - t.spacing.medium * 2.0)
                                    / size::RAW_BODY_LINE_HEIGHT)
                                    .max(3.0) as usize,
                            )
                            .max_height(field_height)
                            .spans(request_body_spans(s))
                            .placeholder("Request body")
                            .on_edit(|s: &mut State| &mut s.draft.body.raw)
                            .on_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                                text_nav::handle(&mut s.draft.body.raw, ev)
                                    || commands::dispatch(s, ev, tx)
                            })
                            .build(&s.kit),
                    ),
            );
        }
        BodyMode::Graphql => {
            rows.push(graphql_editor(
                s,
                GraphqlField {
                    label: "GraphQL query",
                    key: "graphql-query-field",
                },
                &s.draft.body.graphql_query,
                size::GRAPHQL_QUERY_HEIGHT,
                |s: &mut State| &mut s.draft.body.graphql_query,
                None,
            ));
            rows.push(graphql_editor(
                s,
                GraphqlField {
                    label: "Variables (JSON)",
                    key: "graphql-variables-field",
                },
                &s.draft.body.graphql_variables,
                size::GRAPHQL_VARIABLES_HEIGHT,
                |s: &mut State| &mut s.draft.body.graphql_variables,
                Some(&s.draft.body.graphql_variables.text),
            ));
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
                        .child(
                            field_input(
                                t,
                                format!("part-value-{i}"),
                                &part.value,
                                if part.file { "Choose file" } else { "Value" },
                                t.fonts.mono,
                                move |s: &mut State| &mut s.draft.body.parts[i].value,
                            )
                            .grow(1.0),
                        )
                        .child(button(
                            t,
                            format!("part-file-{i}"),
                            "Toggle file part",
                            "F",
                            Action::TogglePartFile(i),
                        ))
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

fn graphql_editor(
    s: &State,
    field: GraphqlField,
    edit: &TextEdit,
    height: f32,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
    highlighted_json: Option<&str>,
) -> El {
    let t = &s.theme;
    let spans = highlighted_json.map(|source| request_text_spans(s, source, "application/json"));
    col()
        .key(format!("{}-container", field.key))
        .w_full()
        .gap(t.spacing.x_small)
        .child(text(field.label).font(t.fonts.small).color(t.text_muted))
        .child(
            row()
                .key(field.key)
                .w_full()
                .h(height)
                .radius(t.radii.small)
                .fill(t.surface)
                .border(t.metrics.hairline_border_width, t.border)
                .focus_within_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(
                    TextArea::new(edit)
                        .width(None)
                        .rows(1)
                        .max_height(height)
                        .spans(spans.unwrap_or_default())
                        .placeholder(field.label)
                        .on_edit(accessor)
                        .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                            text_nav::handle(accessor(s), ev) || commands::dispatch(s, ev, tx)
                        })
                        .build(&s.kit),
                ),
        )
}

fn select_button(t: &Theme, key: &'static str, value: &str, action: Action) -> El {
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
    request_text_spans(s, &s.draft.body.raw.text, &s.draft.body.content_type.text)
}

fn request_text_spans(s: &State, source: &str, content_type: &str) -> Vec<Span> {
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
                color: Some(s.theme.token_color(token.token)),
                ..Default::default()
            });
        }
        offset += document.line(line).len() + 1;
    }
    spans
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
        .child(
            text(format!("+ {label}"))
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}
