# Feature parity matrix

Status key: `not_started` · `partial` (some tested Rust exists, much
remains) · `migrated` (full parity, independently reviewed).
**Nothing is `migrated` yet.** Verified rows link the crate that a
reviewer can run `cargo test` against today.

| Feature (upstream area) | Status | Rust implementation | Notes / remaining |
|---|---|---|---|
| BLI math: vectors | partial | `crates/blender-math/src/vector.rs` | dot/cross/len/normalize (incl. 1e-35 quirk)/lerp/angle. Remaining: most of `math_vector.cc` (interp variants, projections, closest-point, etc.) |
| BLI math: quaternions | partial | `crates/blender-math/src/quaternion.rs` | axis-angle, mul, rotate, conjugate, normalize. Remaining: slerp/interp, euler conversions, quat↔axis-angle extraction |
| BLI math: matrices | partial | `crates/blender-math/src/matrix.rs` | affine only, Blender row-vector layout. Remaining: perspective divide, inverse/transpose, decomposition, most of `math_matrix.cc` |
| BLI math: color | partial | `crates/blender-math/src/color.rs` | HSV/HSL/YUV/YCC/sRGB/cpack/hex from `math_color.cc`. Remaining: blend modes, SIMD uchar paths (upstream SIMD pow parity is tracked debt) |
| Blender version constants/format | partial | `crates/blender-version` | `BKE_blender_version.h` + `blender.cc` formatters. Rest of `blenkernel` is `not_started` |
| DNA / blendfile structures | not_started | — | `makesdna`, `blenloader` — needs its own architecture slice first |
| BMesh / geometry core | not_started | — | |
| Modifiers / Geometry Nodes | not_started | — | |
| Depsgraph / animation evaluation | not_started | — | |
| Rigging / Armature / IK | not_started | — | |
| Sculpt / mesh editing tools | not_started | — | |
| UV / image editors | not_started | — | |
| Compositor | not_started | — | |
| Grease Pencil | not_started | — | |
| Physics (cloth/fluid/rigid body/particles) | not_started | — | upstream legs: `simulation`, `intern/mantaflow`, `extern/bullet2` |
| Cycles | not_started | — | `intern/cycles` (964 files in pinned tree) |
| EEVEE / GPU draw | not_started | — | `source/blender/gpu`, `draw` |
| Render core / Freestyle | not_started | — | |
| Video sequencer / audio | not_started | — | `sequencer`, `extern/audaspace` |
| IO: FBX/USD/OBJ/PLY/Alembic… | not_started | — | `source/blender/io` |
| Window manager / GHOST / UI | not_started | — | `windowmanager`, `intern/ghost`, editors |
| Python API (`bpy`, `bmesh`, `mathutils`) | not_started | — | strategy in `docs/ARCHITECTURE.md`; CPython itself is reference-only, not a migration target |
| Build system (`build_files`, CMake) | not_started | Cargo workspace + GitHub Actions only | full CMake parity is a later, separately-scoped slice |
| Tests harness parity | not_started | upstream test *values* reused in Rust unit tests | running upstream's C++ test binaries against Rust is not yet wired |

Measured upstream scope: see `inventory.json`
(Blender `main` @ `5087d6f…`: 21,257 files).
Team ownership per directory: see `teams.json` (100 teams).
