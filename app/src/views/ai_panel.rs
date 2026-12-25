//! Right-side AI chat panel: transcript, model picker, status line and composer.

use rune::{
    Cursor, Drag, El, Key, KeyEvent, LiveRegion, Phase, Span, Tx, col, el, icon, rich, row, text,
    text_input,
};

use crate::ai::{AiMessage, AiTool, Role};
use crate::commands;
use crate::effects;
use crate::markdown::{self, Block, Inline, Style};
use crate::redact;
use crate::state::{Action, State};
use crate::theme::{Theme, ai, alpha};

use super::icons;

pub fn view(s: &State, width: f32) -> El {
    let t = &s.theme;
    let content = col()
        .key("ai-content")
        .grow(1.0)
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .fill(t.surface)
        .child(header(s))
        .child(transcript(s))
        .child(composer(s));
    row()
        .key("ai-panel")
        .role("complementary")
        .label("AI panel")
        .h_full()
        .w(width)
        .child(grip(s, width))
        .child(content)
}

/// The draggable leading edge: dragging left widens the panel, like the sidebar's mirror.
fn grip(s: &State, width: f32) -> El {
    let t = &s.theme;
    let step = t.metrics.resize_step;
    let clamped = width.clamp(ai::PANEL_MIN_WIDTH, ai::PANEL_MAX_WIDTH);
    row()
        .key("ai-grip")
        .role("separator")
        .label("Resize AI panel")
        .description("Left and Right resize; Enter or Home resets")
        .a11y_value(format!("{clamped:.0} px"))
        .range_value(
            f64::from(clamped),
            f64::from(ai::PANEL_MIN_WIDTH),
            f64::from(ai::PANEL_MAX_WIDTH),
        )
        .range_step(f64::from(step))
        .w(t.metrics.ai_grip_width)
        .h_full()
        .justify_center()
        .cursor(Cursor::ResizeColumn)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(el().w(1.0).h_full().fill(t.border))
        .on_drag(
            move |s: &mut State, drag: &mut Drag, tx: &mut Tx| match drag.phase {
                // Start from the width on screen, not the saved request, so a drag moves the
                // panel at once even when the window had clamped it narrower.
                Phase::Down => drag.data = width,
                Phase::Move => {
                    tx.instant();
                    effects::dispatch(s, Action::AiWidth(drag.data - drag.dx), tx);
                }
                Phase::Up => {
                    if drag.cancelled() {
                        effects::dispatch(s, Action::AiWidth(drag.data), tx);
                    } else {
                        effects::dispatch(s, Action::AiWidthSettled, tx);
                    }
                }
            },
        )
        .on_step(move |s: &mut State, delta: i32, tx: &mut Tx| {
            // The grip is the panel's leading edge: Left widens it.
            let next = width - delta as f32 * step;
            effects::dispatch(s, Action::AiWidth(next), tx);
            effects::dispatch(s, Action::AiWidthSettled, tx);
        })
        .on_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if !matches!(ev.key, Key::Enter | Key::Home) {
                return false;
            }
            effects::dispatch(s, Action::AiWidthReset, tx);
            true
        })
        .on_double_press_tx(|s, tx| effects::dispatch(s, Action::AiWidthReset, tx))
}

