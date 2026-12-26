//! Model-provider data types. The `ModelProvider` *trait* lives in
//! `caius-provider`; this module holds the plain data passed across it.

use crate::tools::ToolSpec;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Which kind of endpoint a provider adapter talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Anthropic,
    OpenAiCompatible,
    Ollama,
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::OpenAiCompatible => "openai_compatible",
            ProviderKind::Ollama => "ollama",
        };
        write!(f, "{s}")
    }
}

/// One model offered by a provider.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: Option<String>,
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
}

/// What a model can do. Empty by default; adapters fill this in.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Capabilities {
    pub tools: bool,
    pub parallel_tools: bool,    // not yet used by the loop but advertised
    pub images: bool,
    pub prompt_caching: bool,
    pub thinking: bool,
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
}

/// A chat message handed to a provider.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelMessage {
    pub role: ModelRole,
    pub blocks: Vec<ModelBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    System,
    User,
    Assistant,
    Tool,
}

/// A content block inside a `ModelMessage`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelBlock {
    Text { text: String },
    Image { media_type: String, data: String },
    /// Tool call emitted by the assistant.
    ToolCall { id: String, name: String, arguments: serde_json::Value },
    /// Result of a tool call, attached as a `tool` role message.
    ToolResult { id: String, content: String, is_error: bool },
}

/// Everything needed to make one streaming request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelRequest {
    pub model: String,
    pub system: Vec<ModelBlock>,
    pub messages: Vec<ModelMessage>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
    pub temperature: f32,
    #[serde(default)]
    pub stop_sequences: Vec<String>,
    /// When true, ask the model to emit tool calls rather than text.
    #[serde(default)]
    pub force_tools: bool,
}

/// Token accounting for one call.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    pub input_tokens: u32,
    pub cache_write: u32,
    pub cache_read: u32,
    pub output_tokens: u32,
}

/// Streaming events produced by a provider adapter (SPEC §9.1).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ModelEvent {
    TextDelta(String),
    ThinkingDelta(String),
    ToolCallStart { id: String, name: String },
    ToolCallDelta { id: String, json_fragment: String },
    ToolCallEnd { id: String },
    Usage(Usage),
    Stop(ModelStopReason),
}

impl ModelEvent {
    /// Approximate token estimate of an event (used when no usage is reported).
    pub fn approx_tokens(&self) -> u32 {
        match self {
            ModelEvent::TextDelta(s) | ModelEvent::ThinkingDelta(s) => (s.len() / 4) as u32,
            ModelEvent::ToolCallDelta { json_fragment, .. } => (json_fragment.len() / 4) as u32,
            _ => 0,
        }
    }
}

/// Why a request failed, with a retry hint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ProviderError {
    Unauthorized,
    NotFound(String),
    RateLimited(Option<u64>), // retry-after seconds
    ServerError(u16),
    Network(String),
    ContextTooLong,
    BadRequest(String),
    Parse(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Unauthorized => write!(f, "authentication failed (401)"),
            ProviderError::NotFound(m) => write!(f, "not found: {m}"),
            ProviderError::RateLimited(Some(s)) => write!(f, "rate limited; retry after {s}s"),
            ProviderError::RateLimited(None) => write!(f, "rate limited"),
            ProviderError::ServerError(c) => write!(f, "server error {c}"),
            ProviderError::Network(m) => write!(f, "network error: {m}"),
            ProviderError::ContextTooLong => write!(f, "context window exceeded"),
            ProviderError::BadRequest(m) => write!(f, "bad request: {m}"),
            ProviderError::Parse(m) => write!(f, "parse error: {m}"),
        }
    }
}

impl std::error::Error for ProviderError {}

/// A model's reported stop reason (provider-agnostic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStopReason {
    StopSequence,
    ToolUse,
    MaxTokens,
    EndTurn,
    Error,
}
