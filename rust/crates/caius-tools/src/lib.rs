//! Built-in code-mode tools (SPEC §11): `read_file`, `list_dir`, `search`,
//! `write_file`, `edit_file`, `run_command`, plus `undo`.
//!
//! Design rules:
//! * Every tool reports its risk *per call* and the *target* string that
//!   policy rules match against. Tools never prompt; the agent asks the policy
//!   engine first (SEC-02).
//! * All paths resolve inside the workspace root (lexically, and by
//!   canonicalizing existing paths so symlinks cannot escape it).
//! * Every file mutation snapshots the previous bytes first, so `undo` can
//!   restore them (SPEC §11.5).
//! * Shell commands run with a scrubbed environment: API keys in the daemon's
//!   environment are not inherited.
//! * Large outputs are truncated for the model; the full text is stored as a
//!   content-addressed blob (`<blob_dir>/<blake3>`).

#![forbid(unsafe_code)]

use async_trait::async_trait;
use caius_policy::{classify_command, path_risk};
use caius_types::{Risk, ToolError, ToolResult, ToolSpec};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Inline output limit before truncation (characters).
pub const MAX_INLINE_CHARS: usize = 16_000;
/// Largest file `read_file` will load (bytes).
pub const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;

/// One snapshot taken before a mutation.
#[derive(Debug, Clone)]
pub struct UndoEntry {
    pub path: PathBuf,
    /// Previous bytes, or `None` if the file did not exist.
    pub previous: Option<Vec<u8>>,
}

/// The sandboxed workspace a run operates in.
pub struct Workspace {
    root: PathBuf,
    blob_dir: PathBuf,
    undo: Mutex<Vec<UndoEntry>>,
}

impl Workspace {
    /// Create a workspace rooted at `root` (must exist). Blobs go to `blob_dir`.
    pub fn new(root: &Path, blob_dir: PathBuf) -> Result<Self, ToolError> {
        let root = root.canonicalize()?;
        fs::create_dir_all(&blob_dir)?;
        Ok(Self {
            root,
            blob_dir,
            undo: Mutex::new(Vec::new()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a user- or model-supplied path inside the root.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, ToolError> {
        if rel.trim().is_empty() {
            return Err(ToolError::InvalidArgs("empty path".into()));
        }
        let p = Path::new(rel);
        let joined = if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.root.join(p)
        };
        let mut out = PathBuf::new();
        for c in joined.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other.as_os_str()),
            }
        }
        if !out.starts_with(&self.root) {
            return Err(ToolError::Refused(format!("path is outside the workspace: {rel}")));
        }
        // Existing paths: check the real location, so a symlink cannot escape.
        if let Ok(real) = out.canonicalize() {
            if !real.starts_with(&self.root) {
                return Err(ToolError::Refused(format!("path resolves outside the workspace: {rel}")));
            }
        }
        Ok(out)
    }

    fn snapshot(&self, path: &Path) {
        let previous = fs::read(path).ok();
        if let Ok(mut u) = self.undo.lock() {
            u.push(UndoEntry {
                path: path.to_path_buf(),
                previous,
            });
        }
    }

    /// Write a file, snapshotting its previous contents first.
    pub fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
        self.snapshot(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)?;
        Ok(())
    }

    /// Undo the most recent mutation. Returns the affected path, or `None`
    /// when there is nothing to undo.
    pub fn undo_last(&self) -> Result<Option<PathBuf>, ToolError> {
        let entry = match self.undo.lock() {
            Ok(mut u) => u.pop(),
            Err(_) => return Err(ToolError::Other("undo log poisoned".into())),
        };
        let Some(entry) = entry else { return Ok(None) };
        match entry.previous {
            Some(bytes) => fs::write(&entry.path, bytes)?,
            None => {
                if entry.path.exists() {
                    fs::remove_file(&entry.path)?;
                }
            }
        }
        Ok(Some(entry.path))
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.lock().map(|u| u.len()).unwrap_or(0)
    }

    /// Store `bytes` as a content-addressed blob and return its hash.
    pub fn store_blob(&self, bytes: &[u8]) -> Result<String, ToolError> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let path = self.blob_dir.join(&hash);
        if !path.exists() {
            let mut f = fs::File::create(&path)?;
            f.write_all(bytes)?;
        }
        Ok(hash)
    }
}

/// Truncate long text for the model. Returns `(text, truncated)`.
pub fn truncate_inline(s: &str) -> (String, bool) {
    if s.chars().count() <= MAX_INLINE_CHARS {
        return (s.to_string(), false);
    }
    let head: String = s.chars().take(MAX_INLINE_CHARS).collect();
    (format!("{head}\n[... output truncated ...]"), true)
}

