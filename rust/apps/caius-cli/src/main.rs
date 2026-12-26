//! `caius` — terminal client. Chat mode answers without tools; code mode lets
//! the model use the workspace tools, each gated by the policy engine.
//!
//! Config lives at the platform config dir (`caius/config.toml`). Provider API
//! keys are NOT stored there: the config names an environment variable that
//! holds the key (CFG-04).

#![forbid(unsafe_code)]

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use caius_agent::{Agent, AgentConfig, AgentEvent, Approver, Conversation};
use caius_policy::PolicyEngine;
use caius_provider::{build as build_provider, ProviderConfig};
use caius_store::{derive_title, ts, BlockRow, MessageRow, SessionRow, Store};
use caius_tools::{builtin_tools, Workspace};
use caius_types::{
    ApprovalView, BlockId, Decision, MessageId, Mode, PermissionLevel, ProviderKind, Role,
    Rule, SessionId, StopReason,
};
use clap::{Args, Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};

#[derive(Parser)]
#[command(name = "caius", version, about = "Local-first AI assistant (chat and code modes)")]
struct Cli {
    /// Path to the config file (default: platform config dir).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Interactive chat (default).
    Chat(ChatArgs),
    /// List models offered by the configured provider.
    Models,
    /// Print the config file path.
    ConfigPath,
    /// List saved sessions, optionally filtered by a search query.
    Sessions {
        #[arg(long)]
        query: Option<String>,
    },
}

#[derive(Args, Default)]
struct ChatArgs {
    /// Model id (overrides config).
    #[arg(long)]
    model: Option<String>,
    /// Workspace root for code mode (overrides config).
    #[arg(long)]
    workspace: Option<PathBuf>,
    /// Permission level: ask | auto | full (overrides config).
    #[arg(long)]
    level: Option<String>,
    /// `chat` (no tools) or `code` (workspace tools, policy-gated).
    #[arg(long, default_value = "chat")]
    mode: String,
}

// ---- Config -----------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    provider: ProviderSection,
    permissions: PermSection,
    workspace: WorkspaceSection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct ProviderSection {
    /// `openai` | `ollama` | `anthropic`
    kind: String,
    model: String,
    base_url: Option<String>,
    /// Name of the environment variable holding the API key. Never the key.
    api_key_env: Option<String>,
    timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct PermSection {
    level: String,
    /// Trusted folders may run commands at the chosen level; untrusted ones ask (POL-08).
    trusted: bool,
    rules: Vec<Rule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct WorkspaceSection {
    root: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: ProviderSection::default(),
            permissions: PermSection::default(),
            workspace: WorkspaceSection::default(),
        }
    }
}

impl Default for ProviderSection {
    fn default() -> Self {
        Self {
            kind: "ollama".into(),
            model: String::new(),
            base_url: None,
            api_key_env: None,
            timeout_secs: 120,
        }
    }
}

impl Default for PermSection {
    fn default() -> Self {
        Self {
            level: "ask".into(),
            trusted: false,
            rules: Vec::new(),
        }
    }
}

fn config_path(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    match directories::ProjectDirs::from("", "", "caius") {
        Some(d) => d.config_dir().join("config.toml"),
        None => PathBuf::from("caius.toml"),
    }
}

fn data_dir() -> PathBuf {
    match directories::ProjectDirs::from("", "", "caius") {
        Some(d) => d.data_dir().to_path_buf(),
        None => PathBuf::from(".caius"),
    }
}

fn load_config(path: &Path) -> Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let cfg: Config = toml::from_str(&text)
        .with_context(|| format!("parsing {}", path.display()))?;
    // CFG-04: refuse configs that try to store a raw key.
    if cfg.provider.api_key_env.as_deref().is_some_and(|v| v.starts_with("sk-")) {
        return Err(anyhow!(
            "provider.api_key_env looks like a raw key; put the variable NAME there, not the key"
        ));
    }
    Ok(cfg)
}

fn parse_kind(s: &str) -> Result<ProviderKind> {
    Ok(match s {
        "openai" | "openai_compatible" => ProviderKind::OpenAiCompatible,
        "ollama" => ProviderKind::Ollama,
        "anthropic" => ProviderKind::Anthropic,
        other => return Err(anyhow!("unknown provider kind `{other}`")),
    })
}

fn parse_level(s: &str) -> Result<PermissionLevel> {
    Ok(match s {
        "ask" => PermissionLevel::Ask,
        "auto" => PermissionLevel::Auto,
        "full" => PermissionLevel::Full,
        other => return Err(anyhow!("unknown permission level `{other}` (ask|auto|full)")),
    })
}

