//! Wire protocol shared by every Caius client and the daemon (SPEC §8).
//!
//! One message schema is used for both local IPC (WebSocket over 127.0.0.1 or a
//! Unix socket) and the encrypted remote transport (iroh QUIC). Every message
//! carries a protocol version `v` and a unique `id`. Server events carry a
//! per-session increasing `seq` so a client can resume with `since_seq` and
//! miss nothing (PRO-03 / PRO-04).

#![forbid(unsafe_code)]

use caius_types::*;
use serde::{Deserialize, Serialize};

/// Current protocol major version. Bump the major on any breaking change; the
/// daemon rejects clients with a different major (PRO-05).
pub const PROTOCOL_VERSION: u16 = 1;

/// Wraps any message body with version and id (SPEC §8.2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Envelope<T> {
    pub v: u16,
    pub id: uuid::Uuid,
    pub body: T,
}

impl<T> Envelope<T> {
    pub fn new(body: T) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id: uuid::Uuid::new_v4(),
            body,
        }
    }
}

/// What kind of client is connecting (used for capability negotiation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Cli,
    Tui,
    Desktop,
    Mobile,
}

/// Messages sent from a client to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    Hello {
        client: ClientKind,
        since_seq: Option<u64>,
    },
    CreateSession {
        project: Option<ProjectId>,
        mode: Mode,
    },
    SendMessage {
        session: SessionId,
        content: Vec<InputBlock>,
    },
    Interrupt {
        session: SessionId,
    },
    Approve {
        approval: ApprovalId,
        decision: Decision,
    },
    ApprovePlan {
        run: RunId,
        edits: Option<String>,
    },
    Fork {
        session: SessionId,
        at_message: MessageId,
    },
    Revert {
        checkpoint: CheckpointId,
        paths: Option<Vec<String>>,
    },
    ListSessions {
        query: Option<String>,
        cursor: Option<String>,
    },
    Subscribe {
        session: SessionId,
    },
}

/// Events pushed from the daemon to a client. Each carries the `seq` of the
/// session it belongs to (filled in by the daemon).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    RunStarted {
        run: RunId,
    },
    TextDelta {
        run: RunId,
        text: String,
    },
    PlanProposed {
        run: RunId,
        plan: Plan,
    },
    ToolStarted {
        run: RunId,
        call: ToolCallView,
    },
    ToolOutput {
        run: RunId,
        call: CallId,
        chunk: String,
        stream: Stream,
    },
    ToolFinished {
        run: RunId,
        call: CallId,
        status: ToolStatus,
    },
    ApprovalNeeded {
        approval: ApprovalView,
    },
    ApprovalResolved {
        approval: ApprovalId,
        decision: Decision,
    },
    Evidence {
        run: RunId,
        items: Vec<EvidenceItem>,
    },
    UsageUpdated {
        run: RunId,
        usage: UsageView,
    },
    RunFinished {
        run: RunId,
        reason: StopReason,
    },
    Error {
        code: ErrorCode,
        message: String,
        retryable: bool,
    },
}

/// A view of a tool call emitted when it starts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCallView {
    pub id: CallId,
    pub name: String,
    pub args_summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Success,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionSummary {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub mode: Mode,
    pub title: String,
    pub status: String,
    pub updated_at: i64,
}

/// Validates that a client's major version is compatible with the daemon.
pub fn check_version(v: u16) -> Result<(), ProtocolError> {
    if v != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            got: v,
            want: PROTOCOL_VERSION,
        });
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ProtocolError {
    #[error("unsupported protocol version {got}; expected {want}")]
    UnsupportedVersion { got: u16, want: u16 },
    #[error("invalid message: {0}")]
    Invalid(&'static str),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrip() {
        let msg = ClientMsg::CreateSession {
            project: None,
            mode: Mode::Code,
        };
        let env = Envelope::new(msg);
        assert_eq!(env.v, PROTOCOL_VERSION);
        let json = serde_json::to_string(&env).unwrap();
        let back: Envelope<ClientMsg> = serde_json::from_str(&json).unwrap();
        assert_eq!(env, back);
    }

    #[test]
    fn version_check() {
        assert!(check_version(PROTOCOL_VERSION).is_ok());
        assert!(check_version(PROTOCOL_VERSION + 1).is_err());
    }

    #[test]
    fn server_event_tagged() {
        let ev = ServerEvent::RunFinished {
            run: RunId::new(),
            reason: StopReason::EndTurn,
        };
        let json = serde_json::to_value(&ev).unwrap();
        assert_eq!(json["type"], "run_finished");
    }
}
