//! 4x4 matrices in Blender layout.
//!
//! Blender stores `float m[4][4]` row-major and multiplies *row vectors*
//! on the left: `p' = p * M`. Translation therefore lives in row 3
//! (`m[3][0..3]`), which is the single most common porting mistake —
//! this module keeps Blender's convention and says so everywhere.
//!
//! Scope: affine transforms only in this first slice. Perspective
//! divide (upstream `mul_m4_v3` handles `w`) is **not** implemented yet
//! and is tracked in the migration registry; [`Mat4::transform_point`]
//! documents its precondition instead of silently pretending.

use crate::vector::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    /// Row-major `[row][col]`, upstream `float mat[4][4]` layout.
    pub m: [[f32; 4]; 4],
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    #[inline]
    pub const fn from_rows(m: [[f32; 4]; 4]) -> Self {
        Self { m }
    }

    pub fn zero() -> Self {
        Self { m: [[0.0; 4]; 4] }
    }

    /// Translation matrix: identity with `translation` in row 3,
    /// matching upstream `unit_m4` + `copy_v3_v3(mat[3], loc)` idiom.
    #[must_use]
    pub fn from_translation(translation: Vec3) -> Self {
        let mut mat = Self::IDENTITY;
        mat.m[3][0] = translation.x;
        mat.m[3][1] = translation.y;
        mat.m[3][2] = translation.z;
        mat
    }

    /// Scale matrix (diagonal in rows/cols 0..3).
    #[must_use]
    pub fn from_scale(scale: Vec3) -> Self {
        let mut mat = Self::IDENTITY;
        mat.m[0][0] = scale.x;
        mat.m[1][1] = scale.y;
        mat.m[2][2] = scale.z;
        mat
    }

    // Matrix product lives on the `Mul` trait impl below (row-vector
    // order: `p * (A * B) == (p * A) * B`).

    /// Transform a point, affine case only (fourth column treated as
    /// `0,0,0,1`; perspective divide is tracked-not-implemented, see
    /// module docs). Precondition: callers supplying matrices with a
    /// non-trivial fourth column get the affine part only.
    ///
    /// Formula (upstream `mul_m4_v3` affine part):
    /// `r[c] = v.x*m[0][c] + v.y*m[1][c] + v.z*m[2][c] + m[3][c]`.
    #[must_use]
    pub fn transform_point(self, v: Vec3) -> Vec3 {
        Vec3::new(
            v.x * self.m[0][0] + v.y * self.m[1][0] + v.z * self.m[2][0] + self.m[3][0],
            v.x * self.m[0][1] + v.y * self.m[1][1] + v.z * self.m[2][1] + self.m[3][1],
            v.x * self.m[0][2] + v.y * self.m[1][2] + v.z * self.m[2][2] + self.m[3][2],
        )
    }

    /// Transform a direction vector: like [`Mat4::transform_point`]
    /// but without row-3 translation (upstream `mul_m4_v3` on a
    /// direction is obtained by zeroing `w`/translation upstream;
    /// here it is explicit).
    #[must_use]
    pub fn transform_direction(self, v: Vec3) -> Vec3 {
        Vec3::new(
            v.x * self.m[0][0] + v.y * self.m[1][0] + v.z * self.m[2][0],
            v.x * self.m[0][1] + v.y * self.m[1][1] + v.z * self.m[2][1],
            v.x * self.m[0][2] + v.y * self.m[1][2] + v.z * self.m[2][2],
        )
    }

    #[inline]
    pub fn translation(self) -> Vec3 {
        Vec3::new(self.m[3][0], self.m[3][1], self.m[3][2])
    }

    #[inline]
    pub fn to_rows(self) -> [[f32; 4]; 4] {
        self.m
    }
}

impl std::ops::Mul for Mat4 {
    type Output = Self;

    /// Standard matrix product. With Blender row vectors, `(self * other)`
    /// transforms a point by `self` first, then by `other`.
    fn mul(self, other: Self) -> Self {
        let mut result = Self::zero();
        for (i, row) in result.m.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                let mut sum = 0.0f32;
                for k in 0..4 {
                    sum += self.m[i][k] * other.m[k][j];
                }
                *cell = sum;
            }
        }
        result
    }
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_leaves_points_unchanged() {
        let p = Vec3::new(1.0, -2.0, 3.5);
        assert_eq!(Mat4::IDENTITY.transform_point(p), p);
        assert_eq!(Mat4::IDENTITY.transform_direction(p), p);
    }

    #[test]
    fn translation_lives_in_row_three() {
        let m = Mat4::from_translation(Vec3::new(10.0, 20.0, 30.0));
        assert_eq!(m.m[3], [10.0, 20.0, 30.0, 1.0]);
        assert_eq!(
            m.transform_point(Vec3::new(1.0, 2.0, 3.0)),
            Vec3::new(11.0, 22.0, 33.0)
        );
        // Directions ignore translation, points do not.
        assert_eq!(
            m.transform_direction(Vec3::new(1.0, 2.0, 3.0)),
            Vec3::new(1.0, 2.0, 3.0)
        );
        assert_eq!(m.translation(), Vec3::new(10.0, 20.0, 30.0));
    }

    #[test]
    fn multiplication_applies_left_operand_first_for_row_vectors() {
        let translate = Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
        let scale = Mat4::from_scale(Vec3::new(2.0, 2.0, 2.0));
        let p = Vec3::new(1.0, 1.0, 1.0);
        // p * translate = (2,1,1); then scale -> (4,2,2)
        assert_eq!(
            (translate * scale).transform_point(p),
            Vec3::new(4.0, 2.0, 2.0)
        );
        // Reverse order differs, proving order is honored, not accidental.
        assert_eq!(
            (scale * translate).transform_point(p),
            Vec3::new(3.0, 2.0, 2.0)
        );
    }

    #[test]
    fn scale_scales_points() {
        let m = Mat4::from_scale(Vec3::new(2.0, 3.0, 4.0));
        assert_eq!(
            m.transform_point(Vec3::new(1.0, 1.0, 1.0)),
            Vec3::new(2.0, 3.0, 4.0)
        );
    }
}
