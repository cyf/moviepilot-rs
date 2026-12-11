use crate::{
    cache::CachePolicy,
    metadata::bounded_bytes,
    models::*,
    providers::{endpoint, NotificationProvider},
    AppError, Result,
};
use async_trait::async_trait;
use base64::Engine as _;
use reqwest::{header::HeaderValue, Client, RequestBuilder};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(super) struct CachedToken {
    pub value: String,
    pub expires: Instant,
}
type TokenKey = (u64, u64, String);
type Tokens = moka::sync::Cache<TokenKey, CachedToken>;

#[derive(Default)]
struct TokenCoordination {
    gate: tokio::sync::Mutex<()>,
    version: AtomicU64,
}

pub(super) struct TokenSlot {
    local: tokio::sync::Mutex<Option<CachedToken>>,
    coordination: Arc<TokenCoordination>,
    values: Tokens,
    policy: Arc<CachePolicy>,
    generation: Option<u64>,
    epoch: Arc<AtomicU64>,
    accepted_epoch: u64,
    accepted_version: u64,
    revision: String,
}

pub(super) struct TokenGuard<'a> {
    slot: &'a TokenSlot,
    local: tokio::sync::MutexGuard<'a, Option<CachedToken>>,
    _coordination: tokio::sync::MutexGuard<'a, ()>,
}

impl TokenSlot {
    fn current(&self) -> bool {
        self.generation.is_some_and(|generation| {
            self.policy.is_current(generation)
                && self.epoch.load(Ordering::Acquire) == self.accepted_epoch
                && self.coordination.version.load(Ordering::Acquire) == self.accepted_version
        })
    }

    fn key(&self) -> TokenKey {
        (
            self.generation.unwrap_or_default(),
            self.accepted_epoch,
            self.revision.clone(),
        )
    }

    pub(super) async fn lock(&self) -> TokenGuard<'_> {
        // Synchronization is operation state. Its identity survives cache
        // eviction and is shared by all active deliveries for this revision.
        let coordination = self.coordination.gate.lock().await;
        let mut local = self.local.lock().await;
        if self.current() {
            // Always reread shared state: another delivery may have rejected
            // and replaced a token since this delivery's previous chunk.
            *local = self.values.get(&self.key());
        }
        TokenGuard {
            slot: self,
            local,
            _coordination: coordination,
        }
    }
}

impl Deref for TokenGuard<'_> {
    type Target = Option<CachedToken>;

    fn deref(&self) -> &Self::Target {
        &self.local
    }
}

impl DerefMut for TokenGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.local
    }
}

impl Drop for TokenGuard<'_> {
    fn drop(&mut self) {
        if !self.slot.current() {
            return;
        }
        let key = self.slot.key();
        if let Some(token) = self
            .local
            .as_ref()
            .filter(|token| token.expires > Instant::now())
        {
            self.slot.values.insert(key.clone(), token.clone());
            // A settings/credential change may race publication. Old keys
            // remain inaccessible, and this check promptly removes their data.
            if !self.slot.current() {
                self.slot.values.invalidate(&key);
            }
        } else {
            self.slot.values.invalidate(&key);
        }
    }
}

pub(crate) struct TokenCache {
    values: Tokens,
    policy: Arc<CachePolicy>,
    epoch: Arc<AtomicU64>,
    coordination: Mutex<HashMap<String, Weak<TokenCoordination>>>,
}