/// A built-in tool.
#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;

    /// Risk for this specific call (SPEC §13.4 refines the default per call).
    fn risk(&self, ws: &Workspace, args: &Value) -> Result<Risk, ToolError>;

    /// The string policy rules match against (a command line or a path).
    fn target(&self, args: &Value) -> String;

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError>;
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidArgs(format!("missing string field `{key}`")))
}

fn path_target(args: &Value) -> String {
    args.get("path").and_then(Value::as_str).unwrap_or("").to_string()
}

// ---- read_file --------------------------------------------------------------

pub struct ReadFile;

#[async_trait]
impl Tool for ReadFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read_file".into(),
            description: "Read a UTF-8 text file inside the workspace.".into(),
            schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"]
            }),
            risk: Risk::Read,
        }
    }

    fn risk(&self, ws: &Workspace, args: &Value) -> Result<Risk, ToolError> {
        let p = ws.resolve(str_arg(args, "path")?)?;
        Ok(path_risk(&p))
    }

    fn target(&self, args: &Value) -> String {
        path_target(args)
    }

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError> {
        let p = ws.resolve(str_arg(&args, "path")?)?;
        let meta = fs::metadata(&p)?;
        if meta.len() > MAX_READ_BYTES {
            return Ok(ToolResult::err(format!(
                "file is {} bytes; limit is {MAX_READ_BYTES}",
                meta.len()
            )));
        }
        let bytes = fs::read(&p)?;
        let text = String::from_utf8_lossy(&bytes).to_string();
        let (out, truncated) = truncate_inline(&text);
        let mut r = ToolResult::ok(out);
        r.truncated = truncated;
        if truncated {
            r.blob_ref = Some(ws.store_blob(&bytes)?);
        }
        Ok(r)
    }
}

// ---- list_dir ---------------------------------------------------------------

pub struct ListDir;

#[async_trait]
impl Tool for ListDir {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "list_dir".into(),
            description: "List entries of a directory inside the workspace.".into(),
            schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"]
            }),
            risk: Risk::Read,
        }
    }

    fn risk(&self, _ws: &Workspace, _args: &Value) -> Result<Risk, ToolError> {
        Ok(Risk::Read)
    }

    fn target(&self, args: &Value) -> String {
        path_target(args)
    }

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError> {
        let p = ws.resolve(str_arg(&args, "path")?)?;
        let mut names: Vec<String> = fs::read_dir(&p)?
            .filter_map(|e| e.ok())
            .map(|e| {
                let mut n = e.file_name().to_string_lossy().to_string();
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    n.push('/');
                }
                n
            })
            .collect();
        names.sort();
        Ok(ToolResult::ok(names.join("\n")))
    }
}

// ---- search -----------------------------------------------------------------

pub struct Search;

#[async_trait]
impl Tool for Search {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "search".into(),
            description: "Find lines containing a literal string under a directory.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "path": {"type": "string", "description": "directory, default '.'"}
                },
                "required": ["query"]
            }),
            risk: Risk::Read,
        }
    }

    fn risk(&self, _ws: &Workspace, _args: &Value) -> Result<Risk, ToolError> {
        Ok(Risk::Read)
    }

    fn target(&self, args: &Value) -> String {
        args.get("path").and_then(Value::as_str).unwrap_or(".").to_string()
    }

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError> {
        let query = str_arg(&args, "query")?;
        let start = ws.resolve(args.get("path").and_then(Value::as_str).unwrap_or("."))?;
        let mut hits = Vec::new();
        let mut stack = vec![start];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(text) = fs::read_to_string(&p) {
                    for (i, line) in text.lines().enumerate() {
                        if line.contains(query) {
                            let rel = p.strip_prefix(ws.root()).unwrap_or(p.as_path());
                            hits.push(format!("{}:{}: {}", rel.display(), i + 1, line.trim()));
                            if hits.len() >= 200 {
                                break;
                            }
                        }
                    }
                }
                if hits.len() >= 200 {
                    break;
                }
            }
        }
        hits.sort();
        let (out, truncated) = truncate_inline(&hits.join("\n"));
        let body: String = if out.is_empty() { "no matches".to_string() } else { out };
        let mut r = ToolResult::ok(body);
        r.truncated = truncated;
        Ok(r)
    }
}

// ---- write_file -------------------------------------------------------------

pub struct WriteFile;

#[async_trait]
impl Tool for WriteFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write_file".into(),
            description: "Create or overwrite a file inside the workspace. Undoable.".into(),
            schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
                "required": ["path", "content"]
            }),
            risk: Risk::Write,
        }
    }

    fn risk(&self, ws: &Workspace, args: &Value) -> Result<Risk, ToolError> {
        let p = ws.resolve(str_arg(args, "path")?)?;
        Ok(if path_risk(&p) == Risk::Secret { Risk::Secret } else { Risk::Write })
    }

    fn target(&self, args: &Value) -> String {
        path_target(args)
    }

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError> {
        let p = ws.resolve(str_arg(&args, "path")?)?;
        let content = str_arg(&args, "content")?;
        ws.write_file(&p, content.as_bytes())?;
        Ok(ToolResult::ok(format!("wrote {} bytes to {}", content.len(), str_arg(&args, "path")?)))
    }
}

