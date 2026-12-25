//! 2D/3D/4D `f32` vectors.
//!
//! Rust redesign of Blender's C array APIs (`float v[3]`, `dot_v3v3`,
//! `cross_v3v3v3`, `len_v3`, `normalize_v3_v3`, `interp_v3_v3v3`, ...):
//! owned values instead of raw array pointers, no aliasing hazards.
//! Numerics intentionally track upstream, including the quirks called out
//! in each function.

use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };

    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Upstream `dot_v2v2`.
    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    /// Upstream `len_squared_v2v2(self, other)` is the squared distance;
    /// this is `dot(self, self)`.
    #[inline]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// Safe normalization with upstream `normalize_v2_v2` semantics:
    /// a squared length of at most `1.0e-35` (or NaN) yields [`Vec2::ZERO`].
    #[must_use]
    pub fn normalized(self) -> Self {
        let d = self.length_squared();
        if d > 1.0e-35 {
            let s = 1.0 / d.sqrt();
            Self::new(self.x * s, self.y * s)
        } else {
            Self::ZERO
        }
    }

    /// Upstream `interp_v2_v2v2`: `(1 - t) * a + t * b`, component-wise.
    #[inline]
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let s = 1.0 - t;
        Self::new(s * self.x + t * other.x, s * self.y + t * other.y)
    }

    #[inline]
    pub fn distance_squared(self, other: Self) -> f32 {
        (self - other).length_squared()
    }

    #[inline]
    pub fn distance(self, other: Self) -> f32 {
        self.distance_squared(other).sqrt()
    }

    #[inline]
    pub fn is_zero(self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }

    #[inline]
    pub fn to_array(self) -> [f32; 2] {
        [self.x, self.y]
    }
}

impl From<[f32; 2]> for Vec2 {
    fn from(v: [f32; 2]) -> Self {
        Self::new(v[0], v[1])
    }
}
impl From<Vec2> for [f32; 2] {
    fn from(v: Vec2) -> Self {
        v.to_array()
    }
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const ONE: Self = Self {
        x: 1.0,
        y: 1.0,
        z: 1.0,
    };
    pub const X_AXIS: Self = Self {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Y_AXIS: Self = Self {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    pub const Z_AXIS: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Upstream `dot_v3v3`.
    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    /// Upstream `cross_v3v3v3`.
    #[inline]
    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    /// Upstream `len_squared_v3v3(self, other)` is the squared distance;
    /// this is `dot(self, self)` (upstream computes both the same way).
    #[inline]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    /// Upstream `len_v3`: `sqrt(dot(v, v))`.
    #[inline]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// Safe normalization tracking upstream `normalize_v3_v3` exactly:
    /// if `dot(v, v) > 1.0e-35` scale to unit length, otherwise (tiny or
    /// NaN input) the result is the zero vector. Upstream's comment notes
    /// the threshold guards scaled-down models near cameras; we preserve
    /// it so geometry code ported later behaves identically.
    #[must_use]
    pub fn normalized(self) -> Self {
        let d = self.length_squared();
        if d > 1.0e-35 {
            let s = 1.0 / d.sqrt();
            Self::new(self.x * s, self.y * s, self.z * s)
        } else {
            Self::ZERO
        }
    }

    /// In-place version of [`Vec3::normalized`], returning the original
    /// length (0.0 for the degenerate case). Mirrors upstream
    /// `normalize_v3`, which returns `normalize_v3_v3(n, n)`.
    pub fn normalize_in_place(&mut self) -> f32 {
        let d = self.length_squared();
        if d > 1.0e-35 {
            let len = d.sqrt();
            let s = 1.0 / len;
            self.x *= s;
            self.y *= s;
            self.z *= s;
            len
        } else {
            *self = Self::ZERO;
            0.0
        }
    }

    /// Upstream `interp_v3_v3v3`: `(1 - t) * a + t * b`, component-wise.
    #[inline]
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let s = 1.0 - t;
        Self::new(
            s * self.x + t * other.x,
            s * self.y + t * other.y,
            s * self.z + t * other.z,
        )
    }

    #[inline]
    pub fn distance_squared(self, other: Self) -> f32 {
        (self - other).length_squared()
    }

    /// Upstream `len_v3v3`.
    #[inline]
    pub fn distance(self, other: Self) -> f32 {
        self.distance_squared(other).sqrt()
    }

    /// Angle between vectors, following upstream `angle_v3v3`:
    /// both inputs are normalized first (degenerate inputs normalize to
    /// the zero vector, giving a dot of 0 and therefore [`std::f32::consts::FRAC_PI_2`]).
    #[must_use]
    pub fn angle_between(self, other: Self) -> f32 {
        let d = self.normalized().dot(other.normalized()).clamp(-1.0, 1.0);
        d.acos()
    }

    #[inline]
    pub fn is_zero(self) -> bool {
        self.x == 0.0 && self.y == 0.0 && self.z == 0.0
    }

    /// Upstream `is_zero_v3`-style component test used by `normalized`
    /// callers is the squared-length threshold; this is an exact-zero test.
    #[inline]
    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    #[inline]
    pub fn xy(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }
}

impl From<[f32; 3]> for Vec3 {
    fn from(v: [f32; 3]) -> Self {
        Self::new(v[0], v[1], v[2])
    }
}
impl From<Vec3> for [f32; 3] {
    fn from(v: Vec3) -> Self {
        v.to_array()
    }
}

impl Vec4 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };
    pub const ONE: Self = Self {
        x: 1.0,
        y: 1.0,
        z: 1.0,
        w: 1.0,
    };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }

    /// Upstream `dot_v4v4`.
    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z + self.w * other.w
    }

    #[inline]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// Same `1.0e-35` threshold policy as [`Vec3::normalized`].
    #[must_use]
    pub fn normalized(self) -> Self {
        let d = self.length_squared();
        if d > 1.0e-35 {
            let s = 1.0 / d.sqrt();
            Self::new(self.x * s, self.y * s, self.z * s, self.w * s)
        } else {
            Self::ZERO
        }
    }

    /// Upstream `interp_v4_v4v4`.
    #[inline]
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let s = 1.0 - t;
        Self::new(
            s * self.x + t * other.x,
            s * self.y + t * other.y,
            s * self.z + t * other.z,
            s * self.w + t * other.w,
        )
    }

    #[inline]
    pub fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }

    #[inline]
    pub fn xyz(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }
}

