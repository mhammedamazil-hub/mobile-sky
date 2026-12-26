//! Model provider adapters (SPEC §9). Three wire protocols are supported:
//!
//! * `OpenAiCompatible` — `POST {base}/chat/completions`, SSE (`data:` lines).
//!   Covers OpenAI, OpenRouter, LM Studio, llama.cpp server, vLLM, etc.
//! * `Ollama` — `POST {base}/api/chat`, newline-delimited JSON.
//! * `Anthropic` — `POST {base}/v1/messages`, SSE with typed events.
//!
//! Each adapter is split into pure pieces (request body builders and line
//! parsers, unit-tested below) and a thin HTTP layer. Adapters send
//! `ModelEvent`s into an mpsc channel as they arrive (streaming, SPEC §9.1).
//! API keys are passed in by the caller and are never written to config or logs.

#![forbid(unsafe_code)]

use async_trait::async_trait;
use caius_types::*;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;
use tokio::sync::mpsc;

/// Connection settings for one provider. The API key is held only in memory;
/// it is resolved from the OS keychain or an environment variable by the
/// caller (CFG-04) and is redacted from `Debug` output.
#[derive(Clone)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key: Option<String>,
    pub timeout_secs: u64,
}

impl ProviderConfig {
    /// Sensible default endpoint for each provider kind.
    pub fn default_base_url(kind: ProviderKind) -> &'static str {
        match kind {
            ProviderKind::OpenAiCompatible => "https://api.openai.com/v1",
            ProviderKind::Ollama => "http://localhost:11434",
            ProviderKind::Anthropic => "https://api.anthropic.com",
        }
    }
}

impl fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

/// The provider trait the agent loop depends on.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;

    /// Capabilities for a model. Adapters use conservative defaults.
    fn capabilities(&self, model: &str) -> Capabilities;

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;

    /// Stream one completion. Events are sent in order. The sender is dropped
    /// when this returns, which signals the end of the stream to the receiver.
    /// If the receiver is dropped the adapter stops quietly (cancellation).
    async fn stream(
        &self,
        req: ModelRequest,
        tx: mpsc::Sender<ModelEvent>,
    ) -> Result<(), ProviderError>;
}

/// Build the adapter for a config.
pub fn build(cfg: ProviderConfig) -> Result<Box<dyn ModelProvider>, ProviderError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(cfg.timeout_secs.max(1)))
        .build()
        .map_err(|e| ProviderError::Network(e.to_string()))?;
    let base = cfg.base_url.trim_end_matches('/').to_string();
    let cfg = ProviderConfig { base_url: base, ..cfg };
    let provider: Box<dyn ModelProvider> = match cfg.kind {
        ProviderKind::OpenAiCompatible => Box::new(OpenAiCompatible { cfg, client }),
        ProviderKind::Ollama => Box::new(Ollama { cfg, client }),
        ProviderKind::Anthropic => Box::new(Anthropic { cfg, client }),
    };
    Ok(provider)
}

// ---------------------------------------------------------------------------
// Shared HTTP plumbing
// ---------------------------------------------------------------------------

fn net_err(e: reqwest::Error) -> ProviderError {
    ProviderError::Network(e.to_string())
}

fn short(s: &str) -> String {
    s.chars().take(300).collect()
}

/// Map an HTTP status to a `ProviderError` (SPEC §9.4 retry classes).
async fn check_status(resp: reqwest::Response) -> Result<reqwest::Response, ProviderError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let text = resp.text().await.unwrap_or_default();
    let lower = text.to_ascii_lowercase();
    let code = status.as_u16();
    Err(match code {
        401 | 403 => ProviderError::Unauthorized,
        404 => ProviderError::NotFound(short(&text)),
        429 => ProviderError::RateLimited(retry_after),
        400 | 413 if lower.contains("context") || lower.contains("too long") => {
            ProviderError::ContextTooLong
        }
        400..=499 => ProviderError::BadRequest(short(&text)),
        500..=599 => ProviderError::ServerError(code),
        other => ProviderError::BadRequest(format!("http {other}: {}", short(&text))),
    })
}

