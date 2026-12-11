//! Participant-bound choices. Callback strings are references, never commands
//! that can supply provider IDs, filesystem paths or arbitrary operations.
use super::{
    config::TelegramConnection,
    session::{Intent, Session, View},
    store::Envelope,
    telegram::{TelegramChatKind, TelegramEvent},
};
use crate::{
    models::*,
    service::{id, now},
    AppError, Engine, Result,
};
use std::{future::Future, sync::Arc, time::Duration};

pub(super) fn stale() -> AppError {
    AppError::new(
        "telegram_session",
        "This choice has expired or changed. Start a fresh conversation.",
    )
}

fn request() -> AppError {
    AppError::new("telegram_request", "Use a displayed choice or start a new title search. Downloads and subscription changes require confirmation.")
}

pub(super) fn phrase<'a>(language: &str, english: &'a str, chinese: &'a str) -> &'a str {
    if language.starts_with("zh") {
        chinese
    } else {
        english
    }
}

fn done(message: impl Into<String>) -> View {
    View::Done {
        message: message.into(),
    }
}

fn callback(value: &str) -> Result<(&str, &str, &str, usize)> {
    let parts: Vec<_> = value.split(':').collect();
    if value.len() > 64
        || parts.len() != 5
        || parts[0] != "mp"
        || !uuid::Uuid::parse_str(parts[1]).is_ok_and(|id| id.to_string() == parts[1])
        || parts[2].len() != 8
        || !parts[2].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(stale());
    }
    let index = parts[4].parse::<usize>().map_err(|_| stale())?;
    if index > 999 || index.to_string() != parts[4] {
        return Err(stale());
    }
    Ok((parts[1], parts[2], parts[3], index))
}

/// In groups every command must explicitly address this bot, avoiding responses
/// to ordinary group conversation or commands intended for a different bot.
fn addressed(text: &str, kind: TelegramChatKind, bot: &str) -> Result<String> {
    let mut words: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
    let Some(first) = words.first_mut() else {
        return Err(request());
    };
    let mut mentioned = false;
    if first.starts_with('/') {
        if let Some((command, target)) = first.split_once('@') {
            if !target.eq_ignore_ascii_case(bot) {
                return Err(request());
            }
            let command = command.to_string();
            *first = command;
            mentioned = true;
        }
    }
    let mention = format!("@{bot}");
    words.retain(|word| {
        if word.eq_ignore_ascii_case(&mention) {
            mentioned = true;
            false
        } else {
            true
        }
    });
    if kind != TelegramChatKind::Private && !mentioned {
        return Err(request());
    }
    Ok(words.join(" "))
}

