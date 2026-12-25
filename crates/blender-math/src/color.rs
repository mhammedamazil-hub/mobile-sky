//! Color conversions ported from
//! `source/blender/blenlib/intern/math_color.cc` (constants and formulas
//! tracked 1:1; C out-parameters become Rust return tuples).
//!
//! Upstream test expectations are taken from
//! `source/blender/blenlib/tests/BLI_math_color_test.cc`.

/// Upstream `BLI_YUV_ITU_BT601` / `BLI_YUV_ITU_BT709`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpaceYuv {
    Bt601,
    Bt709,
}

/// Upstream `BLI_YCC_ITU_BT601`, `BLI_YCC_ITU_BT709`, `BLI_YCC_JFIF_0_255`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpaceYcc {
    Bt601,
    Bt709,
    Jfif0To255,
}

fn clamp01(c: f32) -> f32 {
    c.clamp(0.0, 1.0)
}

/// Upstream `hsv_to_rgb`.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let nr = (h * 6.0 - 3.0).abs() - 1.0;
    let ng = 2.0 - (h * 6.0 - 2.0).abs();
    let nb = 2.0 - (h * 6.0 - 4.0).abs();
    let nr = clamp01(nr);
    let ng = clamp01(ng);
    let nb = clamp01(nb);
    (
        ((nr - 1.0) * s + 1.0) * v,
        ((ng - 1.0) * s + 1.0) * v,
        ((nb - 1.0) * s + 1.0) * v,
    )
}

/// Upstream `hsl_to_rgb`.
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let nr = clamp01((h * 6.0 - 3.0).abs() - 1.0);
    let ng = clamp01(2.0 - (h * 6.0 - 2.0).abs());
    let nb = clamp01(2.0 - (h * 6.0 - 4.0).abs());
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    (
        (nr - 0.5) * chroma + l,
        (ng - 0.5) * chroma + l,
        (nb - 0.5) * chroma + l,
    )
}

/// Upstream `rgb_to_yuv`. Unknown upstream enum values hit an assert and
/// fall into the BT709 branch; the Rust enum makes that case unrepresentable.
pub fn rgb_to_yuv(r: f32, g: f32, b: f32, colorspace: ColorSpaceYuv) -> (f32, f32, f32) {
    match colorspace {
        ColorSpaceYuv::Bt601 => (
            0.299 * r + 0.587 * g + 0.114 * b,
            -0.147 * r - 0.289 * g + 0.436 * b,
            0.615 * r - 0.515 * g - 0.100 * b,
        ),
        ColorSpaceYuv::Bt709 => (
            0.2126 * r + 0.7152 * g + 0.0722 * b,
            -0.09991 * r - 0.33609 * g + 0.436 * b,
            0.615 * r - 0.55861 * g - 0.05639 * b,
        ),
    }
}

/// Upstream `yuv_to_rgb`.
pub fn yuv_to_rgb(y: f32, u: f32, v: f32, colorspace: ColorSpaceYuv) -> (f32, f32, f32) {
    match colorspace {
        ColorSpaceYuv::Bt601 => (y + 1.140 * v, y - 0.394 * u - 0.581 * v, y + 2.032 * u),
        ColorSpaceYuv::Bt709 => (
            y + 1.28033 * v,
            y - 0.21482 * u - 0.38059 * v,
            y + 2.12798 * u,
        ),
    }
}

/// Upstream `rgb_to_ycc`. Inputs are gamma-corrected 0..1 RGB; outputs are
/// studio-range (16-235 / 16-240) except JFIF (0-255).
pub fn rgb_to_ycc(r: f32, g: f32, b: f32, colorspace: ColorSpaceYcc) -> (f32, f32, f32) {
    let (sr, sg, sb) = (255.0 * r, 255.0 * g, 255.0 * b);
    match colorspace {
        ColorSpaceYcc::Bt601 => (
            0.257 * sr + 0.504 * sg + 0.098 * sb + 16.0,
            -0.148 * sr - 0.291 * sg + 0.439 * sb + 128.0,
            0.439 * sr - 0.368 * sg - 0.071 * sb + 128.0,
        ),
        ColorSpaceYcc::Bt709 => (
            0.183 * sr + 0.614 * sg + 0.062 * sb + 16.0,
            -0.101 * sr - 0.338 * sg + 0.439 * sb + 128.0,
            0.439 * sr - 0.399 * sg - 0.040 * sb + 128.0,
        ),
        ColorSpaceYcc::Jfif0To255 => (
            0.299 * sr + 0.587 * sg + 0.114 * sb,
            -0.16874 * sr - 0.33126 * sg + 0.5 * sb + 128.0,
            0.5 * sr - 0.41869 * sg - 0.08131 * sb + 128.0,
        ),
    }
}

