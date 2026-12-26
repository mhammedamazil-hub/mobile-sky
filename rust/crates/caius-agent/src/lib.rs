//! The agent turn loop (SPEC §8–§12, simplified for this build).
//!
//! One user turn = repeated model calls until the model stops asking for tools
//! or the step limit is reached. For each tool call the loop:
//!   1. resolves the tool's risk and target for this call,
//!   2. asks the policy engine (never the model) for a verdict,
//!   3. asks the `Approver` only when the verdict is `Ask`,
//!   4. runs the tool, streams the result, and feeds it back to the model.
//!
//! The loop itself does no I/O beyond the provider and tools it is given, so
//! it can be tested with a scripted provider (see tests).

#![forbid(unsafe_code)]

use async_trait::async_trait;
use caius_policy::{PolicyEngine, Verdict};
use caius_provider::ModelProvider;
use caius_tools::{find, Tool, Workspace};
use caius_types::*;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Mutex;
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("model provider: {0}")]
    Provider(#[from] ProviderError),
}

/// Settings for one agent.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub model: String,
    pub system: String,
    pub max_tokens: u32,
    pub temperature: f32,
    /// Maximum model calls per user turn (guards against tool loops).
    pub max_steps: u32,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            system: "You are Caius, a careful local assistant. Prefer small, verifiable steps."
                .into(),
            max_tokens: 4096,
            temperature: 0.2,
            max_steps: 25,
        }
    }
}

/// Conversation history owned by the caller and passed to every turn.
#[derive(Debug, Clone, Default)]
pub struct Conversation {
    pub messages: Vec<ModelMessage>,
}

/// Events streamed to the UI while a turn runs.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    Text(String),
    ToolStarted { name: String, target: String },
    ToolFinished { name: String, output: String, is_error: bool },
    Usage(Usage),
    Notice(String),
}

/// What a finished turn produced.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    pub stop: StopReason,
    /// All assistant text produced during the turn (across steps).
    pub text: String,
    pub steps: u32,
}

/// Answers approval prompts. The CLI implements this with stdin; tests use a
/// fixed answer.
#[async_trait]
pub trait Approver: Send + Sync {
    async fn decide(&self, view: &ApprovalView) -> Decision;
}

/// The agent. Holds the provider, tools, policy, workspace and per-session
/// "allow for session" grants.
pub struct Agent {
    provider: Box<dyn ModelProvider>,
    tools: Vec<Box<dyn Tool>>,
    policy: PolicyEngine,
    ws: Workspace,
    cfg: AgentConfig,
    session_allows: Mutex<HashSet<(String, String)>>,
}

