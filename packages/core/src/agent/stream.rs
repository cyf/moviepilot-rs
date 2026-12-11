//! Bounded SSE decoding. Only a validated terminal reply can publish tool calls.
use super::{
    models::{failure, parse, Completion},
    ModelProtocol,
};
use crate::Result;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const MAX_STREAM: usize = 2 * 1024 * 1024;
const MAX_TEXT: usize = 65536;

#[derive(Default)]
struct Events {
    line: Vec<u8>,
    data: String,
    first_line: bool,
    previous_cr: bool,
}
impl Events {
    fn line(&mut self) -> Result<Option<String>> {
        let bytes = std::mem::take(&mut self.line);
        let mut line = std::str::from_utf8(&bytes).map_err(|_| failure("model_response"))?;
        if !self.first_line {
            self.first_line = true;
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            return Ok((!self.data.is_empty()).then(|| {
                let mut value = std::mem::take(&mut self.data);
                value.pop(); // SSE joins data fields with one newline, excluding the last.
                value
            }));
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        if field == "data" {
            self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
            self.data.push('\n');
        }
        Ok(None)
    }
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<String>> {
        let mut events = Vec::new();
        for &byte in bytes {
            if byte == b'\n' && self.previous_cr {
                self.previous_cr = false;
                continue;
            }
            self.previous_cr = byte == b'\r';
            if byte == b'\r' || byte == b'\n' {
                if let Some(event) = self.line()? {
                    events.push(event);
                }
            } else {
                self.line.push(byte);
            }
        }
        Ok(events)
    }
}

#[derive(Default)]
struct Function {
    id: String,
    name: String,
    arguments: String,
}
#[derive(Default)]
struct Chat {
    text: String,
    calls: BTreeMap<u64, Function>,
    finish: Option<String>,
}
pub(super) fn append(target: &mut String, fragment: &Value, bound: usize) -> Result<()> {
    if fragment.is_null() {
        return Ok(());
    }
    let text = fragment.as_str().ok_or_else(|| failure("model_response"))?;
    if target.len().saturating_add(text.len()) > bound {
        return Err(failure("model_response"));
    }
    target.push_str(text);
    Ok(())
}
impl Chat {
    fn event(&mut self, value: &Value) -> Result<()> {
        if !value["error"].is_null() {
            return Err(failure("model_incomplete"));
        }
        let choices = value["choices"]
            .as_array()
            .ok_or_else(|| failure("model_response"))?;
        if choices.len() > 1 {
            return Err(failure("model_response"));
        }
        let Some(choice) = choices.first() else {
            return Ok(());
        };
        if choice["index"] != 0 || self.finish.is_some() {
            return Err(failure("model_response"));
        }
        let delta = &choice["delta"];
        if !delta.is_object() || (!delta["role"].is_null() && delta["role"] != "assistant") {
            return Err(failure("model_response"));
        }
        append(&mut self.text, &delta["content"], MAX_TEXT)?;
        append(&mut self.text, &delta["refusal"], MAX_TEXT)?;
        if let Some(calls) = delta.get("tool_calls").filter(|value| !value.is_null()) {
            for call in calls
                .as_array()
                .filter(|calls| calls.len() <= 8)
                .ok_or_else(|| failure("model_response"))?
            {
                let index = call["index"]
                    .as_u64()
                    .filter(|index| *index < 8)
                    .ok_or_else(|| failure("model_response"))?;
                if !call["type"].is_null() && call["type"] != "function" {
                    return Err(failure("model_response"));
                }
                let function = self.calls.entry(index).or_default();
                append(&mut function.id, &call["id"], 128)?;
                append(&mut function.name, &call["function"]["name"], 128)?;
                append(
                    &mut function.arguments,
                    &call["function"]["arguments"],
                    32768,
                )?;
            }
        }
        if !choice["finish_reason"].is_null() {
            self.finish = Some(
                choice["finish_reason"]
                    .as_str()
                    .ok_or_else(|| failure("model_response"))?
                    .into(),
            );
        }
        Ok(())
    }
    fn finish(self) -> Result<Completion> {
        if self.calls.keys().copied().ne(0..self.calls.len() as u64) {
            return Err(failure("model_response"));
        }
        let calls: Vec<_> = self.calls.into_values().map(|call| {
            json!({"id":call.id,"type":"function","function":{"name":call.name,"arguments":call.arguments}})
        }).collect();
        if (self.finish.as_deref() == Some("tool_calls")) != !calls.is_empty() {
            return Err(failure("model_incomplete"));
        }
        parse(
            ModelProtocol::OpenaiChat,
            json!({"choices":[{"finish_reason":self.finish,"message":{"role":"assistant","content":self.text,"tool_calls":calls}}]}),
        )
    }
}

pub(super) async fn read(
    mut response: reqwest::Response,
    protocol: ModelProtocol,
    mut progress: impl FnMut(&str) -> Result<()> + Send,
) -> Result<Completion> {
    let mut events = Events::default();
    let mut chat = Chat::default();
    let mut anthropic = super::anthropic::Stream::default();
    let mut gemini = super::gemini::Stream::default();
    let mut text = String::new();
    let mut bytes = 0usize;
    let mut published = String::new();
    let mut last_publish = Instant::now();
    while let Some(chunk) = response.chunk().await? {
        bytes = bytes.saturating_add(chunk.len());
        if bytes > MAX_STREAM {
            return Err(failure("model_response"));
        }
        for event in events.feed(&chunk)? {
            if protocol == ModelProtocol::OpenaiChat && event == "[DONE]" {
                let completion = chat.finish()?;
                if completion.text != published && !completion.text.is_empty() {
                    progress(&completion.text)?;
                }
                return Ok(completion);
            }
            let value: Value =
                serde_json::from_str(&event).map_err(|_| failure("model_response"))?;
            match protocol {
                ModelProtocol::OpenaiChat => {
                    chat.event(&value)?;
                    text.clone_from(&chat.text);
                }
                ModelProtocol::OpenaiResponses => match value["type"].as_str() {
                    Some("response.output_text.delta" | "response.refusal.delta") => {
                        append(&mut text, &value["delta"], MAX_TEXT)?;
                    }
                    Some("response.completed") => {
                        let completion = parse(protocol, value["response"].clone())?;
                        if completion.text != published && !completion.text.is_empty() {
                            progress(&completion.text)?;
                        }
                        return Ok(completion);
                    }
                    Some(
                        "error" | "response.failed" | "response.incomplete" | "response.cancelled",
                    ) => {
                        return Err(failure("model_incomplete"));
                    }
                    Some(_) => {}
                    None => return Err(failure("model_response")),
                },
                ModelProtocol::Anthropic | ModelProtocol::Gemini => {
                    let completion = match protocol {
                        ModelProtocol::Anthropic => anthropic.event(value)?,
                        ModelProtocol::Gemini => gemini.event(value)?,
                        _ => unreachable!(),
                    };
                    if let Some(completion) = completion {
                        if completion.text != published && !completion.text.is_empty() {
                            progress(&completion.text)?;
                        }
                        return Ok(completion);
                    }
                    text.clone_from(if protocol == ModelProtocol::Anthropic {
                        &anthropic.text
                    } else {
                        &gemini.text
                    });
                }
            }
            // Checkpoint the first text promptly, then at most four times per second.
            // Partial tool arguments and private reasoning are never published.
            if !text.is_empty()
                && text != published
                && (published.is_empty() || last_publish.elapsed() >= Duration::from_millis(250))
            {
                progress(&text)?;
                published.clone_from(&text);
                last_publish = Instant::now();
            }
        }
    }
    // A disconnected stream is not a completed generation, even with valid-looking calls.
    Err(failure("model_incomplete"))
}
