use super::{config::TelegramConnection, session::Session, telegram::*, types::*};
use crate::{
    db::{write_document, WriteTxn},
    service::{id, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Envelope {
    pub history: TelegramHistoryEntry,
    pub event: Option<TelegramEvent>,
    pub receiver_revision: String,
    pub channel_revision: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Reply {
    pub id: String,
    pub action_id: String,
    pub receiver_revision: String,
    pub channel_revision: String,
    pub chat_id: String,
    pub user_id: String,
    pub session_id: Option<String>,
    pub view_id: Option<String>,
    pub message_id: Option<String>,
    pub callback_id: Option<String>,
    pub text: String,
    pub keyboard: Vec<Vec<TelegramButton>>,
    pub state: TelegramReplyState,
    pub error_code: Option<String>,
    pub created_at: String,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct Cursor {
    pub next_offset: Option<i64>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct Runtime {
    pub receiver_revision: String,
    pub channel_revision: String,
    pub polling: bool,
    pub last_poll_at: Option<String>,
    #[serde(default)]
    pub webhook_checked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub bot: Option<TelegramConnectionTest>,
    pub error_code: Option<String>,
}

pub(super) fn participant(event: &TelegramEvent) -> (&str, &str) {
    match event {
        TelegramEvent::Text { chat, actor_id, .. }
        | TelegramEvent::Callback { chat, actor_id, .. } => (&chat.id, actor_id),
    }
}

impl Reply {
    pub fn for_action(action: &Envelope, text: String) -> Self {
        Self {
            id: id(),
            action_id: action.history.id.clone(),
            receiver_revision: action.receiver_revision.clone(),
            channel_revision: action.channel_revision.clone(),
            chat_id: action.history.chat_id.clone(),
            user_id: action.history.user_id.clone(),
            session_id: None,
            view_id: None,
            message_id: None,
            callback_id: None,
            text,
            keyboard: vec![],
            state: TelegramReplyState::Pending,
            error_code: None,
            created_at: now(),
        }
    }
}

fn prune_telegram(tx: &mut WriteTxn) -> Result<()> {
    let mut actions = tx.list::<Envelope>("telegram_actions")?;
    actions.sort_by(|a, b| {
        b.history
            .received_at
            .cmp(&a.history.received_at)
            .then_with(|| b.history.id.cmp(&a.history.id))
    });
    let keep_actions: HashSet<_> = actions
        .iter()
        .take(1000)
        .map(|action| action.history.id.clone())
        .collect();
    for action in &actions {
        let active = matches!(
            action.history.state,
            TelegramActionState::Pending | TelegramActionState::Running
        );
        if !active && !keep_actions.contains(&action.history.id) {
            tx.delete("telegram_actions", &action.history.id)?;
        }
    }
    let action_ids: HashSet<_> = tx
        .list::<Envelope>("telegram_actions")?
        .into_iter()
        .map(|action| action.history.id)
        .collect();
    for reply in tx.list::<Reply>("telegram_replies")? {
        let active = matches!(
            reply.state,
            TelegramReplyState::Pending | TelegramReplyState::Sending
        );
        if !active && !action_ids.contains(&reply.action_id) {
            tx.delete("telegram_replies", &reply.id)?;
        }
    }
    let mut sessions = tx.list::<Session>("telegram_sessions")?;
    sessions.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    for session in sessions.into_iter().skip(1000) {
        tx.delete("telegram_sessions", &session.id)?;
    }
    Ok(())
}

impl Engine {
    pub fn telegram_history(&self, page: u32) -> Result<TelegramHistoryPage> {
        if page > 100_000 {
            return Err(AppError::new(
                "telegram_request",
                "Select a valid history page.",
            ));
        }
        let mut items = self.db.list::<Envelope>("telegram_actions")?;
        items.sort_by(|a, b| {
            b.history
                .received_at
                .cmp(&a.history.received_at)
                .then_with(|| b.history.id.cmp(&a.history.id))
        });
        let total = u32::try_from(items.len())
            .map_err(|_| AppError::new("telegram_history", "Telegram history is too large."))?;
        let start = usize::try_from(page)
            .unwrap_or(usize::MAX)
            .saturating_mul(30);
        Ok(TelegramHistoryPage {
            items: items
                .into_iter()
                .skip(start)
                .take(30)
                .map(|action| action.history)
                .collect(),
            page,
            total,
            pages: total.div_ceil(30),
        })
    }

    pub(crate) fn recover_telegram(&self) -> Result<()> {
        for mut action in self.db.list::<Envelope>("telegram_actions")? {
            if action.history.state == TelegramActionState::Running {
                action.history.state = TelegramActionState::Review;
                action.history.error_code = Some("telegram_interrupted".into());
                action.history.finished_at = Some(now());
                self.db
                    .put("telegram_actions", &action.history.id, &action)?;
            }
        }
        for mut reply in self.db.list::<Reply>("telegram_replies")? {
            if matches!(
                reply.state,
                TelegramReplyState::Sending | TelegramReplyState::Pending
            ) {
                reply.state = if reply.state == TelegramReplyState::Sending {
                    TelegramReplyState::Uncertain
                } else {
                    TelegramReplyState::Cancelled
                };
                reply.error_code = Some("telegram_interrupted".into());
                self.telegram_record_reply(&reply, None)?;
            }
        }
        for mut session in self.db.list::<Session>("telegram_sessions")? {
            session.expires_at = now();
            self.db.put("telegram_sessions", &session.id, &session)?;
        }
        self.db.delete("telegram_runtime", "main")?;
        Ok(())
    }

    pub(super) fn telegram_admit(
        &self,
        connection: &TelegramConnection,
        batch: TelegramBatch,
    ) -> Result<u32> {
        connection.guard(self, || {
            self.db.write_once(|tx| {
                let mut cursor: Cursor = tx
                    .get("telegram_cursors", &connection.channel_revision)?
                    .unwrap_or_default();
                let mut pending = tx
                    .list::<Envelope>("telegram_actions")?
                    .into_iter()
                    .filter(|action| action.history.state == TelegramActionState::Pending)
                    .count() as u32;
                let mut admitted = 0;
                for update in batch.updates {
                    if cursor
                        .next_offset
                        .is_some_and(|offset| update.update_id < offset)
                    {
                        continue;
                    }
                    let Some(event) = update.event else {
                        continue;
                    };
                    let (chat_id, user_id) = participant(&event);
                    let authorized = connection.authorized(chat_id, user_id);
                    let bounded = match &event {
                        TelegramEvent::Text { text, .. } => text.chars().count() <= 512,
                        _ => true,
                    };
                    if authorized && bounded && pending >= 128 {
                        // Do not acknowledge a batch that has not been admitted.
                        return Err(AppError::retryable(
                            "telegram_capacity",
                            "Telegram commands are queued. Wait for current actions to finish.",
                        ));
                    }
                    let key = hex::encode(Sha256::digest(format!(
                        "{}:{}",
                        connection.channel_revision, update.update_id
                    )));
                    if tx.get::<Envelope>("telegram_actions", &key)?.is_some() {
                        continue;
                    }
                    let command = match &event {
                        TelegramEvent::Text { text, .. } if authorized && bounded => {
                            text.chars().take(200).collect()
                        }
                        TelegramEvent::Callback { .. } if authorized => "callback".into(),
                        _ => "rejected".into(),
                    };
                    let accept = authorized && bounded;
                    let history = TelegramHistoryEntry {
                        id: key.clone(),
                        update_id: update.update_id.to_string(),
                        chat_id: chat_id.into(),
                        user_id: user_id.into(),
                        command,
                        state: if accept {
                            TelegramActionState::Pending
                        } else {
                            TelegramActionState::Rejected
                        },
                        received_at: now(),
                        finished_at: (!accept).then(now),
                        error_code: (!accept).then(|| {
                            if authorized {
                                "telegram_request"
                            } else {
                                "telegram_unauthorized"
                            }
                            .into()
                        }),
                        session_id: None,
                        job_id: None,
                        subscription_id: None,
                        reply_state: None,
                        reply_error_code: None,
                    };
                    let action = Envelope {
                        history,
                        event: accept.then_some(event),
                        receiver_revision: connection.revision.clone(),
                        channel_revision: connection.channel_revision.clone(),
                    };
                    write_document(tx, "telegram_actions", &key, &action)?;
                    if accept {
                        pending += 1;
                    }
                    admitted += 1;
                }
                cursor.next_offset = cursor.next_offset.max(batch.next_offset);
                write_document(
                    tx,
                    "telegram_cursors",
                    &connection.channel_revision,
                    &cursor,
                )?;
                prune_telegram(tx)?;
                Ok(admitted)
            })
        })
    }

    pub(super) fn telegram_pending_actions(&self) -> Result<Vec<Envelope>> {
        let mut pending: Vec<_> = self
            .db
            .list::<Envelope>("telegram_actions")?
            .into_iter()
            .filter(|action| action.history.state == TelegramActionState::Pending)
            .collect();
        pending.sort_by(|a, b| {
            a.history
                .received_at
                .cmp(&b.history.received_at)
                .then_with(|| a.history.id.cmp(&b.history.id))
        });
        pending.truncate(128);
        Ok(pending)
    }

    pub(super) fn telegram_finish_action(
        &self,
        action: &mut Envelope,
        session: Option<&Session>,
        replies: Vec<Reply>,
    ) -> Result<()> {
        action.history.finished_at = Some(now());
        if let Some(session) = session {
            action.history.session_id = Some(session.id.clone());
        }
        if let Some(reply) = replies.iter().find(|r| r.callback_id.is_none()) {
            action.history.reply_state = Some(reply.state);
        }
        self.db.write_once(|tx| {
            write_document(tx, "telegram_actions", &action.history.id, action)?;
            if let Some(session) = session {
                let expired = now();
                for mut other in tx.list::<Session>("telegram_sessions")? {
                    if other.id != session.id
                        && other.receiver_revision == session.receiver_revision
                        && other.chat_id == session.chat_id
                        && other.user_id == session.user_id
                    {
                        other.expires_at = expired.clone();
                        write_document(tx, "telegram_sessions", &other.id, &other)?;
                    }
                }
                write_document(tx, "telegram_sessions", &session.id, session)?;
            }
            for reply in &replies {
                write_document(tx, "telegram_replies", &reply.id, reply)?;
            }
            Ok(())
        })?;
        self.emit("messaging", "Telegram command updated");
        Ok(())
    }

    pub(super) fn telegram_record_reply(
        &self,
        reply: &Reply,
        message: Option<TelegramMessage>,
    ) -> Result<()> {
        self.db.write_once(|tx| {
            write_document(tx, "telegram_replies", &reply.id, reply)?;
            if reply.callback_id.is_none() {
                if let Some(mut action) =
                    tx.get::<Envelope>("telegram_actions", &reply.action_id)?
                {
                    action.history.reply_state = Some(reply.state);
                    action.history.reply_error_code = reply.error_code.clone();
                    write_document(tx, "telegram_actions", &reply.action_id, &action)?;
                }
                if let (Some(id), Some(message)) = (&reply.session_id, message) {
                    if let Some(mut session) = tx.get::<Session>("telegram_sessions", id)? {
                        if Some(&session.view_id) == reply.view_id.as_ref() {
                            session.message_id = Some(message.message_id);
                            write_document(tx, "telegram_sessions", id, &session)?;
                        }
                    }
                }
            }
            Ok(())
        })?;
        self.emit("messaging", "Telegram reply updated");
        Ok(())
    }

    pub(super) fn telegram_runtime_status(&self, status: &mut TelegramStatus) -> Result<()> {
        if let Some(runtime) = self.db.get::<Runtime>("telegram_runtime", "main")? {
            if runtime.receiver_revision == status.config.revision {
                status.polling = runtime.polling && status.ready;
                status.last_poll_at = runtime.last_poll_at;
                status.bot = runtime.bot;
                if status.ready {
                    status.error_code = runtime.error_code;
                }
            }
        }
        status.pending = self
            .db
            .list::<Envelope>("telegram_actions")?
            .into_iter()
            .filter(|action| {
                matches!(
                    action.history.state,
                    TelegramActionState::Pending | TelegramActionState::Running
                )
            })
            .count() as u32;
        status.uncertain_replies = self
            .db
            .list::<Reply>("telegram_replies")?
            .into_iter()
            .filter(|reply| {
                reply.state == TelegramReplyState::Uncertain && reply.callback_id.is_none()
            })
            .count() as u32;
        Ok(())
    }
}
