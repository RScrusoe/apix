//! Runs the side effects `apply` asks for: sending, cancelling, clipboard and the flight timer.
//! This is the only module that talks to a `Transport`.

use std::sync::Arc;

use rune::Tx;

use crate::state::{Action, Effect, State, apply};
use crate::transport::Transport;

pub type Job = Box<dyn FnOnce(&mut State, &mut Tx) + Send>;
/// Hands a job to the UI thread; in the app this is `AppHandle::update`.
pub type Deliver = Arc<dyn Fn(Job) + Send + Sync>;

#[derive(Clone)]
pub struct Runner {
    pub transport: Arc<dyn Transport>,
    pub deliver: Deliver,
    pub ai: Arc<dyn crate::ai::AiLauncher>,
}

pub fn dispatch(s: &mut State, action: Action, tx: &mut Tx) {
    let effects = apply(s, action);
    run(s, effects, tx);
}

pub fn run(s: &mut State, effects: Vec<Effect>, tx: &mut Tx) {
    for effect in effects {
        match effect {
            Effect::Send {
                id,
                request,
                max_body_bytes,
            } => start_send(s, id, request, max_body_bytes),
            Effect::Cancel => {
                if let Some(cancel) = s.cancel.take() {
                    cancel();
                }
            }
            Effect::Copy(text) => tx.copy(text),
            Effect::PasteCurl => tx.read_clipboard(|s: &mut State, content, tx| {
                let text = content.text().to_string();
                dispatch(s, Action::PasteCurl(text), tx);
            }),
            Effect::SaveBody { text, file_name } => save_body(s, tx, text, file_name),
            Effect::WakeAfter(delay) => tx.wake_after(delay),
            Effect::OpenPostman => open_postman(s, tx),
            Effect::ExportPostman { json, file_name } => export_postman(s, tx, json, file_name),
            Effect::ChooseBinaryFile => choose_binary_file(s, tx),
            Effect::ChoosePartFile(index) => choose_part_file(s, index, tx),
            Effect::FindResponse {
                query,
                generation,
                lines,
            } => find_response(s, query, generation, lines),
            Effect::FindRequest {
                query,
                generation,
                text,
            } => find_request(s, query, generation, text),
            Effect::ScrollToResponseLine(line) => tx.scroll_center(format!("l{line}")),
            Effect::ScrollToRequestRow(row) => {
                tx.scroll_center_in("request-body-view", format!("request-l{row}"))
            }
            Effect::ScrollToRequestLine(line) => tx.scroll_to_y(
                "body-raw-scroll",
                line as f32 * crate::theme::request_editor::RAW_BODY_LINE_HEIGHT,
            ),
            Effect::AiSend { text } => send_ai(s, text),
            Effect::AiCancel => cancel_ai(s),
            Effect::LoadThemes => load_themes(s),
            Effect::DeleteTheme { path } => delete_theme_file(s, path),
            Effect::SaveHistory {
                path,
                entries,
                ticket,
            } => save_history(path, entries, ticket),
            Effect::LoadRequest(load) => load_request(s, load),
            Effect::LoadWorkspace {
                generation,
                paths,
                now,
            } => load_workspace(s, generation, paths, now),
            Effect::TrimHistories { root, keep } => {
                std::thread::spawn(move || crate::history::trim_all(&root, keep));
            }
        }
    }
}

/// Sends one message to the AI session, starting the CLI process on the first turn.
fn send_ai(s: &mut State, text: String) {
    if s.prefs.ai_disabled {
        return;
    }
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver.clone();
    let fail = |deliver: &Deliver, message: String| {
        deliver(Box::new(move |s, tx| {
            dispatch(s, Action::AiFailed(message), tx)
        }));
    };
    if s.ai.session.is_none() {
        let command = match crate::ai::session_command(s) {
            Ok(command) => command,
            Err(message) => return fail(&deliver, message),
        };
        match runner.ai.start(&command) {
            Ok((session, events)) => {
                s.ai.generation += 1;
                s.ai.session = Some(session);
                pump_ai(events, deliver.clone(), s.ai.generation);
            }
            Err(message) => return fail(&deliver, message),
        }
    }
    if let Some(session) = s.ai.session.as_mut()
        && let Err(message) = session.send(&text)
    {
        fail(&deliver, message);
    }
}

/// Forwards the CLI's events to the UI thread; the thread ends when the process does.
/// Every message carries the generation it belongs to, so a cancelled session's tail can
/// never touch the conversation that replaced it.
fn pump_ai(events: std::sync::mpsc::Receiver<apix_ai::Event>, deliver: Deliver, generation: u64) {
    std::thread::spawn(move || {
        for event in events {
            let deliver = deliver.clone();
            deliver(Box::new(move |s, tx| {
                dispatch(s, Action::AiEvent { generation, event }, tx)
            }));
        }
        deliver(Box::new(move |s, tx| {
            dispatch(s, Action::AiSessionEnded { generation }, tx)
        }));
    });
}

