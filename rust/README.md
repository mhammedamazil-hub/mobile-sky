# Caius (Rust)

Caius is a local-first AI assistant with two modes:

* **Chat** — streaming conversation with a model; no tools.
* **Code** — the model can read/search/edit files and run commands inside a
  workspace. Every risky action goes through a policy engine and, when needed,
  an approval prompt. File changes can be undone.

Caius is **not** "Claude" and shares no code with it. Its name, logo and domain
are its own. Caius needs no account and sends no telemetry. It talks only to the
model endpoint you configure.

> **Build status:** the source is complete for the core crates but has **not
> been compiled in the environment it was written in** (no Rust toolchain could
> be installed there). Read `docs/HANDOFF.md` before building.

## Layout

| Crate | Role |
| --- | --- |
| `caius-types` | Shared data types and strongly typed ids. No I/O. |
| `caius-protocol` | Client ↔ daemon message envelope and versioning. |
| `caius-store` | SQLite storage, numbered migrations, FTS5 search, backups. |
| `caius-policy` | Permission levels, rules, shell command classification. |
| `caius-provider` | Model adapters: OpenAI-compatible, Ollama, Anthropic (streaming). |
| `caius-tools` | Built-in tools with per-call risk, path confinement and undo. |
| `caius-agent` | Turn loop: stream → gate tools by policy → approve → execute → repeat. |
| `apps/caius-cli` | The `caius` terminal client. |

## Build and run

```bash
cd rust
source setup.sh            # installs a Rust toolchain if missing (see docs/HANDOFF.md)
cargo build --workspace
cargo test --workspace
cargo run -p caius-cli -- --help
```

Configuration lives at the platform config directory, printed by
`caius config-path`. Example:

```toml
[provider]
kind = "ollama"                      # openai | ollama | anthropic
model = "llama3.1"
base_url = "http://localhost:11434"  # optional; defaults per kind
# api_key_env = "OPENAI_API_KEY"     # NAME of an env var; never the key itself

[permissions]
level = "ask"        # ask | auto | full
trusted = false      # untrusted folders ask before executing or deleting

[workspace]
root = "/path/to/project"
```

Start a chat: `caius chat`. Start code mode: `caius chat --mode code --workspace .`
Inside the chat: `/undo` reverts the last file change; `/quit` exits.

## Permissions

* `ask` — reads run; writes and commands ask.
* `auto` — reads and workspace writes run; commands and risky classes ask.
* `full` — everything runs without asking, except in untrusted folders.

Destructive, outbound (network) and secret-reading actions always ask unless an
exact allow rule matches. Deny rules always win. Project-level files cannot
loosen the policy. At an approval prompt, `a` allows the same action for the
rest of the session; this is never remembered for destructive or secret-reading
actions.

## Not yet included

Memory, skills and MCP, the UI, remote access, and the `caiusd` daemon are not
in this build. See `docs/HANDOFF.md`.