impl TokenCache {
    pub(crate) fn new(policy: Arc<CachePolicy>) -> Self {
        Self {
            values: moka::sync::Cache::builder()
                .max_capacity(32)
                .time_to_live(Duration::from_secs(604800))
                .build(),
            policy,
            epoch: Arc::new(AtomicU64::new(0)),
            coordination: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn slot(&self, revision: &str) -> Result<TokenSlot> {
        let mut active = crate::service::lock(&self.coordination)?;
        active.retain(|_, coordination| coordination.strong_count() > 0);
        let coordination = active
            .get(revision)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let coordination = Arc::new(TokenCoordination::default());
                active.insert(revision.into(), Arc::downgrade(&coordination));
                coordination
            });
        let accepted_version = coordination.version.load(Ordering::Acquire);
        Ok(TokenSlot {
            local: tokio::sync::Mutex::new(None),
            coordination,
            values: self.values.clone(),
            policy: self.policy.clone(),
            generation: self.policy.generation(),
            epoch: self.epoch.clone(),
            accepted_epoch: self.epoch.load(Ordering::Acquire),
            accepted_version,
            revision: revision.into(),
        })
    }

    pub(crate) fn clear(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.values.invalidate_all();
    }

    pub(super) fn remove(&self, revision: &str) -> Result<()> {
        let active = crate::service::lock(&self.coordination)?;
        if let Some(coordination) = active.get(revision).and_then(Weak::upgrade) {
            coordination.version.fetch_add(1, Ordering::AcqRel);
        }
        if let Some(generation) = self.policy.generation() {
            self.values.invalidate(&(
                generation,
                self.epoch.load(Ordering::Acquire),
                revision.to_owned(),
            ));
        }
        for (key, _) in self.values.iter() {
            if key.2 == revision {
                self.values.invalidate(key.as_ref());
            }
        }
        Ok(())
    }
}

