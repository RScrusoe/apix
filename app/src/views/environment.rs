//! Environment editor: named variable sets and their values. The active set is expanded into
//! requests when they are sent; placeholders with no value are reported in a notice.

use rune::{El, KeyEvent, Tx, col, el, row, text, text_input};

use crate::commands;
use crate::effects;
use crate::state::{Action, State};
use crate::text_nav;
use crate::theme::environment as size;

use super::{dismiss, hairline, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let environments = s
        .environments
        .environments
        .iter()
        .map(|environment| {
            let name = environment.name.clone();
            let active = s.environments.active.as_deref() == Some(environment.name.as_str());
            row()
                .key(format!("environment-row-{}", environment.name))
                .role("radio")
                .label(environment.name.clone())
                .h(size::ROW_HEIGHT)
                .px(t.spacing.small)
                .gap(t.spacing.small)
                .center_y()
                .radius(t.radii.small)
                .border(1.0, if active { t.accent } else { t.border })
                .fill(if active { t.selection } else { t.bg.alpha(0.0) })
                .hover(t.hover)
                .focusable(true)
                .focus_ring(2.0, 0.0, t.focus_ring)
                .child(
                    text(environment.name.clone())
                        .font(t.fonts.ui_medium)
                        .color(if active { t.text } else { t.text_muted }),
                )
                .child(el().grow(1.0))
                .child(
                    text(format!("{}", environment.variables.len()))
                        .font(t.fonts.numeric)
                        .color(t.text_faint),
                )
                .on_press_tx(move |s, tx| {
                    effects::dispatch(s, Action::EnvironmentSelect(name.clone()), tx)
                })
        })
        .collect::<Vec<_>>();

    let name_input = row()
        .h(size::INPUT_HEIGHT)
        .px(t.spacing.small)
        .grow(1.0)
        .center_y()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(1.0, t.border)
        .focus_within_ring(2.0, 0.0, t.focus_ring)
        .child(
            text_input(&s.environment_name, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key("environment-name-input")
                .label("Environment or variable name")
                .single_line()
                .grow(1.0)
                .placeholder("Environment or variable name", t.text_faint)
                .on_edit(|s: &mut State| &mut s.environment_name)
                .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    text_nav::handle(&mut s.environment_name, ev) || commands::dispatch(s, ev, tx)
                }),
        );

    let mut body = col()
        .gap(t.spacing.medium)
        .px(t.spacing.large)
        .py(t.spacing.medium)
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(text("Environments").font(t.fonts.title).color(t.text))
        .child(
            col()
                .key("environment-list")
                .gap(t.spacing.x_small)
                .children(if environments.is_empty() {
                    vec![
                        text("No environments yet")
                            .key("environment-empty")
                            .font(t.fonts.small)
                            .color(t.text_faint),
                    ]
                } else {
                    environments
                }),
        )
        .child(
            row()
                .gap(t.spacing.x_small)
                .center_y()
                .child(name_input)
                .child(small_button(
                    "environment-add",
                    "Add environment",
                    "+",
                    t,
                    Action::EnvironmentAdd,
                ))
                .child(small_button(
                    "environment-rename",
                    "Rename active environment",
                    "R",
                    t,
                    Action::EnvironmentNameCommit,
                ))
                .child(small_button(
                    "environment-remove",
                    "Remove active environment",
                    "×",
                    t,
                    Action::EnvironmentRemove,
                )),
        );

    let variables = s
        .environment_rows
        .iter()
        .enumerate()
        .map(|(i, row_edit)| {
            row()
                .key(format!("env-var-row-{i}"))
                .w_full()
                .h(size::VARIABLE_ROW_HEIGHT)
                .gap(t.spacing.x_small)
                .center_y()
                .child(variable_input(
                    t,
                    format!("env-var-name-{i}"),
                    &row_edit.name,
                    "Name",
                    move |s: &mut State| &mut s.environment_rows[i].name,
                ))
                .child(variable_input(
                    t,
                    format!("env-var-value-{i}"),
                    &row_edit.value,
                    "Value",
                    move |s: &mut State| &mut s.environment_rows[i].value,
                ))
                .child(small_button(
                    format!("remove-env-var-{i}"),
                    "Remove variable",
                    "×",
                    t,
                    Action::RemoveEnvironmentVariable(i),
                ))
        })
        .collect::<Vec<_>>();

    body = body
        .child(hairline(t))
        .child(
            text("Variables")
                .font(t.fonts.small_medium)
                .color(t.text_muted),
        )
        .child(
            col()
                .key("environment-variables")
                .gap(t.spacing.x_small)
                .children(if variables.is_empty() {
                    vec![
                        text("Select or create an environment to add variables")
                            .key("environment-variables-empty")
                            .font(t.fonts.small)
                            .color(t.text_faint),
                    ]
                } else {
                    variables
                }),
        )
        .child(small_button(
            "add-env-var",
            "Add variable",
            "+ Add variable",
            t,
            Action::AddEnvironmentVariable,
        ));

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
        .child(body)
        .child(hairline(t))
        .child(
            row()
                .px(t.spacing.large)
                .h(52.0)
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

fn variable_input(
    t: &crate::theme::Theme,
    key: impl Into<String>,
    edit: &rune::TextEdit,
    placeholder: &'static str,
    accessor: impl for<'a> Fn(&'a mut State) -> &'a mut rune::TextEdit + Copy + 'static,
) -> El {
    row()
        .h(size::VARIABLE_INPUT_HEIGHT)
        .px(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(1.0, t.border)
        .focus_within_ring(2.0, 0.0, t.focus_ring)
        .child(
            text_input(edit, t.fonts.mono)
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

fn small_button(
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static str,
    t: &crate::theme::Theme,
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
        .border(1.0, t.border)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(text(glyph).font(t.fonts.small_medium).color(t.text))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}