fn header(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("ai-header")
        .w_full()
        .h(ai::HEADER_HEIGHT)
        .px(t.spacing.medium)
        .gap(t.spacing.small)
        .center_y()
        .child(text("AI").font(t.fonts.title).color(t.text))
        .child(
            text(status_label(s))
                .key("ai-status")
                .role("status")
                .live_region(LiveRegion::Polite)
                .font(t.fonts.small)
                .color(if s.ai.error.is_some() {
                    t.error
                } else {
                    t.text_muted
                })
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            row()
                .key("ai-new-chat")
                .role("button")
                .label("New chat")
                .help("New chat (⌥⌘J)")
                .size(ai::HEADER_ACTION, ai::HEADER_ACTION)
                .center()
                .radius(t.radii.medium)
                .hover(t.hover)
                .focusable(true)
                .focus_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(icon(&icons::PLUS, ai::HEADER_ICON).color(t.text_muted))
                .on_press_tx(|s, tx| {
                    effects::dispatch(s, Action::Run(commands::CommandId::AiNewChat), tx)
                }),
        )
        .child(
            row()
                .key("ai-close")
                .role("button")
                .label("Close AI panel")
                .help("Close AI panel (⌘J)")
                .size(ai::HEADER_ACTION, ai::HEADER_ACTION)
                .center()
                .radius(t.radii.medium)
                .hover(t.hover)
                .focusable(true)
                .focus_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(text("×").font(t.fonts.ui).color(t.text_muted))
                .on_press_tx(|s, tx| effects::dispatch(s, Action::AiToggle, tx)),
        )
}

/// Claude's mark, drawn locally as a starburst: the chip names the model, the mark names
/// the assistant.
static CLAUDE: rune::Icon = rune::Icon {
    name: "apix-claude",
    view: 16.0,
    body: r#"<path d="M8 2v12M2 8h12M3.8 3.8l8.4 8.4M12.2 3.8l-8.4 8.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

fn model_chip(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("ai-model-chip")
        .role("button")
        .label("Choose model")
        .help("Choose the Claude model")
        .h(24.0)
        .px(t.spacing.small)
        .center_y()
        .gap(t.spacing.x_small)
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(icon(&CLAUDE, 13.0).color(t.text_muted))
        .child(
            text(s.ai.model_label())
                .font(t.fonts.small_medium)
                .color(t.text),
        )
        .child(text("⌄").font(t.fonts.tag).color(t.text_muted))
        .on_press_tx(|s, tx| effects::dispatch(s, Action::AiModelMenu(!s.ai.model_menu), tx))
}

fn status_label(s: &State) -> String {
    if s.ai.is_thinking() {
        return "Thinking…".into();
    }
    match s.ai.last_turn {
        Some(turn) => format!(
            "{:.1}s · ${:.3}",
            turn.duration_ms as f64 / 1000.0,
            turn.cost_usd
        ),
        None => "Ready".into(),
    }
}

fn transcript(s: &State) -> El {
    let t = &s.theme;
    let secrets = s.environments.secret_values();
    let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let rows: Vec<El> = if s.ai.messages.is_empty() {
        vec![empty_transcript(s)]
    } else {
        s.ai.messages
            .iter()
            .enumerate()
            .map(|(index, message)| message_view(s, index, message, &secret_refs))
            .collect()
    };
    col()
        .key("ai-transcript")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(t.metrics.ai_message_gap)
        .padding(t.spacing.medium)
        .scroll(rune::ScrollSpec { stick_bottom: true })
        .children(rows)
}

/// The first-run state: one sentence and a few prompts that fill the composer, so an empty
/// panel is a starting point rather than a blank.
const STARTERS: [&str; 3] = [
    "Find a request",
    "Send this request",
    "Explain this response",
];

fn empty_transcript(s: &State) -> El {
    let t = &s.theme;
    col()
        .key("ai-empty")
        .w_full()
        .gap(t.spacing.small)
        .child(
            text("Ask about your saved APIs, or ask me to send one.")
                .font(t.fonts.small)
                .color(t.text_faint)
                .wrap(),
        )
        .child(
            row().flex_wrap().gap(t.spacing.x_small).children(
                STARTERS
                    .iter()
                    .enumerate()
                    .map(|(index, label)| starter_chip(s, index, label)),
            ),
        )
}

fn starter_chip(s: &State, index: usize, label: &'static str) -> El {
    let t = &s.theme;
    row()
        .key(format!("ai-starter-{index}"))
        .role("button")
        .label(label)
        .help(format!("Fill the composer: {label}"))
        .h(ai::STARTER_CHIP_HEIGHT)
        .px(t.spacing.small)
        .center()
        .radius(t.radii.pill)
        .fill(t.surface_raised)
        .border(t.metrics.hairline_border_width, t.border)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(text(label).font(t.fonts.small_medium).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::AiFill(label.to_string()), tx))
}

