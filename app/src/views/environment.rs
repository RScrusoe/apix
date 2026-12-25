//! Environment editor: named variable sets and their values. The active set is expanded into
//! requests when they are sent; placeholders with no value are reported in a notice.

use std::borrow::Cow;

use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Cell, Menu, MenuItem, Table, TableColumn, TableStyle};

use crate::commands::{self, CommandId};
use crate::effects;
use crate::state::{Action, State};
use crate::text_nav;
use crate::theme::{Theme, alpha, environment as size};

use super::{dismiss, hairline, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let panel = col()
        .key("environment-editor")
        .role("dialog")
        .label("Environments")
        .w(size::WIDTH)
        .max_h(size::MAX_HEIGHT.min(max_height))
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(
            row()
                .h(size::HEADER_HEIGHT)
                .px(t.spacing.large)
                .center_y()
                .child(text("Environments").font(t.fonts.title).color(t.text)),
        )
        .child(hairline(t))
        .child(
            row()
                .key("environment-panes")
                .w_full()
                .h(size::PANES_HEIGHT)
                .min_h(0.0)
                .shrink()
                .child(list_pane(s))
                .child(
                    el().w(t.metrics.hairline_border_width)
                        .h_full()
                        .fill(t.border)
                        .a11y_hidden(),
                )
                .child(variables_pane(s)),
        )
        .child(hairline(t))
        .child(
            row()
                .px(t.spacing.large)
                .h(size::FOOTER_HEIGHT)
                .center_y()
                .child(el().grow(1.0))
                .child(small_button(
                    "environment-done",
                    "Done",
                    "Done",
                    t,
                    Action::EnvironmentMenu(false),
                )),
        );
    overlay(t, "environment", panel, max_height)
}

/// The environment dropdown under the request tabs: every environment, "No environment",
/// a divider, then the dialog's command. Anchored to the Select trigger in the tab row.
pub fn menu_layer(s: &State, layers: &mut Vec<El>) {
    if !s.environment_menu {
        return;
    }
    let mut menu = Menu::new("environment-select")
        .open(true)
        .on_close(|s: &mut State| s.environment_menu = false)
        .group_label("Environments");
    for environment in &s.environments.environments {
        let name = environment.name.clone();
        menu = menu.item(
            MenuItem::new(name.clone())
                .checked(s.environments.active.as_deref() == Some(name.as_str()))
                .on_select_tx(move |s: &mut State, tx| {
                    effects::dispatch(s, Action::EnvironmentSelect(name.clone()), tx)
                }),
        );
    }
    menu = menu
        .item(
            MenuItem::new("No environment")
                .checked(s.environments.active.is_none())
                .on_select_tx(|s: &mut State, tx| {
                    effects::dispatch(s, Action::EnvironmentClear, tx)
                }),
        )
        .separator()
        .item(
            MenuItem::new("Edit environments…")
                .shortcut(
                    commands::chord_labels(CommandId::Environments)
                        .into_iter()
                        .next()
                        .unwrap_or_default(),
                )
                .on_select_tx(|s: &mut State, tx| {
                    effects::dispatch(s, Action::Run(CommandId::Environments), tx)
                }),
        );
    // The returned trigger row is dropped: the Select trigger in the tab row already carries
    // the anchor key this menu resolves.
    menu.build(&s.kit, layers);
}