fn apply_headers(
    mut rb: reqwest::RequestBuilder,
    headers: &[(&str, String)],
) -> reqwest::RequestBuilder {
    for (k, v) in headers {
        rb = rb.header(*k, v.as_str());
    }
    rb
}

async fn get_json(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, String)],
) -> Result<Value, ProviderError> {
    let resp = apply_headers(client.get(url), headers)
        .send()
        .await
        .map_err(net_err)?;
    let resp = check_status(resp).await?;
    resp.json::<Value>()
        .await
        .map_err(|e| ProviderError::Parse(e.to_string()))
}

async fn post_stream(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
) -> Result<reqwest::Response, ProviderError> {
    let resp = apply_headers(client.post(url).json(body), headers)
        .send()
        .await
        .map_err(net_err)?;
    check_status(resp).await
}

/// A parser for one wire protocol. `line` receives each complete line
/// (without its newline); `finish` runs once after the body ends.
pub trait LineParser: Send {
    fn line(&mut self, line: &str) -> Result<Vec<ModelEvent>, ProviderError>;
    fn finish(&mut self) -> Vec<ModelEvent>;
}

/// Drive a response body through a parser, forwarding events to `tx`.
async fn pump(
    resp: reqwest::Response,
    tx: &mpsc::Sender<ModelEvent>,
    parser: &mut dyn LineParser,
) -> Result<(), ProviderError> {
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(net_err)?;
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let raw: Vec<u8> = buf.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&raw);
            let line = text.trim_end_matches(&['\r', '\n'][..]);
            for ev in parser.line(line)? {
                if tx.send(ev).await.is_err() {
                    return Ok(()); // receiver gone: cancelled
                }
            }
        }
    }
    if !buf.is_empty() {
        let text = String::from_utf8_lossy(&buf).to_string();
        for ev in parser.line(text.trim())? {
            if tx.send(ev).await.is_err() {
                return Ok(());
            }
        }
    }
    for ev in parser.finish() {
        if tx.send(ev).await.is_err() {
            return Ok(());
        }
    }
    Ok(())
}

fn parse_json(s: &str) -> Result<Value, ProviderError> {
    serde_json::from_str(s).map_err(|e| ProviderError::Parse(e.to_string()))
}

// ---------------------------------------------------------------------------
// Message conversion
// ---------------------------------------------------------------------------

fn text_of(blocks: &[ModelBlock]) -> String {
    blocks
        .iter()
        .filter_map(|b| match b {
            ModelBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Convert to OpenAI chat messages. Tool results become separate `tool` messages.
pub fn openai_messages(system: &[ModelBlock], messages: &[ModelMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    let sys = text_of(system);
    if !sys.is_empty() {
        out.push(json!({"role": "system", "content": sys}));
    }
    for m in messages {
        let mut texts: Vec<String> = Vec::new();
        let mut calls: Vec<Value> = Vec::new();
        for b in &m.blocks {
            match b {
                ModelBlock::Text { text } => texts.push(text.clone()),
                ModelBlock::Image { .. } => {
                    texts.push("[image omitted: provider has no image support]".into())
                }
                ModelBlock::ToolCall { id, name, arguments } => calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": {"name": name, "arguments": arguments.to_string()}
                })),
                ModelBlock::ToolResult { id, content, .. } => out.push(json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": content
                })),
            }
        }
        if texts.is_empty() && calls.is_empty() {
            continue;
        }
        let role = role_name(m.role);
        let mut msg = json!({"role": role, "content": texts.join("\n")});
        if !calls.is_empty() {
            msg["tool_calls"] = Value::Array(calls);
        }
        out.push(msg);
    }
    out
}

fn role_name(r: ModelRole) -> &'static str {
    match r {
        ModelRole::System => "system",
        ModelRole::User => "user",
        ModelRole::Assistant => "assistant",
        ModelRole::Tool => "tool",
    }
}

