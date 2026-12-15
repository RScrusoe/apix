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
            Effect::WakeAfter(delay) => tx.wake_after(delay),
            Effect::OpenPostman => open_postman(s, tx),
            Effect::ExportPostman { json, file_name } => export_postman(s, tx, json, file_name),
            Effect::ChooseBinaryFile => choose_binary_file(s, tx),
            Effect::FindResponse {
                query,
                generation,
                lines,
            } => find_response(s, query, generation, lines),
            Effect::ScrollToResponseLine(line) => tx.scroll_center(format!("l{line}")),
        }
    }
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
                    query,
                    generation,
                    hits,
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
                s.notice = Some(format!("Could not choose file: {error}"));
                return;
            }
        };
        dispatch(s, Action::BinaryFile(path), tx);
    });
}

fn start_send(s: &mut State, id: u64, request: apix_core::Request, max_body_bytes: u64) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver.clone();
    let cancel = runner.transport.send(
        request,
        max_body_bytes,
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
    let loading = s.paths.is_some() && !s.sidebar.loaded;
    if loading && s.sidebar.armed {
        dispatch(s, Action::LoadWorkspace, tx);
    }
    s.sidebar.armed = true;
    dispatch(s, Action::Tick(now), tx);
    was_sending || loading
}
