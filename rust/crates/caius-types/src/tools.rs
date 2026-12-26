//! Tool-facing types: the risk classes, the tool specification, and the call /
//! result envelope shared between the agent, the tools, the policy engine and
//! the client protocol.

use crate::ids::CallId;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Risk class of a tool or command. The same enum classifies shell commands
/// (SPEC §13.4) and built-in tools, so the policy engine has one vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Read,       // reading files / the repo
    Write,      // editing files inside the project
    Execute,    // running code / builds / tests
    Destructive, // rm, reset --hard, sudo, dropping tables
    Outbound,   // network egress: push, curl -d, ssh, web fetch
    Secret,     // reading credentials / key material
}

impl fmt::Display for Risk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Risk::Read => "read",
            Risk::Write => "write",
            Risk::Execute => "execute",
            Risk::Destructive => "destructive",
            Risk::Outbound => "outbound",
            Risk::Secret => "secret",
        };
        write!(f, "{s}")
    }
}

/// Static description of a tool, including a JSON-schema for its arguments.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema (draft-07) describing the tool's arguments.
    pub schema: serde_json::Value,
    /// Default risk class before the policy engine refines it per-call.
    pub risk: Risk,
}

/// An invocation of a tool by the model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCall {
    pub id: CallId,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// The outcome of running a tool.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolResult {
    /// Human/assistant readable output. Large outputs are truncated here and
    /// the full text is stored as a blob (see `blob_ref`).
    pub output: String,
    pub is_error: bool,
    /// True when `output` was truncated for the context window.
    pub truncated: bool,
    /// Reference to the full output blob, if one was written.
    pub blob_ref: Option<String>,
    /// Optional machine-readable structured payload (e.g. a diff).
    pub structured: Option<serde_json::Value>,
}

impl ToolResult {
    pub fn ok(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            is_error: false,
            truncated: false,
            blob_ref: None,
            structured: None,
        }
    }

    pub fn err(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            is_error: true,
            truncated: false,
            blob_ref: None,
            structured: None,
        }
    }
}

/// Error returned when a tool cannot run at all (distinct from a tool producing
/// an `is_error` result, which is a normal, model-visible outcome).
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("refused: {0}")]
    Refused(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("command failed: {0}")]
    Command(String),
    #[error("{0}")]
    Other(String),
}
