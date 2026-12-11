//! One daemon receiver per profile. Admission, domain actions and reply delivery
//! have separate journals so a lost reply never replays a download or mutation.
use super::{
    config::TelegramConnection,
    conversation::phrase,
    render,
    store::{Cursor, Reply, Runtime},
    telegram::{parse_update, TelegramBatch, TelegramChatKind, TelegramEvent, TelegramMessage},
    types::*,
};
use crate::{service::now, AppError, Engine, Result};
use std::{sync::Arc, time::Duration};

fn changed() -> AppError {
    AppError::new("telegram_changed", "Telegram receiver changed.")
}

fn safe_code(error: &AppError) -> String {
    if error.code.len() <= 80
        && error
            .code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        error.code.clone()
    } else {
        "telegram_action".into()
    }
}

fn error_text(language: &str, error: &AppError) -> String {
    let text = match error.code.as_str() {
        "telegram_session" | "expired_search" | "telegram_selection_changed" => phrase(language,"This choice has expired or changed. Start a new search.","此选项已过期或发生变化，请重新搜索。"),
        "duplicate" | "download_duplicate" | "subscription_exists" => phrase(language,"This item is already saved or downloading. Review downloads or subscriptions in the app.","此项目已保存或正在下载，请在应用中检查下载或订阅。"),
        "telegram_request" => phrase(language,"Use a displayed choice or /help. Start a title search before choosing a number.","请使用显示的选项或 /help，输入序号前请先搜索名称。"),
        "authentication" | "credentials" => phrase(language,"An integration rejected its credentials. Review the configured connection in the app, then start a new search.","集成服务凭据不可用，请在应用中检查连接配置后重新搜索。"),
        "timeout" | "connection" => phrase(language,"The service could not be reached. Check its connection in the app, then start a new search.","无法连接服务，请在应用中检查连接后重新搜索。"),
        _ => phrase(language,"The operation could not be completed. Review Telegram command history and integration settings in the app before starting again.","操作未能完成，请在应用中检查 Telegram 命令历史和集成设置后重试。"),
    };
    format!("{text}\n{}", safe_code(error))
}

impl Engine {
    pub(crate) fn admit_telegram_webhook(
        &self,
        source: Option<&str>,
        payload: &serde_json::Value,
    ) -> Result<()> {
        let connection = self.telegram_connection()?.ok_or_else(|| {
            AppError::new(
                "telegram_disabled",
                "Enable the saved Telegram receiver before receiving commands.",
            )
        })?;
        if let Some(source) = source.filter(|name| !name.is_empty()) {
            let (channel, _) = self.telegram_notification_channel(&connection.channel_id)?;
            if channel.config.name != source || channel.revision != connection.channel_revision {
                return Err(changed());
            }
        }
        let update = parse_update(payload)?;
        let next_offset = Some(update.update_id + 1);
        self.telegram_admit(
            &connection,
            TelegramBatch {
                updates: vec![update],
                next_offset,
            },
        )?;
        self.messaging_wakeup.notify_one();
        Ok(())
    }

    /// A nonblocking receive cycle for service tests and hosts that explicitly
    /// drive the receiver. Production hosts use the same cycle with long polling.
    pub async fn process_telegram_commands(self: &Arc<Self>) -> Result<u32> {
        self.telegram_cycle(0).await
    }

