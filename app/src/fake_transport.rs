//! A scripted `Transport` for tests: answers immediately or when the test says so.

use std::sync::{Arc, Mutex};

use apix_core::Request;
use apix_http::SendError;

use crate::transport::{Cancel, Done, Reply, SendConfig, Transport};

type Outcome = Result<Reply, SendError>;

#[derive(Default)]
struct Script {
    immediate: Option<Box<dyn Fn() -> Outcome + Send>>,
    pending: Vec<Done>,
    sent: Vec<Request>,
    cancels: usize,
}

#[derive(Clone, Default)]
pub struct FakeTransport {
    script: Arc<Mutex<Script>>,
}

impl FakeTransport {
    /// Completes every send synchronously with `outcome()`.
    pub fn immediate(outcome: impl Fn() -> Outcome + Send + 'static) -> Self {
        let fake = Self::default();
        fake.script.lock().unwrap().immediate = Some(Box::new(outcome));
        fake
    }

    /// Holds every send until `complete` is called.
    pub fn deferred() -> Self {
        Self::default()
    }

    pub fn complete(&self, outcome: Outcome) {
        let done = {
            let mut script = self.script.lock().unwrap();
            assert!(
                !script.pending.is_empty(),
                "no request is waiting to complete"
            );
            script.pending.remove(0)
        };
        done(outcome);
    }

    pub fn sent(&self) -> Vec<Request> {
        self.script.lock().unwrap().sent.clone()
    }

    pub fn cancel_count(&self) -> usize {
        self.script.lock().unwrap().cancels
    }
}

impl Transport for FakeTransport {
    fn send(&self, request: Request, _config: SendConfig, done: Done) -> Cancel {
        let outcome = {
            let mut script = self.script.lock().unwrap();
            script.sent.push(request);
            match &script.immediate {
                Some(make) => Some(make()),
                None => {
                    script.pending.push(done);
                    return self.cancel_handle();
                }
            }
        };
        if let Some(outcome) = outcome {
            done(outcome);
        }
        self.cancel_handle()
    }
}

impl FakeTransport {
    fn cancel_handle(&self) -> Cancel {
        let script = self.script.clone();
        Box::new(move || script.lock().unwrap().cancels += 1)
    }
}
