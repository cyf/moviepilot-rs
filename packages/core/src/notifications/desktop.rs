use crate::{service::lock, AppError, Result};
use serde::{Deserialize, Serialize};
use std::{sync::Mutex, time::Duration};
use tokio::sync::{oneshot, Notify};

pub(crate) const POLL_SECONDS: u32 = 25;
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize, Deserialize)]
pub struct DesktopNotification {
    pub id: String,
    pub body: String,
}

struct Pending {
    id: String,
    body: Option<String>,
    claimed_by: Option<uuid::Uuid>,
    confirmation: Option<oneshot::Sender<bool>>,
}

#[derive(Default)]
pub(crate) struct DesktopNotifications {
    sending: tokio::sync::Mutex<()>,
    pending: Mutex<Option<Pending>>,
    available: Notify,
}

impl DesktopNotifications {
    pub(crate) async fn show(&self, body: String) -> Result<()> {
        let _sending = self.sending.lock().await;
        let (confirmation, result) = oneshot::channel();
        *lock(&self.pending)? = Some(Pending {
            id: uuid::Uuid::new_v4().to_string(),
            body: Some(body),
            claimed_by: None,
            confirmation: Some(confirmation),
        });
        self.available.notify_one();

        let result = tokio::time::timeout(DELIVERY_TIMEOUT, result).await;
        let claimed = lock(&self.pending)?
            .take()
            .is_some_and(|pending| pending.body.is_none());
        match result {
            Ok(Ok(true)) => Ok(()),
            Ok(Ok(false)) => Err(AppError::new(
                "notification_desktop",
                "The operating system could not accept the notification.",
            )),
            _ if claimed => Err(AppError::new(
                "notification_uncertain",
                "MoviePilot Desktop did not confirm the notification.",
            )),
            _ => Err(AppError::new(
                "notification_desktop",
                "Connect MoviePilot Desktop locally or sign in as an administrator to receive desktop notifications.",
            )),
        }
    }

    pub(crate) async fn next(
        &self,
        session: Option<uuid::Uuid>,
    ) -> Result<Option<DesktopNotification>> {
        let wait = async {
            loop {
                let available = self.available.notified();
                {
                    let mut slot = lock(&self.pending)?;
                    if let Some(pending) = slot.as_mut().filter(|pending| {
                        pending
                            .confirmation
                            .as_ref()
                            .is_some_and(|confirmation| !confirmation.is_closed())
                    }) {
                        if let Some(body) = pending.body.take() {
                            pending.claimed_by = session;
                            return Ok(Some(DesktopNotification {
                                id: pending.id.clone(),
                                body,
                            }));
                        }
                    }
                }
                available.await;
            }
        };
        tokio::time::timeout(Duration::from_secs(u64::from(POLL_SECONDS)), wait)
            .await
            .unwrap_or(Ok(None))
    }

    pub(crate) fn confirm(&self, id: &str, shown: bool, session: Option<uuid::Uuid>) -> Result<()> {
        let expired = || {
            AppError::new(
                "notification_desktop_expired",
                "This desktop notification is no longer awaiting confirmation.",
            )
        };
        let mut slot = lock(&self.pending)?;
        let confirmation = slot
            .as_mut()
            .filter(|pending| {
                pending.id == id && pending.body.is_none() && pending.claimed_by == session
            })
            .and_then(|pending| pending.confirmation.take())
            .ok_or_else(expired)?;
        confirmation.send(shown).map_err(|_| expired())
    }
}
