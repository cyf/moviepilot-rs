use super::key;
use crate::{
    models::{
        NotificationChannel, NotificationChannelKind, NotificationCredential,
        WechatCallbackCredential,
    },
    AppError, Engine, Result,
};
use aes::cipher::{block_padding::NoPadding, BlockModeDecrypt, KeyIvInit};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use serde::Deserialize;
use sha1::{Digest, Sha1};

#[derive(Deserialize)]
pub(crate) struct WechatCallback {
    msg_signature: String,
    timestamp: String,
    nonce: String,
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "Encrypt")]
    encrypted: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Message {
    msg_type: String,
    from_user_name: String,
    msg_id: Option<String>,
    content: Option<String>,
}

pub(super) fn valid(credential: &WechatCallbackCredential) -> bool {
    !credential.token.is_empty()
        && credential.token.len() <= 128
        && credential
            .token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric())
        && credential.encoding_aes_key.len() == 43
        && decode_key(&credential.encoding_aes_key).is_some()
}

fn decode_key(value: &str) -> Option<[u8; 32]> {
    STANDARD_NO_PAD.decode(value).ok()?.try_into().ok()
}

fn forbidden() -> AppError {
    AppError::new("message_forbidden", "WeChat callback verification failed.")
}

fn decrypt(
    query: &WechatCallback,
    credential: &NotificationCredential,
    encrypted: &str,
) -> Result<String> {
    let callback = credential.wechat_callback.as_ref().ok_or_else(forbidden)?;
    if query.msg_signature.len() != 40
        || query.timestamp.is_empty()
        || query.timestamp.len() > 20
        || !query.timestamp.bytes().all(|byte| byte.is_ascii_digit())
        || query.nonce.is_empty()
        || query.nonce.len() > 128
        || encrypted.len() > 65536
    {
        return Err(forbidden());
    }
    let mut parts = [
        callback.token.as_str(),
        &query.timestamp,
        &query.nonce,
        encrypted,
    ];
    parts.sort_unstable();
    let mut digest = Sha1::new();
    for part in parts {
        digest.update(part);
    }
    let signature = hex::encode(digest.finalize());
    if signature
        .bytes()
        .zip(query.msg_signature.bytes())
        .fold(0, |diff, (a, b)| diff | (a ^ b))
        != 0
    {
        return Err(forbidden());
    }
    let key = decode_key(&callback.encoding_aes_key).ok_or_else(forbidden)?;
    let mut bytes = STANDARD.decode(encrypted).map_err(|_| forbidden())?;
    if bytes.is_empty() || bytes.len() % 32 != 0 {
        return Err(forbidden());
    }
    let plain = cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, &key[..16])
        .map_err(|_| forbidden())?
        .decrypt_padded::<NoPadding>(&mut bytes)
        .map_err(|_| forbidden())?;
    let padding = usize::from(*plain.last().ok_or_else(forbidden)?);
    if !(1..=32).contains(&padding)
        || plain[plain.len() - padding..]
            .iter()
            .any(|&byte| usize::from(byte) != padding)
    {
        return Err(forbidden());
    }
    let plain = &plain[..plain.len() - padding];
    let size: [u8; 4] = plain
        .get(16..20)
        .ok_or_else(forbidden)?
        .try_into()
        .map_err(|_| forbidden())?;
    let end = 20usize
        .checked_add(u32::from_be_bytes(size) as usize)
        .ok_or_else(forbidden)?;
    if plain.get(end..) != Some(credential.token.as_bytes()) {
        return Err(forbidden());
    }
    String::from_utf8(plain[20..end].to_vec()).map_err(|_| forbidden())
}

impl Engine {
    fn open_wechat_callback(
        &self,
        source: Option<&str>,
        callback: &WechatCallback,
        ciphertext: &str,
    ) -> Result<(NotificationChannel, String)> {
        let mut found = None;
        for channel in self
            .db
            .list::<NotificationChannel>("notification_channels")?
        {
            if !channel.config.enabled
                || channel.config.kind != NotificationChannelKind::Wechat
                || source.is_some_and(|source| {
                    source != channel.config.name && source != channel.config.id
                })
            {
                continue;
            }
            let Ok(stored) = self.vault.get(&key(&channel)) else {
                continue;
            };
            let Ok(credential) = serde_json::from_str::<NotificationCredential>(&stored) else {
                continue;
            };
            if let Ok(text) = decrypt(callback, &credential, ciphertext) {
                if found.is_some() {
                    return Err(forbidden());
                }
                found = Some((channel, text));
            }
        }
        found.ok_or_else(forbidden)
    }

    pub(crate) fn verify_wechat_callback(
        &self,
        source: Option<&str>,
        callback: &WechatCallback,
        challenge: &str,
    ) -> Result<String> {
        self.open_wechat_callback(source, callback, challenge)
            .map(|(_, text)| text)
    }

    pub(crate) fn admit_wechat_callback(
        &self,
        source: Option<&str>,
        callback: &WechatCallback,
        body: &[u8],
    ) -> Result<()> {
        let envelope: Envelope = quick_xml::de::from_reader(body).map_err(|_| forbidden())?;
        let (channel, text) = self.open_wechat_callback(source, callback, &envelope.encrypted)?;
        let message: Message = quick_xml::de::from_str(&text).map_err(|_| forbidden())?;
        if message.msg_type != "text" {
            return Ok(());
        }
        self.admit_notification_message(crate::notifications::InboundMessage {
            source: &channel.config.id,
            kind: NotificationChannelKind::Wechat,
            actor: &message.from_user_name,
            group: None,
            provider_token: Some(&channel.revision),
            event: message.msg_id.as_deref().unwrap_or_default(),
            text: message.content.as_deref().unwrap_or_default(),
        })
    }
}
