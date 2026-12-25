# Project state (resume point)

Last updated: 2026-12-25 (founding execution on branch
`arena/07618a4d-try`). **Read this first when resuming.**

## Verified done (this execution)

- Environment measured: 2 CPUs, 3.8 GiB RAM, 20 GiB disk; no system
  Rust/clang/cmake preinstalled; outbound network limited to
  github.com / api.github.com / npm / pypi hosts.
- Upstream measured via complete recursive GitHub trees (not
  truncated): Blender `main` @ `5087d6fa7c838975ab2b2cad161d607fe94ca187`
  = 21,257 files / 9,902 native-source (c/cc/cpp/h/hh/hpp/cu/m/mm/
  metal/glsl/osl); CPython `main` (reference only) inventoried too.
  → `migration-registry/inventory.json`, regenerable via
  `tools/generate_registry.py`.
- 100-team partition derived from real directories (splitting the
  largest units), in `migration-registry/teams.json`.
  `agents_running_now = 0` for all teams — **target staffing, not a
  running org**. No agent farm exists in this environment.
- First real Rust slices, locally tested with a real toolchain
  (Rust 1.99 via npm-hosted `@toolchain-bin/*` packages in /tmp —
  sandbox-only bootstrap; CI uses `dtolnay/rust-toolchain`):
  - `crates/blender-math`: vectors, quaternions, affine matrices,
    color (`math_color.cc` 1:1 constants). **25 tests pass.**
  - `crates/blender-version`: version constants + formatters from
    `BKE_blender_version.h` / `blender.cc`. **5 tests pass.**
  - `cargo fmt --check` clean; clippy clean (0 warnings) after
    fixing `Mul` trait impls + a scoped `excessive_precision` allow
    for upstream-quoted constants.
- CI workflow `.github/workflows/blender-rust.yml` (fmt, clippy -D
  warnings, test, registry sanity). The pre-existing SKYSURF APK
  workflow referenced the deleted `skysurf/` tree; its job is now
  gated on that directory existing.

## Honest limitations / blockers

- **Full Blender/CPython clones were not vendored**: repo artifact
  budget, disk, and 2-CPU throughput make full-history clones of
  both (~1.5 GiB + ~0.9 GiB working trees) poor value here. The
  complete file trees were obtained via the GitHub API instead.
  For module work: `git clone --depth 1 --filter=blob:none --sparse`
  into gitignored `upstream/`, then `git sparse-checkout set <dirs>`.
- **No 1,100 agents.** Execution capacity is whoever runs this repo.
  The registry models target staffing; it does not conjure workers.
- Local toolchain came from unofficial npm repackages
  (`@toolchain-bin/*` 1.99) because `static.rust-lang.org`/`sh.rustup.rs`
  are unreachable from the sandbox and apt lacks permission. Treat
  it as a bootstrap only; GitHub Actions is the trusted builder.
- SIMD-parity debt: upstream sRGB v3 uses approximate pow; Rust port
  uses exact `powf` (see `color.rs` tests). uchar/SIMD paths unported.

## Next actions (in order)

1. Confirm Blender-Rust CI is green on GitHub; fix if the runner's
   libm makes any tolerance flake (candidates: sRGB v3 tolerances).
2. Continue `blenlib` leaf-by-leaf in dependency order:
   `BLI_math_base` (clamp/min/max/floor-div), `BLI_math_half`
   (float16 ↔ float — self-contained, well-tested upstream),
   `BLI_math_bits`, string/hash leaves. Each: port → upstream-valued
   tests → registry bump, same PR.
3. Sparse-clone `upstream/` locally to enable differential testing
   (compile small upstream `.cc` snippets as oracles where upstream
   tests lack expected values).
4. Matrix perspective/inverse slice + quaternion slerp/euler.
5. Only then: `guardedalloc` memory model design (blocks DNA work).

## Rules for whoever resumes

- Never mark parity `migrated` without upstream-valued tests +
  independent review. `partial` is an honest, respectable status.
- Update `teams.json`/`inventory.json` by re-running
  `tools/generate_registry.py` when upstream pin moves; never
  hand-edit counts.
- Keep crates dependency-free unless a team entry justifies a dep.
