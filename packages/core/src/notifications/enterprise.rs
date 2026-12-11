//! Outbound notification wire contracts.
use super::{
    positive_id,
    transport::{
        authentication, preparation_error, rate_limited, rejected, response_error,
        split_utf8_bytes, CachedToken, HttpNotifications,
    },
    voce_target,
};
use crate::{
    metadata::HttpArtwork,
    models::*,
    providers::{endpoint, ArtworkProvider},
    AppError, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::header::HeaderValue;
use serde_json::{json, Value};
use sha2::Sha256;
use std::time::{Duration, Instant};

fn sized_json(value: Value) -> Result<Value> {
    check_size(serde_json::to_vec(&value)?.len(), 20_000)?;
    Ok(value)
}
fn append_artwork(text: &mut String, artwork: Option<&str>) {
    if let Some(artwork) = artwork {
        text.push_str(&format!("\n\n![]({artwork})"));
    }
}
fn check_size(size: usize, limit: usize) -> Result<()> {
    if size > limit {
        return Err(AppError::new("notification_message_size", "This message exceeds the channel's supported size. Read its full content in the local inbox."));
    }
    Ok(())
}
fn sensitive_header(value: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(value).map_err(|_| {
        AppError::new(
            "notification_credentials",
            "Invalid notification credential.",
        )
    })?;
    value.set_sensitive(true);
    Ok(value)
}
impl HttpNotifications {
    pub(super) async fn send_enterprise(
        &self,
        notification: &Notification,
        body: &str,
        artwork: Option<&str>,
    ) -> Result<()> {
        match self.config.kind {
            NotificationChannelKind::Qq => self.qq(body).await,
            NotificationChannelKind::Wechat => self.wechat(body, artwork).await,
            NotificationChannelKind::WechatClawBot => self.wechat_clawbot(body).await,
            NotificationChannelKind::DingTalk => self.dingtalk(body, artwork).await,
            NotificationChannelKind::Feishu => self.feishu(notification, body, artwork).await,
            NotificationChannelKind::SynologyChat => self.synology(body, artwork).await,
            NotificationChannelKind::VoceChat => self.voce(body, artwork).await,
            _ => Err(rejected()),
        }
    }
    async fn qq_token(&self) -> Result<String> {
        let mut cached = self.token.as_ref().ok_or_else(super::invalid)?.lock().await;
        if let Some(token) = cached
            .as_ref()
            .filter(|token| token.expires > Instant::now())
        {
            return Ok(token.value.clone());
        }
        *cached = None;
        let token_endpoint = if url::Url::parse(&self.config.endpoint)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .as_deref()
            == Some("api.sgroup.qq.com")
        {
            "https://bots.qq.com/app/getAppAccessToken".to_owned()
        } else {
            endpoint(&self.config.endpoint, "app/getAppAccessToken")?
        };
        let result = self
            .request_json(
                self.client.post(token_endpoint).json(&json!({
                    "appId": self.credential.app_id,
                    "clientSecret": self.credential.app_secret,
                })),
                true,
            )
            .await?;
        let token = result["access_token"]
            .as_str()
            .filter(|token| {
                !token.is_empty() && token.len() <= 4096 && !token.chars().any(char::is_control)
            })
            .ok_or_else(|| preparation_error(response_error()))?;
        let expire = result["expires_in"]
            .as_u64()
            .filter(|seconds| *seconds > 0 && *seconds <= 604800)
            .ok_or_else(|| preparation_error(response_error()))?;
        sensitive_header(&format!("QQBot {token}"))?;
        *cached = Some(CachedToken {
            value: token.into(),
            expires: Instant::now() + Duration::from_secs(expire - (expire / 10).min(600)),
        });
        Ok(token.into())
    }
    async fn qq(&self, body: &str) -> Result<()> {
        let target = self.config.target.strip_prefix("group:");
        let (path, target) = match target {
            Some(target) => ("v2/groups", target),
            None => ("v2/users", self.config.target.as_str()),
        };
        let token = self.qq_token().await?;
        let payload = sized_json(json!({
            "content": super::transport::bounded_text(body, 4000),
            "msg_type": 0,
        }))?;
        let bytes = self
            .request_bytes(
                self.client
                    .post(endpoint(
                        &self.config.endpoint,
                        &format!("{path}/{target}/messages"),
                    )?)
                    .header(
                        "Authorization",
                        sensitive_header(&format!("QQBot {token}"))?,
                    )
                    .json(&payload),
                false,
            )
            .await?;
        let result: Value = serde_json::from_slice(&bytes).map_err(|_| response_error())?;
        if result["code"].as_i64().is_some_and(|code| code != 0) {
            return Err(rejected());
        }
        if result["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.len() <= 128)
            || result["message_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && id.len() <= 128)
        {
            Ok(())
        } else {
            Err(response_error())
        }
    }
    async fn wechat_token(&self, rejected_token: Option<&str>) -> Result<String> {
        let mut cached = self.token.as_ref().ok_or_else(super::invalid)?.lock().await;
        if cached
            .as_ref()
            .is_some_and(|token| rejected_token == Some(token.value.as_str()))
        {
            *cached = None;
        }
        if let Some(token) = cached
            .as_ref()
            .filter(|token| token.expires > Instant::now())
        {
            return Ok(token.value.clone());
        }
        *cached = None;
        let result = self
            .request_json(
                self.client
                    .get(endpoint(&self.config.endpoint, "cgi-bin/gettoken")?)
                    .query(&[
                        ("corpid", self.credential.token.as_str()),
                        ("corpsecret", self.credential.app_secret.as_str()),
                    ]),
                true,
            )
            .await?;
        match result["errcode"].as_i64() {
            Some(0) => {}
            Some(40013) | Some(40001) => return Err(authentication()),
            Some(45009) => return Err(rate_limited()),
            Some(_) => return Err(authentication()),
            None => return Err(preparation_error(response_error())),
        }
        let token = result["access_token"]
            .as_str()
            .filter(|token| {
                !token.is_empty() && token.len() <= 4096 && !token.chars().any(char::is_control)
            })
            .ok_or_else(|| preparation_error(response_error()))?;
        let expire = result["expires_in"]
            .as_u64()
            .filter(|seconds| *seconds > 0 && *seconds <= 604800)
            .ok_or_else(|| preparation_error(response_error()))?;
        sensitive_header(&format!("Bearer {token}"))?;
        *cached = Some(CachedToken {
            value: token.into(),
            expires: Instant::now() + Duration::from_secs(expire - (expire / 10).min(600)),
        });
        Ok(token.into())
    }
    async fn wechat(&self, body: &str, artwork: Option<&str>) -> Result<()> {
        let recipient = if self.config.target.is_empty() {
            "@all"
        } else {
            self.config.target.as_str()
        };
        let messages = if let Some(artwork) = artwork {
            let (title, description) = body.split_once('\n').unwrap_or((body, ""));
            let title = split_utf8_bytes(title, 128)
                .into_iter()
                .next()
                .ok_or_else(rejected)?;
            let description = description.trim().replace("\n\n", "\n");
            let description = split_utf8_bytes(&description, 512)
                .into_iter()
                .next()
                .unwrap_or_default();
            vec![json!({
                "touser": recipient,
                "msgtype": "news",
                "agentid": self.credential.app_id,
                "news": {"articles": [{
                    "title": title, "description": description, "picurl": artwork, "url": artwork,
                }]},
            })]
        } else {
            split_utf8_bytes(body, 2048)
                .into_iter()
                .map(|chunk| {
                    json!({
                        "touser": recipient,
                        "msgtype": "text",
                        "agentid": self.credential.app_id,
                        "text": {"content": chunk},
                        "safe": 0,
                        "enable_id_trans": 0,
                        "enable_duplicate_check": 0,
                    })
                })
                .collect::<Vec<_>>()
        };
        if messages.is_empty() {
            return Err(rejected());
        }
        let mut rejected_token: Option<String> = None;
        let mut sent_any = false;
        for message in messages {
            let mut delivered = false;
            for attempt in 0..2 {
                let token = self.wechat_token(rejected_token.as_deref()).await;
                let result = match token {
                    Ok(token) => {
                        let result = self
                            .request_json(
                                self.client
                                    .post(endpoint(&self.config.endpoint, "cgi-bin/message/send")?)
                                    .query(&[("access_token", token.as_str())])
                                    .json(&message),
                                false,
                            )
                            .await;
                        match result {
                            Ok(result) => match result["errcode"].as_i64() {
                                Some(0) => Ok(()),
                                Some(40014) | Some(42001) if attempt == 0 => {
                                    rejected_token = Some(token);
                                    continue;
                                }
                                Some(40014) | Some(42001) => {
                                    let mut cached = self
                                        .token
                                        .as_ref()
                                        .ok_or_else(super::invalid)?
                                        .lock()
                                        .await;
                                    if cached.as_ref().is_some_and(|cached| cached.value == token) {
                                        *cached = None;
                                    }
                                    Err(rejected())
                                }
                                Some(45009) => Err(rate_limited()),
                                Some(_) => Err(rejected()),
                                None => Err(response_error()),
                            },
                            Err(error) => Err(error),
                        }
                    }
                    Err(error) => Err(error),
                };
                match result {
                    Ok(()) => {
                        delivered = true;
                        break;
                    }
                    Err(error) if sent_any => {
                        return Err(AppError::new(
                            "notification_uncertain",
                            format!(
                                "The WeChat message was only partially delivered ({}) and needs review.",
                                error.code
                            ),
                        ));
                    }
                    Err(error) => return Err(error),
                }
            }
            if !delivered {
                return Err(AppError::new(
                    "notification_uncertain",
                    "The WeChat message could not be confirmed after token refresh.",
                ));
            }
            sent_any = true;
        }
        Ok(())
    }
    async fn wechat_clawbot(&self, body: &str) -> Result<()> {
        let recipient = self
            .config
            .target
            .strip_prefix("user:")
            .unwrap_or(self.config.target.as_str());
        let account_id = self.credential.app_id.as_str();
        let mut payload = json!({
            "msg": {
                "from_user_id": account_id,
                "to_user_id": recipient,
                "client_id": format!("mp-{}", uuid::Uuid::new_v4()),
                "message_type": 2,
                "message_state": 2,
                "item_list": [{"type": 1, "text_item": {"text": super::transport::bounded_text(body, 4000)}}]
            },
            "base_info": {"channel_version": "1.0.2"}
        });
        if let Some(context) = &self.clawbot_context {
            payload["msg"]["context_token"] = json!(context);
        }
        let uin =
            base64::engine::general_purpose::STANDARD.encode(&uuid::Uuid::new_v4().as_bytes()[..4]);
        let bytes = self
            .request_bytes(
                self.client
                    .post(endpoint(&self.config.endpoint, "ilink/bot/sendmessage")?)
                    .header("AuthorizationType", "ilink_bot_token")
                    .header(
                        "Authorization",
                        sensitive_header(&format!("Bearer {}", self.credential.token))?,
                    )
                    .header("X-WECHAT-UIN", uin)
                    .json(&payload),
                false,
            )
            .await?;
        if bytes.is_empty() {
            return Ok(());
        }
        let result: Value = serde_json::from_slice(&bytes).map_err(|_| response_error())?;
        if result
            .get("errcode")
            .or_else(|| result.get("code"))
            .or_else(|| result.get("ret"))
            .and_then(Value::as_i64)
            .is_some_and(|code| code != 0)
        {
            return Err(rejected());
        }
        for key in ["error", "errmsg", "error_msg", "detail"] {
            if result[key].as_str().is_some_and(|value| {
                !value.is_empty() && !matches!(value, "ok" | "success" | "sent")
            }) {
                return Err(rejected());
            }
        }
        if result["success"].as_bool() == Some(false)
            || result["ok"].as_bool() == Some(false)
            || result["status"].as_str().is_some_and(|status| {
                matches!(
                    status.to_ascii_lowercase().as_str(),
                    "error" | "failed" | "fail"
                )
            })
        {
            return Err(rejected());
        }
        Ok(())
    }
    async fn dingtalk(&self, body: &str, artwork: Option<&str>) -> Result<()> {
        let mut url =
            url::Url::parse(&self.credential.webhook_url).map_err(|_| super::invalid())?;
        if !self.credential.signing_secret.is_empty() {
            let timestamp = chrono::Utc::now().timestamp_millis().to_string();
            let mut mac = Hmac::<Sha256>::new_from_slice(self.credential.signing_secret.as_bytes())
                .map_err(|_| super::invalid())?;
            mac.update(format!("{timestamp}\n{}", self.credential.signing_secret).as_bytes());
            let signature = STANDARD.encode(mac.finalize().into_bytes());
            let pairs: Vec<_> = url
                .query_pairs()
                .filter(|(key, _)| key != "timestamp" && key != "sign")
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect();
            url.set_query(None);
            url.query_pairs_mut()
                .extend_pairs(pairs)
                .append_pair("timestamp", &timestamp)
                .append_pair("sign", &signature);
        }
        let mut text = format!("### MoviePilot Desktop\n\n{body}");
        append_artwork(&mut text, artwork);
        let payload = sized_json(
            json!({"msgtype":"markdown","markdown":{"title":"MoviePilot Desktop","text":text}}),
        )?;
        let result = self
            .request_json(self.client.post(url).json(&payload), false)
            .await?;
        match result["errcode"].as_i64() {
            Some(0) => Ok(()),
            Some(130101) => Err(rate_limited()),
            Some(310000) => Err(AppError::new("notification_signature", "DingTalk rejected the robot security check. Check the signing secret, keywords, IP allow list and system clock.")),
            Some(_) => Err(rejected()),
            None => Err(response_error()),
        }
    }
    async fn synology(&self, body: &str, artwork: Option<&str>) -> Result<()> {
        let users = if self.config.target.is_empty() {
            let mut url =
                url::Url::parse(&self.credential.webhook_url).map_err(|_| super::invalid())?;
            url.set_path("/webapi/entry.cgi");
            url.set_query(None);
            url.query_pairs_mut().extend_pairs([
                ("api", "SYNO.Chat.External"),
                ("method", "user_list"),
                ("version", "2"),
                ("token", self.credential.token.as_str()),
            ]);
            let result = self.request_json(self.client.get(url), true).await?;
            match result["success"].as_bool() {
                Some(true) => {}
                Some(false) => return Err(rejected()),
                None => return Err(preparation_error(response_error())),
            }
            let rows = result["data"]["users"]
                .as_array()
                .filter(|rows| rows.len() <= 256)
                .ok_or_else(|| preparation_error(response_error()))?;
            let mut ids = Vec::new();
            for row in rows.iter().filter(|row| row["deleted"] == false) {
                let id = row["user_id"]
                    .as_i64()
                    .filter(|id| *id > 0)
                    .ok_or_else(|| preparation_error(response_error()))?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            if ids.is_empty() {
                return Err(AppError::new("notification_recipient", "No active users are visible to the Synology Chat bot. Set bot visibility or a numeric recipient ID."));
            }
            ids
        } else {
            vec![positive_id(&self.config.target).ok_or_else(super::invalid)?]
        };
        // Form encoding protects +, &, % and Unicode; the JSON text itself is not pre-escaped.
        let mut payload = json!({"text":body,"user_ids":users});
        if let Some(artwork) = artwork {
            payload["file_url"] = json!(artwork);
        }
        let payload = sized_json(payload)?.to_string();
        let result = self
            .request_json(
                self.client
                    .post(&self.credential.webhook_url)
                    .form(&[("payload", payload)]),
                false,
            )
            .await?;
        match result["success"].as_bool() {
            Some(true) => Ok(()),
            Some(false) => Err(rejected()),
            None => Err(response_error()),
        }
    }
    async fn voce(&self, body: &str, artwork: Option<&str>) -> Result<()> {
        let (action, id) = voce_target(&self.config.target)?;
        let mut caption = format!("**MoviePilot Desktop**\n{body}");
        append_artwork(&mut caption, artwork);
        check_size(caption.len(), 64_000)?;
        let bytes = self
            .request_bytes(
                self.client
                    .post(endpoint(
                        &self.config.endpoint,
                        &format!("api/bot/{action}/{id}"),
                    )?)
                    .header("x-api-key", sensitive_header(&self.credential.token)?)
                    .header("Content-Type", "text/markdown; charset=utf-8")
                    .header("Accept", "application/json")
                    .body(caption),
                false,
            )
            .await?;
        // API versions return a numeric message ID, or an empty successful response.
        if bytes.is_empty()
            || serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|value| value.as_i64())
                .is_some_and(|id| id > 0)
        {
            Ok(())
        } else {
            Err(response_error())
        }
    }
    async fn feishu_token(&self, rejected_token: Option<&str>) -> Result<String> {
        let mut cached = self.token.as_ref().ok_or_else(super::invalid)?.lock().await;
        if cached
            .as_ref()
            .is_some_and(|token| rejected_token == Some(token.value.as_str()))
        {
            *cached = None;
        }
        if let Some(token) = cached
            .as_ref()
            .filter(|token| token.expires > Instant::now())
        {
            return Ok(token.value.clone());
        }
        *cached = None;
        let result = self.request_json(self.client.post(endpoint(&self.config.endpoint,"open-apis/auth/v3/tenant_access_token/internal")?)
            .json(&json!({"app_id":self.credential.app_id,"app_secret":self.credential.app_secret})),true).await?;
        match result["code"].as_i64() {
            Some(0) => {}
            Some(99991400) => return Err(rate_limited()),
            Some(_) => return Err(authentication()),
            None => return Err(preparation_error(response_error())),
        }
        let token = result["tenant_access_token"]
            .as_str()
            .filter(|token| {
                !token.is_empty() && token.len() <= 4096 && !token.chars().any(char::is_control)
            })
            .ok_or_else(|| preparation_error(response_error()))?;
        sensitive_header(&format!("Bearer {token}"))?;
        let expire = result["expire"]
            .as_u64()
            .filter(|seconds| *seconds > 0 && *seconds <= 604800)
            .ok_or_else(|| preparation_error(response_error()))?;
        *cached = Some(CachedToken {
            value: token.into(),
            expires: Instant::now() + Duration::from_secs(expire - (expire / 10).min(600)),
        });
        Ok(token.into())
    }
    async fn feishu_image(&self, token: &str, url: &str) -> Result<String> {
        let image = HttpArtwork {
            client: self.client.clone(),
            origins: HttpArtwork::default_origins(),
        }
        .image(url)
        .await?;
        let (extension, mime) = match image::guess_format(&image) {
            Ok(image::ImageFormat::Jpeg) => ("jpg", "image/jpeg"),
            Ok(image::ImageFormat::Png) => ("png", "image/png"),
            Ok(image::ImageFormat::WebP) => ("webp", "image/webp"),
            _ => return Err(response_error()),
        };
        let part = reqwest::multipart::Part::bytes(image)
            .file_name(format!("poster.{extension}"))
            .mime_str(mime)
            .map_err(|_| response_error())?;
        let form = reqwest::multipart::Form::new()
            .text("image_type", "message")
            .part("image", part);
        let result = self
            .request_json(
                self.client
                    .post(endpoint(&self.config.endpoint, "open-apis/im/v1/images")?)
                    .header(
                        "Authorization",
                        sensitive_header(&format!("Bearer {token}"))?,
                    )
                    .multipart(form),
                false,
            )
            .await?;
        if result["code"].as_i64() != Some(0) {
            return Err(rejected());
        }
        result["data"]["image_key"]
            .as_str()
            .filter(|key| {
                key.starts_with("img_")
                    && key.len() <= 160
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            })
            .map(str::to_owned)
            .ok_or_else(response_error)
    }

    async fn feishu(
        &self,
        notification: &Notification,
        body: &str,
        artwork: Option<&str>,
    ) -> Result<()> {
        let receive_type = match self.config.feishu_recipient_type {
            FeishuRecipientType::ChatId => "chat_id",
            FeishuRecipientType::OpenId => "open_id",
            FeishuRecipientType::UserId => "user_id",
        };
        let mut message_type = "text";
        let mut content = json!({"text": body});
        if let Some(artwork) = artwork {
            let token = self.feishu_token(None).await?;
            if let Ok(image_key) = self.feishu_image(&token, artwork).await {
                message_type = "interactive";
                content = json!({
                    "config": {"wide_screen_mode": true},
                    "elements": [
                        {"tag": "div", "text": {"tag": "plain_text", "content": body}},
                        {"tag": "img", "img_key": image_key, "alt": {"tag": "plain_text", "content": "Poster"}},
                    ],
                });
            }
        }
        let payload = sized_json(json!({
            "receive_id": self.config.target, "msg_type": message_type,
            "content": content.to_string(), "uuid": notification.id,
        }))?;
        let mut rejected_token = None;
        for attempt in 0..2 {
            let token = self.feishu_token(rejected_token.as_deref()).await?;
            let (status, bytes) = self
                .request_data(
                    self.client
                        .post(endpoint(&self.config.endpoint, "open-apis/im/v1/messages")?)
                        .query(&[("receive_id_type", receive_type)])
                        .header(
                            "Authorization",
                            sensitive_header(&format!("Bearer {token}"))?,
                        )
                        .json(&payload),
                    false,
                    true,
                )
                .await?;
            let result: Value = serde_json::from_slice(&bytes).map_err(|_| {
                if [401, 403].contains(&status.as_u16()) {
                    authentication()
                } else {
                    response_error()
                }
            })?;
            match result["code"].as_i64() {
                Some(99991661 | 99991663) => {
                    if attempt == 0 {
                        rejected_token = Some(token);
                        continue;
                    }
                    let mut cached = self.token.as_ref().ok_or_else(super::invalid)?.lock().await;
                    if cached.as_ref().is_some_and(|cached| cached.value == token) {
                        *cached = None;
                    }
                    return Err(authentication());
                }
                Some(99991400) => return Err(rate_limited()),
                _ if !status.is_success() => {
                    return Err(if [401, 403].contains(&status.as_u16()) {
                        authentication()
                    } else {
                        rejected()
                    })
                }
                Some(0) => {
                    return if result["data"]["message_id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty() && id.len() <= 160)
                    {
                        Ok(())
                    } else {
                        Err(response_error())
                    }
                }
                Some(_) => return Err(rejected()),
                None => return Err(response_error()),
            }
        }
        Err(authentication())
    }
}