fn cancel_ai(s: &mut State) {
    if let Some(mut session) = s.ai.session.take() {
        session.cancel();
        // Queued events from the killed process are now stale.
        s.ai.generation += 1;
    }
}

/// Scans the themes folder on a worker: it reads every theme file for its name and swatch.
fn load_themes(s: &mut State) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let Some(paths) = s.paths.clone() else {
        return;
    };
    let deliver = runner.deliver;
    std::thread::spawn(move || {
        let themes = crate::theme_config::ThemeEntry::library(&paths.themes_dir());
        deliver(Box::new(move |s, tx| {
            dispatch(s, Action::ThemesLoaded(themes), tx)
        }));
    });
}

fn delete_theme_file(s: &mut State, path: std::path::PathBuf) {
    match std::fs::remove_file(&path) {
        Ok(()) => s.notice = Some("Theme deleted".into()),
        Err(error) => s.notice = Some(format!("Could not delete the theme: {error}").into()),
    }
    load_themes(s);
}

/// Serializes and writes the snapshot on a worker; the ticket keeps an older write from
/// landing after a newer one.
fn save_history(
    path: std::path::PathBuf,
    entries: Vec<crate::history::Entry>,
    ticket: crate::history::SaveTicket,
) {
    std::thread::spawn(move || {
        let _ = crate::history::save_ticketed(&path, &entries, ticket);
    });
}

/// Reads environments and history and formats the body on a worker, then hands the result
/// back through `AppHandle::update`.
fn load_request(s: &mut State, load: crate::sidebar::OpenLoad) {
    let Some(runner) = s.runner.clone() else {
        let loaded = crate::sidebar::read_open(&load);
        crate::state::deliver_request_loaded(s, loaded);
        return;
    };
    let deliver = runner.deliver;
    std::thread::spawn(move || {
        let loaded = crate::sidebar::read_open(&load);
        deliver(Box::new(move |s, tx| {
            dispatch(s, Action::RequestLoaded(loaded), tx)
        }));
    });
}

/// Reads the workspace on a worker; the delivery carries its generation so a newer edit or
/// reload is never clobbered by this result.
fn load_workspace(s: &mut State, generation: u64, paths: crate::paths::Paths, now: u64) {
    let Some(runner) = s.runner.clone() else {
        let result = crate::sidebar::read_workspace(&paths, now);
        crate::sidebar::apply_workspace_result(s, generation, result);
        return;
    };
    spawn_workspace_load(runner, generation, paths, now);
}

/// The worker half of a workspace read, shared by startup and the reload after an edit.
pub(crate) fn spawn_workspace_load(
    runner: Runner,
    generation: u64,
    paths: crate::paths::Paths,
    now: u64,
) {
    let deliver = runner.deliver;
    std::thread::spawn(move || {
        let result = crate::sidebar::read_workspace(&paths, now);
        deliver(Box::new(move |s, _tx| {
            crate::sidebar::apply_workspace_result(s, generation, result);
        }));
    });
}

fn find_response(s: &mut State, query: String, generation: u64, lines: Arc<apix_format::Document>) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver;
    std::thread::spawn(move || {
        let hits = lines.find(&query, true);
        deliver(Box::new(move |s, tx| {
            dispatch(
                s,
                Action::FindResultsReady {
                    source: crate::state::FindSource::Response,
                    query,
                    generation,
                    hits,
                    text: None,
                },
                tx,
            );
        }));
    });
}

/// The request body is searched as exact text, so its line numbers match the editable field.
fn find_request(s: &mut State, query: String, generation: u64, text: String) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver;
    std::thread::spawn(move || {
        let document = apix_format::Document::from_text_exact(apix_format::Kind::Text, &text);
        let hits = document.find(&query, true);
        deliver(Box::new(move |s, tx| {
            dispatch(
                s,
                Action::FindResultsReady {
                    source: crate::state::FindSource::Request,
                    query,
                    generation,
                    hits,
                    text: Some(text),
                },
                tx,
            );
        }));
    });
}

fn choose_binary_file(_: &mut State, tx: &mut Tx) {
    let options = rune::FileDialogOptions {
        title: "Choose request body file".into(),
        ..Default::default()
    };
    tx.open_file(options, |s: &mut State, result, tx| {
        let path = match result {
            Ok(path) => path,
            Err(error) => {
                s.notice = Some(format!("Could not choose file: {error}").into());
                return;
            }
        };
        dispatch(s, Action::BinaryFile(path), tx);
    });
}

