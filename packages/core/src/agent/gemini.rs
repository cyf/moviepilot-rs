//! Google Generative Language generateContent/streamGenerateContent adapters.
use super::{
    models::{block_history, call, failure, validate, Completion},
    ModelConfig,
};
use crate::{providers::endpoint, service::id, tools::ServiceTool, Result};
use serde_json::{json, Value};

pub(super) fn model_path(model: &str) -> Result<String> {
    let name = model.strip_prefix("models/").unwrap_or(model);
    if !name
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(failure("agent_validation"));
    }
    Ok(format!("models/{name}"))
}
pub(super) fn url(config: &ModelConfig) -> Result<String> {
    let method = if config.stream {
        "streamGenerateContent"
    } else {
        "generateContent"
    };
    let path = format!("{}:{method}", model_path(&config.model)?);
    let mut url = url::Url::parse(&endpoint(&config.base_url, &path)?)
        .map_err(|_| failure("agent_validation"))?;
    if config.stream {
        url.query_pairs_mut().append_pair("alt", "sse");
    }
    Ok(url.into())
}
pub(super) fn request(
    config: &ModelConfig,
    history: &[Value],
    tools: &[ServiceTool],
    instructions: &str,
) -> Result<Value> {
    let mut body = json!({"contents":block_history(history,"parts")?,"systemInstruction":{"parts":[{"text":instructions}]},"generationConfig":{"maxOutputTokens":config.max_output_tokens,"candidateCount":1}});
    if !tools.is_empty() {
        body["tools"] = json!([{"functionDeclarations":tools.iter().map(|tool|json!({"name":tool.name,"description":tool.description,"parametersJsonSchema":tool.input_schema})).collect::<Vec<_>>()}]);
        body["toolConfig"] = json!({"functionCallingConfig":{"mode":"AUTO"}});
    }
    Ok(body)
}
pub(super) fn parse(body: Value) -> Result<Completion> {
    if !body["promptFeedback"]["blockReason"].is_null() {
        return Err(failure("model_incomplete"));
    }
    let candidates = body["candidates"]
        .as_array()
        .filter(|items| items.len() == 1)
        .ok_or_else(|| failure("model_response"))?;
    let candidate = &candidates[0];
    if candidate["finishReason"] != "STOP" {
        return Err(failure("model_incomplete"));
    }
    if !candidate["index"].is_null() && candidate["index"] != 0 {
        return Err(failure("model_response"));
    }
    let mut content = candidate["content"].clone();
    if content["role"].is_null() && content.is_object() {
        content["role"] = json!("model");
    }
    if content["role"] != "model" {
        return Err(failure("model_response"));
    }
    let parts = content["parts"]
        .as_array()
        .filter(|parts| parts.len() <= 4096)
        .ok_or_else(|| failure("model_response"))?;
    let mut text = String::new();
    let mut calls = Vec::new();
    for part in parts {
        if let Some(function) = part.get("functionCall") {
            if !function.is_object() || function.get("partialArgs").is_some() {
                return Err(failure("model_response"));
            }
            let call_id = match function.get("id") {
                Some(value) => value.clone(),
                None => json!(id()),
            };
            calls.push(call(
                &call_id,
                &function["name"],
                &json!(serde_json::to_string(
                    function
                        .get("args")
                        .filter(|value| !value.is_null())
                        .unwrap_or(&json!({}))
                )?),
            )?);
        } else if let Some(value) = part.get("text") {
            let value = value.as_str().ok_or_else(|| failure("model_response"))?;
            if part["thought"] != true {
                text.push_str(value);
            }
        } else {
            return Err(failure("model_response"));
        }
    }
    validate(Completion {
        text,
        calls,
        wire: vec![content.clone()],
    })
}

#[derive(Default)]
pub(super) struct Stream {
    parts: Vec<Value>,
    pub text: String,
}
impl Stream {
    pub fn event(&mut self, event: Value) -> Result<Option<Completion>> {
        if !event["error"].is_null() || !event["promptFeedback"]["blockReason"].is_null() {
            return Err(failure("model_incomplete"));
        }
        let Some(candidates) = event.get("candidates") else {
            // Usage-only chunks can appear between content chunks.
            if event.get("usageMetadata").is_some() {
                return Ok(None);
            }
            return Err(failure("model_response"));
        };
        let candidates = candidates
            .as_array()
            .filter(|items| items.len() == 1)
            .ok_or_else(|| failure("model_incomplete"))?;
        let candidate = &candidates[0];
        if !candidate["index"].is_null() && candidate["index"] != 0 {
            return Err(failure("model_response"));
        }
        if let Some(content) = candidate.get("content") {
            if !content["role"].is_null() && content["role"] != "model" {
                return Err(failure("model_response"));
            }
            let parts = content["parts"]
                .as_array()
                .ok_or_else(|| failure("model_response"))?;
            if self.parts.len() + parts.len() > 4096 {
                return Err(failure("model_response"));
            }
            for part in parts {
                if part["thought"] != true {
                    if let Some(text) = part.get("text") {
                        super::stream::append(&mut self.text, text, 65536)?;
                    }
                }
                // Preserve part boundaries and thought signatures exactly. In particular,
                // never synthesize a function-call signature or merge it into a text part.
                self.parts.push(part.clone());
            }
        }
        if let Some(reason) = candidate
            .get("finishReason")
            .filter(|value| !value.is_null())
        {
            return parse(json!({"candidates":[{"index":0,"finishReason":reason,"content":{"role":"model","parts":std::mem::take(&mut self.parts)}}]})).map(Some);
        }
        Ok(None)
    }
}