/// Convert to Anthropic messages. The system prompt is passed separately and
/// `system`-role messages are skipped. Tool results are `user` content blocks.
pub fn anthropic_messages(messages: &[ModelMessage]) -> Vec<Value> {
    messages
        .iter()
        .filter(|m| m.role != ModelRole::System)
        .filter_map(|m| {
            let blocks: Vec<Value> = m
                .blocks
                .iter()
                .map(|b| match b {
                    ModelBlock::Text { text } => json!({"type": "text", "text": text}),
                    ModelBlock::Image { media_type, data } => json!({
                        "type": "image",
                        "source": {"type": "base64", "media_type": media_type, "data": data}
                    }),
                    ModelBlock::ToolCall { id, name, arguments } => {
                        json!({"type": "tool_use", "id": id, "name": name, "input": arguments})
                    }
                    ModelBlock::ToolResult { id, content, is_error } => json!({
                        "type": "tool_result",
                        "tool_use_id": id,
                        "content": content,
                        "is_error": is_error
                    }),
                })
                .collect();
            if blocks.is_empty() {
                return None;
            }
            let role = if m.role == ModelRole::Assistant { "assistant" } else { "user" };
            Some(json!({"role": role, "content": blocks}))
        })
        .collect()
}

/// Convert to Ollama chat messages.
pub fn ollama_messages(system: &[ModelBlock], messages: &[ModelMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    let sys = text_of(system);
    if !sys.is_empty() {
        out.push(json!({"role": "system", "content": sys}));
    }
    for m in messages {
        let mut texts: Vec<String> = Vec::new();
        let mut calls: Vec<Value> = Vec::new();
        for b in &m.blocks {
            match b {
                ModelBlock::Text { text } => texts.push(text.clone()),
                ModelBlock::Image { .. } => {
                    texts.push("[image omitted: provider has no image support]".into())
                }
                ModelBlock::ToolCall { name, arguments, .. } => {
                    calls.push(json!({"function": {"name": name, "arguments": arguments}}))
                }
                ModelBlock::ToolResult { content, .. } => {
                    out.push(json!({"role": "tool", "content": content}))
                }
            }
        }
        if texts.is_empty() && calls.is_empty() {
            continue;
        }
        let mut msg = json!({"role": role_name(m.role), "content": texts.join("\n")});
        if !calls.is_empty() {
            msg["tool_calls"] = Value::Array(calls);
        }
        out.push(msg);
    }
    out
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

pub fn openai_body(req: &ModelRequest) -> Value {
    let mut body = json!({
        "model": req.model,
        "stream": true,
        "stream_options": {"include_usage": true},
        "messages": openai_messages(&req.system, &req.messages),
        "max_tokens": req.max_tokens,
        "temperature": req.temperature,
    });
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({
                    "type": "function",
                    "function": {"name": t.name, "description": t.description, "parameters": t.schema}
                }))
                .collect(),
        );
        if req.force_tools {
            body["tool_choice"] = json!("required");
        }
    }
    if !req.stop_sequences.is_empty() {
        body["stop"] = json!(req.stop_sequences);
    }
    body
}

pub fn anthropic_body(req: &ModelRequest) -> Value {
    let mut body = json!({
        "model": req.model,
        "stream": true,
        "max_tokens": req.max_tokens,
        "temperature": req.temperature,
        "messages": anthropic_messages(&req.messages),
    });
    let sys = text_of(&req.system);
    if !sys.is_empty() {
        body["system"] = json!(sys);
    }
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.schema
                }))
                .collect(),
        );
        if req.force_tools {
            body["tool_choice"] = json!({"type": "any"});
        }
    }
    if !req.stop_sequences.is_empty() {
        body["stop_sequences"] = json!(req.stop_sequences);
    }
    body
}

pub fn ollama_body(req: &ModelRequest) -> Value {
    let mut body = json!({
        "model": req.model,
        "stream": true,
        "messages": ollama_messages(&req.system, &req.messages),
        "options": {
            "num_predict": req.max_tokens,
            "temperature": req.temperature,
        },
    });
    if !req.stop_sequences.is_empty() {
        body["options"]["stop"] = json!(req.stop_sequences);
    }
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({
                    "type": "function",
                    "function": {"name": t.name, "description": t.description, "parameters": t.schema}
                }))
                .collect(),
        );
    }
    body
}

// ---------------------------------------------------------------------------
// OpenAI-compatible
// ---------------------------------------------------------------------------

/// Parses `data: {...}` SSE lines from chat completions.
#[derive(Default)]
pub struct OpenAiParser {
    /// Tool-call stream index -> call id.
    tools: BTreeMap<u64, String>,
    stop: Option<ModelStopReason>,
}

