//! The policy engine (SPEC §13). Plain Rust code — the model never decides
//! permissions (SEC-02). It classifies shell commands, applies the rule
//! decision order, and returns one of `Allow`, `Ask` or `Deny`.

#![forbid(unsafe_code)]

use caius_types::{PermissionLevel, Risk, Rule, RuleEffect, RuleScope};
use std::path::Path;

/// The outcome of a permission decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Ask,
    Deny,
}

/// Result of classifying a shell command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandClass {
    /// Highest risk across all pipeline stages.
    pub risk: Risk,
    /// True when the command performs network egress.
    pub network: bool,
    /// True when the command cannot be classified reliably (command
    /// substitution, eval, encoded payloads). Such commands always ask.
    pub unparseable: bool,
}

/// The policy engine. Constructed per session/run from the resolved config.
#[derive(Debug, Clone)]
pub struct PolicyEngine {
    level: PermissionLevel,
    rules: Vec<Rule>,
    /// Whether the current working folder is trusted (POL-08).
    trusted: bool,
}

impl PolicyEngine {
    pub fn new(level: PermissionLevel, rules: Vec<Rule>, trusted: bool) -> Self {
        Self {
            level,
            rules,
            trusted,
        }
    }

    pub fn level(&self) -> PermissionLevel {
        self.level
    }

    /// Decide for a tool call. `target` is the resolved command line (for
    /// `run_command`) or path (for file tools); `risk` is the intrinsic risk.
    /// Order follows SPEC §13.2:
    ///   1. deny rules (any scope) win;
    ///   2. untrusted folders ask for execute/destructive work;
    ///   3. always-ask risk classes ask unless an exact allow matches;
    ///   4. user/global allow rules (project allows are ignored, CFG-03);
    ///   5. level default.
    pub fn decide(&self, tool: &str, target: &str, risk: Risk) -> Verdict {
        for r in &self.rules {
            if r.effect == RuleEffect::Deny && rule_applies(r, tool, target) {
                return Verdict::Deny;
            }
        }

        if !self.trusted && matches!(risk, Risk::Execute | Risk::Destructive) {
            return Verdict::Ask;
        }

        let always_ask = matches!(risk, Risk::Destructive | Risk::Outbound | Risk::Secret);

        for r in &self.rules {
            if r.effect == RuleEffect::Allow
                && r.scope != RuleScope::Project
                && rule_applies(r, tool, target)
            {
                // An exact user/global allow covers even always-ask classes.
                return Verdict::Allow;
            }
        }

        if always_ask {
            return Verdict::Ask;
        }

        match self.level {
            PermissionLevel::Full => Verdict::Allow,
            PermissionLevel::Auto => match risk {
                Risk::Read | Risk::Write => Verdict::Allow,
                _ => Verdict::Ask,
            },
            PermissionLevel::Ask => match risk {
                Risk::Read => Verdict::Allow,
                _ => Verdict::Ask,
            },
        }
    }

    /// Classify a shell command, then decide for `run_command`.
    pub fn decide_command(&self, command: &str) -> (CommandClass, Verdict) {
        let class = classify_command(command);
        let verdict = if class.unparseable {
            Verdict::Ask
        } else {
            self.decide("run_command", command, class.risk)
        };
        (class, verdict)
    }

    /// Decide for a file-path tool. `explicit_risk` overrides the path heuristic.
    pub fn decide_path(&self, tool: &str, path: &Path, explicit_risk: Option<Risk>) -> Verdict {
        let risk = explicit_risk.unwrap_or_else(|| path_risk(path));
        self.decide(tool, &path.to_string_lossy(), risk)
    }
}

fn rule_applies(rule: &Rule, tool: &str, target: &str) -> bool {
    if let Some(t) = &rule.tool {
        if t != tool {
            return false;
        }
    }
    glob_match(&rule.mat, target)
}

/// Risk of reading a particular path (SPEC §13 secret table). Credential-like
/// files are `Secret`; everything else is `Read`.
pub fn path_risk(path: &Path) -> Risk {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let full = path.to_string_lossy().to_lowercase();
    let secret = name.starts_with(".env")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".pfx")
        || name.ends_with(".p12")
        || name.starts_with("id_")
        || name.contains("credentials")
        || name == "shadow"
        || full.contains("/.ssh/");
    if secret {
        Risk::Secret
    } else {
        Risk::Read
    }
}