/// Upstream `ycc_to_rgb`: RGB outputs are in range 0..1.
pub fn ycc_to_rgb(y: f32, cb: f32, cr: f32, colorspace: ColorSpaceYcc) -> (f32, f32, f32) {
    let (r, g, b) = match colorspace {
        ColorSpaceYcc::Bt601 => (
            1.164 * (y - 16.0) + 1.596 * (cr - 128.0),
            1.164 * (y - 16.0) - 0.813 * (cr - 128.0) - 0.392 * (cb - 128.0),
            1.164 * (y - 16.0) + 2.017 * (cb - 128.0),
        ),
        ColorSpaceYcc::Bt709 => (
            1.164 * (y - 16.0) + 1.793 * (cr - 128.0),
            1.164 * (y - 16.0) - 0.534 * (cr - 128.0) - 0.213 * (cb - 128.0),
            1.164 * (y - 16.0) + 2.115 * (cb - 128.0),
        ),
        ColorSpaceYcc::Jfif0To255 => (
            y + 1.402 * cr - 179.456,
            y - 0.34414 * cb - 0.71414 * cr + 135.45984,
            y + 1.772 * cb - 226.816,
        ),
    };
    (r / 255.0, g / 255.0, b / 255.0)
}

/// Upstream `rgb_to_hsv` (swap-based branchless formulation, kept 1:1).
pub fn rgb_to_hsv(r_in: f32, g_in: f32, b_in: f32) -> (f32, f32, f32) {
    let (mut r, mut g, mut b) = (r_in, g_in, b_in);
    let mut k: f32 = 0.0;
    if g < b {
        std::mem::swap(&mut g, &mut b);
        k = -1.0;
    }
    let mut min_gb = b;
    if r < g {
        std::mem::swap(&mut r, &mut g);
        k = -2.0 / 6.0 - k;
        min_gb = g.min(b);
    }
    let chroma = r - min_gb;
    let h = (k + (g - b) / (6.0 * chroma + 1.0e-20)).abs();
    let s = chroma / (r + 1.0e-20);
    let v = r;
    (h, s, v)
}

/// Upstream `rgb_to_hsl`.
pub fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let cmax = r.max(g).max(b);
    let cmin = r.min(g).min(b);
    let l = 1.0f32.min((cmax + cmin) / 2.0);
    let (mut h, mut s) = (0.0f32, 0.0f32);
    if cmax != cmin {
        let d = cmax - cmin;
        s = if l > 0.5 {
            d / (2.0 - cmax - cmin)
        } else {
            d / (cmax + cmin)
        };
        h = if cmax == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if cmax == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
    }
    h /= 6.0;
    (h, s, l)
}

/// Upstream `rgb_to_hsv_compat`: like [`rgb_to_hsv`] but preserves the
/// caller's previous hue/saturation where upstream considers them
/// undefined (near-zero value/saturation), and keeps hue on the same
/// side of the 0/1 wrap.
pub fn rgb_to_hsv_compat(r: f32, g: f32, b: f32, orig_h: f32, orig_s: f32) -> (f32, f32, f32) {
    let (mut h, mut s, v) = rgb_to_hsv(r, g, b);
    let threshold = 1.0e-5f32;
    if v <= threshold {
        h = orig_h;
        s = orig_s;
    } else if s <= threshold {
        h = orig_h;
    }
    if h.abs() <= threshold && (orig_h - 1.0).abs() <= threshold {
        h = 1.0;
    } else if (h - 1.0).abs() <= threshold && orig_h.abs() <= threshold {
        h = 0.0;
    }
    (h, s, v)
}

/// Upstream `rgb_to_hsl_compat`; see [`rgb_to_hsv_compat`].
pub fn rgb_to_hsl_compat(r: f32, g: f32, b: f32, orig_h: f32, orig_s: f32) -> (f32, f32, f32) {
    let (mut h, mut s, l) = rgb_to_hsl(r, g, b);
    let threshold = 1.0e-5f32;
    if l <= threshold {
        h = orig_h;
        s = orig_s;
    } else if s <= threshold {
        h = orig_h;
    }
    if h.abs() <= threshold && (orig_h - 1.0).abs() <= threshold {
        h = 1.0;
    } else if (h - 1.0).abs() <= threshold && orig_h.abs() <= threshold {
        h = 0.0;
    }
    (h, s, l)
}

