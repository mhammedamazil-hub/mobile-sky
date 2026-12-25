//! Blender version constants and formatting.
//!
//! Ported from upstream (Blender `main`, pinned in
//! `migration-registry/inventory.json`):
//!
//! - `source/blender/blenkernel/BKE_blender_version.h` — the constants.
//! - `source/blender/blenkernel/intern/blender.cc` —
//!   `blender_version_init()` (string formats) and
//!   `BKE_blender_version_blendfile_string_from_values()`.
//!
//! License: GPL-2.0-or-later, matching upstream.
//!
//! Note upstream's `%01d` format: it pads to width 1, i.e. *no* zero
//! padding for two-digit minors — version 504 renders as `5.4`, not
//! `5.04`. The tests pin this.

/// `BLENDER_VERSION` (major*100 + minor). 504 == 5.4.
pub const BLENDER_VERSION: i32 = 504;
/// `BLENDER_VERSION_PATCH`.
pub const BLENDER_VERSION_PATCH: i32 = 0;
/// `BLENDER_FILE_VERSION`.
pub const BLENDER_FILE_VERSION: i32 = BLENDER_VERSION;
/// `BLENDER_FILE_SUBVERSION`.
pub const BLENDER_FILE_SUBVERSION: i16 = 20;
/// `BLENDER_FILE_MIN_VERSION`.
pub const BLENDER_FILE_MIN_VERSION: i32 = 405;
/// `BLENDER_FILE_MIN_SUBVERSION`.
pub const BLENDER_FILE_MIN_SUBVERSION: i16 = 85;

/// Release cycle stage (`BLENDER_VERSION_CYCLE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionCycle {
    Alpha,
    Beta,
    ReleaseCandidate,
    Release,
}

/// Current upstream cycle: `alpha`.
pub const BLENDER_VERSION_CYCLE: VersionCycle = VersionCycle::Alpha;

/// `BLENDER_VERSION_SUFFIX` is empty (not an LTS build).
pub const BLENDER_VERSION_SUFFIX: &str = "";

fn cycle_suffix(cycle: VersionCycle) -> &'static str {
    match cycle {
        VersionCycle::Alpha => " Alpha",
        VersionCycle::Beta => " Beta",
        VersionCycle::ReleaseCandidate => " Release Candidate",
        VersionCycle::Release => "",
    }
}

fn cycle_suffix_compact(cycle: VersionCycle) -> &'static str {
    match cycle {
        VersionCycle::Alpha => " a",
        VersionCycle::Beta => " b",
        VersionCycle::ReleaseCandidate => " RC",
        VersionCycle::Release => "",
    }
}

/// Decode a packed version (`major*100 + minor`) into `(major, minor)`.
/// Mirrors upstream `file_version / 100`, `file_version % 100`.
#[inline]
pub fn decode_version(version: i32) -> (i32, i32) {
    (version / 100, version % 100)
}

/// Encode `(major, minor)` into packed form. Inverse of
/// [`decode_version`] for non-negative inputs.
#[inline]
pub fn encode_version(major: i32, minor: i32) -> i32 {
    major * 100 + minor
}

/// Core of upstream `blender_version_init()`'s long string:
/// `"%d.%01d.%d%s%s"` with suffix *before* cycle
/// (e.g. `"5.4.0 Alpha"`, LTS release would be `"4.5.0 LTS"`).
pub fn version_string_for(version: i32, patch: i32, cycle: VersionCycle, is_lts: bool) -> String {
    let (major, minor) = decode_version(version);
    let suffix = if is_lts { " LTS" } else { "" };
    format!("{major}.{minor}.{patch}{}{}", suffix, cycle_suffix(cycle))
}

/// Core of the compact string: `"%d.%01d.%d%s"` with the compact cycle
/// suffix only (upstream compact form omits patch-cycle words and LTS).
pub fn version_string_compact_for(version: i32, patch: i32, cycle: VersionCycle) -> String {
    let (major, minor) = decode_version(version);
    format!("{major}.{minor}.{patch}{}", cycle_suffix_compact(cycle))
}