fn provider_config(cfg: &Config) -> Result<ProviderConfig> {
    let kind = parse_kind(&cfg.provider.kind)?;
    let api_key = match &cfg.provider.api_key_env {
        Some(var) => Some(
            std::env::var(var)
                .with_context(|| format!("environment variable {var} is not set"))?,
        ),
        None => None,
    };
    Ok(ProviderConfig {
        kind,
        base_url: cfg
            .provider
            .base_url
            .clone()
            .unwrap_or_else(|| ProviderConfig::default_base_url(kind).to_string()),
        api_key,
        timeout_secs: cfg.provider.timeout_secs,
    })
}

// ---- Terminal input and approvals -------------------------------------------

/// Shared stdin reader, used by both the REPL and approval prompts.
struct Input {
    lines: tokio::sync::Mutex<Lines<BufReader<Stdin>>>,
}

impl Input {
    fn new() -> Self {
        Self {
            lines: tokio::sync::Mutex::new(BufReader::new(tokio::io::stdin()).lines()),
        }
    }

    async fn line(&self) -> Option<String> {
        self.lines.lock().await.next_line().await.ok().flatten()
    }
}

struct CliApprover {
    input: Arc<Input>,
}

#[async_trait]
impl Approver for CliApprover {
    async fn decide(&self, view: &ApprovalView) -> Decision {
        eprintln!("\n? approve {} (risk: {}): {}", view.tool, view.risk, view.summary);
        eprint!("  [y] once  [a] always this session  [n] no: ");
        let _ = io::stderr().flush();
        let answer = self.input.line().await.unwrap_or_default();
        match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Decision::AllowOnce,
            "a" | "always" => Decision::AllowSession,
            _ => Decision::Reject,
        }
    }
}

fn render(ev: &AgentEvent) {
    match ev {
        AgentEvent::Text(t) => {
            print!("{t}");
            let _ = io::stdout().flush();
        }
        AgentEvent::ToolStarted { name, target } => {
            let short: String = target.chars().take(120).collect();
            eprintln!("\n› {name} {short}");
        }
        AgentEvent::ToolFinished { output, is_error, .. } => {
            let head: Vec<&str> = output.lines().take(6).collect();
            let mark = if *is_error { "✗" } else { "✓" };
            eprintln!("  {mark} {}", head.join("\n    "));
        }
        AgentEvent::Usage(u) => {
            eprintln!("  [tokens in {} out {}]", u.input_tokens, u.output_tokens);
        }
        AgentEvent::Notice(n) => eprintln!("! {n}"),
    }
}

// ---- Persistence ------------------------------------------------------------

fn persist_message(store: &Store, session: SessionId, role: Role, text: &str) -> Result<()> {
    let msg = MessageRow {
        id: MessageId::new(),
        session_id: session,
        seq: store.next_message_seq(session)?,
        role,
        created_at: ts(),
    };
    store.create_message(&msg)?;
    store.add_block(&BlockRow {
        id: BlockId::new(),
        message_id: msg.id,
        idx: 0,
        kind: "text".into(),
        body: text.to_string(),
        full_ref: None,
        token_est: (text.len() / 4) as i64,
    })?;
    Ok(())
}

fn create_session(store: &Store, title: &str, mode: Mode) -> Result<SessionId> {
    let now = ts();
    let row = SessionRow {
        id: SessionId::new(),
        project_id: None,
        mode,
        title: derive_title(title),
        parent_id: None,
        fork_point: None,
        status: "idle".into(),
        created_at: now,
        updated_at: now,
    };
    store.create_session(&row)?;
    Ok(row.id)
}

// ---- Commands ---------------------------------------------------------------

fn parse_mode(s: &str) -> Result<Mode> {
    match s {
        "chat" => Ok(Mode::Chat),
        "code" => Ok(Mode::Code),
        other => Err(anyhow!("unknown mode `{other}` (chat|code)")),
    }
}

