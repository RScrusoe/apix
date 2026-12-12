//! Response headers as a two-column table.

use rune::{El, col, row, text};

use crate::state::State;
use crate::theme::{font, space};

pub fn view(s: &State, headers: &[(String, String)]) -> El {
    let t = &s.theme;
    let rows = headers
        .iter()
        .enumerate()
        .map(|(i, (name, value))| {
            row()
                .key(format!("header-{i}"))
                .w_full()
                .gap(space::LG)
                .py(space::XS)
                .child(
                    text(name.clone())
                        .font(font::MONO)
                        .color(t.syntax.key)
                        .w(220.0)
                        .shrink()
                        .selectable(true),
                )
                .child(
                    text(value.clone())
                        .font(font::MONO)
                        .color(t.text)
                        .grow(1.0)
                        .wrap()
                        .selectable(true),
                )
        })
        .collect::<Vec<_>>();
    col()
        .key("headers")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(space::LG)
        .py(space::SM)
        .children(rows)
}
