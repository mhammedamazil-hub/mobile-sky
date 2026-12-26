# Handoff

Read this before building. It says what was done, what was not, and what must
happen first in an environment with network access.

## 1. Build status (honest summary)

* **Not compiled.** The environment this was written in could not install a Rust
  toolchain, so `cargo build`, `cargo test`, `cargo clippy` and `cargo fmt` have
  **never run** against this code.
* **Syntax checked.** All 13 `.rs` files were parsed with the tree-sitter Rust
  grammar, which reported zero syntax errors. That does not check types, borrows
  or trait bounds.
* **`Cargo.lock` is not included.** It requires resolving against crates.io,
  which was unreachable.

### Output of `source setup.sh` in this environment

```
Trying conda-forge (micromamba)...
conda-forge unreachable; falling back to rustup.
curl: (35) OpenSSL SSL_connect: SSL_ERROR_SYSCALL in connection to sh.rustup.rs:443
```

Reachable from the sandbox: `github.com`, `api.github.com`, `pypi.org`, and
`registry.npmjs.org`. Not reachable: `crates.io`, `static.rust-lang.org`,
`sh.rustup.rs` and `conda.anaconda.org`. Ordinary `apt-get update` was denied.

## 2. First steps for the next person

```bash
cd rust
source setup.sh              # needs crates.io and static.rust-lang.org
cargo generate-lockfile      # creates Cargo.lock; commit it
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo deny check             # uses deny.toml
cargo clean                  # before handing back
```

Expect a first round of compile fixes. The places most likely to need them:

* `caius-store`: `parse_id`/`parse_opt_id` generic bounds (`T::Err: Error + Send + Sync`),
  and the `FromSqlConversionFailure` signature for the installed rusqlite version.
* `caius-provider`: `pump` takes `&mut dyn LineParser`, and the `Send` bound on the
  `async_trait` futures depends on `LineParser: Send`. The `Box<dyn ModelProvider>` match in `build`.
* `caius-agent`: the `tokio::join!` over the provider future and the event collector,
  which borrows `on` and `acc`. Also `execute_call`'s `refuse` closure.
* `caius-tools`: the `Tool` trait with `async_trait` and `&Workspace` borrows across `.await`.
* `caius-policy`: `split_stages` and `first_program`. Behaviour is covered by tests.
* Dependency versions in `Cargo.toml` were assumed, not verified (see §5).

## 3. What is implemented

| Area | Crate | State |
| --- | --- | --- |
| Shared types, ids | `caius-types` | Complete, unit-tested |
| Protocol envelope and versioning | `caius-protocol` | Complete, unit-tested. No daemon uses it yet. |
| SQLite store, migrations, FTS5, backup | `caius-store` | Complete for the schema. Tested with in-memory DBs. |
| Policy engine and shell classification | `caius-policy` | Complete, unit-tested |
| Provider adapters (3) | `caius-provider` | Complete. Request bodies and stream parsers tested without a network. Live HTTP untested. |
| Tools, path confinement, undo | `caius-tools` | Complete, unit-tested (including undo and edit uniqueness) |
| Agent turn loop | `caius-agent` | Complete. Tested with a scripted provider (allow, reject, approve, unknown tool). |
| Terminal client `caius` | `apps/caius-cli` | Complete. Chat and code modes, approvals on stdin, `/undo`, session persistence, config. |

Requirement IDs cited in tests: `DB-01`, `DB-02`, `DB-03`, `DB-06`, `POL-01`,
`POL-03`, `POL-05`, `SEC-02`, `CFG-03`, `CFG-04`, `TOOL-01`, `TOOL-02`,
`TOOL-03`, `TOOL-04`, `PRV-01`, `PRV-02`, `PRV-03`, `AGT-01`, `AGT-02`, `MEM-09`.
Those IDs come from the spec as the team quoted it. They were not checked against
a copy in the repository, because the spec is not stored here (see §6).

## 4. Not built (deferred, in priority order)

These come from the spec's build order (§27) and were not reached in this pass.

1. **`caius-memory`** (priority 4): memory scopes, supersession (MEM-09), secret
   scan before storing, project and decision records. The store tables and
   FTS for memories exist. The extraction and retrieval logic does not.
2. **`caius-skills`** and **MCP** (priority 5): skill loading, MCP client over stdio.
3. **`caius-testkit`**: the scripted provider currently lives inside the agent's
   tests. Move it here when the crate exists.
4. **`apps/caiusd`** (daemon) and the protocol transport: the protocol types exist,
   but there is no server.
5. **UI** (Tauri or Leptos) and **remote access** (iroh pairing, device scopes): not
   started. Heavy dependencies that could not be fetched here.
6. **Plan and verify loop** (plan approval, evidence, verification), routines,
   scheduled runs and checkpoints via git. Only the policy-gated tool loop exists.
7. **Context management**: no compaction or truncation of history. A long chat
   eventually fails with `ContextTooLong`.
8. **Cancellation**: no cancel path. Dropping the receiver stops the adapter, but
   nothing in the CLI triggers that.
9. **OS keychain** for API keys. Only the environment-variable reference works.
10. **Sandboxing of `run_command`**. Commands run unsandboxed in the workspace
    directory with a scrubbed environment. The policy engine is a heuristic and is
    not a security boundary.
11. **Cost table** for usage records. The `usage` table and `UsageRow` exist,
    but the CLI does not write usage rows yet.

## 5. Assumptions and risks

* **Dependency versions are unverified.** They are commonly used stable lines
  (tokio 1, reqwest 0.12 with rustls, rusqlite 0.31 with `bundled` and `backup`,
  clap 4, toml 0.8, directories 5, blake3 1, chrono 0.4, uuid 1). Check each one
  against crates.io once it is reachable, and then run `cargo update` with care.
* **`deny.toml`** has not been run. Its license list may need adjusting once the
  real dependency tree is known.
* **Rust version**: `rust-version = 1.80` is required by `let ... else`, `is_some_and`
  and similar features. The toolchain is pinned to `stable` in `rust-toolchain.toml`.
* **FTS queries** pass user text straight to FTS5 `MATCH`. Characters such as `"`,
  `*` and `-` can cause a query error. Callers should quote or escape input before
  searching. This is not handled yet.
* **Approval prompts** read stdin, which the REPL shares. This is correct for the
  CLI, and the daemon will need its own approval channel.

## 6. Things this handoff could not do

* **`docs/SPEC.md`** was not created. The spec was supplied in the conversation,
  not as a file in the repository, and copying it from memory would have introduced
  errors. Add the authoritative copy here.
* **`docs/plans/`** was not created, for the same reason.
* **`THIRD_PARTY.md`** lists only the crate dependencies named in the manifests.
  It was not generated from `cargo metadata`, because that needs a resolved lock file.
* **Reference projects.** No third-party product source was read, copied or adapted.
  Behaviour was designed from the spec and from the public wire formats of the
  three providers. In particular, the Anthropic adapter follows the public
  Messages API documentation and nothing else.

## 7. Repository notes

* The `.github/workflows/build-apk.yml` workflow belongs to an unrelated project
  (`skysurf/`). It was not changed.
* Build artifacts (`target/`) are not committed. Run `cargo clean` before handing
  back a checkout.
