//! Permission model types (SPEC §13). Pure data so both the policy engine and
//! the configuration layer can share them without a dependency.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A permission level. The model can never raise this; only a user action can.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    /// Reads inside the project run automatically; everything else asks.
    Ask,
    /// Reads, project writes and known-safe commands run; risky ones ask.
    Auto,
    /// Runs everything inside the sandbox; a permanent red banner shows.
    Full,
}

impl fmt::Display for PermissionLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PermissionLevel::Ask => write!(f, "ask"),
            PermissionLevel::Auto => write!(f, "auto"),
            PermissionLevel::Full => write!(f, "full"),
        }
    }
}

impl Default for PermissionLevel {
    /// SPEC §13 POL-01: the default level is `ask`.
    fn default() -> Self {
        PermissionLevel::Ask
    }
}

/// The effect a rule produces when it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleEffect {
    Allow,
    Ask,
    Deny,
}

/// A single permission rule (SPEC §13.3). Globs are matched against the
/// resolved target string (a command line or a file path).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub effect: RuleEffect,
    /// Tool name to constrain the rule to (e.g. `run_command`). Empty = any.
    #[serde(default)]
    pub tool: Option<String>,
    /// Glob/match string, interpreted by the policy engine.
    pub mat: String,
    /// `project` narrows the rule to a project root; `global` applies anywhere.
    #[serde(default)]
    pub scope: RuleScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RuleScope {
    #[default]
    Global,
    Project,
}

/// Scopes a paired device can hold (SPEC §21.2 REM-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceScope {
    View,
    Chat,
    Approve,
    Run,
    Admin,
}

impl fmt::Display for DeviceScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            DeviceScope::View => "view",
            DeviceScope::Chat => "chat",
            DeviceScope::Approve => "approve",
            DeviceScope::Run => "run",
            DeviceScope::Admin => "admin",
        };
        write!(f, "{}", s)
    }
}