impl Engine {
    /// Only read operations may be dropped on revocation. Mutations run through
    /// guarded application services and must finish their durable journals.
    async fn telegram_read<T>(
        &self,
        connection: &TelegramConnection,
        read: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        tokio::pin!(read);
        let mut interval = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                result = &mut read => {
                    if !connection.current(self)? { return Err(AppError::new("telegram_changed", "Telegram receiver changed.")); }
                    return result;
                },
                _ = interval.tick() => {
                    if !connection.current(self)? { return Err(AppError::new("telegram_changed", "Telegram receiver changed.")); }
                }
            }
        }
    }

    fn telegram_session(
        &self,
        connection: &TelegramConnection,
        action: &Envelope,
        language: String,
        view: View,
    ) -> Session {
        Session {
            id: id(),
            view_id: uuid::Uuid::new_v4().simple().to_string()[..8].into(),
            receiver_revision: connection.revision.clone(),
            channel_revision: connection.channel_revision.clone(),
            chat_id: action.history.chat_id.clone(),
            user_id: action.history.user_id.clone(),
            language,
            created_at: now(),
            expires_at: (chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339(),
            message_id: None,
            view,
        }
    }

    fn telegram_valid_session(
        &self,
        connection: &TelegramConnection,
        action: &Envelope,
        session: &Session,
    ) -> bool {
        session.receiver_revision == connection.revision
            && session.channel_revision == connection.channel_revision
            && session.chat_id == action.history.chat_id
            && session.user_id == action.history.user_id
            && chrono::DateTime::parse_from_rfc3339(&session.expires_at)
                .is_ok_and(|time| time > chrono::Utc::now())
    }

    fn telegram_latest_session(
        &self,
        connection: &TelegramConnection,
        action: &Envelope,
    ) -> Result<Session> {
        let mut sessions = self.db.list::<Session>("telegram_sessions")?;
        sessions.retain(|session| self.telegram_valid_session(connection, action, session));
        sessions.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        sessions.into_iter().next().ok_or_else(stale)
    }

    fn telegram_consume_view(
        &self,
        connection: &TelegramConnection,
        session: &Session,
        action: &mut Envelope,
        verb: &str,
    ) -> Result<()> {
        connection.guard(self, || {
            self.db.write_once(|tx| {
                let mut saved = tx
                    .get::<Session>("telegram_sessions", &session.id)?
                    .ok_or_else(stale)?;
                if saved.view_id != session.view_id || saved.expires_at != session.expires_at {
                    return Err(stale());
                }
                // Consume before awaiting a domain action. If it fails or the process
                // stops, this confirmation cannot be reused as a new update.
                saved.expires_at = now();
                crate::db::write_document(tx, "telegram_sessions", &saved.id, &saved)?;
                action.history.session_id = Some(session.id.clone());
                if matches!(verb, "confirm" | "search") {
                    action.history.subscription_id = match &session.view {
                        View::Subscribe { subscription } => Some(subscription.id.clone()),
                        View::Subscription { entry } | View::Delete { entry } => {
                            Some(entry.id.clone())
                        }
                        _ => None,
                    };
                }
                crate::db::write_document(tx, "telegram_actions", &action.history.id, action)?;
                Ok(())
            })
        })
    }

    pub(super) async fn telegram_conversation(
        self: &Arc<Self>,
        connection: &TelegramConnection,
        bot: &str,
        action: &mut Envelope,
    ) -> Result<Session> {
        let event = action.event.clone().ok_or_else(request)?;
        match event {
            TelegramEvent::Callback {
                message_id, data, ..
            } => {
                let (id, view_id, verb, index) = callback(&data)?;
                let mut session = self
                    .db
                    .get::<Session>("telegram_sessions", id)?
                    .ok_or_else(stale)?;
                if !self.telegram_valid_session(connection, action, &session)
                    || session.view_id != view_id
                    || session.message_id.as_deref() != Some(message_id.as_str())
                {
                    return Err(stale());
                }
                self.telegram_consume_view(connection, &session, action, verb)?;
                self.telegram_transition(connection, &mut session, verb, index, action)
                    .await?;
                Ok(session)
            }
            TelegramEvent::Text { chat, text, .. } => {
                let text = addressed(&text, chat.kind, bot)?;
                if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
                    let mut session = self.telegram_latest_session(connection, action)?;
                    let number = text.parse::<usize>().map_err(|_| request())?;
                    // Resource index `0` is automatic selection across the saved
                    // list, not page slot zero. Manual choices remain `1`–`8`.
                    let (verb, index) = if number == 0 {
                        if !matches!(session.view, View::Resources { .. }) {
                            return Err(request());
                        }
                        ("auto", 0)
                    } else {
                        let page = match &session.view {
                            View::Media { page, .. }
                            | View::Seasons { page, .. }
                            | View::Resources { page, .. }
                            | View::Destinations { page, .. } => *page * 8,
                            View::Subscriptions { page, .. } => *page * 6,
                            _ => return Err(request()),
                        };
                        let limit = if matches!(session.view, View::Subscriptions { .. }) {
                            6
                        } else {
                            8
                        };
                        if number > limit {
                            return Err(request());
                        }
                        ("select", page + number - 1)
                    };
                    // A text response publishes a new message. Old buttons are
                    // invalidated by the fresh view and original-message check.
                    self.telegram_consume_view(connection, &session, action, verb)?;
                    session.message_id = None;
                    self.telegram_transition(connection, &mut session, verb, index, action)
                        .await?;
                    return Ok(session);
                }
                let language = self.settings()?.language;
                let (command, tail) = text.split_once(' ').unwrap_or((&text, ""));
                let view = match command.to_ascii_lowercase().as_str() {
                    "/help" | "/start" | "帮助" => done(phrase(&language,
                        "Send a movie or TV title to search. /search TITLE searches resources; /subscribe TITLE subscribes; /upgrade TITLE enables upgrades. /subscribes manages subscriptions. /downloading shows downloads. /cancel closes the conversation. Choose a displayed button or a page-relative number; 0 auto-selects the best matching resource and may save a subscription for remaining coverage. Every download, subscription or deletion requires its own confirmation.",
                        "发送电影或电视剧名称开始搜索。/search 名称 搜索资源；/subscribe 名称 创建订阅；/upgrade 名称 创建洗版订阅。/subscribes 管理订阅；/downloading 查看下载；/cancel 取消会话。点击按钮或输入当前页的序号，输入 0 自动选择最优匹配资源，并可能为剩余缺口保存订阅。下载、订阅和删除均需单独确认。")),
                    "/cancel" | "取消" => done(phrase(&language, "Conversation cancelled.", "已取消会话。")),
                    "/subscribes" | "订阅列表" => self.telegram_subscription_list()?,
                    "/downloading" | "下载列表" => self.telegram_download_view(&language)?,
                    _ => {
                        let (intent, query) = match command.to_ascii_lowercase().as_str() {
                            "/search" | "搜索" | "下载" => (Intent::Research, tail),
                            "/subscribe" | "订阅" => (Intent::Subscribe, tail),
                            "/upgrade" | "洗版" => (Intent::Upgrade, tail),
                            "/noai" => (Intent::Search, tail),
                            _ if command.starts_with('/') => return Err(request()),
                            _ => (Intent::Search, text.as_str()),
                        };
                        if query.trim().is_empty() { return Err(request()); }
                        let candidates = self.telegram_read(connection, self.telegram_media(query, &language)).await?;
                        let season_hint = self.recognition_words(&[])?.recognize(query)?.season;
                        View::Media { intent, query: query.into(), candidates, page: 0, season_hint }
                    }
                };
                Ok(self.telegram_session(connection, action, language, view))
            }
        }
    }

    fn telegram_subscription_list(&self) -> Result<View> {
        let mut entries = self.subscriptions()?;
        entries.sort_by(|a, b| a.media.title.cmp(&b.media.title).then(a.id.cmp(&b.id)));
        entries.truncate(1000);
        Ok(View::Subscriptions { entries, page: 0 })
    }

    /// After an automatic download, subscribe only when shared coverage still has gaps.
    async fn telegram_auto_fallback_subscription(
        &self,
        connection: &TelegramConnection,
        media: &Media,
        season: Option<u32>,
        language: &str,
        action: &mut Envelope,
    ) -> Result<View> {
        if !self
            .telegram_coverage_incomplete(media, season, language)
            .await?
        {
            return Ok(done(phrase(
                language,
                "Download submitted. Use /downloading or the app to view progress.",
                "已提交下载，可使用 /downloading 或应用查看进度。",
            )));
        }
        let subscription = self.telegram_subscription(media.clone(), season, false)?;
        match self.telegram_create_subscription(connection, &subscription) {
            Ok(()) => {
                action.history.subscription_id = Some(subscription.id);
                Ok(done(phrase(
                    language,
                    "Download submitted. Remaining coverage was saved as a subscription. Use /subscribes to manage it.",
                    "已提交下载，并为剩余缺口保存了订阅。可使用 /subscribes 管理。",
                )))
            }
            Err(error) if error.code == "subscription_exists" => Ok(done(phrase(
                language,
                "Download submitted. Remaining coverage is already subscribed. Use /subscribes to manage it.",
                "已提交下载，剩余缺口已有订阅。可使用 /subscribes 管理。",
            ))),
            Err(error) => Err(error),
        }
    }

    fn telegram_download_view(&self, language: &str) -> Result<View> {
        let mut lines = vec![phrase(language, "Downloads", "下载任务").to_owned()];
        let history = self.download_history()?;
        for task in history
            .tasks
            .iter()
            .filter(|task| {
                !matches!(
                    task.state,
                    DownloadTaskState::Retired | DownloadTaskState::Failed
                )
            })
            .take(20)
        {
            let status = match task.state {
                DownloadTaskState::Completed => phrase(language, "Completed", "已完成"),
                DownloadTaskState::Paused => phrase(language, "Paused", "已暂停"),
                DownloadTaskState::Checking => phrase(language, "Checking", "校验中"),
                DownloadTaskState::Moving => phrase(language, "Moving", "移动中"),
                DownloadTaskState::Downloading => phrase(language, "Downloading", "下载中"),
                DownloadTaskState::Submitting | DownloadTaskState::Awaiting => {
                    phrase(language, "Waiting", "等待中")
                }
                _ => phrase(language, "Review in the app", "请在应用中检查"),
            };
            let title: String = task.release_title.chars().take(100).collect();
            let progress = if task.progress.is_finite() {
                task.progress.clamp(0.0, 1.0) * 100.0
            } else {
                0.0
            };
            lines.push(format!("{title} · {progress:.0}% · {status}"));
        }
        if lines.len() == 1 {
            lines.push(phrase(language, "No downloads yet.", "暂无下载任务。").into());
        }
        Ok(done(lines.join("\n")))
    }

    async fn telegram_selected_media(
        &self,
        connection: &TelegramConnection,
        media: Media,
        season: Option<u32>,
        intent: Intent,
        language: &str,
    ) -> Result<View> {
        if matches!(intent, Intent::Subscribe | Intent::Upgrade) {
            return Ok(View::Subscribe {
                subscription: self.telegram_subscription(
                    media,
                    season,
                    intent == Intent::Upgrade,
                )?,
            });
        }
        let resources = self
            .telegram_read(
                connection,
                self.telegram_resources(&media, season, intent == Intent::Research, language),
            )
            .await?;
        Ok(View::Resources {
            media,
            season,
            resources,
            page: 0,
        })
    }

    async fn telegram_transition(
        self: &Arc<Self>,
        connection: &TelegramConnection,
        session: &mut Session,
        verb: &str,
        index: usize,
        action: &mut Envelope,
    ) -> Result<()> {
        let language = session.language.clone();
        if matches!(
            verb,
            "cancel" | "list" | "downloads" | "confirm" | "delete" | "search" | "refresh" | "auto"
        ) && index != 0
        {
            return Err(request());
        }
        let view = match verb {
            "cancel" => done(phrase(&language, "Conversation cancelled.", "已取消会话。")),
            "list" => self.telegram_subscription_list()?,
            "downloads" => self.telegram_download_view(&language)?,
            "auto" => match session.view.clone() {
                View::Resources {
                    media,
                    season,
                    resources,
                    ..
                } => {
                    let release = resources.first().ok_or_else(request)?.clone();
                    let choices = self.telegram_destinations(&release, &media)?;
                    View::Destinations {
                        media,
                        season,
                        release,
                        choices,
                        page: 0,
                        automatic: true,
                    }
                }
                _ => return Err(request()),
            },
            "prev" | "next" => {
                let mut view = session.view.clone();
                let (page, total, size) = match &mut view {
                    View::Media {
                        page, candidates, ..
                    } => (page, candidates.len(), 8),
                    View::Seasons { page, seasons, .. } => (page, seasons.len(), 8),
                    View::Resources {
                        page, resources, ..
                    } => (page, resources.len(), 8),
                    View::Destinations { page, choices, .. } => (page, choices.len(), 8),
                    View::Subscriptions { page, entries } => (page, entries.len(), 6),
                    _ => return Err(request()),
                };
                if index > total.saturating_sub(1) / size
                    || if verb == "prev" {
                        page.checked_sub(1) != Some(index)
                    } else {
                        page.checked_add(1) != Some(index)
                    }
                {
                    return Err(request());
                }
                *page = index;
                view
            }
            "select" => match session.view.clone() {
                View::Media {
                    intent,
                    candidates,
                    season_hint,
                    ..
                } => {
                    let media = candidates.get(index).ok_or_else(request)?.clone();
                    if media.kind == "tv" {
                        let seasons = self
                            .telegram_read(connection, self.telegram_seasons(&media, &language))
                            .await?;
                        if let Some(season) = season_hint {
                            if !seasons.contains(&season) {
                                return Err(request());
                            }
                            self.telegram_selected_media(
                                connection,
                                media,
                                Some(season),
                                intent,
                                &language,
                            )
                            .await?
                        } else {
                            View::Seasons {
                                intent,
                                media,
                                seasons,
                                page: 0,
                            }
                        }
                    } else {
                        self.telegram_selected_media(connection, media, None, intent, &language)
                            .await?
                    }
                }
                View::Seasons {
                    intent,
                    media,
                    seasons,
                    ..
                } => {
                    let season = *seasons.get(index).ok_or_else(request)?;
                    self.telegram_selected_media(connection, media, Some(season), intent, &language)
                        .await?
                }
                View::Resources {
                    media,
                    season,
                    resources,
                    ..
                } => {
                    let release = resources.get(index).ok_or_else(request)?.clone();
                    let choices = self.telegram_destinations(&release, &media)?;
                    View::Destinations {
                        media,
                        season,
                        release,
                        choices,
                        page: 0,
                        automatic: false,
                    }
                }
                View::Destinations {
                    media,
                    season,
                    release,
                    choices,
                    automatic,
                    ..
                } => {
                    let destination = choices.get(index).ok_or_else(request)?.clone();
                    View::Download {
                        media,
                        season,
                        release,
                        destination,
                        automatic,
                    }
                }
                View::Subscriptions { entries, .. } => View::Subscription {
                    entry: entries.get(index).ok_or_else(request)?.clone(),
                },
                _ => return Err(request()),
            },
            "confirm" => match session.view.clone() {
                View::Download {
                    media,
                    season,
                    release,
                    destination,
                    automatic,
                } => {
                    let job = self
                        .telegram_submit(connection, media.clone(), season, release, destination)
                        .await?;
                    action.history.job_id = Some(job.id);
                    if automatic {
                        self.telegram_auto_fallback_subscription(
                            connection, &media, season, &language, action,
                        )
                        .await?
                    } else {
                        done(phrase(
                            &language,
                            "Download submitted. Use /downloading or the app to view progress.",
                            "已提交下载，可使用 /downloading 或应用查看进度。",
                        ))
                    }
                }
                View::Subscribe { subscription } => {
                    self.telegram_create_subscription(connection, &subscription)?;
                    action.history.subscription_id = Some(subscription.id);
                    done(phrase(
                        &language,
                        "Subscription saved. Use /subscribes to manage subscriptions.",
                        "已保存订阅，可使用 /subscribes 管理。",
                    ))
                }
                View::Delete { entry } => {
                    self.telegram_delete_subscription(connection, &entry)?;
                    action.history.subscription_id = Some(entry.id);
                    done(phrase(&language, "Subscription deleted.", "已删除订阅。"))
                }
                _ => return Err(request()),
            },
            "delete" => match &session.view {
                View::Subscription { entry } => View::Delete {
                    entry: entry.clone(),
                },
                _ => return Err(request()),
            },
            "search" => match &session.view {
                View::Subscription { entry } => {
                    let job = self.telegram_search_subscription(connection, entry)?;
                    action.history.job_id = Some(job.id);
                    action.history.subscription_id = Some(entry.id.clone());
                    done(phrase(
                        &language,
                        "Subscription search started. Review its durable job in the app.",
                        "已开始订阅搜索，可在应用中查看任务。",
                    ))
                }
                _ => return Err(request()),
            },
            "refresh" => match &session.view {
                View::Subscriptions { .. } => self.telegram_subscription_list()?,
                View::Subscription { entry } => View::Subscription {
                    entry: self
                        .subscriptions()?
                        .into_iter()
                        .find(|saved| saved.id == entry.id)
                        .ok_or_else(stale)?,
                },
                _ => return Err(request()),
            },
            _ => return Err(request()),
        };
        session.fresh_view(view);
        Ok(())
    }
}