/// Text as it may be painted: credential-shaped values and environment secrets masked.
fn masked(text: &str, secrets: &[&str]) -> String {
    redact::redact_with(text, secrets).into_owned()
}

fn message_view(s: &State, index: usize, message: &AiMessage, secrets: &[&str]) -> El {
    let t = &s.theme;
    let key = format!("ai-message-{index}");
    match message.role {
        Role::User => col()
            .key(key)
            .self_end()
            .max_w(300.0)
            .min_w(0.0)
            .padding(t.spacing.small)
            .radius(t.radii.medium)
            .fill(t.surface_raised)
            .child(
                text(masked(&message.text, secrets))
                    .font(t.fonts.ui)
                    .color(t.text)
                    .w_full()
                    .wrap_anywhere(),
            ),
        Role::Assistant => col()
            .key(key.clone())
            .w_full()
            .gap(t.spacing.x_small)
            .children(markdown_blocks(t, &key, &masked(&message.text, secrets))),
        Role::Notice => text(masked(&message.text, secrets))
            .key(key)
            .w_full()
            .font(t.fonts.small)
            .color(t.text_muted),
        Role::Tool => match &message.tool {
            Some(tool) => tool_card(s, index, tool, secrets),
            None => col().key(key),
        },
    }
}

fn tool_card(s: &State, index: usize, tool: &AiTool, secrets: &[&str]) -> El {
    let t = &s.theme;
    let open = s.ai.tool_open.as_deref() == Some(tool.id.as_str());
    let result_json = tool
        .result
        .as_deref()
        .and_then(|result| serde_json::from_str::<serde_json::Value>(result).ok());

    let mut title = row()
        .key(format!("ai-tool-{index}-title"))
        .w_full()
        .h(ai::TOOL_TITLE_HEIGHT)
        .gap(t.spacing.small)
        .center_y()
        .child(
            text(format!("Tool: {}", tool.name))
                .font(t.fonts.small_medium)
                .color(if tool.is_error { t.error } else { t.accent }),
        );
    if result_json.is_some() {
        title = title.child(
            text(if open { "▾" } else { "▸" })
                .font(t.fonts.small)
                .color(t.text_muted),
        );
    }
    title = title.child(
        text(masked(&tool.summary, secrets))
            .font(t.fonts.small)
            .color(t.text_muted)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );

    let mut card = col()
        .key(format!("ai-tool-{index}"))
        .w_full()
        .gap(t.spacing.x_small)
        .padding(t.spacing.small)
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .border(1.0, if tool.is_error { t.error } else { t.border });

    if result_json.is_some() {
        let id = tool.id.clone();
        let label = format!("Tool: {}", tool.name);
        title = title
            .role("button")
            .label(label)
            .help("Show the raw JSON result")
            .radius(t.radii.small)
            .hover(t.hover)
            .focusable(true)
            .focus_ring(
                t.metrics.focus_ring_width,
                t.metrics.focus_ring_gap,
                t.focus_ring,
            )
            .on_press_tx(move |s, tx| effects::dispatch(s, Action::AiToolToggle(id.clone()), tx));
    }
    card = card.child(title);

    match (&tool.result, &result_json) {
        (None, _) => card.child(text("running…").font(t.fonts.small).color(t.text_faint)),
        (Some(_), Some(value)) if open => {
            let pretty = serde_json::to_string_pretty(&redact::redact_json(value, secrets))
                .unwrap_or_default();
            card.child(
                col()
                    .key(format!("ai-tool-{index}-json"))
                    .w_full()
                    .max_h(ai::TOOL_JSON_MAX_HEIGHT)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        text(pretty)
                            .font(t.fonts.mono)
                            .color(t.text_muted)
                            .w_full()
                            .wrap_anywhere(),
                    ),
            )
        }
        (Some(result), None) => card.child(
            text(preview(t, &masked(result, secrets)))
                .font(t.fonts.mono)
                .color(if tool.is_error { t.error } else { t.text_muted })
                .w_full()
                .wrap_anywhere(),
        ),
        (Some(_), Some(_)) => card,
    }
}