    async fn telegram_poll(
        &self,
        connection: &TelegramConnection,
        offset: Option<i64>,
        wait: u32,
    ) -> Result<TelegramBatch> {
        let poll = connection.transport.get_updates(offset, wait);
        tokio::pin!(poll);
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                result = &mut poll => {
                    if !connection.current(self)? { return Err(changed()); }
                    return result;
                },
                _ = interval.tick() => { if !connection.current(self)? { return Err(changed()); } }
            }
        }
    }

    async fn telegram_cycle(self: &Arc<Self>, wait: u32) -> Result<u32> {
        let _permit = self
            .messaging_gate
            .acquire()
            .await
            .map_err(|_| AppError::new("internal", "Telegram receiver is unavailable."))?;
        let Some(connection) = self.telegram_connection()? else {
            return Ok(0);
        };
        let mut runtime = self
            .db
            .get::<Runtime>("telegram_runtime", "main")?
            .filter(|runtime| {
                runtime.receiver_revision == connection.revision
                    && runtime.channel_revision == connection.channel_revision
            })
            .unwrap_or_else(|| Runtime {
                receiver_revision: connection.revision.clone(),
                channel_revision: connection.channel_revision.clone(),
                ..Default::default()
            });
        let result = self.telegram_receive(&connection, &mut runtime, wait).await;
        runtime.polling = false;
        runtime.error_code = result.as_ref().err().map(safe_code);
        // Revoked snapshots may finish local journals but cannot publish status
        // over the receiver that replaced them.
        if connection.current(self)? {
            connection.guard(self, || self.db.put("telegram_runtime", "main", &runtime))?;
        }
        result
    }

    async fn telegram_receive(
        self: &Arc<Self>,
        connection: &TelegramConnection,
        runtime: &mut Runtime,
        wait: u32,
    ) -> Result<u32> {
        if runtime.bot.is_none() {
            let bot = connection.transport.get_me().await?;
            connection.guard(self, || {
                runtime.bot = Some(TelegramConnectionTest {
                    bot_id: bot.id,
                    bot_username: bot.username,
                });
                self.db.put("telegram_runtime", "main", runtime)
            })?;
        }
        let bot = runtime
            .bot
            .as_ref()
            .ok_or_else(changed)?
            .bot_username
            .clone();
        self.telegram_send_pending(connection).await?;
        let mut processed = self.telegram_process_pending(connection, &bot).await?;
        if runtime.webhook_checked_at.is_some_and(|checked| {
            let age = chrono::Utc::now()
                .signed_duration_since(checked)
                .num_seconds();
            (0..60).contains(&age)
        }) {
            return Ok(processed);
        }
        runtime.webhook_checked_at = None;
        let cursor = self
            .db
            .get::<Cursor>("telegram_cursors", &connection.channel_revision)?
            .unwrap_or_default();
        runtime.polling = true;
        runtime.error_code = None;
        connection.guard(self, || self.db.put("telegram_runtime", "main", runtime))?;
        let batch = match self
            .telegram_poll(connection, cursor.next_offset, wait)
            .await
        {
            Ok(batch) => batch,
            Err(error) if error.code == "telegram_conflict" => {
                if connection
                    .transport
                    .webhook_enabled()
                    .await
                    .unwrap_or(false)
                    && connection.current(self)?
                {
                    runtime.webhook_checked_at = Some(chrono::Utc::now());
                    return Ok(processed);
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        runtime.polling = false;
        runtime.last_poll_at = Some(now());
        self.telegram_admit(connection, batch)?;
        processed += self.telegram_process_pending(connection, &bot).await?;
        Ok(processed)
    }

    async fn telegram_process_pending(
        self: &Arc<Self>,
        connection: &TelegramConnection,
        bot: &str,
    ) -> Result<u32> {
        let mut processed = 0;
        for mut action in self.telegram_pending_actions()? {
            if action.receiver_revision != connection.revision
                || action.channel_revision != connection.channel_revision
                || !connection.authorized(&action.history.chat_id, &action.history.user_id)
            {
                action.history.state = TelegramActionState::Rejected;
                action.history.error_code = Some("telegram_changed".into());
                action.event = None;
                self.telegram_finish_action(&mut action, None, vec![])?;
                continue;
            }
            // A durable running marker precedes all domain actions. A crash
            // after this point requires review, even when no reply was sent.
            connection.guard(self, || {
                action.history.state = TelegramActionState::Running;
                self.db.put("telegram_actions", &action.history.id, &action)
            })?;
            let outcome = self
                .telegram_conversation(connection, bot, &mut action)
                .await;
            if !connection.current(self)? {
                action.history.state = TelegramActionState::Review;
                action.history.error_code = Some("telegram_changed".into());
                action.event = None;
                self.telegram_finish_action(&mut action, None, vec![])?;
                return Err(changed());
            }
            let mut replies = Vec::new();
            if let Some(TelegramEvent::Callback { callback_id, .. }) = &action.event {
                let mut ack = Reply::for_action(&action, String::new());
                ack.callback_id = Some(callback_id.clone());
                replies.push(ack);
            }
            let session = match outcome {
                Ok(session) => {
                    action.history.state = TelegramActionState::Completed;
                    let (text, keyboard) = render::render(&session);
                    let mut reply = Reply::for_action(&action, text);
                    reply.keyboard = keyboard;
                    reply.session_id = Some(session.id.clone());
                    reply.view_id = Some(session.view_id.clone());
                    reply.message_id = session.message_id.clone();
                    replies.push(reply);
                    Some(session)
                }
                Err(error) => {
                    let rejected = matches!(
                        error.code.as_str(),
                        "telegram_session" | "telegram_request" | "telegram_unauthorized"
                    );
                    let mutation = matches!(&action.event, Some(TelegramEvent::Callback {data,..}) if matches!(data.split(':').nth(3),Some("confirm" | "search")));
                    let definite = matches!(
                        error.code.as_str(),
                        "duplicate"
                            | "subscription_exists"
                            | "subscription_changed"
                            | "download_destination_changed"
                            | "download_connection_changed"
                            | "telegram_selection_changed"
                    );
                    action.history.state = if rejected {
                        TelegramActionState::Rejected
                    } else if mutation && !definite {
                        TelegramActionState::Review
                    } else {
                        TelegramActionState::Failed
                    };
                    action.history.error_code = Some(safe_code(&error));
                    // Do not speak in a group in response to unaddressed text.
                    let unaddressed = matches!(&action.event,Some(TelegramEvent::Text {chat,..}) if chat.kind != TelegramChatKind::Private)
                        && rejected;
                    if !unaddressed {
                        let language = self.settings()?.language;
                        let text = if action.history.state == TelegramActionState::Review {
                            phrase(&language,"This operation may have completed. Review its download, subscription and Telegram command history in the app before trying again.","此次操作可能已完成。重试前，请在应用中检查下载、订阅和 Telegram 命令历史。").into()
                        } else {
                            error_text(&language, &error)
                        };
                        replies.push(Reply::for_action(&action, text));
                    }
                    None
                }
            };
            action.event = None;
            if let Err(error) = connection.guard(self, || {
                self.telegram_finish_action(&mut action, session.as_ref(), replies)
            }) {
                if error.code != "telegram_changed" {
                    return Err(error);
                }
                action.history.state = TelegramActionState::Review;
                action.history.error_code = Some("telegram_changed".into());
                self.telegram_finish_action(&mut action, None, vec![])?;
                return Err(error);
            }
            processed += 1;
            // Publish each view before the next already-admitted callback uses
            // its original message identity. Delivery errors never replay actions.
            self.telegram_send_pending(connection).await?;
        }
        Ok(processed)
    }

    async fn telegram_send_pending(&self, connection: &TelegramConnection) -> Result<()> {
        let mut replies = self.db.list::<Reply>("telegram_replies")?;
        replies.retain(|reply| reply.state == TelegramReplyState::Pending);
        replies.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        for mut reply in replies {
            let mut valid = reply.receiver_revision == connection.revision
                && reply.channel_revision == connection.channel_revision
                && connection.authorized(&reply.chat_id, &reply.user_id)
                && connection.current(self)?;
            if let Some(id) = &reply.session_id {
                valid &= self
                    .db
                    .get::<super::session::Session>("telegram_sessions", id)?
                    .is_some_and(|session| {
                        Some(&session.view_id) == reply.view_id.as_ref()
                            && session.chat_id == reply.chat_id
                            && session.user_id == reply.user_id
                            && chrono::DateTime::parse_from_rfc3339(&session.expires_at)
                                .is_ok_and(|time| time > chrono::Utc::now())
                    });
            }
            if !valid {
                reply.state = TelegramReplyState::Cancelled;
                reply.error_code = Some("telegram_changed".into());
                self.telegram_record_reply(&reply, None)?;
                continue;
            }
            connection.guard(self, || {
                reply.state = TelegramReplyState::Sending;
                self.telegram_record_reply(&reply, None)
            })?;
            // No retry, and no send fallback after an ambiguous edit. A durable
            // Sending entry becomes Uncertain during startup recovery.
            let result: Result<Option<TelegramMessage>> = if let Some(callback) = &reply.callback_id
            {
                connection
                    .transport
                    .answer_callback(callback, None)
                    .await
                    .map(|()| None)
            } else if let Some(message) = &reply.message_id {
                connection
                    .transport
                    .edit_message(&reply.chat_id, message, &reply.text, &reply.keyboard)
                    .await
                    .map(Some)
            } else {
                connection
                    .transport
                    .send_message(&reply.chat_id, &reply.text, &reply.keyboard)
                    .await
                    .map(Some)
            };
            let message = match result {
                Ok(message) => {
                    reply.state = TelegramReplyState::Sent;
                    message
                }
                Err(error) => {
                    reply.state = if error.code == "telegram_uncertain" {
                        TelegramReplyState::Uncertain
                    } else {
                        TelegramReplyState::Failed
                    };
                    reply.error_code = Some(safe_code(&error));
                    None
                }
            };
            self.telegram_record_reply(&reply, message)?;
        }
        Ok(())
    }

    pub async fn run_telegram_worker(self: Arc<Self>) {
        let mut failures = 0_u32;
        loop {
            match self.telegram_cycle(25).await {
                Ok(_) => failures = 0,
                Err(error) => {
                    failures = failures.saturating_add(1);
                    tracing::warn!(code=%safe_code(&error),"Telegram receiver cycle deferred");
                }
            }
            let enabled = self.telegram_connection().ok().flatten().is_some();
            let delay = if failures > 0 {
                (1_u64 << failures.min(6)).min(60)
            } else if enabled {
                1
            } else {
                5
            };
            tokio::select! {
                _ = self.messaging_wakeup.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(delay)) => {},
            }
        }
    }
}