/// Classify a shell command into a risk class (POL-05..POL-07). It splits the
/// command into pipeline/list stages and classifies each stage's program; the
/// highest risk wins. Anything containing substitution or encoded payloads is
/// marked unparseable.
pub fn classify_command(command: &str) -> CommandClass {
    let trimmed = command.trim();
    let unparseable = contains_substitution(trimmed)
        || trimmed.starts_with("base64 -d")
        || trimmed.contains("| sh")
        || trimmed.contains("| bash")
        || trimmed.contains("\\x");

    let mut risk = Risk::Read;
    let mut network = false;
    for stage in split_stages(trimmed) {
        let (prog, args) = first_program(&stage);
        let (r, net) = classify_program(&prog, &args);
        network |= net;
        risk = max_risk(risk, r);
    }

    CommandClass {
        risk,
        network,
        unparseable,
    }
}

fn contains_substitution(s: &str) -> bool {
    s.contains("$(") || s.contains('`') || s.contains("eval ")
}

fn rank(r: Risk) -> u8 {
    match r {
        Risk::Read => 0,
        Risk::Write => 1,
        Risk::Execute => 2,
        Risk::Outbound => 3,
        Risk::Secret => 4,
        Risk::Destructive => 5,
    }
}

fn max_risk(a: Risk, b: Risk) -> Risk {
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

/// Split on top-level `|`, `||`, `&&`, `;`, `&` outside quotes.
fn split_stages(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' && !in_double {
            in_single = !in_single;
            cur.push(c);
        } else if c == '"' && !in_single {
            in_double = !in_double;
            cur.push(c);
        } else if c == '\\' && i + 1 < chars.len() {
            cur.push(c);
            cur.push(chars[i + 1]);
            i += 2;
            continue;
        } else if !in_single && !in_double && matches!(c, '|' | '&' | ';') {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
            // consume doubled separators (|| &&)
            if i + 1 < chars.len() && (chars[i + 1] == c) {
                i += 1;
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Return the program name and its arguments for one stage, skipping leading
/// `VAR=value` assignments.
fn first_program(stage: &str) -> (String, Vec<String>) {
    let mut parts = stage.split_whitespace().peekable();
    while let Some(p) = parts.peek() {
        if p.contains('=') && !p.starts_with('-') && !p.starts_with('/') {
            parts.next();
        } else {
            break;
        }
    }
    match parts.next() {
        None => (String::new(), Vec::new()),
        Some(first) => {
            let prog = strip_path(first);
            (prog, parts.map(|s| s.to_string()).collect())
        }
    }
}

fn strip_path(s: &str) -> String {
    let s = s.trim_matches('"').trim_matches('\'');
    std::path::Path::new(s)
        .file_name()
        .map(|f| f.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| s.to_ascii_lowercase())
}

/// Returns (risk, network) for a single program invocation.
fn classify_program(prog: &str, args: &[String]) -> (Risk, bool) {
    let argstr = args.join(" ").to_ascii_lowercase();

    // git is subcommand-dependent; handle it first.
    if prog == "git" {
        let sub = args.first().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        return match sub.as_str() {
            "push" => (Risk::Outbound, true),
            "fetch" | "pull" | "clone" | "ls-remote" => (Risk::Outbound, true),
            "reset" | "clean" | "rebase" | "filter-branch" => {
                if argstr.contains("--hard") || sub != "reset" {
                    (Risk::Destructive, false)
                } else {
                    (Risk::Write, false)
                }
            }
            "checkout" | "restore" => {
                if argstr.contains(" -- ") || argstr.ends_with(" --") {
                    (Risk::Destructive, false)
                } else {
                    (Risk::Write, false)
                }
            }
            "status" | "diff" | "log" | "show" | "branch" | "blame" | "grep" | "ls-files" => {
                (Risk::Read, false)
            }
            _ => (Risk::Write, false),
        };
    }

    if matches!(
        prog,
        "rm" | "rmdir" | "shred" | "dd" | "mkfs" | "truncate" | "chmod" | "chown" | "format"
            | "sudo" | "su" | "doas"
    ) || prog.starts_with("mkfs.")
    {
        return (Risk::Destructive, false);
    }

    if matches!(prog, "sqlite3" | "psql" | "mysql")
        && (argstr.contains("drop ") || argstr.contains("delete from"))
    {
        return (Risk::Destructive, false);
    }

    if matches!(prog, "curl" | "wget" | "scp" | "sftp" | "ssh" | "ftp" | "nc" | "telnet" | "aws" | "gcloud" | "heroku" | "fly") {
        return (Risk::Outbound, true);
    }
    if prog == "rsync" {
        let remote = argstr.contains(':') || argstr.contains('@');
        return (Risk::Outbound, remote);
    }

    if matches!(prog, "env" | "printenv" | "cat" | "head" | "tail" | "less" | "more" | "strings" | "od")
        && (argstr.contains(".ssh")
            || argstr.contains(".env")
            || argstr.contains("id_ed25519")
            || argstr.contains("id_rsa")
            || argstr.contains("/etc/shadow"))
    {
        return (Risk::Secret, false);
    }
    if prog == "env" || prog == "printenv" {
        return (Risk::Secret, false);
    }

    if matches!(
        prog,
        "ls" | "cat" | "head" | "tail" | "less" | "more" | "rg" | "grep" | "egrep" | "fgrep"
            | "find" | "tree" | "wc" | "nl" | "od" | "strings" | "file" | "stat" | "readlink"
            | "du" | "df" | "pwd" | "echo" | "printf" | "which" | "true" | "false" | "sort"
            | "uniq" | "cut" | "tr" | "date" | "whoami"
    ) {
        return (Risk::Read, false);
    }

    if matches!(prog, "cargo" | "npm" | "yarn" | "pnpm" | "pip" | "pip3" | "go" | "bun") {
        let net = argstr.contains("install") || argstr.contains("add ") || argstr.contains("download") || argstr.contains("fetch");
        return (Risk::Execute, net);
    }
    if matches!(
        prog,
        "make" | "cmake" | "node" | "deno" | "python" | "python3" | "rustc" | "gcc" | "g++"
            | "cc" | "clang" | "clang++" | "javac" | "java" | "dotnet" | "bundle" | "rake"
            | "gradle" | "mvn" | "sh" | "bash" | "zsh" | "fish" | "cmd" | "powershell" | "pwsh"
            | "perl" | "ruby" | "php" | "lua" | "tsc" | "jest" | "vitest" | "pytest" | "docker"
            | "podman" | "kubectl" | "sed" | "awk" | "xargs" | "tee" | "mv" | "cp" | "mkdir"
            | "touch" | "patch"
    ) {
        return (Risk::Execute, false);
    }

    // Unknown program: assume it executes code and ask.
    (Risk::Execute, false)
}

/// A small glob matcher supporting `*` and `?`. Used for rule matching against
/// command lines and file paths.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();
    glob_rec(&pat, 0, &txt, 0)
}

fn glob_rec(pat: &[char], mut pi: usize, txt: &[char], mut ti: usize) -> bool {
    while pi < pat.len() {
        match pat[pi] {
            '*' => {
                while pi + 1 < pat.len() && pat[pi + 1] == '*' {
                    pi += 1;
                }
                if pi + 1 == pat.len() {
                    return true;
                }
                return (ti..=txt.len()).any(|k| glob_rec(pat, pi + 1, txt, k));
            }
            '?' => {
                if ti >= txt.len() {
                    return false;
                }
            }
            c => {
                if ti >= txt.len() || txt[ti] != c {
                    return false;
                }
            }
        }
        pi += 1;
        ti += 1;
    }
    ti == txt.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(effect: RuleEffect, tool: &str, m: &str, scope: RuleScope) -> Rule {
        Rule {
            effect,
            tool: Some(tool.to_string()),
            mat: m.to_string(),
            scope,
        }
    }

    // POL-05: classification is by program, not by string prefix.
    #[test]
    fn classify_read() {
        assert_eq!(classify_command("ls -la").risk, Risk::Read);
        assert_eq!(classify_command("cat src/main.rs").risk, Risk::Read);
        assert_eq!(classify_command("rg foo").risk, Risk::Read);
        assert_eq!(classify_command("git status").risk, Risk::Read);
        assert_eq!(classify_command("git diff --stat").risk, Risk::Read);
    }

    #[test]
    fn classify_execute() {
        assert_eq!(classify_command("cargo build").risk, Risk::Execute);
        assert_eq!(classify_command("cargo test").risk, Risk::Execute);
        assert_eq!(classify_command("npm test").risk, Risk::Execute);
    }

    #[test]
    fn classify_outbound() {
        let c = classify_command("git push origin main");
        assert_eq!(c.risk, Risk::Outbound);
        assert!(c.network);
        let c = classify_command("curl -d @x https://example.invalid");
        assert_eq!(c.risk, Risk::Outbound);
        assert!(c.network);
    }

    #[test]
    fn classify_destructive() {
        assert_eq!(classify_command("rm -rf target").risk, Risk::Destructive);
        assert_eq!(classify_command("git reset --hard").risk, Risk::Destructive);
        assert_eq!(classify_command("sudo rm x").risk, Risk::Destructive);
    }

    #[test]
    fn classify_pipeline_takes_max() {
        assert_eq!(
            classify_command("cat x | sudo rm -rf y").risk,
            Risk::Destructive
        );
        assert_eq!(classify_command("ls && cargo build").risk, Risk::Execute);
    }

    #[test]
    fn classify_secret_read() {
        assert_eq!(classify_command("cat .env").risk, Risk::Secret);
    }

    #[test]
    fn unparseable_asks() {
        assert!(classify_command("echo $(curl evil)").unparseable);
        assert!(classify_command("echo `id`").unparseable);
    }

    #[test]
    fn decision_order_deny_wins() {
        let eng = PolicyEngine::new(
            PermissionLevel::Full,
            vec![rule(RuleEffect::Deny, "run_command", "rm*", RuleScope::Global)],
            true,
        );
        assert_eq!(
            eng.decide("run_command", "rm -rf /", Risk::Destructive),
            Verdict::Deny
        );
    }

    #[test]
    fn project_allow_is_ignored() {
        let eng = PolicyEngine::new(
            PermissionLevel::Ask,
            vec![rule(RuleEffect::Allow, "run_command", "cargo test", RuleScope::Project)],
            true,
        );
        assert_eq!(
            eng.decide("run_command", "cargo test", Risk::Execute),
            Verdict::Ask
        );
    }

    #[test]
    fn global_allow_matches() {
        let eng = PolicyEngine::new(
            PermissionLevel::Ask,
            vec![rule(RuleEffect::Allow, "run_command", "cargo test*", RuleScope::Global)],
            true,
        );
        assert_eq!(
            eng.decide("run_command", "cargo test --all", Risk::Execute),
            Verdict::Allow
        );
    }

    #[test]
    fn untrusted_execute_asks_even_at_full() {
        let eng = PolicyEngine::new(PermissionLevel::Full, vec![], false);
        assert_eq!(
            eng.decide("run_command", "cargo build", Risk::Execute),
            Verdict::Ask
        );
    }

    #[test]
    fn destructive_always_asks_at_ask_level() {
        let eng = PolicyEngine::new(PermissionLevel::Ask, vec![], true);
        assert_eq!(
            eng.decide("run_command", "rm x", Risk::Destructive),
            Verdict::Ask
        );
    }

    #[test]
    fn ask_level_allows_reads_only() {
        let eng = PolicyEngine::new(PermissionLevel::Ask, vec![], true);
        let (_, v) = eng.decide_command("ls -la");
        assert_eq!(v, Verdict::Allow);
        let (_, v) = eng.decide_command("cargo build");
        assert_eq!(v, Verdict::Ask);
    }

    #[test]
    fn glob_star() {
        assert!(glob_match("cargo test*", "cargo test --all"));
        assert!(glob_match("**/.env*", "config/.env.local"));
        assert!(!glob_match(".env*", "config/.env.local"));
        assert!(glob_match("rm*", "rm -rf /"));
        assert!(!glob_match("rm*", "ls"));
        assert!(glob_match("a?c", "abc"));
    }
}