fn choose_part_file(_: &mut State, index: usize, tx: &mut Tx) {
    let options = rune::FileDialogOptions {
        title: "Choose multipart file".into(),
        ..Default::default()
    };
    tx.open_file(options, move |s: &mut State, result, tx| match result {
        Ok(Some(path)) => dispatch(s, Action::PartFile { index, path }, tx),
        Ok(None) => {}
        Err(error) => s.notice = Some(format!("Could not choose file: {error}").into()),
    });
}

fn start_send(s: &mut State, id: u64, request: apix_core::Request, max_body_bytes: u64) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver.clone();
    let config = crate::transport::SendConfig {
        max_body_bytes,
        timeout: Some(std::time::Duration::from_secs(s.prefs.request_timeout_s)),
        follow_redirects: s.prefs.follow_redirects,
        insecure: !s.prefs.verify_tls,
    };
    let cancel = runner.transport.send(
        request,
        config,
        Box::new(move |result| {
            deliver(Box::new(move |s, tx| {
                dispatch(s, Action::Completed { id, result }, tx)
            }));
        }),
    );
    s.cancel = Some(cancel);
}

fn open_postman(s: &mut State, tx: &mut Tx) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver.clone();
    let options = rune::FileDialogOptions {
        title: "Import Postman collection".into(),
        ..Default::default()
    }
    .filter("Postman collection", &["json"]);
    tx.open_file(options, move |_: &mut State, result, _| {
        let content = match result {
            Ok(Some(path)) => {
                let worker = deliver.clone();
                std::thread::spawn(move || {
                    let content = std::fs::read_to_string(&path).map_err(|error| error.to_string());
                    worker(Box::new(move |s, tx| {
                        dispatch(s, Action::PostmanFile(content), tx);
                    }));
                });
                return;
            }
            Ok(None) => return,
            Err(error) => Err(error.to_string()),
        };
        deliver(Box::new(move |s, tx| {
            dispatch(s, Action::PostmanFile(content), tx);
        }));
    });
}

fn save_body(s: &mut State, tx: &mut Tx, text: String, file_name: String) {
    let Some(runner) = s.runner.clone() else {
        s.notice = Some("Saving is unavailable".into());
        return;
    };
    let deliver = runner.deliver;
    let options = rune::FileDialogOptions {
        title: "Save response body".into(),
        file_name: Some(file_name),
        ..Default::default()
    }
    .filter("Response body", &["txt", "json", "xml", "html"]);
    tx.save_file(options, move |_: &mut State, result, _| {
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                deliver(Box::new(move |s, tx| {
                    dispatch(s, Action::BodySaved(Err(error.to_string())), tx);
                }));
                return;
            }
        };
        let worker = deliver.clone();
        std::thread::spawn(move || {
            let saved = std::fs::write(&path, text)
                .map(|()| path.display().to_string())
                .map_err(|error| error.to_string());
            worker(Box::new(move |s, tx| {
                dispatch(s, Action::BodySaved(saved), tx);
            }));
        });
    });
}

fn export_postman(s: &mut State, tx: &mut Tx, json: String, file_name: String) {
    let Some(runner) = s.runner.clone() else {
        s.notice = Some("Postman export is unavailable".into());
        return;
    };
    let deliver = runner.deliver;
    let options = rune::FileDialogOptions {
        title: "Export as Postman collection".into(),
        file_name: Some(file_name),
        ..Default::default()
    }
    .filter("Postman collection", &["json"]);
    tx.save_file(options, move |_: &mut State, result, _| {
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                deliver(Box::new(move |s, tx| {
                    dispatch(s, Action::PostmanExported(Err(error.to_string())), tx);
                }));
                return;
            }
        };
        let worker = deliver.clone();
        std::thread::spawn(move || {
            let exported = std::fs::write(&path, json)
                .map(|()| path.display().to_string())
                .map_err(|error| error.to_string());
            worker(Box::new(move |s, tx| {
                dispatch(s, Action::PostmanExported(exported), tx);
            }));
        });
    });
}

/// The frame-start hook: advances the elapsed clock. Returns whether the screen needs a redraw,
/// which is only ever true while a request is in flight.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    crate::startup::report_first_frame_if_requested();
    let was_sending = s.is_sending();
    let loading = s.paths.is_some() && !s.sidebar.loaded && !s.sidebar.loading;
    if loading && s.sidebar.armed {
        dispatch(s, Action::LoadWorkspace, tx);
    }
    // One more frame is needed to dispatch after the first one; once the read is running its
    // delivery wakes the loop, so nothing polls for it.
    let awaiting_dispatch = loading && !s.sidebar.armed;
    s.sidebar.armed = true;
    dispatch(s, Action::Tick(now), tx);
    was_sending || awaiting_dispatch
}
