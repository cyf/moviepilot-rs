use super::ModelProtocol;
use crate::{AppError, Result};
use base64::Engine as _;
use serde_json::{json, Value};

pub(crate) const MAX_MESSAGE_BYTES: usize = 800 * 1024;

pub(super) struct Image<'a> {
    mime: &'a str,
    encoded: &'a str,
    url: &'a str,
}

pub(super) fn decode<'a>(urls: &[&'a str]) -> Result<Vec<Image<'a>>> {
    if urls.len() > 4
        || urls.iter().map(|url| url.len()).sum::<usize>() > MAX_MESSAGE_BYTES - 32 * 1024
    {
        return Err(invalid());
    }
    urls.iter()
        .map(|&url| {
            let (kind, encoded) = url
                .strip_prefix("data:")
                .and_then(|url| url.split_once(";base64,"))
                .ok_or_else(invalid)?;
            let format = match kind {
                "image/jpeg" => image::ImageFormat::Jpeg,
                "image/png" => image::ImageFormat::Png,
                _ => return Err(invalid()),
            };
            let data = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| invalid())?;
            if image::guess_format(&data).ok() != Some(format) {
                return Err(invalid());
            }
            let (width, height) =
                image::ImageReader::with_format(std::io::Cursor::new(&data), format)
                    .into_dimensions()
                    .map_err(|_| invalid())?;
            if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_777_216 {
                return Err(invalid());
            }
            Ok(Image {
                mime: kind,
                encoded,
                url,
            })
        })
        .collect()
}

pub(super) fn message(protocol: ModelProtocol, text: &str, images: &[Image<'_>]) -> Value {
    use ModelProtocol::*;
    if images.is_empty() {
        return json!({"role": "user", "content": text});
    }
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(match protocol {
            Gemini => json!({"text": text}),
            OpenaiResponses => json!({"type": "input_text", "text": text}),
            OpenaiChat | Anthropic => json!({"type": "text", "text": text}),
        });
    }
    parts.extend(images.iter().map(|image| match protocol {
        OpenaiChat => json!({"type": "image_url", "image_url": {"url": image.url}}),
        OpenaiResponses => json!({"type": "input_image", "image_url": image.url, "detail": "auto"}),
        Anthropic => json!({"type": "image", "source": {"type": "base64", "media_type": image.mime, "data": image.encoded}}),
        Gemini => json!({"inlineData": {"mimeType": image.mime, "data": image.encoded}}),
    }));
    if protocol == Gemini {
        json!({"role": "user", "parts": parts})
    } else {
        json!({"role": "user", "content": parts})
    }
}

pub(super) fn history_images(message: &Value) -> Vec<String> {
    message["content"]
        .as_array()
        .or_else(|| message["parts"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|part| {
            if let Some(url) = part["image_url"]
                .as_str()
                .or_else(|| part["image_url"]["url"].as_str())
            {
                return url.starts_with("data:image/").then(|| url.to_owned());
            }
            let (mime, data) = if part["type"] == "image" {
                (
                    part["source"]["media_type"].as_str()?,
                    part["source"]["data"].as_str()?,
                )
            } else {
                (
                    part["inlineData"]["mimeType"].as_str()?,
                    part["inlineData"]["data"].as_str()?,
                )
            };
            matches!(mime, "image/jpeg" | "image/png").then(|| format!("data:{mime};base64,{data}"))
        })
        .collect()
}

fn invalid() -> AppError {
    AppError::new(
        "agent_attachments",
        "Send up to four JPEG or PNG images within the conversation size limit.",
    )
}
