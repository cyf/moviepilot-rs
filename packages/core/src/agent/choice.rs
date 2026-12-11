use super::{AgentMessage, AgentSession, AgentState, AgentToolState};
use crate::{tools::ServiceTool, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(super) const TOOL: &str = "ask_user_choice";
const PREFIX: &str = "agent_interaction:choice:";

#[derive(Deserialize, Serialize)]
pub(crate) struct ChoiceOption {
    label: String,
    value: String,
    description: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Choice {
    id: String,
    title: Option<String>,
    #[serde(rename = "message")]
    prompt: String,
    options: Vec<ChoiceOption>,
}

pub(super) fn tool() -> ServiceTool {
    ServiceTool {
        name: TOOL.into(),
        description: "Ask the user to choose from buttons. This ends the current reply. The selected value arrives as the next user message.".into(),
        read_only: true,
        input_schema: json!({
            "type": "object",
            "required": ["message", "options"],
            "properties": {
                "message": {"type": "string"},
                "title": {"type": "string"},
                "options": {"type": "array", "minItems": 1, "maxItems": 12, "items": {
                    "type": "object", "required": ["label", "value"], "properties": {
                        "label": {"type": "string"}, "value": {"type": "string"},
                        "description": {"type": "string"}
                    }
                }}
            }
        }),
    }
}

pub(super) fn build(arguments: &Value) -> Result<Value> {
    #[derive(Deserialize)]
    struct Prompt {
        message: String,
        title: Option<String>,
        options: Vec<ChoiceOption>,
    }
    let invalid = || {
        AppError::new(
            "agent_choice",
            "Provide a question and between one and twelve valid choices.",
        )
    };
    let input: Prompt = serde_json::from_value(arguments.clone()).map_err(|_| invalid())?;
    if input.options.is_empty() || input.options.len() > 12 {
        return Err(invalid());
    }
    let text = |value: &str, limit: usize| !value.trim().is_empty() && value.len() <= limit;
    if !text(&input.message, 2048)
        || input
            .title
            .as_deref()
            .is_some_and(|title| !text(title, 256))
        || input.options.iter().any(|option| {
            !text(&option.label, 256)
                || !text(&option.value, 1024)
                || option
                    .description
                    .as_deref()
                    .is_some_and(|description| !text(description, 512))
        })
    {
        return Err(invalid());
    }
    Ok(serde_json::to_value(Choice {
        id: crate::service::id(),
        title: input.title,
        prompt: input.message,
        options: input.options,
    })?)
}

impl Choice {
    pub(crate) fn from_message(message: &AgentMessage) -> Option<Self> {
        let call = message
            .tools
            .iter()
            .find(|call| call.name == TOOL && call.state == AgentToolState::Completed)?;
        serde_json::from_value(call.result.as_ref()?.get("choice")?.clone()).ok()
    }

    pub(crate) fn pending(session: &AgentSession) -> Option<Self> {
        if session.state != AgentState::Completed {
            return None;
        }
        let message = session.messages.last()?;
        let created = chrono::DateTime::parse_from_rfc3339(&message.created_at).ok()?;
        (chrono::Utc::now().signed_duration_since(created) < chrono::TimeDelta::hours(24))
            .then(|| Self::from_message(message))
            .flatten()
    }

    pub(crate) fn display(&self) -> Value {
        let buttons: Vec<_> = self
            .options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                json!({
                    "label": option.label,
                    "callback_data": format!("{PREFIX}{}:{}", self.id, index + 1),
                    "description": option.description.as_deref().unwrap_or(&option.label),
                })
            })
            .collect();
        let button_rows: Vec<_> = buttons.iter().map(|button| [button]).collect();
        json!({"id": self.id, "title": self.title, "prompt": self.prompt, "buttons": buttons, "button_rows": button_rows})
    }

    pub(crate) fn resolve(&self, callback: &str, session_id: &str) -> Option<Value> {
        let (id, index) = callback
            .strip_prefix(PREFIX)
            .or_else(|| callback.strip_prefix("agent_choice:"))?
            .split_once(':')?;
        if id != self.id {
            return None;
        }
        let option = self
            .options
            .get(index.parse::<usize>().ok()?.checked_sub(1)?)?;
        let mut selection = self.display();
        let description = option.description.as_deref().unwrap_or(&option.label);
        selection["choice_id"] = json!(self.id);
        selection["request_id"] = json!(self.id);
        selection["selected_label"] = json!(option.label);
        selection["selected_value"] = json!(option.value);
        selection["selected_description"] = json!(description);
        Some(json!({
            "message": option.value, "display_message": description, "session_id": session_id,
            "choice_selection": selection, "feedback": selection,
        }))
    }

    pub(crate) fn matches(&self, selection: &Value, prompt: &str) -> bool {
        selection["choice_id"] == self.id
            && self
                .options
                .iter()
                .any(|option| selection["selected_label"] == option.label && option.value == prompt)
    }
}