/// Upstream `srgb_to_linearrgb` (scalar path; upstream also has SIMD
/// approximations for uchar buffers which are *not* ported here yet).
pub fn srgb_to_linear(c: f32) -> f32 {
    if c < 0.04045 {
        if c < 0.0 {
            0.0
        } else {
            c * (1.0 / 12.92)
        }
    } else {
        ((c + 0.055) * (1.0 / 1.055)).powf(2.4)
    }
}

/// Upstream `linearrgb_to_srgb` (scalar path).
pub fn linear_to_srgb(c: f32) -> f32 {
    if c < 0.0031308 {
        if c < 0.0 {
            0.0
        } else {
            c * 12.92
        }
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Upstream `srgb_to_linearrgb_v3_v3`, component-wise.
pub fn srgb_to_linear_v3(c: [f32; 3]) -> [f32; 3] {
    [
        srgb_to_linear(c[0]),
        srgb_to_linear(c[1]),
        srgb_to_linear(c[2]),
    ]
}

/// Upstream `linearrgb_to_srgb_v3_v3`, component-wise.
pub fn linear_to_srgb_v3(c: [f32; 3]) -> [f32; 3] {
    [
        linear_to_srgb(c[0]),
        linear_to_srgb(c[1]),
        linear_to_srgb(c[2]),
    ]
}

/// Upstream `rgb_to_cpack`: `(r) + (g*256) + (b*256*256)` with each channel
/// `min(floor(255 * max(channel, 0)), 255)`.
pub fn rgb_to_cpack(r: f32, g: f32, b: f32) -> u32 {
    fn chan(c: f32) -> u32 {
        let v = (255.0 * c.max(0.0)).floor();
        // Upstream casts to uint then mins with 255; for huge/NaN inputs C
        // behavior is UB-adjacent, Rust saturates. Documented deviation.
        (v as u32).min(255)
    }
    chan(r) + chan(g) * 256 + chan(b) * 256 * 256
}

/// Upstream `hsv_to_cpack`: `hsv_to_rgb` then truncating `uint(channel * 255)`
/// (no clamp in upstream; Rust float->int casts saturate instead).
pub fn hsv_to_cpack(h: f32, s: f32, v: f32) -> u32 {
    let (rf, gf, bf) = hsv_to_rgb(h, s, v);
    let r = (rf * 255.0) as u32;
    let g = (gf * 255.0) as u32;
    let b = (bf * 255.0) as u32;
    r + g * 256 + b * 256 * 256
}

/// Upstream `cpack_to_rgb`.
pub fn cpack_to_rgb(col: u32) -> (f32, f32, f32) {
    let scale = 1.0 / 255.0;
    (
        (col & 0xFF) as f32 * scale,
        ((col >> 8) & 0xFF) as f32 * scale,
        ((col >> 16) & 0xFF) as f32 * scale,
    )
}

/// Parse a hex color like upstream `hex_to_rgba`.
///
/// Accepted forms (after an optional leading `#`): `RRGGBBAA`, `RRGBBA`
/// (alpha digit expanded `a << 4`), `RRGGBB`, `RGBAA` (short RGB expanded,
/// long alpha), `RGBA`, `RGB`, `AB` (gray: all channels = `AB`),
/// `A` (gray: `AA` repeated). Returns `(r, g, b, alpha)` where `alpha` is
/// `Some(..)` only when the input carried an alpha channel — mirroring
/// upstream leaving `*r_a` untouched when no alpha was parsed.
/// Returns `None` on invalid length or non-hex digits.
///
/// Deviation (recorded for review): upstream uses `sscanf("%x")`, which
/// also accepts signs/`0x` prefixes per component. This Rust version
/// accepts hex digits only, which is stricter.
pub fn hex_to_rgba(hexcol: &str) -> Option<(f32, f32, f32, Option<f32>)> {
    let s = hexcol.strip_prefix('#').unwrap_or(hexcol);
    let bytes = s.as_bytes();
    let nib = |i: usize| -> Option<u32> { (bytes[i] as char).to_digit(16) };
    let pair = |i: usize| -> Option<u32> { Some(nib(i)? * 16 + nib(i + 1)?) };
    let (r, g, b, a): (u32, u32, u32, Option<u32>) = match bytes.len() {
        8 => (pair(0)?, pair(2)?, pair(4)?, Some(pair(6)?)),
        7 => (pair(0)?, pair(2)?, pair(4)?, Some(nib(6)? << 4)),
        6 => (pair(0)?, pair(2)?, pair(4)?, None),
        5 => {
            let (r, g, b) = (nib(0)?, nib(1)?, nib(2)?);
            ((r << 4) | r, (g << 4) | g, (b << 4) | b, Some(pair(3)?))
        }
        4 => {
            let (r, g, b, a) = (nib(0)?, nib(1)?, nib(2)?, nib(3)?);
            ((r << 4) | r, (g << 4) | g, (b << 4) | b, Some((a << 4) | a))
        }
        3 => {
            let (r, g, b) = (nib(0)?, nib(1)?, nib(2)?);
            ((r << 4) | r, (g << 4) | g, (b << 4) | b, None)
        }
        2 => {
            let v = pair(0)?;
            (v, v, v, None)
        }
        1 => {
            let v = nib(0)?;
            let v = (v << 4) | v;
            (v, v, v, None)
        }
        _ => return None,
    };
    let scale = 1.0 / 255.0;
    Some((
        clamp01(r as f32 * scale),
        clamp01(g as f32 * scale),
        clamp01(b as f32 * scale),
        a.map(|a| clamp01(a as f32 * scale)),
    ))
}

/// Upstream `hex_to_rgb`: [`hex_to_rgba`] dropping alpha.
pub fn hex_to_rgb(hexcol: &str) -> Option<(f32, f32, f32)> {
    hex_to_rgba(hexcol).map(|(r, g, b, _a)| (r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near3(a: (f32, f32, f32), b: (f32, f32, f32), tol: f32) {
        for (x, y) in [(a.0, b.0), (a.1, b.1), (a.2, b.2)] {
            assert!((x - y).abs() <= tol, "{x} vs {y} (tol {tol})");
        }
    }

    // --- Expectations mirrored from upstream BLI_math_color_test.cc ---

    #[test]
    fn hsv_roundtrip_upstream_values() {
        let orig = (0.1f32, 0.2, 0.3);
        let hsv = rgb_to_hsv(orig.0, orig.1, orig.2);
        near3(hsv_to_rgb(hsv.0, hsv.1, hsv.2), orig, 1e-5);
    }

    #[test]
    fn hsl_roundtrip_upstream_values() {
        let orig = (0.1f32, 0.2, 0.3);
        let hsl = rgb_to_hsl(orig.0, orig.1, orig.2);
        near3(hsl_to_rgb(hsl.0, hsl.1, hsl.2), orig, 1e-5);
    }

    #[test]
    fn yuv_roundtrip_bt709_upstream_values() {
        let orig = (0.1f32, 0.2, 0.3);
        let yuv = rgb_to_yuv(orig.0, orig.1, orig.2, ColorSpaceYuv::Bt709);
        near3(
            yuv_to_rgb(yuv.0, yuv.1, yuv.2, ColorSpaceYuv::Bt709),
            orig,
            1e-4,
        );
    }

    #[test]
    fn ycc_roundtrip_all_spaces_upstream_values() {
        let orig = (0.1f32, 0.2, 0.3);
        for cs in [
            ColorSpaceYcc::Bt601,
            ColorSpaceYcc::Bt709,
            ColorSpaceYcc::Jfif0To255,
        ] {
            let ycc = rgb_to_ycc(orig.0, orig.1, orig.2, cs);
            near3(ycc_to_rgb(ycc.0, ycc.1, ycc.2, cs), orig, 1e-3);
        }
    }

    #[test]
    fn linear_to_srgb_upstream_values() {
        // TEST(math_color, LinearRGBTosRGBNearZero)
        assert!((linear_to_srgb(0.002) - 0.02584).abs() <= 1e-5);
        // TEST(math_color, LinearRGBTosRGB)
        assert!((linear_to_srgb(0.75) - 0.880824).abs() <= 1e-5);
    }

    #[test]
    fn srgb_roundtrip_upstream_values() {
        for i in 0..50 {
            let orig = i as f32 / 50.0;
            let back = srgb_to_linear(linear_to_srgb(orig));
            assert!((orig - back).abs() <= 1e-5, "{orig} vs {back}");
        }
    }

    #[test]
    fn linear_to_srgb_v3_upstream_values() {
        // TEST(math_color, linearrgb_to_srgb_v3_v3); tolerances relaxed
        // from upstream's per-libm values to stay portable across libms.
        let out = linear_to_srgb_v3([0.0023, 0.0024, 0.0025]);
        for (x, y) in out.iter().zip([0.029716f32, 0.031008, 0.032300]) {
            assert!((x - y).abs() <= 1e-6, "{x} vs {y}");
        }
        // Values > 1: upstream's v3 path uses SIMD-approximate pow, so its
        // published expectations differ from exact scalar powf by ~4e-5 at
        // 1.5 (1.1942182 upstream vs 1.1941764 here). This port implements
        // the exact scalar formula (same as upstream's scalar
        // linearrgb_to_srgb), so tolerance here is 5e-4 (SIMD approx error
        // grows with magnitude; exact powf is the reference), not
        // upstream's 1.3e-7. Tracked as SIMD-parity debt in the registry.
        let out = linear_to_srgb_v3([1.5, 2.8, 5.6]);
        for (x, y) in out.iter().zip([1.1942182f32, 1.5654286, 2.1076257]) {
            assert!((x - y).abs() <= 5e-4, "{x} vs {y}");
        }
    }

    // Constants below are quoted verbatim from upstream
    // BLI_math_color_test.cc, hence the scoped precision allow.
    #[test]
    #[allow(clippy::excessive_precision)]
    fn srgb_to_linear_v3_upstream_values() {
        let out = srgb_to_linear_v3([0.0023, 0.0024, 0.0025]);
        for (x, y) in out
            .iter()
            .zip([0.00017801858f32, 0.00018575852, 0.00019349845])
        {
            assert!((x - y).abs() <= 1e-9, "{x} vs {y}");
        }
        let out = srgb_to_linear_v3([1.1, 2.5, 5.6]);
        for (x, y) in out
            .iter()
            .zip([1.24277031422f32, 8.35472869873, 56.2383270264])
        {
            assert!((x - y).abs() <= 1e-5, "{x} vs {y}");
        }
        // Negative inputs clamp to 0 upstream (scalar path).
        assert_eq!(srgb_to_linear(-0.5), 0.0);
        assert_eq!(linear_to_srgb(-0.5), 0.0);
    }

    #[test]
    fn cpack_roundtrip() {
        let col = rgb_to_cpack(1.0, 0.5, 0.0);
        // floor(255 * 0.5) = 127, not 128 (upstream floors, never rounds).
        assert_eq!(col, 0x00_7F_FF);
        near3(cpack_to_rgb(col), (1.0, 127.0 / 255.0, 0.0), 1e-6);
        // Values above 1 clamp per channel upstream (after flooring).
        assert_eq!(rgb_to_cpack(2.0, -1.0, 0.5), 0x7F_00_FF);
    }

    #[test]
    fn hex_parsing_matches_upstream_cases() {
        let (r, g, b, a) = hex_to_rgba("#FF8000").unwrap();
        assert!((r - 1.0).abs() < 1e-6 && (g - 128.0 / 255.0).abs() < 1e-6 && b == 0.0);
        assert_eq!(a, None);

        let (_, _, _, a) = hex_to_rgba("FF800080").unwrap();
        assert!((a.unwrap() - 128.0 / 255.0).abs() < 1e-6);

        // 7-digit form: alpha nibble shifted left 4 (upstream quirk).
        let (_, _, _, a) = hex_to_rgba("#FF80008").unwrap();
        assert!((a.unwrap() - 0x80 as f32 / 255.0).abs() < 1e-6);

        // Short forms expand by nibble duplication.
        let (r, g, b, _) = hex_to_rgba("#F80").unwrap();
        assert!((r - 1.0).abs() < 1e-6 && (g - 0x88 as f32 / 255.0).abs() < 1e-6 && b == 0.0);

        // 2-digit gray form: upstream assigns the same byte to all channels.
        let (r, g, b, _) = hex_to_rgba("#12").unwrap();
        assert!(r == g && g == b && (r - 0x12 as f32 / 255.0).abs() < 1e-6);

        // Invalid inputs.
        assert_eq!(hex_to_rgba("#GG"), None);
        assert_eq!(hex_to_rgba("#123456789"), None);
        assert_eq!(hex_to_rgba(""), None);
    }

    #[test]
    fn compat_variants_preserve_undefined_hue() {
        // Achromatic input: hue undefined -> upstream compat keeps orig_h.
        let (h, _s, _v) = rgb_to_hsv_compat(0.5, 0.5, 0.5, 0.25, 0.9);
        assert_eq!(h, 0.25);
        let (h, _s, _l) = rgb_to_hsl_compat(0.0, 0.0, 0.0, 0.75, 0.5);
        assert_eq!(h, 0.75);
    }
}
