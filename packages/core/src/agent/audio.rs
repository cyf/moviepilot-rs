use super::{
    models::{bounded_text, model_client},
    ModelProtocol,
};
use crate::{
    metadata::bounded_bytes,
    providers::{checked, endpoint},
    AppError, Engine, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;

pub(crate) const MAX_AUDIO_BYTES: usize = 10 * 1024 * 1024;
const DEFAULT_MODEL: &str = "gpt-4o-mini-transcribe";

#[derive(Deserialize)]
struct Transcript {
    text: String,
}

fn invalid_audio() -> AppError {
    AppError::new(
        "agent_audio_input",
        "Choose a supported audio file of up to 10 MiB.",
    )
}

pub(crate) fn audio_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        Some(("input.wav", "audio/wav"))
    } else if bytes.starts_with(b"OggS") {
        Some(("input.ogg", "audio/ogg"))
    } else if bytes.starts_with(b"fLaC") {
        Some(("input.flac", "audio/flac"))
    } else if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some(("input.webm", "audio/webm"))
    } else if bytes.get(4..8) == Some(b"ftyp") {
        Some(("input.m4a", "audio/mp4"))
    } else if bytes.starts_with(b"ID3")
        || bytes.first() == Some(&0xff) && bytes.get(1).is_some_and(|byte| byte & 0xe0 == 0xe0)
    {
        Some(("input.mp3", "audio/mpeg"))
    } else {
        None
    }
}

impl Engine {
    pub async fn transcribe_agent_audio(
        &self,
        provider_id: &str,
        audio: &str,
        model: Option<&str>,
        language: Option<&str>,
    ) -> Result<String> {
        if audio.len() > MAX_AUDIO_BYTES.div_ceil(3) * 4 {
            return Err(invalid_audio());
        }
        let bytes = STANDARD.decode(audio).map_err(|_| invalid_audio())?;
        if bytes.len() > MAX_AUDIO_BYTES {
            return Err(invalid_audio());
        }
        let (name, mime) = audio_format(&bytes).ok_or_else(invalid_audio)?;
        let model = model.unwrap_or(DEFAULT_MODEL);
        if model.len() > 200 || model.is_empty() || model.chars().any(char::is_control) {
            return Err(AppError::new(
                "agent_validation",
                "Enter a valid transcription model.",
            ));
        }
        let file = Part::bytes(bytes).file_name(name).mime_str(mime)?;
        let mut form = Form::new()
            .text("model", model.to_owned())
            .part("file", file);
        if let Some(language) = language {
            if language.len() != 2 || !language.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                return Err(AppError::new(
                    "agent_validation",
                    "Enter a two-letter audio language code.",
                ));
            }
            form = form.text("language", language.to_ascii_lowercase());
        }
        let request = self
            .agent_audio_request(provider_id, "audio/transcriptions")?
            .multipart(form);
        let failure = || {
            AppError::new(
                "agent_audio_response",
                "The transcription service did not return usable text.",
            )
        };
        let response = checked(request.send().await.map_err(|_| failure())?).await?;
        let body = bounded_bytes(response, 64 * 1024)
            .await
            .map_err(|_| failure())?;
        let transcript: Transcript = serde_json::from_slice(&body).map_err(|_| failure())?;
        let text = transcript.text.trim();
        bounded_text(text, 16_384, false).map_err(|_| failure())?;
        Ok(text.to_owned())
    }

    pub async fn speak_agent_message(
        &self,
        session_id: &str,
        message_id: &str,
        model: Option<&str>,
        voice: Option<&str>,
    ) -> Result<String> {
        let session = self.agent_session(session_id)?;
        let text = session
            .messages
            .iter()
            .find(|message| {
                message.id == message_id && message.role == "assistant" && !message.incomplete
            })
            .map(|message| message.text.trim())
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                AppError::new("agent_validation", "Choose a completed assistant reply.")
            })?;
        let model = model.unwrap_or("gpt-4o-mini-tts");
        let voice = voice.unwrap_or("alloy");
        bounded_text(model, 200, false)?;
        bounded_text(voice, 200, false)?;

        let request = self
            .agent_audio_request(&session.provider_id, "audio/speech")?
            .json(&serde_json::json!({
                "model": model,
                "voice": voice,
                "input": text,
                "response_format": "mp3"
            }));
        let failure = || {
            AppError::new(
                "agent_audio_playback",
                "The speech service did not return playable audio.",
            )
        };
        let response = checked(request.send().await.map_err(|_| failure())?).await?;
        let audio = bounded_bytes(response, MAX_AUDIO_BYTES)
            .await
            .map_err(|_| failure())?;
        if !matches!(audio_format(&audio), Some((_, "audio/mpeg"))) {
            return Err(failure());
        }
        Ok(STANDARD.encode(audio))
    }

    fn agent_audio_request(
        &self,
        provider_id: &str,
        path: &str,
    ) -> Result<reqwest::RequestBuilder> {
        let provider = self.saved_model(provider_id)?;
        let config = &provider.config;
        if !config.enabled
            || !matches!(
                config.protocol,
                ModelProtocol::OpenaiChat | ModelProtocol::OpenaiResponses
            )
        {
            return Err(AppError::new(
                "agent_audio_provider",
                "Choose an enabled OpenAI-compatible model connection.",
            ));
        }
        let request = model_client()?.post(endpoint(&config.base_url, path)?);
        match self.model_secret(&provider)? {
            Some(secret) => Ok(request.bearer_auth(secret)),
            None if config.credential_required => Err(AppError::new(
                "credentials",
                "Save the model connection credentials.",
            )),
            None => Ok(request),
        }
    }
}