fn list_pane(s: &State) -> El {
    let t = &s.theme;
    let rows = s
        .environments
        .environments
        .iter()
        .map(|environment| {
            if s.environment_rename.as_deref() == Some(environment.name.as_str()) {
                return rename_input(s, &environment.name);
            }
            let name = environment.name.clone();
            let active = s.environments.active.as_deref() == Some(name.as_str());
            row()
                .key(format!("environment-row-{name}"))
                .role("radio")
                .label(name.clone())
                .focus_selected(active)
                .h(size::ROW_HEIGHT)
                .px(t.spacing.small)
                .gap(t.spacing.small)
                .center_y()
                .radius(t.radii.small)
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
                .child(text(name.clone()).font(t.fonts.ui_medium).color(if active {
                    t.text
                } else {
                    t.text_muted
                }))
                .child(el().grow(1.0))
                .child(
                    text(format!("{}", environment.variables.len()))
                        .font(t.fonts.numeric)
                        .color(t.text_faint),
                )
                .on_press_tx({
                    let name = name.clone();
                    move |s, tx| effects::dispatch(s, Action::EnvironmentSelect(name.clone()), tx)
                })
                .on_double_press_tx(move |s, tx| {
                    effects::dispatch(s, Action::EnvironmentRenameStart(name.clone()), tx)
                })
        })
        .collect::<Vec<_>>();
    col()
        .key("environment-list-pane")
        .w(size::LIST_WIDTH)
        .shrink()
        .h_full()
        .gap(t.spacing.x_small)
        .px(t.spacing.medium)
        .py(t.spacing.medium)
        .child(
            text("Environments")
                .font(t.fonts.small_medium)
                .color(t.text_muted),
        )
        .child(
            col()
                .key("environment-radio-group")
                .role("radiogroup")
                .focus_group()
                .w_full()
                .gap(t.spacing.x_small)
                .children(rows),
        )
        .child(el().grow(1.0))
        .child(
            row()
                .key("environment-add-row")
                .h(size::INPUT_HEIGHT)
                .gap(t.spacing.x_small)
                .center_y()
                .child(
                    row()
                        .h(size::INPUT_HEIGHT)
                        .px(t.spacing.small)
                        .grow(1.0)
                        .min_w(0.0)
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
                            text_input(&s.environment_name, t.fonts.mono)
                                .color(t.text)
                                .caret(t.text, t.selection)
                                .key("environment-name-input")
                                .label("New environment name")
                                .single_line()
                                .grow(1.0)
                                .min_w(0.0)
                                .placeholder("New environment", t.text_faint)
                                .on_edit(|s: &mut State| &mut s.environment_name)
                                .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                                    text_nav::handle(&mut s.environment_name, ev)
                                        || commands::dispatch(s, ev, tx)
                                }),
                        ),
                )
                .child(small_button(
                    "environment-add",
                    "Add environment",
                    "+",
                    t,
                    Action::EnvironmentAdd,
                )),
        )
}

fn rename_input(s: &State, name: &str) -> El {
    let t = &s.theme;
    row()
        .key(format!("environment-rename-row-{name}"))
        .h(size::ROW_HEIGHT)
        .px(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(t.metrics.hairline_border_width, t.accent)
        .focus_within_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text_input(&s.environment_rename_edit, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key("environment-rename-input")
                .label("Rename environment")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|s: &mut State| &mut s.environment_rename_edit)
                .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                    Key::Enter => {
                        effects::dispatch(s, Action::EnvironmentRenameCommit, tx);
                        true
                    }
                    Key::Escape => {
                        effects::dispatch(s, Action::EnvironmentRenameCancel, tx);
                        true
                    }
                    _ => {
                        text_nav::handle(&mut s.environment_rename_edit, ev)
                            || commands::dispatch(s, ev, tx)
                    }
                }),
        )
}

fn variables_pane(s: &State) -> El {
    let t = &s.theme;
    let mut pane = col()
        .key("environment-variables-pane")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .px(t.spacing.medium)
        .py(t.spacing.medium)
        .gap(t.spacing.small);
    let Some(active) = s.environments.active.clone() else {
        return pane.child(
            text("Select or create an environment to edit its variables")
                .key("environment-variables-empty")
                .font(t.fonts.small)
                .color(t.text_faint),
        );
    };
    pane = pane
        .child(
            row()
                .key("environment-variables-header")
                .h(size::ROW_HEIGHT)
                .center_y()
                .gap(t.spacing.small)
                .child(text(active).font(t.fonts.ui_medium).color(t.text))
                .child(el().grow(1.0))
                .child(small_button(
                    "environment-remove",
                    "Delete environment",
                    "Delete environment",
                    t,
                    Action::EnvironmentRemove,
                )),
        )
        .child(variables_table(s))
        .child(small_button(
            "add-env-var",
            "Add variable",
            "+ Add variable",
            t,
            Action::AddEnvironmentVariable,
        ));
    pane
}

