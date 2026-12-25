//! Quaternions in Blender layout `(w, x, y, z)`.
//!
//! Upstream references: `BLI_math_quaternion_types.hh`,
//! `BLI_math_rotation.cc` (`axis_angle_to_quat`, `mul_qt_qt`,
//! `mul_qt_v3`, `normalize_qt`). Multiplication is the Hamilton product;
//! `a * b` means "apply `b` first, then `a`" when rotating a vector,
//! matching upstream `mul_qt_v3` semantics (`q * v * q^-1`).

use crate::vector::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quat {
    pub w: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Quat {
    pub const IDENTITY: Self = Self {
        w: 1.0,
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    #[inline]
    pub const fn new(w: f32, x: f32, y: f32, z: f32) -> Self {
        Self { w, x, y, z }
    }

    /// Upstream `axis_angle_to_quat`: `(cos(a/2), axis * sin(a/2))` with
    /// the axis normalized upstream-style (`normalize_v3_v3`, threshold
    /// `1.0e-35`). A degenerate axis yields identity here (upstream
    /// callers pass unit axes; we choose a safe, documented fallback
    /// instead of upstream's unchecked divide).
    #[must_use]
    pub fn from_axis_angle(axis: Vec3, angle_rad: f32) -> Self {
        let n = axis.normalized();
        if n.is_zero() {
            return Self::IDENTITY;
        }
        let half = angle_rad * 0.5;
        let (s, c) = half.sin_cos();
        Self::new(c, n.x * s, n.y * s, n.z * s)
    }

    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.w * other.w + self.x * other.x + self.y * other.y + self.z * other.z
    }

    #[inline]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// Conjugate; for a unit quaternion this is the inverse rotation.
    #[inline]
    #[must_use]
    pub fn conjugate(self) -> Self {
        Self::new(self.w, -self.x, -self.y, -self.z)
    }

    /// Normalize; zero/NaN length collapses to identity (documented
    /// safe fallback, upstream `normalize_qt` divides unchecked).
    #[must_use]
    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > 0.0 && len.is_finite() {
            let s = 1.0 / len;
            Self::new(self.w * s, self.x * s, self.y * s, self.z * s)
        } else {
            Self::IDENTITY
        }
    }

    // Hamilton product lives on the `Mul` trait impl below.

    /// Rotate `v` by this quaternion (assumed unit; non-unit input is
    /// normalized internally so results stay predictable).
    /// Mirrors upstream `mul_qt_v3`.
    #[must_use]
    pub fn rotate_vector(self, v: Vec3) -> Vec3 {
        let q = self.normalized();
        // v' = v + 2 * cross(q.xyz, cross(q.xyz, v) + q.w * v)
        let qv = Vec3::new(q.x, q.y, q.z);
        let inner = qv.cross(v) + v * q.w;
        v + qv.cross(inner) * 2.0
    }

    #[inline]
    pub fn to_array(self) -> [f32; 4] {
        [self.w, self.x, self.y, self.z]
    }
}

impl std::ops::Mul for Quat {
    type Output = Self;

    /// Hamilton product (upstream `mul_qt_qt`): `a * b` rotates by `b`
    /// first, then `a`.
    fn mul(self, other: Self) -> Self {
        Self::new(
            self.w * other.w - self.x * other.x - self.y * other.y - self.z * other.z,
            self.w * other.x + self.x * other.w + self.y * other.z - self.z * other.y,
            self.w * other.y - self.x * other.z + self.y * other.w + self.z * other.x,
            self.w * other.z + self.x * other.y - self.y * other.x + self.z * other.w,
        )
    }
}

impl From<[f32; 4]> for Quat {
    fn from(v: [f32; 4]) -> Self {
        Self::new(v[0], v[1], v[2], v[3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn near_vec(a: Vec3, b: Vec3, tol: f32) {
        assert!((a - b).length() <= tol, "{a:?} vs {b:?} (tol {tol})");
    }

    #[test]
    fn axis_angle_rotates_about_z() {
        // 90 degrees about Z maps X to Y.
        let q = Quat::from_axis_angle(Vec3::Z_AXIS, FRAC_PI_2);
        near_vec(q.rotate_vector(Vec3::X_AXIS), Vec3::Y_AXIS, 1e-6);
        near_vec(q.rotate_vector(Vec3::Y_AXIS), -Vec3::X_AXIS, 1e-6);
        near_vec(q.rotate_vector(Vec3::Z_AXIS), Vec3::Z_AXIS, 1e-6);
    }

    #[test]
    fn axis_is_normalized_and_degenerate_axis_is_identity() {
        let q = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 5.0), PI);
        near_vec(q.rotate_vector(Vec3::X_AXIS), -Vec3::X_AXIS, 1e-6);
        assert_eq!(
            Quat::from_axis_angle(Vec3::ZERO, PI),
            Quat::IDENTITY,
            "documented safe fallback"
        );
    }

    #[test]
    fn multiplication_applies_right_operand_first() {
        let z90 = Quat::from_axis_angle(Vec3::Z_AXIS, FRAC_PI_2);
        let x90 = Quat::from_axis_angle(Vec3::X_AXIS, FRAC_PI_2);
        let combined = z90 * x90;
        let expect = z90.rotate_vector(x90.rotate_vector(Vec3::Y_AXIS));
        near_vec(combined.rotate_vector(Vec3::Y_AXIS), expect, 1e-6);
    }

    #[test]
    fn conjugate_undoes_rotation_and_normalized_is_unit() {
        let q = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0), 1.1);
        let v = Vec3::new(0.3, -0.7, 2.0);
        near_vec(q.conjugate().rotate_vector(q.rotate_vector(v)), v, 1e-5);
        assert!((q.normalized().length() - 1.0).abs() <= 1e-6);
        assert_eq!(Quat::new(0.0, 0.0, 0.0, 0.0).normalized(), Quat::IDENTITY);
    }
}
