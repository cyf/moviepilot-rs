use super::{enqueue_notification, key, positive_id, voce_target};
use crate::{
    agent::AgentState,
    models::{Notification, NotificationChannel, NotificationChannelKind, NotificationCredential},
    service::{lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const MESSAGES: &str = "notification_inbound";

#[derive(Deserialize, Serialize)]
struct Message {
    id: String,
    channel: String,
    revision: String,
    session_id: String,
    created_at: String,
    text: Option<String>,
}

pub(crate) struct InboundMessage<'a> {
    pub source: &'a str,
    pub kind: NotificationChannelKind,
    pub actor: &'a str,
    pub group: Option<&'a str>,
    pub provider_token: Option<&'a str>,
    pub event: &'a str,
    pub text: &'a str,
}

impl Engine {
    pub(crate) fn admit_notification_message(&self, message: InboundMessage<'_>) -> Result<()> {
        let InboundMessage {
            source,
            kind,
            actor,
            group,
            provider_token,
            event,
            text,
        } = message;
        let _gate = lock(&self.notification_config_gate)?;
        let mut channels = self
            .db
            .list::<NotificationChannel>("notification_channels")?
            .into_iter()
            .filter(|channel| {
                channel.config.enabled
                    && channel.config.kind == kind
                    && (channel.config.id == source || channel.config.name == source)
            });
        let channel = channels
            .next()
            .filter(|_| channels.next().is_none())
            .ok_or_else(forbidden)?;
        let actor = match kind {
            NotificationChannelKind::SynologyChat => {
                let actor = positive_id(actor).ok_or_else(forbidden)?;
                if positive_id(&channel.config.target) != Some(actor) {
                    return Err(forbidden());
                }
                let provider_token = provider_token.ok_or_else(forbidden)?;
                let secret: NotificationCredential =
                    serde_json::from_str(&self.vault.get(&key(&channel))?)
                        .map_err(|_| forbidden())?;
                let supplied = Sha256::digest(provider_token);
                let expected = Sha256::digest(secret.token);
                if supplied
                    .iter()
                    .zip(expected)
                    .fold(0u8, |diff, (left, right)| diff | (left ^ right))
                    != 0
                {
                    return Err(forbidden());
                }
                actor.to_string()
            }
            NotificationChannelKind::VoceChat => {
                let actor = positive_id(actor).ok_or_else(forbidden)?;
                let (target, recipient) = voce_target(&channel.config.target)?;
                if (target == "send_to_user" && (recipient != actor || group.is_some()))
                    || (target == "send_to_group" && group.and_then(positive_id) != Some(recipient))
                {
                    return Err(forbidden());
                }
                actor.to_string()
            }
            NotificationChannelKind::Wechat => {
                if actor.is_empty()
                    || actor == "@all"
                    || actor.contains('|')
                    || actor != channel.config.target
                    || provider_token != Some(channel.revision.as_str())
                {
                    return Err(forbidden());
                }
                actor.to_owned()
            }
            NotificationChannelKind::Slack => {
                if !super::slack_socket::identifier(actor, ['U', 'W'])
                    || group != Some(channel.config.target.as_str())
                    || provider_token != Some(channel.revision.as_str())
                {
                    return Err(forbidden());
                }
                actor.to_owned()
            }
            NotificationChannelKind::Discord => {
                if positive_id(actor).is_none()
                    || group != Some(channel.config.target.as_str())
                    || provider_token != Some(channel.revision.as_str())
                {
                    return Err(forbidden());
                }
                actor.to_owned()
            }
            NotificationChannelKind::WechatClawBot => {
                let recipient = channel
                    .config
                    .target
                    .strip_prefix("user:")
                    .unwrap_or(&channel.config.target);
                if actor.is_empty()
                    || actor != recipient
                    || group.is_some()
                    || provider_token != Some(channel.revision.as_str())
                {
                    return Err(forbidden());
                }
                actor.to_owned()
            }
            _ => return Err(forbidden()),
        };
        let text = text.trim();
        if text.is_empty()
            || text.len() > 4096
            || text.starts_with('/')
            || text
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
            || event.is_empty()
            || event.len() > 256
        {
            return Err(AppError::new(
                "message_input",
                "Send a text message with a message ID.",
            ));
        }
        let id = hex::encode(Sha256::digest(format!(
            "{}\0{actor}\0{event}",
            channel.config.id
        )));
        let session_id = format!(
            "message-{}",
            hex::encode(Sha256::digest(format!(
                "{}\0{}\0{actor}",
                channel.config.id, channel.revision
            )))
        );
        self.db.write_once(|tx| {
            if tx.get_raw(MESSAGES, &id)?.is_some() {
                return Ok(());
            }
            let receipts = tx.list::<Message>(MESSAGES)?;
            if receipts
                .iter()
                .filter(|receipt| receipt.text.is_some())
                .count()
                >= 64
            {
                return Err(AppError::new(
                    "message_busy",
                    "The incoming message queue is full.",
                ));
            }
            if receipts.len() >= 1024 {
                if let Some(receipt) = receipts
                    .iter()
                    .filter(|receipt| receipt.text.is_none())
                    .min_by(|left, right| left.created_at.cmp(&right.created_at))
                {
                    tx.delete(MESSAGES, &receipt.id)?;
                }
            }
            tx.put(
                MESSAGES,
                &id,
                &Message {
                    id: id.clone(),
                    channel: channel.config.id,
                    revision: channel.revision,
                    session_id,
                    created_at: now(),
                    text: Some(text.to_owned()),
                },
            )
        })?;
        self.notification_wakeup.notify_one();
        Ok(())
    }

    pub(super) fn process_inbound_messages(self: &Arc<Self>) -> Result<()> {
        let mut messages = self
            .db
            .list::<Message>(MESSAGES)?
            .into_iter()
            .filter(|message| message.text.is_some())
            .collect::<Vec<_>>();
        messages.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then(left.id.cmp(&right.id))
        });
        for mut message in messages {
            let channel = self
                .db
                .get::<NotificationChannel>("notification_channels", &message.channel)?;
            let Some(channel) = channel
                .filter(|channel| channel.config.enabled && channel.revision == message.revision)
            else {
                message.text = None;
                self.db.put(MESSAGES, &message.id, &message)?;
                continue;
            };
            let session =
                match self.inbound_agent_session(&message.session_id, &channel.config.name) {
                    Ok(session) => session,
                    Err(error) if error.code == "model_selection" => return Ok(()),
                    Err(error) => return Err(error),
                };
            if matches!(
                session.state,
                AgentState::Running | AgentState::AwaitingApproval
            ) {
                continue;
            }
            if let Some(index) = session
                .messages
                .iter()
                .position(|entry| entry.id == message.id)
            {
                let reply = session.messages[index + 1..]
                    .iter()
                    .take_while(|entry| entry.role != "user")
                    .find(|entry| {
                        entry.role == "assistant" && !entry.incomplete && !entry.text.is_empty()
                    });
                let notification = reply.map(|reply| Notification {
                    id: format!("reply-{}", message.id),
                    level: "info".into(),
                    message: reply.text.clone(),
                    localized_message: None,
                    artwork: None,
                    created_at: now(),
                });
                message.text = None;
                self.db.write_once(|tx| {
                    if let Some(notification) = &notification {
                        let current = tx.get::<NotificationChannel>(
                            "notification_channels",
                            &message.channel,
                        )?;
                        if current.is_some_and(|current| {
                            current.config.enabled && current.revision == message.revision
                        }) {
                            enqueue_notification(tx, notification, Some(&message.channel))?;
                        }
                    }
                    tx.put(MESSAGES, &message.id, &message)
                })?;
            } else if let Some(text) = message.text.as_deref() {
                match self.send_channel_agent_message(&session, text, &message.id) {
                    Ok(_) => {}
                    Err(error) if matches!(error.code.as_str(), "agent_busy" | "agent_changed") => {
                    }
                    Err(error) => {
                        message.text = None;
                        self.db.put(MESSAGES, &message.id, &message)?;
                        tracing::warn!(code = %error.code, "Incoming message could not start");
                    }
                }
            }
        }
        Ok(())
    }
}

fn forbidden() -> AppError {
    AppError::new(
        "message_forbidden",
        "This channel or sender is unavailable.",
    )
}