impl LineParser for OpenAiParser {
    fn line(&mut self, line: &str) -> Result<Vec<ModelEvent>, ProviderError> {
        let Some(payload) = line.strip_prefix("data:") else {
            return Ok(Vec::new());
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return Ok(Vec::new());
        }
        let v = parse_json(payload)?;
        if let Some(err) = v.get("error") {
            let msg = err.get("message").and_then(Value::as_str).unwrap_or("unknown error");
            return Err(ProviderError::BadRequest(short(msg)));
        }
        let mut out = Vec::new();
        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
            out.push(ModelEvent::Usage(Usage {
                input_tokens: u_field(u, "prompt_tokens"),
                output_tokens: u_field(u, "completion_tokens"),
                cache_read: u
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32,
                cache_write: 0,
            }));
        }
        let Some(choice) = v.pointer("/choices/0") else {
            return Ok(out);
        };
        if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str) {
            if !text.is_empty() {
                out.push(ModelEvent::TextDelta(text.to_string()));
            }
        }
        if let Some(calls) = choice.pointer("/delta/tool_calls").and_then(Value::as_array) {
            for call in calls {
                let index = call.get("index").and_then(Value::as_u64).unwrap_or(0);
                let func = call.get("function");
                if let std::collections::btree_map::Entry::Vacant(slot) = self.tools.entry(index) {
                    let id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("call_{index}"));
                    let name = func
                        .and_then(|f| f.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    slot.insert(id.clone());
                    out.push(ModelEvent::ToolCallStart { id, name });
                }
                let args = func.and_then(|f| f.get("arguments")).and_then(Value::as_str);
                if let Some(args) = args.filter(|a| !a.is_empty()) {
                    out.push(ModelEvent::ToolCallDelta {
                        id: self.tools[&index].clone(),
                        json_fragment: args.to_string(),
                    });
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.stop = Some(match reason {
                "tool_calls" | "function_call" => ModelStopReason::ToolUse,
                "length" => ModelStopReason::MaxTokens,
                _ => ModelStopReason::EndTurn,
            });
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<ModelEvent> {
        let had_tools = !self.tools.is_empty();
        let mut out: Vec<ModelEvent> = self
            .tools
            .values()
            .map(|id| ModelEvent::ToolCallEnd { id: id.clone() })
            .collect();
        self.tools.clear();
        let reason = self.stop.take().unwrap_or(if had_tools {
            ModelStopReason::ToolUse
        } else {
            ModelStopReason::EndTurn
        });
        out.push(ModelEvent::Stop(reason));
        out
    }
}

fn u_field(v: &Value, key: &str) -> u32 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0) as u32
}