async fn chat(cfg: Config, args: ChatArgs, cfg_path: &Path) -> Result<()> {
    let mode = parse_mode(&args.mode)?;
    let model = args
        .model
        .clone()
        .unwrap_or_else(|| cfg.provider.model.clone());
    if model.is_empty() {
        return Err(anyhow!(
            "no model set: pass --model or set provider.model in {}",
            cfg_path.display()
        ));
    }
    let level = parse_level(args.level.as_deref().unwrap_or(&cfg.permissions.level))?;
    let root = args
        .workspace
        .clone()
        .or_else(|| cfg.workspace.root.clone())
        .unwrap_or(std::env::current_dir()?);
    let ws = Workspace::new(&root, data_dir().join("blobs"))
        .with_context(|| format!("opening workspace {}", root.display()))?;

    let provider = build_provider(provider_config(&cfg)?)?;
    let tools = match mode {
        Mode::Code => builtin_tools(),
        Mode::Chat => Vec::new(),
    };
    let policy = PolicyEngine::new(level, cfg.permissions.rules.clone(), cfg.permissions.trusted);
    let agent = Agent::new(
        provider,
        tools,
        policy,
        ws,
        AgentConfig {
            model: model.clone(),
            ..Default::default()
        },
    );

    let store = Store::open(&caius_store::default_db_path())?;
    let input = Arc::new(Input::new());
    let approver = CliApprover { input: input.clone() };
    let mut conv = Conversation::default();
    let mut session: Option<SessionId> = None;

    println!(
        "Caius — mode {:?}, model {model}, level {level}, workspace {}. /help for commands.",
        mode,
        root.display()
    );
    if mode == Mode::Code && !cfg.permissions.trusted {
        println!("note: this folder is not marked trusted; commands and writes will ask first.");
    }

    loop {
        print!("you> ");
        let _ = io::stdout().flush();
        let Some(line) = input.line().await else { break };
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        match line.as_str() {
            "/quit" | "/exit" => break,
            "/help" => {
                println!("/undo  revert the last file change (code mode)\n/quit  leave");
                continue;
            }
            "/undo" => {
                match agent.workspace().undo_last() {
                    Ok(Some(p)) => println!("reverted {}", p.display()),
                    Ok(None) => println!("nothing to undo"),
                    Err(e) => eprintln!("undo failed: {e}"),
                }
                continue;
            }
            _ => {}
        }

        let sid = match session {
            Some(s) => s,
            None => {
                let s = create_session(&store, &line, mode)?;
                session = Some(s);
                s
            }
        };
        persist_message(&store, sid, Role::User, &line)?;

        match agent.run_turn(&mut conv, &line, &approver, |ev| render(&ev)).await {
            Ok(outcome) => {
                println!();
                if !outcome.text.is_empty() {
                    persist_message(&store, sid, Role::Assistant, &outcome.text)?;
                }
                if outcome.stop != StopReason::EndTurn {
                    eprintln!("(stopped: {:?} after {} step(s))", outcome.stop, outcome.steps);
                }
            }
            Err(e) => eprintln!("\nerror: {e}"),
        }
    }
    Ok(())
}

async fn models(cfg: Config) -> Result<()> {
    let provider = build_provider(provider_config(&cfg)?)?;
    for m in provider.list_models().await? {
        println!("{}", m.id);
    }
    Ok(())
}

fn sessions(query: Option<&str>) -> Result<()> {
    let store = Store::open(&caius_store::default_db_path())?;
    for s in store.list_sessions(query)? {
        println!("{}  {:?}  {}", s.id, s.mode, s.title);
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = config_path(cli.config.as_deref());
    let cfg = load_config(&path)?;
    let cmd = cli.cmd.unwrap_or_else(|| {
        Cmd::Chat(ChatArgs {
            mode: "chat".into(),
            ..Default::default()
        })
    });
    match cmd {
        Cmd::Chat(args) => chat(cfg, args, &path).await,
        Cmd::Models => models(cfg).await,
        Cmd::ConfigPath => {
            println!("{}", path.display());
            Ok(())
        }
        Cmd::Sessions { query } => sessions(query.as_deref()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // CFG-04: config must not carry a raw key.
    #[test]
    fn rejects_raw_key_in_config() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        std::fs::write(&p, "[provider]\nkind = \"openai\"\napi_key_env = \"sk-abc123\"\n").unwrap();
        assert!(load_config(&p).is_err());
    }

    #[test]
    fn default_config_is_safe() {
        let c = Config::default();
        assert_eq!(c.permissions.level, "ask");
        assert!(!c.permissions.trusted);
        assert_eq!(parse_level(&c.permissions.level).unwrap(), PermissionLevel::Ask);
    }

    #[test]
    fn parses_kinds_and_modes() {
        assert_eq!(parse_kind("ollama").unwrap(), ProviderKind::Ollama);
        assert!(parse_kind("nope").is_err());
        assert_eq!(parse_mode("code").unwrap(), Mode::Code);
    }
}
