# Project Blender-Rust

A long-term, incremental migration of Blender's C/C++ codebase to native
Rust — done as verified, tested slices, not as a big-bang rewrite.

**Status: foundation only. This is not (yet) a Blender replacement.**
The first two real, tested crates exist (`blender-math`,
`blender-version`); everything else is tracked honestly as not migrated
in [`migration-registry/feature-parity.md`](migration-registry/feature-parity.md).

Upstream pinned for measurement: `blender/blender@main`
`5087d6fa7c838975ab2b2cad161d607fe94ca187` (21,257 files, 9,902
native-source incl. GLSL/OSL — see `migration-registry/inventory.json`,
regenerate with `python3 tools/generate_registry.py`).

## Layout

| Path | What |
|---|---|
| `crates/blender-math` | BLI math leaves: vectors, quaternions, affine matrices, color conversion (GPL-2.0-or-later, like upstream) |
| `crates/blender-version` | `BKE_blender_version.h` constants + version-string formatting from `blender.cc` |
| `migration-registry/` | Measured upstream inventory, the 100-team work partition, feature-parity matrix |
| `docs/ARCHITECTURE.md` | Rust redesign principles, Blender conventions that bite (row-vector matrices!), FFI/Python policy |
| `docs/STATE.md` | What is verified, blockers, and the exact next steps for whoever resumes |
| `tools/generate_registry.py` | Regenerates the registry from the live GitHub trees |

## Build & test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

CI (`.github/workflows/blender-rust.yml`) runs exactly these plus a
registry sanity check.

## Organization honesty

The mission defines 100 teams × (1 leader + 10 specialists). Those are
recorded in `migration-registry/teams.json` as a **work partition with
target staffing**. `agents_running_now` is `0` everywhere: no phantom
agents are claimed. Work lands when an executor with real capacity
produces tested code; the founding sandbox had 2 CPUs / 3.8 GiB RAM.

## License

Blender is GPL-2.0-or-later. Rust code in this repo that ports Blender
logic is therefore also GPL-2.0-or-later (see each crate's `Cargo.toml`).
Upstream Blender sources are *not* vendored here; they remain at
<https://github.com/blender/blender> and are cloned locally (gitignored
`upstream/`) only as needed.
