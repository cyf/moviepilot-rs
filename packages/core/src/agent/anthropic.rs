//! Anthropic Messages API, pinned to the 2023-06-01 wire contract.
use super::{
    models::{block_history, call, failure, validate, Completion},
    ModelConfig,
};
use crate::{tools::ServiceTool, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) fn request(
    config: &ModelConfig,
    history: &[Value],
    tools: &[ServiceTool],
    instructions: &str,
) -> Result<Value> {
    let mut body = json!({"model":config.model,"system":instructions,"messages":block_history(history,"content")?,"max_tokens":config.max_output_tokens,"stream":config.stream});
    if !tools.is_empty() {
        body["tools"]=tools.iter().map(|tool|json!({"name":tool.name,"description":tool.description,"input_schema":tool.input_schema})).collect();
        body["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
    }
    Ok(body)
}
pub(super) fn parse(body: Value) -> Result<Completion> {
    if body["type"] != "message" || body["role"] != "assistant" {
        return Err(failure("model_response"));
    }
    if !matches!(
        body["stop_reason"].as_str(),
        Some("end_turn" | "stop_sequence" | "tool_use" | "refusal")
    ) {
        return Err(failure("model_incomplete"));
    }
    let content = body["content"]
        .as_array()
        .filter(|parts| parts.len() <= 64)
        .ok_or_else(|| failure("model_response"))?;
    let mut text = String::new();
    let mut calls = Vec::new();
    for part in content {
        match part["type"].as_str() {
            Some("text") => text.push_str(
                part["text"]
                    .as_str()
                    .ok_or_else(|| failure("model_response"))?,
            ),
            Some("tool_use") => calls.push(call(
                &part["id"],
                &part["name"],
                &json!(serde_json::to_string(&part["input"])?),
            )?),
            Some("thinking") => {
                if !part["thinking"].is_string() || !part["signature"].is_string() {
                    return Err(failure("model_response"));
                }
            }
            Some("redacted_thinking") => {
                if !part["data"].is_string() {
                    return Err(failure("model_response"));
                }
            }
            _ => return Err(failure("model_response")),
        }
    }
    if (body["stop_reason"] == "tool_use") == calls.is_empty() {
        return Err(failure("model_incomplete"));
    }
    validate(Completion {
        text,
        calls,
        wire: vec![json!({"role":"assistant","content":content})],
    })
}

struct Block {
    value: Value,
    arguments: String,
    closed: bool,
}
#[derive(Default)]
pub(super) struct Stream {
    started: bool,
    finish: Option<String>,
    blocks: BTreeMap<u64, Block>,
    pub text: String,
}
impl Stream {
    pub fn event(&mut self, event: Value) -> Result<Option<Completion>> {
        match event["type"].as_str() {
            Some("message_start") => {
                if self.started
                    || event["message"]["type"] != "message"
                    || event["message"]["role"] != "assistant"
                    || event["message"]["content"] != json!([])
                {
                    return Err(failure("model_response"));
                }
                self.started = true;
            }
            Some("ping") => {}
            Some("error") => return Err(failure("model_incomplete")),
            Some("content_block_start") => {
                let index = event["index"]
                    .as_u64()
                    .filter(|index| *index < 64)
                    .ok_or_else(|| failure("model_response"))?;
                if !self.started
                    || self.finish.is_some()
                    || index != self.blocks.len() as u64
                    || !event["content_block"].is_object()
                {
                    return Err(failure("model_response"));
                }
                self.blocks.insert(
                    index,
                    Block {
                        value: event["content_block"].clone(),
                        arguments: String::new(),
                        closed: false,
                    },
                );
            }
            Some("content_block_delta" | "content_block_stop") => {
                let index = event["index"]
                    .as_u64()
                    .ok_or_else(|| failure("model_response"))?;
                let block = self
                    .blocks
                    .get_mut(&index)
                    .filter(|block| !block.closed && self.finish.is_none())
                    .ok_or_else(|| failure("model_response"))?;
                if event["type"] == "content_block_stop" {
                    block.closed = true;
                    if !block.arguments.is_empty() {
                        block.value["input"] = serde_json::from_str(&block.arguments)
                            .map_err(|_| failure("model_response"))?;
                    }
                } else {
                    let delta = &event["delta"];
                    let (field, fragment, bound) =
                        match (block.value["type"].as_str(), delta["type"].as_str()) {
                            (Some("text"), Some("text_delta")) => ("text", &delta["text"], 65536),
                            (Some("thinking"), Some("thinking_delta")) => {
                                ("thinking", &delta["thinking"], 1024 * 1024)
                            }
                            (Some("thinking"), Some("signature_delta")) => {
                                ("signature", &delta["signature"], 1024 * 1024)
                            }
                            (Some("tool_use"), Some("input_json_delta")) => {
                                super::stream::append(
                                    &mut block.arguments,
                                    &delta["partial_json"],
                                    32768,
                                )?;
                                return Ok(None);
                            }
                            _ => return Err(failure("model_response")),
                        };
                    let mut value = block.value[field].as_str().unwrap_or_default().to_owned();
                    super::stream::append(&mut value, fragment, bound)?;
                    block.value[field] = json!(value);
                }
            }
            Some("message_delta") => {
                if !self.started || self.blocks.values().any(|block| !block.closed) {
                    return Err(failure("model_response"));
                }
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    if self.finish.is_some() {
                        return Err(failure("model_response"));
                    }
                    self.finish = Some(reason.into());
                }
            }
            Some("message_stop") => {
                if !self.started
                    || self.finish.is_none()
                    || self.blocks.values().any(|block| !block.closed)
                {
                    return Err(failure("model_incomplete"));
                }
                let content: Vec<_> = std::mem::take(&mut self.blocks)
                    .into_values()
                    .map(|block| block.value)
                    .collect();
                return parse(json!({"type":"message","role":"assistant","content":content,"stop_reason":self.finish})).map(Some);
            }
            Some(_) => {} // Providers may add lifecycle events without changing content blocks.
            None => return Err(failure("model_response")),
        }
        self.text.clear();
        for block in self
            .blocks
            .values()
            .filter(|block| block.value["type"] == "text")
        {
            super::stream::append(&mut self.text, &block.value["text"], 65536)?;
        }
        Ok(None)
    }
}
