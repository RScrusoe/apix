//! The single registry of commands. Keyboard dispatch, the command palette and the cheat sheet
//! all read from `REGISTRY`, so a chord can never be listed without working, or vice versa.

use std::sync::OnceLock;

use rune::{KeyEvent, Keybind, Tx};

use crate::effects;
use crate::state::{Action, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandId {
    Send,
    Cancel,
    FocusUrl,
    NextMethod,
    PrevMethod,
    CopyBody,
    ToggleWrap,
    Find,
    Palette,
    CheatSheet,
}

pub struct Command {
    pub id: CommandId,
    pub title: &'static str,
    /// Alternatives separated by commas; the first one is the one shown first.
    pub keys: &'static str,
    pub enabled: fn(&State) -> bool,
    /// Overlay toggles stay live while an overlay is open; everything else waits behind it.
    pub works_in_overlay: bool,
}

fn always(_: &State) -> bool {
    true
}

fn can_send(s: &State) -> bool {
    !s.is_sending() && s.has_url()
}

fn is_sending(s: &State) -> bool {
    s.is_sending()
}

fn has_response(s: &State) -> bool {
    s.reply().is_some()
}

pub const REGISTRY: &[Command] = &[
    Command {
        id: CommandId::Send,
        title: "Send request",
        keys: "mod+enter",
        enabled: can_send,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::Cancel,
        title: "Cancel request",
        keys: "mod+., escape",
        enabled: is_sending,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::FocusUrl,
        title: "Focus URL",
        keys: "mod+l",
        enabled: always,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::NextMethod,
        title: "Next method",
        keys: "mod+m",
        enabled: always,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::PrevMethod,
        title: "Previous method",
        keys: "mod+shift+m",
        enabled: always,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::CopyBody,
        title: "Copy response body",
        keys: "mod+shift+c",
        enabled: has_response,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::ToggleWrap,
        title: "Toggle line wrap",
        keys: "alt+z",
        enabled: has_response,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::Find,
        title: "Find in response",
        keys: "mod+f",
        enabled: has_response,
        works_in_overlay: false,
    },
    Command {
        id: CommandId::Palette,
        title: "Command palette",
        keys: "mod+k",
        enabled: always,
        works_in_overlay: true,
    },
    Command {
        id: CommandId::CheatSheet,
        title: "Keyboard shortcuts",
        keys: "mod+/",
        enabled: always,
        works_in_overlay: true,
    },
];

pub fn command(id: CommandId) -> &'static Command {
    REGISTRY
        .iter()
        .find(|command| command.id == id)
        .expect("every CommandId is registered")
}

pub fn is_enabled(s: &State, id: CommandId) -> bool {
    (command(id).enabled)(s)
}

fn keybinds() -> &'static [Keybind] {
    static PARSED: OnceLock<Vec<Keybind>> = OnceLock::new();
    PARSED.get_or_init(|| {
        REGISTRY
            .iter()
            .map(|command| Keybind::new(command.keys))
            .collect()
    })
}

fn keybind(id: CommandId) -> &'static Keybind {
    let at = REGISTRY
        .iter()
        .position(|command| command.id == id)
        .expect("registered");
    &keybinds()[at]
}

/// Every chord of a command as it is drawn on screen, e.g. "⌘." and "⎋".
pub fn chord_labels(id: CommandId) -> Vec<String> {
    keybind(id)
        .chords()
        .iter()
        .map(|chord| chord.label())
        .collect()
}

/// Runs the command bound to `ev`, if any is enabled. Returns whether the key was consumed.
pub fn dispatch(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let overlay_open = s.overlay_open();
    let hit = REGISTRY.iter().find(|command| {
        (!overlay_open || command.works_in_overlay)
            && (command.enabled)(s)
            && keybind(command.id).matches_tx(ev, tx)
    });
    let Some(command) = hit else { return false };
    effects::dispatch(s, Action::Run(command.id), tx);
    true
}

