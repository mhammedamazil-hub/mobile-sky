# Rust architecture for the Blender migration

## Principles

1. **Port behavior, then idiomatize — in that order, measurably.**
   Each module starts from the upstream C/C++ semantics (including
   quirks like `normalize_v3_v3`'s `1.0e-35` threshold), with upstream
   test expectations where they exist. Idiomatic redesign (owned
   values over `float v[3]` out-params, traits over inheritance)
   happens at the boundary, and every deviation is documented in code
   (e.g. `hex_to_rgba`'s stricter digit parsing vs `sscanf("%x")`).
2. **Leaf-first by dependency order.** Pure, dependency-free leaves
   (`BLI_math_*`, version constants) come before anything that needs
   DNA/RNA, depsgraph, or a window. The registry's team partition
   follows the real directory tree; slice order follows the dependency
   graph, not the org chart.
3. **A module is "migrated" only when tested against upstream values**
   (upstream unit tests, round-trips, or differential checks). A
   compiling stub is `not_started`/`partial`, never done.
4. **FFI is debt, tracked as debt.** Temporary `bindgen`/`cbindgen`
   interop is allowed during migration but must be listed in the
   registry as remaining C/C++ dependency. It never counts as migrated.
5. **No unnecessary dependencies.** First crates are dependency-free;
   anything added needs justification in its owning team's entry.

## Blender conventions that bite

- **Row-vector matrices.** Blender stores `float m[4][4]` row-major and
  computes `p' = p * M`; translation is row 3. `crates/blender-math/src/matrix.rs`
  keeps this convention explicitly. Column-major Rust math crates
  must be adapted at the boundary, not silently substituted.
- **Quaternion layout** is `(w, x, y, z)` upstream.
- **Version packing**: `BLENDER_VERSION = major*100 + minor` (504 = 5.4),
  formatted with `%01d` — i.e. *no* zero-padding (`5.4.0`, not `5.04.0`).
- **sRGB**: upstream's v3 path uses SIMD-approximate `pow`; the Rust
  port uses exact scalar `powf`. Documented divergence (~4e-5 at 1.5,
  ~2e-4 at 2.8) tracked as SIMD-parity debt, with tests pinning both
  behaviors' tolerances.

## Python strategy (reference, not rewrite)

CPython is **not** in migration scope. Blender embeds CPython and
exposes `bpy`/`bmesh`/`mathutils`; the end state must run real Blender
Python workflows (add-ons, operators, automation). The intended
architecture is Rust core + embedded CPython via a future
interoperability crate (PyO3-style), with `mathutils` semantics
reimplemented natively and validated against `bpy` behavior. Until
that crate exists, Python compatibility is `not_started` in the parity
matrix — no claim is made otherwise. CPython's tree is inventoried in
`migration-registry/inventory.json` purely as an integration reference.

## Ownership / safety

Safe Rust by default. `unsafe` only at FFI/platform boundaries, each
use documented with invariants and tests. Blender's manual memory
(`MEM_guardedalloc`, `BKE_main` ownership graphs, refcounted IDs) maps
to Rust ownership/`Arc`/`Rc` decisions made per-module during its
migration — not guessed upfront here.

## What "done" means per module

1. Rust implementation with upstream-traced doc comments.
2. Unit tests using upstream expected values (or differential tests
   against a compiled upstream snippet where upstream has no test).
3. `cargo fmt/clippy/test` green in CI.
4. Registry + parity matrix updated in the same change.
5. Independent review pass (separate from the author) before status
   moves to `migrated`.