fn preview(t: &Theme, result: &str) -> String {
    let limit = t.metrics.ai_tool_result_preview as usize;
    if result.chars().count() <= limit {
        return result.to_string();
    }
    let mut out: String = result.chars().take(limit).collect();
    out.push('…');
    out
}

fn composer(s: &State) -> El {
    let t = &s.theme;
    let composer = col()
        .key("ai-composer")
        .w_full()
        .gap(t.spacing.x_small)
        .padding(t.spacing.medium)
        .child(col().key("ai-composer-rule").w_full().h(1.0).fill(t.border));
    composer
        .child(
            col()
                .key("ai-input-box")
                .w_full()
                .gap(t.spacing.x_small)
                .padding(t.spacing.small)
                .radius(t.radii.large)
                .fill(t.surface_raised)
                .border(
                    1.0,
                    if s.ai.input.focused {
                        t.focus_ring
                    } else {
                        t.border
                    },
                )
                .child(
                    text_input(&s.ai.input, t.fonts.ui)
                        .color(t.text)
                        .caret(t.text, t.selection)
                        .key("ai-input")
                        .label("Message the AI")
                        .w_full()
                        .max_h(t.metrics.ai_composer_max_height)
                        .placeholder("Ask the AI to find or send a request…", t.text_faint)
                        .on_edit(|s: &mut State| &mut s.ai.input)
                        .on_submit(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::AiSend, tx)
                        })
                        .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                            Key::Enter if !ev.mods.shift => {
                                effects::dispatch(s, Action::AiSend, tx);
                                true
                            }
                            Key::Escape => {
                                effects::dispatch(s, Action::AiCancel, tx);
                                true
                            }
                            _ => commands::dispatch(s, ev, tx),
                        }),
                )
                .child(
                    row()
                        .w_full()
                        .gap(t.spacing.small)
                        .center_y()
                        .child(model_chip(s))
                        .child(row().grow(1.0))
                        .child(send_button(s)),
                ),
        )
        .child(
            text("↵ send · ⇧↵ newline · ⎋ stop")
                .font(t.fonts.small)
                .color(t.text_faint),
        )
}

/// The round action at the composer's trailing edge: send, or stop while a turn runs.
fn send_button(s: &State) -> El {
    let t = &s.theme;
    let thinking = s.ai.is_thinking();
    row()
        .key("ai-send")
        .role("button")
        .label(if thinking {
            "Stop the AI turn"
        } else {
            "Send message"
        })
        .help(if thinking { "Stop (⎋)" } else { "Send (↵)" })
        .size(28.0, 28.0)
        .center()
        .radius(t.radii.large)
        .fill(if thinking { t.surface } else { t.accent })
        .hover(if thinking {
            t.hover
        } else {
            t.accent.alpha(alpha::ACCENT_HOVER)
        })
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(if thinking { "■" } else { "↑" })
                .font(t.fonts.ui_medium)
                .color(if thinking { t.text } else { t.on_accent }),
        )
        .on_press_tx(|s, tx| {
            effects::dispatch(
                s,
                if s.ai.is_thinking() {
                    Action::AiCancel
                } else {
                    Action::AiSend
                },
                tx,
            )
        })
}

// ---- Markdown rendering -------------------------------------------------------------------

fn markdown_blocks(t: &Theme, key: &str, source: &str) -> Vec<El> {
    markdown::parse(source)
        .blocks
        .into_iter()
        .enumerate()
        .map(|(index, block)| markdown_block(t, &format!("{key}-md{index}"), block))
        .collect()
}