/// Commands whose title contains the query as a subsequence, best match first; registry order
/// when the query is empty.
pub fn ranked(query: &str) -> Vec<&'static Command> {
    let mut scored: Vec<(i32, &'static Command)> = REGISTRY
        .iter()
        .filter_map(|command| fuzzy_score(query, command.title).map(|score| (score, command)))
        .collect();
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(_, command)| command).collect()
}

fn fuzzy_score(query: &str, title: &str) -> Option<i32> {
    let wanted: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if wanted.is_empty() {
        return Some(0);
    }
    let title: Vec<char> = title.chars().flat_map(char::to_lowercase).collect();
    let mut score = 0;
    let mut next = 0;
    let mut previous_hit: Option<usize> = None;
    for &letter in &wanted {
        let at = (next..title.len()).find(|&at| title[at] == letter)?;
        let starts_word = at == 0 || title[at - 1] == ' ';
        score += 10;
        if starts_word {
            score += 15;
        }
        if previous_hit.is_some_and(|prev| prev + 1 == at) {
            score += 8;
        }
        score -= at as i32 / 4;
        previous_hit = Some(at);
        next = at + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_id_is_registered_exactly_once() {
        let ids = [
            CommandId::Send,
            CommandId::Cancel,
            CommandId::FocusUrl,
            CommandId::NextMethod,
            CommandId::PrevMethod,
            CommandId::CopyBody,
            CommandId::ToggleWrap,
            CommandId::Find,
            CommandId::Palette,
            CommandId::CheatSheet,
        ];
        for id in ids {
            assert_eq!(
                REGISTRY.iter().filter(|command| command.id == id).count(),
                1,
                "{id:?}"
            );
        }
        assert_eq!(REGISTRY.len(), ids.len());
    }

    #[test]
    fn every_chord_in_the_registry_parses_and_is_unique() {
        let mut seen = Vec::new();
        for command in REGISTRY {
            let labels = chord_labels(command.id);
            assert!(!labels.is_empty(), "{} has no chord", command.title);
            for label in labels {
                assert!(!seen.contains(&label), "duplicate chord {label}");
                seen.push(label);
            }
        }
    }

    #[test]
    fn chords_render_in_mac_notation() {
        assert_eq!(chord_labels(CommandId::CopyBody), vec!["⇧⌘C"]);
        assert_eq!(chord_labels(CommandId::Send), vec!["⌘↩"]);
    }

    #[test]
    fn an_empty_query_lists_everything_in_registry_order() {
        let ids: Vec<_> = ranked("").iter().map(|command| command.id).collect();
        let registry: Vec<_> = REGISTRY.iter().map(|command| command.id).collect();
        assert_eq!(ids, registry);
    }

    #[test]
    fn fuzzy_matching_is_a_case_insensitive_subsequence() {
        let ids: Vec<_> = ranked("CPB").iter().map(|command| command.id).collect();
        assert_eq!(ids, vec![CommandId::CopyBody]);
        assert!(ranked("zzz").is_empty());
    }

    #[test]
    fn word_starts_outrank_scattered_matches() {
        let ids: Vec<_> = ranked("meth").iter().map(|command| command.id).collect();
        assert!(ids.contains(&CommandId::NextMethod) && ids.contains(&CommandId::PrevMethod));
        let first = ranked("fi")[0].id;
        assert!(matches!(first, CommandId::Find), "got {first:?}");
    }

    #[test]
    fn enabled_rules_follow_the_state() {
        let mut s = State::default();
        assert!(!is_enabled(&s, CommandId::Send), "no URL yet");
        assert!(!is_enabled(&s, CommandId::Cancel));
        assert!(!is_enabled(&s, CommandId::CopyBody));
        s.url = rune::TextEdit::new("http://a.test");
        assert!(is_enabled(&s, CommandId::Send));
    }
}