impl Agent {
    pub fn new(
        provider: Box<dyn ModelProvider>,
        tools: Vec<Box<dyn Tool>>,
        policy: PolicyEngine,
        ws: Workspace,
        cfg: AgentConfig,
    ) -> Self {
        Self {
            provider,
            tools,
            policy,
            ws,
            cfg,
            session_allows: Mutex::new(HashSet::new()),
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    fn request(&self, conv: &Conversation) -> ModelRequest {
        ModelRequest {
            model: self.cfg.model.clone(),
            system: vec![ModelBlock::Text {
                text: self.cfg.system.clone(),
            }],
            messages: conv.messages.clone(),
            tools: self.tools.iter().map(|t| t.spec()).collect(),
            max_tokens: self.cfg.max_tokens,
            temperature: self.cfg.temperature,
            stop_sequences: Vec::new(),
            force_tools: false,
        }
    }

    /// Run one user turn, appending to `conv`. `on` receives streamed events.
    pub async fn run_turn<F>(
        &self,
        conv: &mut Conversation,
        user_text: &str,
        approver: &dyn Approver,
        mut on: F,
    ) -> Result<TurnOutcome, AgentError>
    where
        F: FnMut(AgentEvent),
    {
        conv.messages.push(ModelMessage {
            role: ModelRole::User,
            blocks: vec![ModelBlock::Text {
                text: user_text.to_string(),
            }],
        });
        let run_id = RunId::new();
        let mut all_text = String::new();

        for step in 1..=self.cfg.max_steps {
            let (tx, mut rx) = mpsc::channel::<ModelEvent>(64);
            let mut acc = Accumulator::default();
            let req = self.request(conv);

            let stream_fut = self.provider.stream(req, tx);
            let collect = async {
                while let Some(ev) = rx.recv().await {
                    match &ev {
                        ModelEvent::TextDelta(t) => on(AgentEvent::Text(t.clone())),
                        ModelEvent::Usage(u) => on(AgentEvent::Usage(u.clone())),
                        _ => {}
                    }
                    acc.apply(ev);
                }
            };
            let (res, ()) = tokio::join!(stream_fut, collect);
            res?;

            all_text.push_str(&acc.text);

            let mut blocks = Vec::new();
            if !acc.text.is_empty() {
                blocks.push(ModelBlock::Text {
                    text: acc.text.clone(),
                });
            }
            for call in &acc.calls {
                blocks.push(ModelBlock::ToolCall {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    arguments: parse_args(&call.args),
                });
            }
            if !blocks.is_empty() {
                conv.messages.push(ModelMessage {
                    role: ModelRole::Assistant,
                    blocks,
                });
            }

            let stop = map_stop(acc.stop, !acc.calls.is_empty());
            if acc.calls.is_empty() {
                return Ok(TurnOutcome {
                    stop,
                    text: all_text,
                    steps: step,
                });
            }

            let mut results = Vec::new();
            for call in &acc.calls {
                let block = self
                    .execute_call(&call.id, &call.name, &parse_args(&call.args), run_id, approver, &mut on)
                    .await;
                results.push(block);
            }
            conv.messages.push(ModelMessage {
                role: ModelRole::Tool,
                blocks: results,
            });
        }

        on(AgentEvent::Notice(format!(
            "stopped after {} steps (limit)",
            self.cfg.max_steps
        )));
        Ok(TurnOutcome {
            stop: StopReason::Limit,
            text: all_text,
            steps: self.cfg.max_steps,
        })
    }

    /// Gate and run one tool call, returning the result block for the model.
    async fn execute_call<F>(
        &self,
        id: &str,
        name: &str,
        args: &Value,
        run_id: RunId,
        approver: &dyn Approver,
        on: &mut F,
    ) -> ModelBlock
    where
        F: FnMut(AgentEvent),
    {
        let refuse = |msg: String| ModelBlock::ToolResult {
            id: id.to_string(),
            content: msg,
            is_error: true,
        };
        let Some(tool) = find(&self.tools, name) else {
            return refuse(format!("unknown tool `{name}`"));
        };
        let risk = match tool.risk(&self.ws, args) {
            Ok(r) => r,
            Err(e) => return refuse(e.to_string()),
        };
        let target = tool.target(args);
        on(AgentEvent::ToolStarted {
            name: name.to_string(),
            target: target.clone(),
        });

        let key = (name.to_string(), target.clone());
        let granted = self
            .session_allows
            .lock()
            .map(|s| s.contains(&key))
            .unwrap_or(false);
        let verdict = match self.policy.decide(name, &target, risk) {
            Verdict::Ask if granted => Verdict::Allow,
            v => v,
        };

        let verdict_ok = match verdict {
            Verdict::Allow => true,
            Verdict::Deny => false,
            Verdict::Ask => {
                let view = ApprovalView {
                    id: ApprovalId::new(),
                    run_id,
                    tool: name.to_string(),
                    summary: format!("{name}: {target}"),
                    detail: args.to_string(),
                    risk,
                    model_words: String::new(),
                    expires_at: None,
                };
                match approver.decide(&view).await {
                    Decision::Reject => false,
                    Decision::AllowOnce => true,
                    Decision::AllowSession => {
                        // Never remember grants for destructive or secret-reading calls.
                        if !matches!(risk, Risk::Destructive | Risk::Secret) {
                            if let Ok(mut s) = self.session_allows.lock() {
                                s.insert(key);
                            }
                        }
                        true
                    }
                }
            }
        };
        if !verdict_ok {
            let msg = if verdict == Verdict::Deny {
                "denied by policy"
            } else {
                "rejected by the user"
            };
            on(AgentEvent::ToolFinished {
                name: name.to_string(),
                output: msg.to_string(),
                is_error: true,
            });
            return refuse(msg.to_string());
        }

        let result = match tool.run(&self.ws, args.clone()).await {
            Ok(r) => r,
            Err(e) => ToolResult::err(e.to_string()),
        };
        let mut content = result.output.clone();
        if let Some(blob) = &result.blob_ref {
            content.push_str(&format!("\n[full output stored as blob {blob}]"));
        }
        on(AgentEvent::ToolFinished {
            name: name.to_string(),
            output: result.output,
            is_error: result.is_error,
        });
        ModelBlock::ToolResult {
            id: id.to_string(),
            content,
            is_error: result.is_error,
        }
    }
}

#[derive(Debug, Default)]
struct Accumulator {
    text: String,
    calls: Vec<PendingCall>,
    stop: Option<ModelStopReason>,
}

#[derive(Debug)]
struct PendingCall {
    id: String,
    name: String,
    args: String,
}

impl Accumulator {
    fn apply(&mut self, ev: ModelEvent) {
        match ev {
            ModelEvent::TextDelta(t) => self.text.push_str(&t),
            ModelEvent::ToolCallStart { id, name } => self.calls.push(PendingCall {
                id,
                name,
                args: String::new(),
            }),
            ModelEvent::ToolCallDelta { id, json_fragment } => {
                if let Some(c) = self.calls.iter_mut().find(|c| c.id == id) {
                    c.args.push_str(&json_fragment);
                }
            }
            ModelEvent::Stop(r) => self.stop = Some(r),
            ModelEvent::ToolCallEnd { .. }
            | ModelEvent::ThinkingDelta(_)
            | ModelEvent::Usage(_) => {}
        }
    }
}

/// Parse accumulated tool arguments. Empty input means no arguments; invalid
/// JSON is passed through as a string so the tool reports a clear error.
fn parse_args(raw: &str) -> Value {
    if raw.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

fn map_stop(r: Option<ModelStopReason>, had_tools: bool) -> StopReason {
    match r {
        Some(ModelStopReason::ToolUse) => StopReason::ToolUse,
        Some(ModelStopReason::MaxTokens) => StopReason::MaxTokens,
        Some(ModelStopReason::StopSequence) => StopReason::StopSequence,
        Some(ModelStopReason::Error) => StopReason::Error,
        Some(ModelStopReason::EndTurn) | None => {
            if had_tools {
                StopReason::ToolUse
            } else {
                StopReason::EndTurn
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caius_policy::PolicyEngine;

    /// Replays one script of events per `stream` call.
    struct Scripted {
        scripts: Mutex<Vec<Vec<ModelEvent>>>,
    }

    #[async_trait]
    impl ModelProvider for Scripted {
        fn kind(&self) -> ProviderKind {
            ProviderKind::OpenAiCompatible
        }
        fn capabilities(&self, _: &str) -> Capabilities {
            Capabilities::default()
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
            Ok(vec![])
        }
        async fn stream(
            &self,
            _req: ModelRequest,
            tx: mpsc::Sender<ModelEvent>,
        ) -> Result<(), ProviderError> {
            let script = self.scripts.lock().unwrap().remove(0);
            for ev in script {
                if tx.send(ev).await.is_err() {
                    break;
                }
            }
            Ok(())
        }
    }

    struct Fixed(Decision);

    #[async_trait]
    impl Approver for Fixed {
        async fn decide(&self, _view: &ApprovalView) -> Decision {
            self.0
        }
    }

    fn make_agent(level: PermissionLevel, scripts: Vec<Vec<ModelEvent>>) -> (tempfile::TempDir, Agent) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let ws = Workspace::new(&root, dir.path().join("blobs")).unwrap();
        let provider = Box::new(Scripted {
            scripts: Mutex::new(scripts),
        });
        let agent = Agent::new(
            provider,
            caius_tools::builtin_tools(),
            PolicyEngine::new(level, vec![], true),
            ws,
            AgentConfig {
                model: "test".into(),
                ..Default::default()
            },
        );
        (dir, agent)
    }

    fn tool_call(id: &str, name: &str, args: &str) -> Vec<ModelEvent> {
        vec![
            ModelEvent::ToolCallStart { id: id.into(), name: name.into() },
            ModelEvent::ToolCallDelta { id: id.into(), json_fragment: args.into() },
            ModelEvent::ToolCallEnd { id: id.into() },
            ModelEvent::Stop(ModelStopReason::ToolUse),
        ]
    }

    fn final_text(t: &str) -> Vec<ModelEvent> {
        vec![
            ModelEvent::TextDelta(t.into()),
            ModelEvent::Stop(ModelStopReason::EndTurn),
        ]
    }

    // AGT-01: a model tool call is executed when policy allows it, and the
    // loop continues to a final answer.
    #[tokio::test]
    async fn tool_call_runs_then_answers() {
        let (_d, agent) = make_agent(
            PermissionLevel::Full,
            vec![
                tool_call("c1", "write_file", r#"{"path":"hello.txt","content":"hi"}"#),
                final_text("done"),
            ],
        );
        let mut conv = Conversation::default();
        let mut events = Vec::new();
        let out = agent
            .run_turn(&mut conv, "make a file", &Fixed(Decision::Reject), |e| events.push(e))
            .await
            .unwrap();
        assert_eq!(out.text, "done");
        assert_eq!(out.stop, StopReason::EndTurn);
        assert_eq!(out.steps, 2);
        assert!(agent.workspace().root().join("hello.txt").exists());
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolFinished { is_error: false, .. })));
    }

    // SEC-02 / POL-03: a destructive call asks; a rejection means it never runs.
    #[tokio::test]
    async fn rejected_destructive_call_does_not_run() {
        let (_d, agent) = make_agent(
            PermissionLevel::Full,
            vec![
                tool_call("c1", "run_command", r#"{"command":"rm -rf keepme"}"#),
                final_text("ok"),
            ],
        );
        std::fs::create_dir_all(agent.workspace().root().join("keepme")).unwrap();
        let mut conv = Conversation::default();
        agent
            .run_turn(&mut conv, "clean up", &Fixed(Decision::Reject), |_| {})
            .await
            .unwrap();
        assert!(agent.workspace().root().join("keepme").exists());
        // The rejection is visible to the model as an error result.
        let result = conv
            .messages
            .iter()
            .flat_map(|m| m.blocks.iter())
            .find_map(|b| match b {
                ModelBlock::ToolResult { content, is_error, .. } => Some((content.clone(), *is_error)),
                _ => None,
            })
            .unwrap();
        assert_eq!(result, ("rejected by the user".to_string(), true));
    }

    // AGT-02: approved destructive call runs once it is allowed.
    #[tokio::test]
    async fn approved_call_runs() {
        let (_d, agent) = make_agent(
            PermissionLevel::Ask,
            vec![
                tool_call("c1", "write_file", r#"{"path":"x.txt","content":"1"}"#),
                final_text("ok"),
            ],
        );
        let mut conv = Conversation::default();
        agent
            .run_turn(&mut conv, "write", &Fixed(Decision::AllowOnce), |_| {})
            .await
            .unwrap();
        assert!(agent.workspace().root().join("x.txt").exists());
    }

    #[tokio::test]
    async fn unknown_tool_is_reported_not_fatal() {
        let (_d, agent) = make_agent(
            PermissionLevel::Full,
            vec![tool_call("c1", "nope", "{}"), final_text("fine")],
        );
        let mut conv = Conversation::default();
        let out = agent
            .run_turn(&mut conv, "x", &Fixed(Decision::Reject), |_| {})
            .await
            .unwrap();
        assert_eq!(out.text, "fine");
    }

    #[test]
    fn parse_args_handles_empty_and_invalid() {
        assert_eq!(parse_args(""), json!({}));
        assert_eq!(parse_args("{\"a\":1}"), json!({"a": 1}));
        assert_eq!(parse_args("{bad"), Value::String("{bad".into()));
    }
}
