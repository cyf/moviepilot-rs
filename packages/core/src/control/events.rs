use super::EventPage;
use crate::{models::EngineEvent, service::lock, Result};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{broadcast, watch};

const RETAINED_EVENTS: usize = 512;
const PAGE_SIZE: usize = 128;

struct Journal {
    revision: String,
    sequence: u64,
    events: VecDeque<(u64, EngineEvent)>,
}

pub(crate) struct EventHub {
    instance: String,
    journal: Mutex<Journal>,
    wake: watch::Sender<u64>,
    accepting: Arc<AtomicBool>,
}

impl EventHub {
    pub(crate) fn new(instance: String, accepting: Arc<AtomicBool>) -> Arc<Self> {
        let (wake, _) = watch::channel(0);
        Arc::new(Self {
            journal: Mutex::new(Journal {
                revision: instance.clone(),
                sequence: 0,
                events: VecDeque::new(),
            }),
            instance,
            wake,
            accepting,
        })
    }

    pub(crate) fn wake(&self) {
        self.wake
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub(crate) fn instance(&self) -> &str {
        &self.instance
    }

    pub(crate) async fn capture(self: Arc<Self>, mut receiver: broadcast::Receiver<EngineEvent>) {
        loop {
            match receiver.recv().await {
                Ok(event) => {
                    let Ok(mut journal) = lock(&self.journal) else {
                        return;
                    };
                    journal.sequence += 1;
                    let sequence = journal.sequence;
                    journal.events.push_back((sequence, event));
                    if journal.events.len() > RETAINED_EVENTS {
                        journal.events.pop_front();
                    }
                    drop(journal);
                    self.wake();
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let Ok(mut journal) = lock(&self.journal) else {
                        return;
                    };
                    journal.revision = uuid::Uuid::new_v4().to_string();
                    journal.sequence = 0;
                    journal.events.clear();
                    drop(journal);
                    self.wake();
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    fn snapshot(&self, cursor: Option<&str>) -> Result<EventPage> {
        let journal = lock(&self.journal)?;
        let parsed =
            cursor
                .and_then(|cursor| cursor.rsplit_once(':'))
                .and_then(|(revision, sequence)| {
                    sequence
                        .parse::<u64>()
                        .ok()
                        .map(|sequence| (revision, sequence))
                });
        let valid = parsed.is_some_and(|(revision, sequence)| {
            revision == journal.revision
                && sequence <= journal.sequence
                && journal
                    .events
                    .front()
                    .is_none_or(|(oldest, _)| sequence >= oldest.saturating_sub(1))
        });
        let mut sequence = journal.sequence;
        let events = if valid {
            let after = parsed.expect("valid cursor").1;
            let entries: Vec<_> = journal
                .events
                .iter()
                .filter(|(sequence, _)| *sequence > after)
                .take(PAGE_SIZE)
                .collect();
            if let Some((last, _)) = entries.last() {
                sequence = *last;
            }
            entries
                .into_iter()
                .map(|(_, event)| event.clone())
                .collect()
        } else {
            Vec::new()
        };
        Ok(EventPage {
            instance: self.instance.clone(),
            cursor: format!("{}:{sequence}", journal.revision),
            reset: !valid,
            events,
        })
    }

    pub(crate) async fn poll(&self, cursor: Option<&str>, wait_seconds: u32) -> Result<EventPage> {
        let mut changed = self.wake.subscribe();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_seconds as u64);
        loop {
            let page = self.snapshot(cursor)?;
            if page.reset
                || !page.events.is_empty()
                || wait_seconds == 0
                || !self.accepting.load(Ordering::Acquire)
            {
                return Ok(page);
            }
            match tokio::time::timeout_at(deadline, changed.changed()).await {
                Ok(Ok(())) => {}
                _ => return self.snapshot(cursor),
            }
        }
    }
}