fn markdown_block(t: &Theme, key: &str, block: Block) -> El {
    match block {
        Block::Paragraph(inline) => inline_text(t, key, inline).font(t.fonts.ui).color(t.text),
        Block::Heading { level, content } => inline_text(t, key, content)
            .font(if level <= 2 {
                t.fonts.title
            } else {
                t.fonts.ui_medium
            })
            .color(t.text)
            .w_full()
            .wrap_anywhere(),
        Block::Code {
            language,
            text: body,
        } => {
            let mut block = col()
                .key(key)
                .w_full()
                .gap(t.spacing.x_small)
                .padding(t.spacing.small)
                .radius(t.radii.medium)
                .fill(t.surface_raised);
            if !language.is_empty() {
                block = block.child(text(language).font(t.fonts.tag).color(t.text_faint));
            }
            block.child(
                text(body)
                    .font(t.fonts.mono)
                    .color(t.text_muted)
                    .w_full()
                    .wrap_anywhere(),
            )
        }
        Block::List { ordered, items } => col().key(key).w_full().gap(t.spacing.x_small).children(
            items.into_iter().enumerate().map(|(index, item)| {
                row()
                    .w_full()
                    .gap(t.spacing.small)
                    .child(
                        text(if ordered {
                            format!("{}.", index + 1)
                        } else {
                            "•".to_string()
                        })
                        .font(t.fonts.ui)
                        .color(t.text_muted),
                    )
                    .child(
                        inline_text(t, "", item)
                            .font(t.fonts.ui)
                            .color(t.text)
                            .grow(1.0)
                            .min_w(0.0),
                    )
            }),
        ),
        Block::Table { header, rows } => {
            let widths = column_widths(&header, &rows);
            col()
                .key(key)
                .w_full()
                .gap(2.0)
                .padding(t.spacing.small)
                .radius(t.radii.medium)
                .fill(t.surface_raised)
                .child(
                    text(table_row(&header, &widths))
                        .font(t.fonts.mono)
                        .color(t.text)
                        .w_full()
                        .wrap_anywhere(),
                )
                .child(col().w_full().h(1.0).fill(t.border))
                .children(rows.iter().map(|cells| {
                    text(table_row(cells, &widths))
                        .font(t.fonts.mono)
                        .color(t.text_muted)
                        .w_full()
                        .wrap_anywhere()
                }))
        }
        Block::Rule => col().key(key).w_full().h(1.0).fill(t.border),
    }
}

fn inline_text(t: &Theme, key: &str, inline: Inline) -> El {
    if inline.spans.is_empty() {
        return text(inline.text).key(key.to_string());
    }
    let spans = inline
        .spans
        .into_iter()
        .map(|span| {
            let style = Span::new(span.start, span.end);
            match span.style {
                Style::Bold => style.bold(),
                Style::Italic => style.italic(),
                Style::Code => style.mono().bg(t.surface_raised, 3.0),
                Style::Link => style.underline(t.accent).color(t.accent),
            }
        })
        .collect();
    rich(inline.text, spans).key(key.to_string())
}

fn column_widths(header: &[String], rows: &[Vec<String>]) -> Vec<usize> {
    let mut widths: Vec<usize> = header.iter().map(|cell| cell.chars().count()).collect();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            let width = cell.chars().count();
            if let Some(slot) = widths.get_mut(index) {
                *slot = (*slot).max(width);
            } else {
                widths.push(width);
            }
        }
    }
    widths
}

fn table_row(cells: &[String], widths: &[usize]) -> String {
    cells
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            let width = widths.get(index).copied().unwrap_or(0);
            let pad = width.saturating_sub(cell.chars().count());
            format!("{cell}{}", " ".repeat(pad))
        })
        .collect::<Vec<_>>()
        .join("  ")
}
