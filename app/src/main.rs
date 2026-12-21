mod ai;
mod body_fold;
mod cli;
mod code_edit;
mod commands;
mod effects;
mod environment;
mod find_text;
mod fmt;
mod fold;
mod history;
mod markdown;
mod paths;
mod prefs;
mod redact;
mod request_editor;
mod request_history;
mod scenes;
mod sidebar;
mod startup;
mod state;
mod tabs;
mod text_nav;
mod theme;
mod theme_config;
mod transport;
mod trash;
mod views;
mod workspace;
mod zoom;

#[cfg(test)]
mod e2e;
#[cfg(test)]
mod fake_transport;
#[cfg(test)]
mod test_server;

use std::sync::Arc;

use rune::{App, AppSpec, Titlebar};

use crate::effects::{Job, Runner};
use crate::state::{Action, State};
use crate::transport::HttpTransport;

fn main() {
    startup::mark_process_start();
    match cli::mode(std::env::args().nth(1).as_deref()) {
        cli::Mode::Mcp => std::process::exit(cli::run_mcp()),
        cli::Mode::Help => {
            print!("{}", cli::HELP);
            return;
        }
        // Rune owns the remaining argv (`--scene`, `--snap`, …).
        cli::Mode::Ui | cli::Mode::Other => {}
    }
    rune::prewarm_gpu();
    let app = App::new(AppSpec {
        scenes: &[
            ("empty", scenes::empty),
            ("success", scenes::success),
            ("timing-hover", scenes::timing_hover),
            ("sending-with-previous", scenes::sending_with_previous),
            ("response-cookies", scenes::response_cookies),
            ("response-cookies-menu", scenes::response_cookies_menu),
            ("response-headers", scenes::response_headers),
            ("truncated-response", scenes::truncated_response),
            ("response-find", scenes::response_find),
            ("error", scenes::error),
            ("sidebar", scenes::sidebar),
            ("sidebar-drag", scenes::sidebar_drag),
            ("sidebar-collapsed", scenes::sidebar_collapsed),
            ("sidebar-empty", scenes::sidebar_empty),
            ("sidebar-filtered", scenes::sidebar_filtered),
            ("history-menu", scenes::history_menu),
            ("preferences", scenes::preferences),
            ("confirm-delete", scenes::confirm_delete),
            ("toast-undo", scenes::toast_undo),
            ("environments", scenes::environments),
            ("environment-menu", scenes::environment_menu),
            ("trash", scenes::trash),
            ("request-history", scenes::request_history),
            ("request-headers", scenes::request_headers),
            ("request-auth", scenes::request_auth),
            ("request-body", scenes::request_body),
            ("request-body-folded", scenes::request_body_folded),
            ("graphql-body", scenes::graphql_body),
            ("request-params", scenes::request_params),
            ("request-tabs", scenes::request_tabs),
            ("tabs-many", scenes::tabs_many),
            ("body-folded", scenes::body_folded),
            ("body-long", scenes::body_long),
            ("request-tabs-light", scenes::request_tabs_light),
            ("method-menu", scenes::method_menu),
            ("palette", scenes::palette),
            ("palette-recent", scenes::palette_recent),
            ("palette-requests", scenes::palette_requests),
            ("cheat-sheet", scenes::cheat_sheet),
            ("cheat-sheet-search", scenes::cheat_sheet_search),
            ("ai-panel", scenes::ai_panel),
            ("ai-panel-with-toast", scenes::ai_panel_with_toast),
            ("ai-model-menu", scenes::ai_model_menu),
            ("ai-tool-open", scenes::ai_tool_open),
            ("ai-panel-light", scenes::ai_panel_light),
            ("preferences-light", scenes::preferences_light),
        ],
        poll: Some(effects::poll),
        on_key: Some(on_key),
        min_size: Some((900.0, 560.0)),
        ..AppSpec::new(
            "apix",
            (
                theme::layout::DEFAULT_WINDOW_WIDTH,
                theme::layout::DEFAULT_WINDOW_HEIGHT,
            ),
            State::default,
            views::view,
        )
    })
    .titlebar(Titlebar::new(theme::layout::TITLEBAR))
    .on_close(on_close);
    let handle = app.handle();
    let deliver: effects::Deliver =
        Arc::new(move |job: Job| handle.update(move |s, tx| job(s, tx)));
    let transport = Arc::new(HttpTransport::default());
    app.init(move || State {
        runner: Some(Runner {
            transport,
            deliver,
            ai: Arc::new(ai::CliLauncher),
        }),
        ..paths::Paths::system().map_or_else(State::default, State::with_paths)
    })
    .run();
}

fn on_key(s: &mut State, ev: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    commands::dispatch(s, ev, tx)
}

/// The window can close between an edit and its debounced save; flush it so nothing is lost.
fn on_close(s: &mut State, tx: &mut rune::Tx) {
    effects::dispatch(s, Action::Quit, tx);
}
