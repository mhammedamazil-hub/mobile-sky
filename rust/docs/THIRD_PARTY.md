# Third-party code

## Provenance rule

Caius is written from the product spec and from public documentation of the
three model APIs it talks to. No third-party product source was read, copied or
adapted. The Anthropic adapter follows the public Messages API documentation. The
other two follow the OpenAI chat-completions and Ollama `/api/chat` formats.

## Crate dependencies

Declared in `Cargo.toml` (workspace `[workspace.dependencies]`). None of them is
vendored. Licenses have not been confirmed, because the lock file could not be
generated in this environment. Run `cargo deny check` once it can be (see
`deny.toml`) and record the result here.

| Crate | Used for |
| --- | --- |
| tokio, futures-util, async-trait | async runtime, streams, async traits |
| reqwest (rustls) | HTTP to model endpoints |
| serde, serde_json, toml | serialization and config |
| rusqlite (bundled, backup) | SQLite with FTS5 |
| chrono, uuid, blake3 | time, ids, content hashes |
| directories | platform config and data paths |
| clap | CLI parsing |
| thiserror, anyhow | error types |
| tempfile (dev) | test directories |
