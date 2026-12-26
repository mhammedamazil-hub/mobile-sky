# Decisions

Each entry records a choice, why it was made, and what it trades away. Requirement
IDs (for example `POL-03`) refer to the product spec and are cited in tests.

## D-01 Build order follows the spec's priorities
Work went core-first: types, store, provider, tools with policy and undo, then the
agent loop and CLI. Memory, skills, MCP, UI and remote access come after, and
those items are not in this build (see HANDOFF). *Trade-off:* breadth was
sacrificed to keep the core small enough to review without a compiler.

## D-02 Pure-logic crates first, with unit tests where logic lives
Policy classification, the decision order, glob matching, SQL migrations and FTS
behaviour, provider wire formats and SSE/NDJSON parsing, and path confinement are
all plain functions with tests. Network and terminal code stays thin. *Why:* this
maximises what can be checked by reading and testing, and minimises what depends
on live services.

## D-03 The model never decides permissions (SEC-02)
Tools report a risk per call (`Tool::risk`) and a target string. `caius-policy`
returns `Allow`, `Ask` or `Deny`. The approver is consulted only on `Ask`. Model
output cannot change a verdict.

## D-04 Decision order (POL-02)
1. Any matching deny rule wins, from any scope.
2. Untrusted folders ask for execute and destructive work, even at `full`.
3. Destructive, outbound and secret risk always ask, unless an exact allow matches.
4. User or global allow rules apply. Project-scoped allows are ignored (CFG-03), so
   a repository cannot loosen the policy it runs under.
5. The permission level supplies the default.

## D-05 Default level is `ask` (POL-01)
Nothing outside reads runs without asking by default.

## D-06 Shell classification is by program, not by prefix
Commands are split on `|`, `&&`, `||`, `;` and `&` outside quotes. Each stage's
program name is classified, and the highest risk wins (POL-05..07). `git` is
classified by subcommand. Command substitution (`$(`, backticks), `eval`,
base64 and `\x` payloads are marked unparseable and always ask. Unknown programs
are treated as `execute`. *Trade-off:* this is a heuristic, not a shell parser. It
errs toward asking, and the policy is not a security boundary against a hostile
shell.

## D-07 Tool arguments are never trusted for path safety
`Workspace::resolve` joins relative paths, normalises `.` and `..` lexically, and
canonicalises existing paths so symlinks cannot escape the root (TOOL-01). Paths
that do not exist yet are checked lexically only.

## D-08 Every mutation is undoable (TOOL-02)
`write_file` and `edit_file` snapshot the previous bytes before writing. `undo`
restores the most recent snapshot, and removes a file if it was created. Shell
commands are **not** undoable. That gap is documented, and checkpoints via git are
deferred.

## D-09 Shell environment is scrubbed
`run_command` clears the environment and passes only an allowlist (PATH, HOME,
LANG and similar). Provider API keys in the daemon's environment are not visible
to commands the model runs.

## D-10 Secrets are references, not values (CFG-04)
Config names an environment variable (`api_key_env`). The loader rejects a value
that looks like a raw key. `ProviderConfig` redacts the key in `Debug` output. OS
keychain integration is **not** implemented; the env-var reference is the only
mechanism in this build.

## D-11 Streaming is an mpsc channel, not a returned stream
`ModelProvider::stream` pushes `ModelEvent`s into a `tokio::sync::mpsc::Sender`.
This keeps the trait object-safe with `async_trait`, and cancellation is simply
dropping the receiver. The agent drives the provider future and the event
collector together with `tokio::join!` on one task, so no spawning or `Send`
gymnastics are needed.

## D-12 Three adapters, one trait
OpenAI-compatible (`/chat/completions`, SSE) covers OpenAI and most local servers.
Ollama (`/api/chat`, NDJSON) and Anthropic (`/v1/messages`, typed SSE events) each
have their own wire format. Adapters translate tool results into each protocol's
shape. Ollama gives no tool-call ids, so the adapter synthesises stable ones.

## D-13 Store: SQLite with numbered forward-only migrations (DB-01)
Schema version lives in `_meta`. Each migration runs once, in a transaction. A
database that needs migrating is copied to `<name>.<timestamp>.bak` first (DB-02).
FTS5 external-content tables are kept in sync by triggers (DB-03). Superseded
memories are kept as history, and `forget` hard-deletes (DB-06). Ids are UUIDs
stored as text. A malformed id in the database is an error, not a panic.

## D-14 Strongly typed ids
Every entity id is a newtype over `Uuid` (`ids.rs`), so a `SessionId` cannot be
passed where a `RunId` is expected.

## D-15 Large outputs spill to content-addressed blobs
Tool output is truncated inline at 16 000 characters, with a `truncated` flag. The
full text goes to `<data>/blobs/<blake3>`, and the result carries `blob_ref`.
*Not yet:* the store does not reference blobs from message blocks beyond the
`full_ref` column.

## D-16 Chat mode has no tools
`caius chat` without `--mode code` passes an empty tool list, so the model cannot
request actions at all.

## D-17 Protocol versioned from day one
`caius-protocol` wraps messages in an envelope with `PROTOCOL_VERSION = 1` and
checks it on receipt. This is ahead of the daemon, which is not in this build.

## D-18 Edition, toolchain and dependency choices
Rust edition 2021, `rust-version = 1.80`. `rusqlite` uses the `bundled` and
`backup` features, so no system SQLite is needed. `reqwest` uses rustls, so
there is no OpenSSL dependency. Versions are the commonly used stable lines
(for example tokio 1, reqwest 0.12, rusqlite 0.31). **They were not checked
against crates.io in this environment** (see HANDOFF).

## D-19 Unsafe code is forbidden everywhere (DEP-01)
Every crate root has `#![forbid(unsafe_code)]`. No crate needs an exception yet.
The sandbox crate, which is planned, is the only expected exception.

## D-20 No telemetry, no accounts
The only network traffic is to the configured model endpoint, and only when a
turn runs or models are listed.
