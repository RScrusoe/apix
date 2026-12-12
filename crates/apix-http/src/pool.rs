use std::collections::HashMap;
use std::sync::Mutex;

use hyper::client::conn::{http1, http2};

use crate::body::SegmentBody;
use crate::connector::Target;

const MAX_IDLE_PER_HOST: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PoolKey {
    pub target: Target,
    pub insecure: bool,
}

pub(crate) enum Sender {
    Http1(http1::SendRequest<SegmentBody>),
    Http2(http2::SendRequest<SegmentBody>),
}

impl Sender {
    fn is_closed(&self) -> bool {
        match self {
            Sender::Http1(sender) => sender.is_closed(),
            Sender::Http2(sender) => sender.is_closed(),
        }
    }

    pub async fn ready(&mut self) -> bool {
        match self {
            Sender::Http1(sender) => sender.ready().await.is_ok(),
            Sender::Http2(sender) => sender.ready().await.is_ok(),
        }
    }
}

/// Idle connections per origin. HTTP/1 senders are exclusive and checked back in after the
/// response body is fully read; an HTTP/2 sender is shared (cloned) by all requests.
#[derive(Default)]
pub(crate) struct Pool {
    idle: Mutex<HashMap<PoolKey, Vec<Sender>>>,
}

impl Pool {
    pub async fn checkout(&self, key: &PoolKey) -> Option<Sender> {
        loop {
            let candidate = self.take_candidate(key)?;
            let mut candidate = candidate;
            if candidate.ready().await {
                return Some(candidate);
            }
        }
    }

    fn take_candidate(&self, key: &PoolKey) -> Option<Sender> {
        let mut idle = self.lock();
        let senders = idle.get_mut(key)?;
        senders.retain(|sender| !sender.is_closed());
        let found = match senders.last() {
            Some(Sender::Http2(shared)) => Some(Sender::Http2(shared.clone())),
            Some(Sender::Http1(_)) => senders.pop(),
            None => None,
        };
        if senders.is_empty() {
            idle.remove(key);
        }
        found
    }

    pub fn checkin(&self, key: PoolKey, sender: Sender) {
        let mut idle = self.lock();
        let senders = idle.entry(key).or_default();
        senders.retain(|existing| !existing.is_closed());
        if matches!(sender, Sender::Http2(_)) {
            senders.clear();
        }
        if senders.len() < MAX_IDLE_PER_HOST {
            senders.push(sender);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<PoolKey, Vec<Sender>>> {
        self.idle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