// ---- edit_file --------------------------------------------------------------

pub struct EditFile;

#[async_trait]
impl Tool for EditFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit_file".into(),
            description: "Replace exactly one occurrence of `old` with `new` in a file. Undoable.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old": {"type": "string"},
                    "new": {"type": "string"}
                },
                "required": ["path", "old", "new"]
            }),
            risk: Risk::Write,
        }
    }

    fn risk(&self, ws: &Workspace, args: &Value) -> Result<Risk, ToolError> {
        let p = ws.resolve(str_arg(args, "path")?)?;
        Ok(if path_risk(&p) == Risk::Secret { Risk::Secret } else { Risk::Write })
    }

    fn target(&self, args: &Value) -> String {
        path_target(args)
    }

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError> {
        let p = ws.resolve(str_arg(&args, "path")?)?;
        let old = str_arg(&args, "old")?;
        let new = str_arg(&args, "new")?;
        if old.is_empty() {
            return Err(ToolError::InvalidArgs("`old` must not be empty".into()));
        }
        let text = fs::read_to_string(&p)?;
        match text.matches(old).count() {
            0 => Ok(ToolResult::err("`old` text not found")),
            1 => {
                let updated = text.replacen(old, new, 1);
                ws.write_file(&p, updated.as_bytes())?;
                Ok(ToolResult::ok("edit applied"))
            }
            n => Ok(ToolResult::err(format!(
                "`old` matches {n} places; include more context so it is unique"
            ))),
        }
    }
}

// ---- run_command ------------------------------------------------------------

pub struct RunCommand;

/// Environment variables passed to child processes. Everything else (including
/// provider API keys) is removed. The Windows entries are needed for `cmd` and
/// for most programs to start; they are harmless on other platforms.
const ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TERM",
    "USER",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "SYSTEMROOT",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
];

/// Build the platform shell invocation for one command line.
fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").arg(command);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    cmd.kill_on_drop(true);
    cmd
}

#[async_trait]
impl Tool for RunCommand {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "run_command".into(),
            description: "Run a shell command in the workspace root with a timeout.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "timeout_secs": {"type": "integer", "minimum": 1, "maximum": 600}
                },
                "required": ["command"]
            }),
            risk: Risk::Execute,
        }
    }

    fn risk(&self, _ws: &Workspace, args: &Value) -> Result<Risk, ToolError> {
        let c = classify_command(str_arg(args, "command")?);
        // Unparseable commands are treated as destructive-grade so they always ask.
        Ok(if c.unparseable { Risk::Destructive } else { c.risk })
    }

    fn target(&self, args: &Value) -> String {
        args.get("command").and_then(Value::as_str).unwrap_or("").to_string()
    }

    async fn run(&self, ws: &Workspace, args: Value) -> Result<ToolResult, ToolError> {
        let command = str_arg(&args, "command")?;
        let secs = args.get("timeout_secs").and_then(Value::as_u64).unwrap_or(120).clamp(1, 600);
        let mut cmd = shell_command(command);
        cmd.current_dir(ws.root())
            .env_clear()
            .stdin(std::process::Stdio::null());
        for key in ENV_ALLOWLIST {
            if let Ok(v) = std::env::var(key) {
                cmd.env(key, v);
            }
        }
        let output = tokio::time::timeout(Duration::from_secs(secs), cmd.output())
            .await
            .map_err(|_| ToolError::Command(format!("timed out after {secs}s")))??;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        let err = String::from_utf8_lossy(&output.stderr);
        if !err.is_empty() {
            text.push_str("\n[stderr]\n");
            text.push_str(&err);
        }
        let code = output.status.code().unwrap_or(-1);
        let full = format!("exit {code}\n{text}");
        let (out, truncated) = truncate_inline(&full);
        let mut r = if output.status.success() {
            ToolResult::ok(out)
        } else {
            ToolResult::err(out)
        };
        r.truncated = truncated;
        if truncated {
            r.blob_ref = Some(ws.store_blob(full.as_bytes())?);
        }
        Ok(r)
    }
}

// ---- undo -------------------------------------------------------------------

pub struct Undo;

