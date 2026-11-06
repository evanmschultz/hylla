//! Typed OpenAI-compatible chat conversations and function-tool messages.

use serde::{Deserialize, Serialize};

use crate::LlmError;

/// One request's ordered history and the tools the model may name.
#[derive(Debug, Clone, Copy)]
pub struct ConversationRequest<'a> {
    pub messages: &'a [ConversationMessage],
    pub tools: &'a [ToolDefinition],
}

/// One message in provider order.
#[derive(Debug, Clone, PartialEq)]
pub enum ConversationMessage {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant(AssistantMessage),
    Tool {
        tool_call_id: String,
        content: String,
    },
}

impl ConversationMessage {
    #[must_use]
    pub fn system(content: impl Into<String>) -> Self {
        Self::System {
            content: content.into(),
        }
    }

    #[must_use]
    pub fn user(content: impl Into<String>) -> Self {
        Self::User {
            content: content.into(),
        }
    }

    #[must_use]
    pub fn tool(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Tool {
            tool_call_id: tool_call_id.into(),
            content: content.into(),
        }
    }
}

/// An assistant turn, including provider state required by the next request.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub content: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub reasoning_details: Option<serde_json::Value>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// A function tool declared for this request.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDefinition {
    pub name: String,
    pub description: Option<String>,
    pub parameters: serde_json::Value,
    pub strict: Option<bool>,
}

/// A function call whose original JSON arguments survive replay unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    arguments: String,
}

impl ToolCall {
    /// Validates the argument object once so no invalid call can be dispatched.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Result<Self, LlmError> {
        let id = id.into();
        let name = name.into();
        if id.is_empty() || name.is_empty() {
            return Err(LlmError::InvalidConversation {
                reason: "tool call id and name must not be empty".to_owned(),
            });
        }
        let arguments = arguments.into();
        let value: serde_json::Value =
            serde_json::from_str(&arguments).map_err(|e| LlmError::InvalidToolArguments {
                id: id.clone(),
                reason: e.to_string(),
            })?;
        if !value.is_object() {
            return Err(LlmError::InvalidToolArguments {
                id,
                reason: "arguments must be a JSON object".to_owned(),
            });
        }
        Ok(Self {
            id,
            name,
            arguments,
        })
    }

    #[must_use]
    pub fn arguments(&self) -> &str {
        &self.arguments
    }

    /// Parses on demand without replacing the exact replay representation.
    pub fn arguments_json(&self) -> Result<serde_json::Value, LlmError> {
        serde_json::from_str(&self.arguments).map_err(|e| LlmError::InvalidToolArguments {
            id: self.id.clone(),
            reason: e.to_string(),
        })
    }
}

impl Serialize for ToolCall {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Function<'a> {
            name: &'a str,
            arguments: &'a str,
        }
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            r#type: &'static str,
            function: Function<'a>,
        }
        Wire {
            id: &self.id,
            r#type: "function",
            function: Function {
                name: &self.name,
                arguments: &self.arguments,
            },
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ToolCall {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Function {
            name: String,
            arguments: String,
        }
        #[derive(Deserialize)]
        struct Wire {
            id: String,
            r#type: String,
            function: Function,
        }
        let wire = Wire::deserialize(deserializer)?;
        if wire.r#type != "function" {
            return Err(serde::de::Error::custom(format!(
                "unsupported tool call type `{}`",
                wire.r#type
            )));
        }
        ToolCall::new(wire.id, wire.function.name, wire.function.arguments)
            .map_err(serde::de::Error::custom)
    }
}

/// One provider completion with its assistant turn and accounting.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationCompletion {
    pub message: AssistantMessage,
    pub finish_reason: Option<String>,
    pub usage: Option<crate::Usage>,
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireTool<'a> {
    r#type: &'static str,
    function: WireFunction<'a>,
}

#[derive(Debug, Serialize)]
struct WireFunction<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: &'a Option<String>,
    parameters: &'a serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    strict: &'a Option<bool>,
}

impl<'a> From<&'a ToolDefinition> for WireTool<'a> {
    fn from(tool: &'a ToolDefinition) -> Self {
        Self {
            r#type: "function",
            function: WireFunction {
                name: &tool.name,
                description: &tool.description,
                parameters: &tool.parameters,
                strict: &tool.strict,
            },
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "role")]
pub(crate) enum WireMessage<'a> {
    #[serde(rename = "system")]
    System { content: &'a str },
    #[serde(rename = "user")]
    User { content: &'a str },
    #[serde(rename = "assistant")]
    Assistant {
        content: &'a Option<String>,
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        tool_calls: &'a [ToolCall],
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning_details: &'a Option<serde_json::Value>,
        #[serde(flatten)]
        extra: &'a serde_json::Map<String, serde_json::Value>,
    },
    #[serde(rename = "tool")]
    Tool {
        tool_call_id: &'a str,
        content: &'a str,
    },
}

impl<'a> From<&'a ConversationMessage> for WireMessage<'a> {
    fn from(message: &'a ConversationMessage) -> Self {
        match message {
            ConversationMessage::System { content } => Self::System { content },
            ConversationMessage::User { content } => Self::User { content },
            ConversationMessage::Assistant(message) => Self::Assistant {
                content: &message.content,
                tool_calls: &message.tool_calls,
                reasoning: &message.reasoning,
                reasoning_details: &message.reasoning_details,
                extra: &message.extra,
            },
            ConversationMessage::Tool {
                tool_call_id,
                content,
            } => Self::Tool {
                tool_call_id,
                content,
            },
        }
    }
}