impl From<[f32; 4]> for Vec4 {
    fn from(v: [f32; 4]) -> Self {
        Self::new(v[0], v[1], v[2], v[3])
    }
}
impl From<Vec4> for [f32; 4] {
    fn from(v: Vec4) -> Self {
        v.to_array()
    }
}

macro_rules! impl_ops {
    ($name:ident, $($f:ident),+ $(,)?) => {
        impl Add for $name {
            type Output = Self;
            #[inline]
            fn add(self, rhs: Self) -> Self {
                Self::new($(self.$f + rhs.$f),+)
            }
        }
        impl Sub for $name {
            type Output = Self;
            #[inline]
            fn sub(self, rhs: Self) -> Self {
                Self::new($(self.$f - rhs.$f),+)
            }
        }
        impl Neg for $name {
            type Output = Self;
            #[inline]
            fn neg(self) -> Self {
                Self::new($(-self.$f),+)
            }
        }
        impl Mul<f32> for $name {
            type Output = Self;
            #[inline]
            fn mul(self, rhs: f32) -> Self {
                Self::new($(self.$f * rhs),+)
            }
        }
    };
}

impl_ops!(Vec2, x, y);
impl_ops!(Vec3, x, y, z);
impl_ops!(Vec4, x, y, z, w);

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn near(a: f32, b: f32, tol: f32) {
        assert!((a - b).abs() <= tol, "{a} vs {b} (tol {tol})");
    }

    #[test]
    fn dot_matches_upstream_formula() {
        // dot_v3v3: a0*b0 + a1*b1 + a2*b2
        near(
            Vec3::new(1.0, 2.0, 3.0).dot(Vec3::new(4.0, 5.0, 6.0)),
            32.0,
            1e-6,
        );
        near(Vec2::new(1.0, 2.0).dot(Vec2::new(3.0, 4.0)), 11.0, 1e-6);
        near(
            Vec4::new(1.0, 2.0, 3.0, 4.0).dot(Vec4::new(5.0, 6.0, 7.0, 8.0)),
            70.0,
            1e-6,
        );
    }

    #[test]
    fn cross_matches_upstream_formula() {
        assert_eq!(
            Vec3::X_AXIS.cross(Vec3::Y_AXIS),
            Vec3::Z_AXIS,
            "cross_v3v3v3(x, y) == z"
        );
        assert_eq!(Vec3::Y_AXIS.cross(Vec3::X_AXIS), -Vec3::Z_AXIS);
        let c = Vec3::new(1.0, 2.0, 3.0).cross(Vec3::new(4.0, 5.0, 6.0));
        assert_eq!(c, Vec3::new(-3.0, 6.0, -3.0));
    }

    #[test]
    fn length_and_distance() {
        near(Vec3::new(3.0, 4.0, 0.0).length(), 5.0, 1e-6);
        near(Vec2::new(3.0, 4.0).length(), 5.0, 1e-6);
        near(Vec3::ZERO.distance(Vec3::new(1.0, 2.0, 2.0)), 3.0, 1e-6);
        near(
            Vec3::ZERO.distance_squared(Vec3::new(1.0, 2.0, 2.0)),
            9.0,
            1e-6,
        );
    }

    #[test]
    fn normalize_scales_and_preserves_degenerate_policy() {
        let n = Vec3::new(3.0, 4.0, 0.0).normalized();
        near(n.length(), 1.0, 1e-6);
        near(n.x, 0.6, 1e-6);
        near(n.y, 0.8, 1e-6);

        // Upstream normalize_v3_v3: squared length <= 1e-35 -> zero vector.
        assert_eq!(Vec3::ZERO.normalized(), Vec3::ZERO);
        assert_eq!(Vec3::new(1.0e-18, 0.0, 0.0).normalized(), Vec3::ZERO);
        // NaN input also collapses to zero (upstream documents this case).
        assert_eq!(Vec3::new(f32::NAN, 0.0, 0.0).normalized(), Vec3::ZERO);

        let mut v = Vec3::new(0.0, 3.0, 4.0);
        let len = v.normalize_in_place();
        near(len, 5.0, 1e-6);
        near(v.length(), 1.0, 1e-6);
        let mut zero = Vec3::ZERO;
        assert_eq!(zero.normalize_in_place(), 0.0);
        assert_eq!(zero, Vec3::ZERO);
    }

    #[test]
    fn lerp_matches_interp_formula() {
        // interp_v3_v3v3: r = (1-t)*a + t*b
        assert_eq!(Vec3::ZERO.lerp(Vec3::ONE, 0.0), Vec3::ZERO);
        assert_eq!(Vec3::ZERO.lerp(Vec3::ONE, 1.0), Vec3::ONE);
        assert_eq!(
            Vec3::ZERO.lerp(Vec3::new(2.0, 4.0, 6.0), 0.5),
            Vec3::new(1.0, 2.0, 3.0)
        );
        // Extrapolation is not clamped upstream either.
        assert_eq!(Vec3::ZERO.lerp(Vec3::ONE, 2.0), Vec3::new(2.0, 2.0, 2.0));
    }

    #[test]
    fn angle_between_follows_angle_v3v3() {
        near(Vec3::X_AXIS.angle_between(Vec3::Y_AXIS), FRAC_PI_2, 1e-6);
        near(Vec3::X_AXIS.angle_between(Vec3::X_AXIS), 0.0, 1e-6);
        near(
            Vec3::X_AXIS.angle_between(Vec3::new(2.0, 0.0, 0.0)),
            0.0,
            1e-6,
        );
        near(
            Vec3::X_AXIS.angle_between(-Vec3::X_AXIS),
            std::f32::consts::PI,
            1e-6,
        );
        // Degenerate input normalizes to zero -> dot 0 -> pi/2 (documented).
        near(Vec3::ZERO.angle_between(Vec3::X_AXIS), FRAC_PI_2, 1e-6);
    }
}