#[async_trait]
impl Tool for Undo {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "undo".into(),
            description: "Undo the most recent file write or edit made in this session.".into(),
            schema: json!({"type": "object", "properties": {}}),
            risk: Risk::Write,
        }
    }

    fn risk(&self, _ws: &Workspace, _args: &Value) -> Result<Risk, ToolError> {
        Ok(Risk::Write)
    }

    fn target(&self, _args: &Value) -> String {
        String::new()
    }

    async fn run(&self, ws: &Workspace, _args: Value) -> Result<ToolResult, ToolError> {
        match ws.undo_last()? {
            Some(p) => Ok(ToolResult::ok(format!("reverted {}", p.display()))),
            None => Ok(ToolResult::err("nothing to undo")),
        }
    }
}

/// The built-in tool set, in a stable order.
pub fn builtin_tools() -> Vec<Box<dyn Tool>> {
    vec![
        Box::new(ReadFile),
        Box::new(ListDir),
        Box::new(Search),
        Box::new(WriteFile),
        Box::new(EditFile),
        Box::new(RunCommand),
        Box::new(Undo),
    ]
}

/// Look a tool up by name.
pub fn find<'a>(tools: &'a [Box<dyn Tool>], name: &str) -> Option<&'a dyn Tool> {
    tools.iter().find(|t| t.spec().name == name).map(|t| t.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("proj");
        fs::create_dir_all(&root).unwrap();
        let blobs = dir.path().join("blobs");
        let ws = Workspace::new(&root, blobs).unwrap();
        (dir, ws)
    }

    // TOOL-01: paths outside the workspace are refused.
    #[test]
    fn path_escape_is_refused() {
        let (_d, ws) = ws();
        assert!(matches!(ws.resolve("../outside.txt"), Err(ToolError::Refused(_))));
        assert!(matches!(ws.resolve("/etc/passwd"), Err(ToolError::Refused(_))));
        assert!(ws.resolve("src/main.rs").is_ok());
    }

    // TOOL-02: a write is undoable and undo restores the previous bytes.
    #[tokio::test]
    async fn write_then_undo_restores() {
        let (_d, ws) = ws();
        let w = WriteFile;
        w.run(&ws, json!({"path": "a.txt", "content": "one"})).await.unwrap();
        w.run(&ws, json!({"path": "a.txt", "content": "two"})).await.unwrap();
        assert_eq!(ws.undo_depth(), 2);
        Undo.run(&ws, json!({})).await.unwrap();
        let p = ws.resolve("a.txt").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "one");
        Undo.run(&ws, json!({})).await.unwrap();
        assert!(!p.exists(), "undoing a create removes the file");
        let r = Undo.run(&ws, json!({})).await.unwrap();
        assert!(r.is_error);
    }

    // TOOL-03: edit_file refuses ambiguous matches.
    #[tokio::test]
    async fn edit_requires_unique_match() {
        let (_d, ws) = ws();
        WriteFile
            .run(&ws, json!({"path": "b.txt", "content": "x x"}))
            .await
            .unwrap();
        let r = EditFile
            .run(&ws, json!({"path": "b.txt", "old": "x", "new": "y"}))
            .await
            .unwrap();
        assert!(r.is_error);
        let r = EditFile
            .run(&ws, json!({"path": "b.txt", "old": "x x", "new": "y"}))
            .await
            .unwrap();
        assert!(!r.is_error);
        assert_eq!(fs::read_to_string(ws.resolve("b.txt").unwrap()).unwrap(), "y");
    }

    // TOOL-04: risk is refined per call (secret paths, shell classes).
    #[test]
    fn risk_is_per_call() {
        let (_d, ws) = ws();
        assert_eq!(ReadFile.risk(&ws, &json!({"path": "src/a.rs"})).unwrap(), Risk::Read);
        assert_eq!(ReadFile.risk(&ws, &json!({"path": ".env"})).unwrap(), Risk::Secret);
        assert_eq!(
            RunCommand.risk(&ws, &json!({"command": "rm -rf x"})).unwrap(),
            Risk::Destructive
        );
        assert_eq!(
            RunCommand.risk(&ws, &json!({"command": "ls"})).unwrap(),
            Risk::Read
        );
    }

    #[tokio::test]
    async fn run_command_captures_output_and_exit() {
        let (_d, ws) = ws();
        let r = RunCommand
            .run(&ws, json!({"command": "echo hello"}))
            .await
            .unwrap();
        assert!(!r.is_error);
        assert!(r.output.contains("hello"));
        let r = RunCommand
            .run(&ws, json!({"command": "exit 3"}))
            .await
            .unwrap();
        assert!(r.is_error);
        assert!(r.output.starts_with("exit 3"));
    }

    #[test]
    fn truncation_flags_long_output() {
        let long = "a".repeat(MAX_INLINE_CHARS + 10);
        let (out, t) = truncate_inline(&long);
        assert!(t);
        assert!(out.contains("truncated"));
        assert!(!truncate_inline("short").1);
    }
}