pub fn parse_openai_models(v: &Value) -> Vec<ModelInfo> {
    v.get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str))
                .map(|id| ModelInfo {
                    id: id.to_string(),
                    display_name: None,
                    context_window: None,
                    max_output: None,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct OpenAiCompatible {
    cfg: ProviderConfig,
    client: reqwest::Client,
}

impl OpenAiCompatible {
    fn headers(&self) -> Vec<(&'static str, String)> {
        match &self.cfg.api_key {
            Some(k) => vec![("authorization", format!("Bearer {k}"))],
            None => Vec::new(),
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatible {
    fn kind(&self) -> ProviderKind {
        ProviderKind::OpenAiCompatible
    }

    fn capabilities(&self, _model: &str) -> Capabilities {
        Capabilities {
            tools: true,
            parallel_tools: true,
            ..Default::default()
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let url = format!("{}/models", self.cfg.base_url);
        let v = get_json(&self.client, &url, &self.headers()).await?;
        Ok(parse_openai_models(&v))
    }

    async fn stream(
        &self,
        req: ModelRequest,
        tx: mpsc::Sender<ModelEvent>,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/chat/completions", self.cfg.base_url);
        let body = openai_body(&req);
        let resp = post_stream(&self.client, &url, &self.headers(), &body).await?;
        let mut parser = OpenAiParser::default();
        pump(resp, &tx, &mut parser).await
    }
}

// ---------------------------------------------------------------------------
// Ollama
// ---------------------------------------------------------------------------

/// Parses newline-delimited JSON from `/api/chat`.
#[derive(Default)]
pub struct OllamaParser {
    next_call: u64,
    saw_tool: bool,
    stopped: bool,
}

impl LineParser for OllamaParser {
    fn line(&mut self, line: &str) -> Result<Vec<ModelEvent>, ProviderError> {
        if line.trim().is_empty() {
            return Ok(Vec::new());
        }
        let v = parse_json(line)?;
        if let Some(err) = v.get("error").and_then(Value::as_str) {
            return Err(ProviderError::BadRequest(short(err)));
        }
        let mut out = Vec::new();
        if let Some(msg) = v.get("message") {
            if let Some(t) = msg.get("thinking").and_then(Value::as_str) {
                if !t.is_empty() {
                    out.push(ModelEvent::ThinkingDelta(t.to_string()));
                }
            }
            if let Some(t) = msg.get("content").and_then(Value::as_str) {
                if !t.is_empty() {
                    out.push(ModelEvent::TextDelta(t.to_string()));
                }
            }
            if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let f = call.get("function");
                    let name = f
                        .and_then(|f| f.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let args = f
                        .and_then(|f| f.get("arguments"))
                        .cloned()
                        .unwrap_or(Value::Object(Default::default()));
                    // Ollama does not assign call ids; synthesize a stable one.
                    let id = format!("ollama_call_{}", self.next_call);
                    self.next_call += 1;
                    self.saw_tool = true;
                    out.push(ModelEvent::ToolCallStart { id: id.clone(), name });
                    out.push(ModelEvent::ToolCallDelta {
                        id: id.clone(),
                        json_fragment: args.to_string(),
                    });
                    out.push(ModelEvent::ToolCallEnd { id });
                }
            }
        }
        if v.get("done").and_then(Value::as_bool) == Some(true) {
            out.push(ModelEvent::Usage(Usage {
                input_tokens: u_field(&v, "prompt_eval_count"),
                output_tokens: u_field(&v, "eval_count"),
                cache_read: 0,
                cache_write: 0,
            }));
            let reason = if self.saw_tool {
                ModelStopReason::ToolUse
            } else if v.get("done_reason").and_then(Value::as_str) == Some("length") {
                ModelStopReason::MaxTokens
            } else {
                ModelStopReason::EndTurn
            };
            out.push(ModelEvent::Stop(reason));
            self.stopped = true;
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<ModelEvent> {
        if self.stopped {
            Vec::new()
        } else {
            vec![ModelEvent::Stop(ModelStopReason::EndTurn)]
        }
    }
}

pub fn parse_ollama_models(v: &Value) -> Vec<ModelInfo> {
    v.get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("name").and_then(Value::as_str))
                .map(|n| ModelInfo {
                    id: n.to_string(),
                    display_name: None,
                    context_window: None,
                    max_output: None,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct Ollama {
    cfg: ProviderConfig,
    client: reqwest::Client,
}

#[async_trait]
impl ModelProvider for Ollama {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Ollama
    }

    fn capabilities(&self, _model: &str) -> Capabilities {
        // Tool support depends on the local model; advertise it and let the
        // agent fall back to text if the model ignores tools.
        Capabilities {
            tools: true,
            ..Default::default()
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let url = format!("{}/api/tags", self.cfg.base_url);
        let v = get_json(&self.client, &url, &[]).await?;
        Ok(parse_ollama_models(&v))
    }

    async fn stream(
        &self,
        req: ModelRequest,
        tx: mpsc::Sender<ModelEvent>,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/api/chat", self.cfg.base_url);
        let body = ollama_body(&req);
        let resp = post_stream(&self.client, &url, &[], &body).await?;
        let mut parser = OllamaParser::default();
        pump(resp, &tx, &mut parser).await
    }
}

// ---------------------------------------------------------------------------
// Anthropic
// ---------------------------------------------------------------------------

/// Parses typed SSE events from `/v1/messages`.
#[derive(Default)]
pub struct AnthropicParser {
    /// Content-block index -> tool_use id.
    blocks: BTreeMap<u64, String>,
    input_tokens: u32,
    cache_write: u32,
    cache_read: u32,
    stopped: bool,
}

impl LineParser for AnthropicParser {
    fn line(&mut self, line: &str) -> Result<Vec<ModelEvent>, ProviderError> {
        let Some(payload) = line.strip_prefix("data:") else {
            return Ok(Vec::new());
        };
        let payload = payload.trim();
        if payload.is_empty() {
            return Ok(Vec::new());
        }
        let v = parse_json(payload)?;
        let mut out = Vec::new();
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                if let Some(u) = v.pointer("/message/usage") {
                    self.input_tokens = u_field(u, "input_tokens");
                    self.cache_write = u_field(u, "cache_creation_input_tokens");
                    self.cache_read = u_field(u, "cache_read_input_tokens");
                }
            }
            "content_block_start" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                if let Some(cb) = v.get("content_block") {
                    if cb.get("type").and_then(Value::as_str) == Some("tool_use") {
                        let id = cb.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let name = cb.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        self.blocks.insert(index, id.clone());
                        out.push(ModelEvent::ToolCallStart { id, name });
                    }
                }
            }
            "content_block_delta" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                let delta = v.get("delta");
                match delta.and_then(|d| d.get("type")).and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(t) = delta.and_then(|d| d.get("text")).and_then(Value::as_str) {
                            out.push(ModelEvent::TextDelta(t.to_string()));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(t) = delta.and_then(|d| d.get("thinking")).and_then(Value::as_str) {
                            out.push(ModelEvent::ThinkingDelta(t.to_string()));
                        }
                    }
                    Some("input_json_delta") => {
                        let frag = delta
                            .and_then(|d| d.get("partial_json"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if let Some(id) = self.blocks.get(&index) {
                            out.push(ModelEvent::ToolCallDelta {
                                id: id.clone(),
                                json_fragment: frag.to_string(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                if let Some(id) = self.blocks.remove(&index) {
                    out.push(ModelEvent::ToolCallEnd { id });
                }
            }
            "message_delta" => {
                let output = v
                    .pointer("/usage/output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                out.push(ModelEvent::Usage(Usage {
                    input_tokens: self.input_tokens,
                    output_tokens: output,
                    cache_write: self.cache_write,
                    cache_read: self.cache_read,
                }));
                let reason = match v.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    Some("tool_use") => ModelStopReason::ToolUse,
                    Some("max_tokens") => ModelStopReason::MaxTokens,
                    Some("stop_sequence") => ModelStopReason::StopSequence,
                    _ => ModelStopReason::EndTurn,
                };
                out.push(ModelEvent::Stop(reason));
                self.stopped = true;
            }
            "error" => {
                let msg = v
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("stream error");
                return Err(ProviderError::Network(short(msg)));
            }
            _ => {}
        }
        Ok(out)
    }

    fn finish(&mut self) -> Vec<ModelEvent> {
        if self.stopped {
            Vec::new()
        } else {
            vec![ModelEvent::Stop(ModelStopReason::EndTurn)]
        }
    }
}

pub fn parse_anthropic_models(v: &Value) -> Vec<ModelInfo> {
    v.get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id").and_then(Value::as_str)?;
                    Some(ModelInfo {
                        id: id.to_string(),
                        display_name: m.get("display_name").and_then(Value::as_str).map(str::to_string),
                        context_window: None,
                        max_output: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct Anthropic {
    cfg: ProviderConfig,
    client: reqwest::Client,
}

impl Anthropic {
    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![("anthropic-version", "2023-06-01".to_string())];
        if let Some(k) = &self.cfg.api_key {
            h.push(("x-api-key", k.clone()));
        }
        h
    }
}

#[async_trait]
impl ModelProvider for Anthropic {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }

    fn capabilities(&self, _model: &str) -> Capabilities {
        Capabilities {
            tools: true,
            parallel_tools: true,
            images: true,
            prompt_caching: true,
            ..Default::default()
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let url = format!("{}/v1/models", self.cfg.base_url);
        let v = get_json(&self.client, &url, &self.headers()).await?;
        Ok(parse_anthropic_models(&v))
    }

    async fn stream(
        &self,
        req: ModelRequest,
        tx: mpsc::Sender<ModelEvent>,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/v1/messages", self.cfg.base_url);
        let body = anthropic_body(&req);
        let resp = post_stream(&self.client, &url, &self.headers(), &body).await?;
        let mut parser = AnthropicParser::default();
        pump(resp, &tx, &mut parser).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request() -> ModelRequest {
        ModelRequest {
            model: "m".into(),
            system: vec![ModelBlock::Text { text: "be brief".into() }],
            messages: vec![
                ModelMessage {
                    role: ModelRole::User,
                    blocks: vec![ModelBlock::Text { text: "hi".into() }],
                },
                ModelMessage {
                    role: ModelRole::Assistant,
                    blocks: vec![ModelBlock::ToolCall {
                        id: "t1".into(),
                        name: "read_file".into(),
                        arguments: json!({"path": "a.txt"}),
                    }],
                },
                ModelMessage {
                    role: ModelRole::Tool,
                    blocks: vec![ModelBlock::ToolResult {
                        id: "t1".into(),
                        content: "contents".into(),
                        is_error: false,
                    }],
                },
            ],
            tools: vec![ToolSpec {
                name: "read_file".into(),
                description: "read".into(),
                schema: json!({"type": "object"}),
                risk: Risk::Read,
            }],
            max_tokens: 100,
            temperature: 0.2,
            stop_sequences: vec![],
            force_tools: false,
        }
    }

    // PRV-01: OpenAI-compatible body carries system, tools and tool results.
    #[test]
    fn openai_body_shape() {
        let b = openai_body(&sample_request());
        assert_eq!(b["stream"], json!(true));
        assert_eq!(b["messages"][0]["role"], "system");
        assert_eq!(b["messages"][2]["tool_calls"][0]["id"], "t1");
        assert_eq!(b["messages"][3]["role"], "tool");
        assert_eq!(b["messages"][3]["tool_call_id"], "t1");
        assert_eq!(b["tools"][0]["function"]["name"], "read_file");
    }

    // PRV-02: Anthropic body moves the system prompt out of messages and
    // turns tool results into user tool_result blocks.
    #[test]
    fn anthropic_body_shape() {
        let b = anthropic_body(&sample_request());
        assert_eq!(b["system"], "be brief");
        assert_eq!(b["messages"].as_array().unwrap().len(), 3);
        assert_eq!(b["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(b["messages"][2]["role"], "user");
        assert_eq!(b["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(b["tools"][0]["input_schema"]["type"], "object");
    }

    // PRV-03: Ollama body carries options and tools.
    #[test]
    fn ollama_body_shape() {
        let b = ollama_body(&sample_request());
        assert_eq!(b["options"]["num_predict"], 100);
        assert_eq!(b["messages"][0]["role"], "system");
        assert_eq!(b["tools"][0]["type"], "function");
    }

    #[test]
    fn openai_stream_text_then_usage_then_stop() {
        let mut p = OpenAiParser::default();
        let mut evs = Vec::new();
        for l in [
            r#"data: {"choices":[{"delta":{"content":"Hel"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"lo"}}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            r#"data: {"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":2}}"#,
            "data: [DONE]",
        ] {
            evs.extend(p.line(l).unwrap());
        }
        evs.extend(p.finish());
        assert_eq!(evs[0], ModelEvent::TextDelta("Hel".into()));
        assert_eq!(evs[1], ModelEvent::TextDelta("lo".into()));
        assert_eq!(
            evs[2],
            ModelEvent::Usage(Usage { input_tokens: 5, output_tokens: 2, cache_read: 0, cache_write: 0 })
        );
        assert_eq!(evs.last(), Some(&ModelEvent::Stop(ModelStopReason::EndTurn)));
    }

    #[test]
    fn openai_stream_tool_call_fragments() {
        let mut p = OpenAiParser::default();
        let mut evs = Vec::new();
        for l in [
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":""}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a\"}"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        ] {
            evs.extend(p.line(l).unwrap());
        }
        evs.extend(p.finish());
        assert_eq!(evs[0], ModelEvent::ToolCallStart { id: "c1".into(), name: "read_file".into() });
        let joined: String = evs
            .iter()
            .filter_map(|e| match e {
                ModelEvent::ToolCallDelta { json_fragment, .. } => Some(json_fragment.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(joined, r#"{"path":"a"}"#);
        assert!(evs.contains(&ModelEvent::ToolCallEnd { id: "c1".into() }));
        assert_eq!(evs.last(), Some(&ModelEvent::Stop(ModelStopReason::ToolUse)));
    }

    #[test]
    fn openai_error_payload_is_reported() {
        let mut p = OpenAiParser::default();
        let r = p.line(r#"data: {"error":{"message":"bad key"}}"#);
        assert!(matches!(r, Err(ProviderError::BadRequest(m)) if m == "bad key"));
    }

    #[test]
    fn ollama_stream_text_and_done() {
        let mut p = OllamaParser::default();
        let mut evs = Vec::new();
        for l in [
            r#"{"message":{"role":"assistant","content":"Hi"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":3,"eval_count":1}"#,
        ] {
            evs.extend(p.line(l).unwrap());
        }
        evs.extend(p.finish());
        assert_eq!(evs[0], ModelEvent::TextDelta("Hi".into()));
        assert_eq!(evs[1], ModelEvent::Usage(Usage { input_tokens: 3, output_tokens: 1, cache_read: 0, cache_write: 0 }));
        assert_eq!(evs[2], ModelEvent::Stop(ModelStopReason::EndTurn));
        assert_eq!(evs.len(), 3, "finish must not add a second Stop");
    }

    #[test]
    fn ollama_tool_call_gets_synthetic_id() {
        let mut p = OllamaParser::default();
        let evs = p
            .line(r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"ls","arguments":{"path":"."}}}]},"done":true,"done_reason":"stop"}"#)
            .unwrap();
        assert!(evs.contains(&ModelEvent::ToolCallStart { id: "ollama_call_0".into(), name: "ls".into() }));
        assert!(evs.contains(&ModelEvent::Stop(ModelStopReason::ToolUse)));
    }

    #[test]
    fn anthropic_stream_text_tool_and_stop() {
        let mut p = AnthropicParser::default();
        let lines = [
            r#"data: {"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":4}}}"#,
            r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Ok."}}"#,
            r#"data: {"type":"content_block_stop","index":0}"#,
            r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"tu_1","name":"run_command"}}"#,
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}"#,
            r#"data: {"type":"content_block_stop","index":1}"#,
            r#"data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":7}}"#,
            r#"data: {"type":"message_stop"}"#,
        ];
        let mut evs = Vec::new();
        for l in lines {
            evs.extend(p.line(l).unwrap());
        }
        evs.extend(p.finish());
        assert_eq!(evs[0], ModelEvent::TextDelta("Ok.".into()));
        assert!(evs.contains(&ModelEvent::ToolCallStart { id: "tu_1".into(), name: "run_command".into() }));
        assert!(evs.contains(&ModelEvent::ToolCallDelta { id: "tu_1".into(), json_fragment: r#"{"command":"ls"}"#.into() }));
        assert!(evs.contains(&ModelEvent::ToolCallEnd { id: "tu_1".into() }));
        assert!(evs.contains(&ModelEvent::Usage(Usage { input_tokens: 10, output_tokens: 7, cache_write: 0, cache_read: 4 })));
        assert_eq!(evs.iter().filter(|e| matches!(e, ModelEvent::Stop(_))).count(), 1);
        assert_eq!(evs.last(), Some(&ModelEvent::Stop(ModelStopReason::ToolUse)));
    }

    #[test]
    fn config_debug_redacts_key() {
        let cfg = ProviderConfig {
            kind: ProviderKind::Anthropic,
            base_url: "https://x".into(),
            api_key: Some("sk-secret".into()),
            timeout_secs: 5,
        };
        let s = format!("{cfg:?}");
        assert!(!s.contains("sk-secret"));
        assert!(s.contains("redacted"));
    }

    #[test]
    fn model_list_parsers() {
        let v = json!({"data":[{"id":"gpt-x"}]});
        assert_eq!(parse_openai_models(&v)[0].id, "gpt-x");
        let v = json!({"models":[{"name":"llama3"}]});
        assert_eq!(parse_ollama_models(&v)[0].id, "llama3");
        let v = json!({"data":[{"id":"model-x","display_name":"X"}]});
        assert_eq!(parse_anthropic_models(&v)[0].display_name.as_deref(), Some("X"));
    }
}