fn variables_table(s: &State) -> El {
    Table::new(
        |s: &State| &s.environment_table,
        |s: &mut State| &mut s.environment_table,
        |s: &State| s.environment_rows.len(),
        |_, index| Cow::Owned(format!("env-var-{index}")),
    )
    .column(TableColumn::new("enabled", "").width(size::CHECK_COLUMN))
    .column(TableColumn::new("name", "Key").flex(1.0).min(120.0))
    .column(TableColumn::new("value", "Value").flex(1.4).min(150.0))
    .column(TableColumn::new("secret", "").width(size::CHECK_COLUMN))
    .column(TableColumn::new("remove", "").width(size::CHECK_COLUMN))
    .cell(variable_cell)
    .style(TableStyle {
        cell_pad: s.theme.spacing.small,
        ..TableStyle::from_kit(&s.kit)
    })
    .name("Environment variables")
    .build(s, &s.kit)
    .grow(1.0)
    .min_h(0.0)
}

fn variable_cell(s: &State, index: usize, column: &str) -> Cell {
    let t = &s.theme;
    let Some(edit) = s.environment_rows.get(index) else {
        return Cell::text("");
    };
    let opacity = if edit.enabled {
        1.0
    } else {
        size::DISABLED_OPACITY
    };
    match column {
        "enabled" => Cell::el(
            checkbox(
                t,
                format!("env-var-enabled-{index}"),
                edit.enabled,
                Action::ToggleEnvironmentVariableEnabled(index),
            )
            .opacity(opacity),
        ),
        "name" => Cell::el(
            variable_input(
                t,
                format!("env-var-name-{index}"),
                &edit.name,
                "Key",
                move |s: &mut State| &mut s.environment_rows[index].name,
            )
            .opacity(opacity),
        ),
        "value" => {
            let mut input = text_input(&edit.value, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key(format!("env-var-value-{index}"))
                .label("Value")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .placeholder("Value", t.text_faint)
                .on_edit(move |s: &mut State| &mut s.environment_rows[index].value)
                .on_input_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    text_nav::handle(&mut s.environment_rows[index].value, ev)
                        || commands::dispatch(s, ev, tx)
                });
            if edit.secret {
                input = input.secure().revealed(edit.revealed);
            }
            let mut field = row()
                .h(size::VARIABLE_INPUT_HEIGHT)
                .w_full()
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
                .opacity(opacity)
                .child(input);
            if edit.secret {
                field = field.child(icon_button(
                    t,
                    format!("env-var-reveal-{index}"),
                    if edit.revealed {
                        "Hide value"
                    } else {
                        "Show value"
                    },
                    if edit.revealed {
                        s.kit.glyph.eye_off
                    } else {
                        s.kit.glyph.eye
                    },
                    Action::RevealEnvironmentVariable(index),
                ));
            }
            Cell::el(field)
        }
        "secret" => Cell::el(
            icon_button(
                t,
                format!("env-var-secret-{index}"),
                if edit.secret {
                    "Marked secret"
                } else {
                    "Mark as secret"
                },
                s.kit.glyph.lock,
                Action::ToggleEnvironmentVariableSecret(index),
            )
            .opacity(if edit.secret {
                1.0
            } else {
                size::DISABLED_OPACITY
            }),
        ),
        "remove" => Cell::el(icon_button(
            t,
            format!("remove-env-var-{index}"),
            "Remove variable",
            s.kit.glyph.close,
            Action::RemoveEnvironmentVariable(index),
        )),
        _ => Cell::text(""),
    }
}

fn variable_input(
    t: &Theme,
    key: impl Into<String>,
    edit: &TextEdit,
    placeholder: &'static str,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    row()
        .h(size::VARIABLE_INPUT_HEIGHT)
        .w_full()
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
            text_input(edit, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key(key)
                .label(placeholder)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .placeholder(placeholder, t.text_faint)
                .on_edit(accessor)
                .on_input_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    text_nav::handle(accessor(s), ev) || commands::dispatch(s, ev, tx)
                }),
        )
}

fn checkbox(t: &Theme, key: impl Into<String>, on: bool, action: Action) -> El {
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
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}

fn icon_button(
    t: &Theme,
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static rune::Icon,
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
        .child(icon(glyph, size::ICON).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}

fn small_button(
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static str,
    t: &Theme,
    action: Action,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(size::INPUT_HEIGHT)
        .px(t.spacing.small)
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
        .child(text(glyph).font(t.fonts.small_medium).color(t.text))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}
