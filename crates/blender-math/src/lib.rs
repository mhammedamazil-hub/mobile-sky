//! Native Rust ports of the first verified Blender `BLI` math leaves.
//!
//! Upstream references (Blender `main`, pinned in
//! `migration-registry/inventory.json`):
//!
//! - `source/blender/blenlib/BLI_math_vector_types.hh`,
//!   `source/blender/blenlib/intern/math_vector.cc`,
//!   `source/blender/blenlib/intern/math_vector_inline.cc`
//! - `source/blender/blenlib/intern/math_rotation.cc`
//! - `source/blender/blenlib/intern/math_color.cc`,
//!   `source/blender/blenlib/BLI_math_color_c.hh`
//! - Tests mirror `source/blender/blenlib/tests/BLI_math_vector_test.cc` and
//!   `BLI_math_color_test.cc` expected values where upstream publishes them.
//!
//! License: GPL-2.0-or-later, matching the upstream Blender sources.
//!
//! Scope honesty: this crate is *not* Blender. It is the first dependency-
//! free leaf slice (vectors / quaternions / affine matrices / color
//! conversion). Everything else in Blender is tracked in
//! `migration-registry/feature-parity.md` as not migrated until it has a
//! tested Rust implementation here (or in a sibling crate).

pub mod color;
pub mod matrix;
pub mod quaternion;
pub mod vector;

pub use color::{ColorSpaceYcc, ColorSpaceYuv};
pub use matrix::Mat4;
pub use quaternion::Quat;
pub use vector::{Vec2, Vec3, Vec4};
