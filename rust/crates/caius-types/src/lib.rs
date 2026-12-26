//! Shared data types for Caius. This crate has **no I/O** and no dependencies on
//! other Caius crates, so it can be used by every layer (store, provider, agent,
//! protocol, UI) without creating cycles.

#![forbid(unsafe_code)]

pub mod ids;
pub mod model;
pub mod policy;
pub mod tools;

pub use ids::*;
pub use model::*;
pub use policy::*;
pub use tools::*;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The two modes Caius can run in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Chat,
    Code,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mode::Chat => write!(f, "chat"),
            Mode::Code => write!(f, "code"),
        }
    }
}

/// Role of a message in a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Tool,
    System,
}

/// Lifecycle state of an agent run (see SPEC §8.3). Transitions are validated
/// in `caius-agent`, but the enum lives here so the protocol and store agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Planning,
    AwaitingPlan,
    Working,
    AwaitingApproval,
    Verifying,
    Done,
    Cancelled,
    Interrupted,
    Failed,
    LimitReached,
}

/// Why a run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    StopSequence,
    ToolUse,
    MaxTokens,
    Cancelled,
    Interrupted,
    EndTurn,
    Limit,
    Error,
}

/// A single piece of an assistant message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContentBlock {
    Text { text: String },
    Image { media_type: String, data: String },
    ToolCall { call: ToolCall },
    ToolResult { call_id: CallId, result: ToolResult },
}

/// What the user sends in a message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputBlock {
    Text { text: String },
    Image { media_type: String, data: String },
}

/// A proposed plan shown to the user before edits (SPEC §19.5).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub goal: String,
    pub steps: Vec<PlanStep>,
    pub files: Vec<String>,
    pub risks: Vec<String>,
    pub verification: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanStep {
    pub label: String,
    pub done: bool,
}

/// Evidence attached to a completed run (SPEC §19).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceItem {
    TestRun {
        command: String,
        exit_code: i32,
        summary: String,
        call_id: Option<CallId>,
    },
    Build {
        command: String,
        exit_code: i32,
        call_id: Option<CallId>,
    },
    Lint {
        command: String,
        findings: Vec<String>,
        call_id: Option<CallId>,
    },
    HttpCheck {
        request: String,
        status: u16,
    },
    Metric {
        name: String,
        value: String,
        target: Option<String>,
    },
    Note {
        text: String,
    },
}

/// A view of an approval request, sent to clients (SPEC §8.2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApprovalView {
    pub id: ApprovalId,
    pub run_id: RunId,
    pub tool: String,
    pub summary: String,
    pub detail: String,
    pub risk: Risk,
    pub model_words: String,
    pub expires_at: Option<i64>,
}

/// Outcome of an approval decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    AllowOnce,
    AllowSession,
    Reject,
}

/// Token / cost record for one model call.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageView {
    pub provider: String,
    pub model: String,
    pub input_tokens: u32,
    pub cache_write: u32,
    pub cache_read: u32,
    pub output_tokens: u32,
    pub estimated_cost_micros: Option<i64>,
}

/// Stream qualifier for tool output chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

/// A stable timestamp helper.
pub fn now() -> DateTime<Utc> {
    Utc::now()
}

/// Error codes sent over the wire (SPEC §29 LOG-05).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unknown,
    BadRequest,
    Unauthorized,
    NotFound,
    ProviderError,
    RateLimited,
    ContextTooLong,
    ToolError,
    Internal,
}