pub(super) struct HttpNotifications {
    pub(super) config: NotificationChannelConfig,
    pub(super) credential: NotificationCredential,
    pub(super) client: Client,
    pub(super) token: Option<TokenSlot>,
    pub(super) clawbot_context: Option<String>,
}
impl HttpNotifications {
    pub(super) fn new(
        config: NotificationChannelConfig,
        credential: NotificationCredential,
        token: Option<TokenSlot>,
    ) -> Result<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(config.timeout_seconds.into()))
            .connect_timeout(Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("MoviePilot-Desktop/0.1")
            .build()?;
        Ok(Self {
            config,
            credential,
            client,
            token,
            clawbot_context: None,
        })
    }
    pub(super) async fn request_bytes(
        &self,
        request: RequestBuilder,
        preparing: bool,
    ) -> Result<Vec<u8>> {
        self.request_data(request, preparing, false)
            .await
            .map(|(_, bytes)| bytes)
    }
    // Feishu's explicit token-expiry response may use HTTP 400/401 as well as 200.
    pub(super) async fn request_data(
        &self,
        request: RequestBuilder,
        preparing: bool,
        allow_rejection_body: bool,
    ) -> Result<(reqwest::StatusCode, Vec<u8>)> {
        let result = async {
            let response = request.send().await.map_err(|error| {
                if error.is_connect() {
                    AppError::retryable("connection", "Cannot connect to the notification service.")
                } else {
                    AppError::new("notification_uncertain", "The notification response was lost or timed out; delivery may have succeeded.")
                }
            })?;
            let status = response.status();
            if status.as_u16() == 429 { return Err(rate_limited()); }
            if !allow_rejection_body && [401, 403].contains(&status.as_u16()) { return Err(authentication()); }
            if status.is_server_error() || status.is_redirection() {
                return Err(AppError::new("notification_uncertain", "The notification service failed or redirected; delivery may have succeeded."));
            }
            if !allow_rejection_body && !status.is_success() { return Err(rejected()); }
            let bytes = bounded_bytes(response, 65536).await.map_err(|_| response_error())?;
            Ok((status, bytes))
        }.await;
        result.map_err(|error| {
            if preparing {
                preparation_error(error)
            } else {
                error
            }
        })
    }
    pub(super) async fn request_json(
        &self,
        request: RequestBuilder,
        preparing: bool,
    ) -> Result<Value> {
        let bytes = self.request_bytes(request, preparing).await?;
        serde_json::from_slice(&bytes).map_err(|_| {
            if preparing {
                preparation_error(response_error())
            } else {
                response_error()
            }
        })
    }

    async fn send_web_push(&self, notification: &Notification, language: &str) -> Result<()> {
        let subscription: web_push_native::WebPushBuilder =
            serde_json::from_str(&self.credential.webhook_url).map_err(|_| {
                AppError::new(
                    "notification_credentials",
                    "The saved Web Push subscription is invalid.",
                )
            })?;
        let key_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(&self.credential.token)
            .map_err(|_| {
                AppError::new(
                    "notification_credentials",
                    "The saved Web Push VAPID key is invalid.",
                )
            })?;
        let key = web_push_native::jwt_simple::algorithms::ES256KeyPair::from_bytes(&key_bytes)
            .map_err(|_| {
                AppError::new(
                    "notification_credentials",
                    "The saved Web Push VAPID key is invalid.",
                )
            })?;
        let body = message(notification, language);
        let fallback = || {
            json!({
                "title": "MoviePilot Desktop",
                "body": bounded_text(&body, 2400),
                "level": notification.level,
                "id": notification.id,
                "language": language,
            })
        };
        let payload = match &notification.localized_message {
            Some(LocalizedMessage::BrowserPush { payload }) => serde_json::to_vec(payload),
            _ => serde_json::to_vec(&fallback()),
        }
        .map_err(|_| response_error())?;
        let subject = if self.credential.app_id.trim().is_empty() {
            "mailto:moviepilot@localhost"
        } else {
            self.credential.app_id.as_str()
        };
        let builder = subscription
            .with_valid_duration(Duration::from_secs(604_800))
            .with_vapid(&key, subject);
        let request = builder.build(payload).map_err(|_| {
            AppError::new(
                "notification_credentials",
                "The Web Push subscription keys are invalid.",
            )
        })?;
        let uri = request.uri().to_string();
        let headers = request
            .headers()
            .iter()
            .map(|(name, value)| {
                Ok((
                    name.as_str().to_owned(),
                    value.to_str().map_err(|_| response_error())?.to_owned(),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let body = request.into_body();
        let mut outbound = self.client.post(uri).body(body);
        for (name, value) in headers {
            outbound = outbound.header(name.as_str(), value);
        }
        self.request_data(outbound, false, false).await.map(|_| ())
    }
}
pub(super) fn message(notification: &Notification, language: &str) -> String {
    if language != "zh-Hans" {
        return notification.message.clone();
    }
    use LocalizedMessage::*;
    match &notification.localized_message {
        Some(SiteLowRatio { site, ratio }) => {
            format!("站点 {site} 分享率较低：{ratio}。请继续做种并检查账号。")
        }
        Some(SiteUnread { site, count }) => {
            format!("站点 {site} 有 {count} 条未读消息，请打开站点收件箱查看。")
        }
        Some(SiteMessage {
            site,
            title,
            date,
            body,
        }) => format!("站点 {site} 消息\n{date}\n{title}\n{body}"),
        Some(PostprocessReview { title, code }) => format!("需要检查自动处理：{title}（{code}）"),
        Some(PostprocessCompleted { title }) => format!("自动处理已完成：{title}"),
        Some(DownloadAccepted) => "已发送到下载器。".into(),
        Some(DownloadCompleted { title }) => format!("下载已完成：{title}"),
        Some(DownloadNeedsReview { title, code }) => format!("下载需要检查：{title}（{code}）"),
        Some(ScrapeProgress { completed, total }) => format!("已刮削 {completed}/{total} 个文件"),
        Some(ScrapeBatchProgress {
            completed,
            total,
            failed,
        }) => format!("已完成 {completed}/{total} 个文件，{failed} 个待处理"),
        Some(Completed) => "已成功完成".into(),
        Some(Interrupted) => "应用退出时操作中断，请检查外部状态后重试。".into(),
        Some(Error { code, .. }) => format!("操作失败（{code}）"),
        Some(SubmissionUncertain { code, .. }) => {
            format!("提交状态不确定，请检查下载器后再重试。（{code}）")
        }
        Some(SubscriptionMatched { title }) => format!("订阅已匹配：{title}"),
        Some(SubscriptionCompleted { title }) => format!("订阅已完成并归档：{title}"),
        Some(SubscriptionFailed { title, code, .. }) => format!("订阅失败：{title}（{code}）"),
        Some(RefreshFailed { code, .. }) => format!("文件已整理，但媒体服务器刷新失败。（{code}）"),
        Some(ScrapeRefreshFailed { code, .. }) => {
            format!("刮削已完成，但媒体服务器刷新失败。（{code}）")
        }
        Some(EpisodeUnrecognized { filename }) => {
            format!("无法识别剧集：{filename}。整理前请检查目标路径。")
        }
        Some(SubtitleSkipped { filename, reason }) => {
            let reason = match reason {
                crate::models::SubtitleSkipReason::Unmatched => "未找到匹配的视频",
                crate::models::SubtitleSkipReason::Ambiguous => "多个视频可能与该字幕匹配",
                crate::models::SubtitleSkipReason::MissingPair => "VobSub 的 .idx/.sub 文件不完整",
                crate::models::SubtitleSkipReason::TooLarge => "字幕超过 256 MiB",
                crate::models::SubtitleSkipReason::UnsafeName => "目标文件名无法跨平台使用",
            };
            format!("字幕保留在源位置：{filename}。{reason}。")
        }
        Some(SubscriptionSearchSkipped) => "此订阅已无需搜索。".into(),
        Some(SubscriptionSearchDeferred { retry_at, sites }) => {
            format!("有 {sites} 个站点正在忙或处于冷却期；将在 {retry_at} 后自动继续搜索。")
        }
        Some(BrowserPush { .. }) | None => notification.message.clone(),
    }
}
pub(super) fn response_error() -> AppError {
    AppError::new(
        "notification_response",
        "The notification service returned an invalid response; delivery may have succeeded.",
    )
}
pub(super) fn rate_limited() -> AppError {
    AppError::retryable(
        "notification_rate_limit",
        "The notification service rate limited the request.",
    )
}
pub(super) fn authentication() -> AppError {
    AppError::new(
        "authentication",
        "The notification service rejected the credentials or target permissions.",
    )
}
pub(super) fn rejected() -> AppError {
    AppError::new(
        "notification_api",
        "The notification service rejected the message. Check the target and bot permissions.",
    )
}
pub(super) fn preparation_error(error: AppError) -> AppError {
    if [
        "connection",
        "notification_uncertain",
        "notification_response",
    ]
    .contains(&error.code.as_str())
    {
        AppError::retryable("notification_prepare", "Could not authorize the app or discover bot recipients before sending. Check the connection and bot/app settings.")
    } else {
        error
    }
}
// Providers count UTF-16 units; preserve Unicode scalar boundaries, including emoji.
pub(super) fn bounded_text(text: &str, limit: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= limit
        })
        .collect()
}
/// Split text into UTF-8 byte-bounded chunks without cutting a Unicode scalar.
pub(super) fn split_utf8_bytes(text: &str, limit: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut bytes = 0usize;
    for line in text.split_inclusive('\n') {
        let line_bytes = line.len();
        if line_bytes > limit {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                bytes = 0;
            }
            let mut piece = String::new();
            let mut piece_bytes = 0usize;
            for character in line.chars() {
                let character_bytes = character.len_utf8();
                if piece_bytes + character_bytes > limit && !piece.is_empty() {
                    chunks.push(std::mem::take(&mut piece));
                    piece_bytes = 0;
                }
                piece.push(character);
                piece_bytes += character_bytes;
            }
            if !piece.is_empty() {
                chunks.push(piece);
            }
        } else if bytes + line_bytes > limit && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            current.push_str(line);
            bytes = line_bytes;
        } else {
            current.push_str(line);
            bytes += line_bytes;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}
#[async_trait]
impl NotificationProvider for HttpNotifications {
    async fn send(&self, notification: &Notification, language: &str) -> Result<()> {
        use NotificationChannelKind::*;
        let body = message(notification, language);
        let artwork = super::catalog_artwork(notification.artwork.as_deref());
        if self.config.kind == NotificationChannelKind::WebPush {
            return self.send_web_push(notification, language).await;
        }
        if matches!(
            self.config.kind,
            Qq | Wechat | WechatClawBot | DingTalk | Feishu | SynologyChat | VoceChat
        ) {
            return self
                .send_enterprise(notification, &body, artwork.as_deref())
                .await;
        }
        let mut request=match self.config.kind {
            Telegram if artwork.is_some() => self.client.post(endpoint(&self.config.endpoint,&format!("bot{}/sendPhoto",self.credential.token))?)
                .json(&json!({"chat_id":self.config.target,"photo":artwork,"caption":bounded_text(&body,1024)})),
            Telegram=>self.client.post(endpoint(&self.config.endpoint,&format!("bot{}/sendMessage",self.credential.token))?)
                .json(&json!({"chat_id":self.config.target,"text":bounded_text(&body,4096),"link_preview_options":{"is_disabled":true}})),
            Slack=>{
                let mut payload = json!({"channel":self.config.target,"text":bounded_text(&body,4000),"mrkdwn":false,"unfurl_links":false,"unfurl_media":false,"client_msg_id":notification.id});
                if let Some(artwork) = &artwork {
                    payload["blocks"] = json!([
                        {"type":"section","text":{"type":"plain_text","text":bounded_text(&body,3000)}},
                        {"type":"image","image_url":artwork,"alt_text":"Poster"}
                    ]);
                }
                self.client.post(endpoint(&self.config.endpoint,"chat.postMessage")?).json(&payload)
            }
            Discord=>{
                let mut payload = json!({"content":bounded_text(&body,2000),"allowed_mentions":{"parse":[]},"nonce":notification.id.replace('-',"").chars().take(25).collect::<String>(),"enforce_nonce":true});
                if let Some(artwork) = &artwork {
                    payload["embeds"] = json!([{"image":{"url":artwork}}]);
                }
                self.client.post(endpoint(&self.config.endpoint,&format!("channels/{}/messages",self.config.target))?).json(&payload)
            }
            Webhook=>self.client.post(&self.credential.webhook_url)
                .header("Idempotency-Key",&notification.id)
                .json(&json!({"id":notification.id,"title":"MoviePilot Desktop","level":notification.level,"message":body,"localized_message":notification.localized_message,"language":language,"created_at":notification.created_at})),
            Desktop=>return Err(AppError::new("notification_desktop","Desktop delivery requires a desktop host.")),
            WebPush => unreachable!(),
            Qq | Wechat | WechatClawBot | DingTalk | Feishu | SynologyChat | VoceChat => {
                unreachable!()
            }
        };
        if matches!(self.config.kind, Slack | Discord) {
            let mut authorization = HeaderValue::from_str(&format!(
                "{} {}",
                if self.config.kind == Slack {
                    "Bearer"
                } else {
                    "Bot"
                },
                self.credential.token
            ))
            .map_err(|_| {
                AppError::new("notification_credentials", "Invalid notification token.")
            })?;
            authorization.set_sensitive(true);
            request = request.header("Authorization", authorization);
        }
        let bytes = self.request_bytes(request, false).await?;
        if self.config.kind == Webhook {
            return Ok(());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| response_error())?;
        if matches!(self.config.kind, Telegram | Slack) {
            match value["ok"].as_bool(){
                Some(true)=>Ok(()),
                Some(false) if value["error"]=="ratelimited" || value["error_code"]==429=>Err(AppError::retryable("notification_rate_limit","The notification service rate limited the request.")),
                Some(false)=>Err(AppError::new("notification_api","The notification service rejected the message. Check the target and bot permissions.")),
                None=>Err(response_error()),
            }
        } else if value["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.len() <= 64)
        {
            Ok(())
        } else {
            Err(response_error())
        }
    }
}