/// Upstream `BKE_blender_version_string()` for this build's constants.
pub fn version_string() -> String {
    version_string_for(
        BLENDER_VERSION,
        BLENDER_VERSION_PATCH,
        BLENDER_VERSION_CYCLE,
        is_lts(),
    )
}

/// Upstream `BKE_blender_version_string_compact()` for this build.
pub fn version_string_compact() -> String {
    version_string_compact_for(
        BLENDER_VERSION,
        BLENDER_VERSION_PATCH,
        BLENDER_VERSION_CYCLE,
    )
}

/// Upstream `BKE_blender_version_is_alpha()`.
pub fn is_alpha() -> bool {
    BLENDER_VERSION_CYCLE == VersionCycle::Alpha
}

/// Upstream `BKE_blender_version_is_lts()`:
/// true only when `BLENDER_VERSION_SUFFIX == "LTS"`.
pub fn is_lts() -> bool {
    BLENDER_VERSION_SUFFIX == "LTS"
}

/// Upstream `BKE_blender_version_blendfile_string_from_values`:
/// `"{major}.{minor} (sub {sub})"` when `file_subversion >= 0`,
/// otherwise `"{major}.{minor}"`.
pub fn blendfile_string_from_values(file_version: i16, file_subversion: i16) -> String {
    let (major, minor) = decode_version(i32::from(file_version));
    if file_subversion >= 0 {
        format!("{major}.{minor} (sub {file_subversion})")
    } else {
        format!("{major}.{minor}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_upstream_header() {
        // BKE_blender_version.h @ pinned upstream main.
        assert_eq!(BLENDER_VERSION, 504);
        assert_eq!(BLENDER_VERSION_PATCH, 0);
        assert_eq!(BLENDER_FILE_VERSION, 504);
        assert_eq!(BLENDER_FILE_SUBVERSION, 20);
        assert_eq!(BLENDER_FILE_MIN_VERSION, 405);
        assert_eq!(BLENDER_FILE_MIN_SUBVERSION, 85);
        assert_eq!(BLENDER_VERSION_SUFFIX, "");
    }

    #[test]
    fn decode_and_encode_roundtrip() {
        assert_eq!(decode_version(504), (5, 4));
        assert_eq!(decode_version(405), (4, 5));
        assert_eq!(decode_version(100), (1, 0));
        assert_eq!(encode_version(5, 4), 504);
        assert_eq!(encode_version(4, 5), 405);
    }

    #[test]
    fn version_strings_match_upstream_format() {
        // "%d.%01d.%d%s%s": minor is NOT zero-padded beyond width 1.
        assert_eq!(version_string(), "5.4.0 Alpha");
        assert_eq!(version_string_compact(), "5.4.0 a");
        assert!(is_alpha());
        assert!(!is_lts());
    }

    #[test]
    fn version_string_variants() {
        assert_eq!(
            version_string_for(405, 1, VersionCycle::Release, true),
            "4.5.1 LTS"
        );
        assert_eq!(
            version_string_for(402, 0, VersionCycle::ReleaseCandidate, false),
            "4.2.0 Release Candidate"
        );
        assert_eq!(
            version_string_for(300, 2, VersionCycle::Beta, false),
            "3.0.2 Beta"
        );
        assert_eq!(
            version_string_compact_for(402, 0, VersionCycle::ReleaseCandidate),
            "4.2.0 RC"
        );
        assert_eq!(
            version_string_compact_for(504, 0, VersionCycle::Release),
            "5.4.0"
        );
    }

    #[test]
    fn blendfile_string_matches_upstream() {
        assert_eq!(blendfile_string_from_values(405, 85), "4.5 (sub 85)");
        assert_eq!(blendfile_string_from_values(504, 20), "5.4 (sub 20)");
        assert_eq!(blendfile_string_from_values(405, -1), "4.5");
        assert_eq!(blendfile_string_from_values(100, 0), "1.0 (sub 0)");
    }
}
