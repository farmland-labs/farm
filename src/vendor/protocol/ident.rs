//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Validation of the identifiers the orchestrator and `farm` exchange.
//!
//! A build id, a context name, an operation or a goal ends up as a path
//! segment (`.farm/run/{build_id}/`, `out/{op}/{name}.token`), as a
//! command-line argument and, on the orchestrator side, as a message
//! subject token. Each validator here accepts only values that are safe in
//! all of those places: no path separators, no `..`, no leading `-` (would
//! be read as an option), no whitespace or control characters, bounded
//! length.
//!
//! Invalid values are rejected, never repaired: a repaired value would name
//! a different directory than the one the sender meant.

use std::fmt;

/// Maximum length of a build id, in bytes.
pub const MAX_BUILD_ID_LEN: usize = 128;

/// Maximum length of an operation, goal, variant or token name, in bytes.
pub const MAX_NAME_LEN: usize = 128;

/// Maximum length of a context (branch) name, in bytes.
pub const MAX_CTX_NAME_LEN: usize = 64;

/// Maximum length of a field name, in bytes.
pub const MAX_FIELD_NAME_LEN: usize = 64;

/// Maximum length of a profile name, in bytes.
pub const MAX_PROFILE_NAME_LEN: usize = 128;

/// A rejected identifier. The offending value is not included, so the
/// error is safe to log and to send back to the requester.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentError {
    /// What was being validated (`"build id"`, `"goal"`, ...).
    pub kind: &'static str,
    /// Why it was rejected.
    pub reason: String,
}

impl IdentError {
    fn new(kind: &'static str, reason: impl Into<String>) -> Self {
        Self { kind, reason: reason.into() }
    }
}

impl fmt::Display for IdentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid {}: {}", self.kind, self.reason)
    }
}

impl std::error::Error for IdentError {}

/// Shared checks: non-empty, length cap, allowed characters, first
/// character.
fn check(
    kind: &'static str,
    value: &str,
    max: usize,
    allowed: impl Fn(char) -> bool,
    allowed_desc: &str,
    first_allowed: impl Fn(char) -> bool,
) -> Result<(), IdentError> {
    if value.is_empty() {
        return Err(IdentError::new(kind, "empty"));
    }
    if value.len() > max {
        return Err(IdentError::new(kind, format!("longer than {max} bytes")));
    }
    if let Some(c) = value.chars().find(|c| !allowed(*c)) {
        return Err(IdentError::new(
            kind,
            format!("character {c:?} not allowed (allowed: {allowed_desc})"),
        ));
    }
    let first = value.chars().next().expect("non-empty");
    if !first_allowed(first) {
        return Err(IdentError::new(kind, format!("may not start with {first:?}")));
    }
    if value.contains("..") {
        return Err(IdentError::new(kind, "contains `..`"));
    }
    Ok(())
}

/// Validate a build id: `[A-Za-z0-9][A-Za-z0-9._-]*`, at most
/// [`MAX_BUILD_ID_LEN`] bytes, no `..`.
///
/// Orchestrators use UUIDs (see [`canonical_build_uuid`]); local runs may
/// use readable ids such as `local`.
pub fn validate_build_id(value: &str) -> Result<(), IdentError> {
    check(
        "build id",
        value,
        MAX_BUILD_ID_LEN,
        |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'),
        "A-Z a-z 0-9 . _ -",
        |c| c.is_ascii_alphanumeric(),
    )
}

/// Parse a build id that must be a UUID and return its canonical form
/// (lowercase, hyphenated, 36 characters).
pub fn canonical_build_uuid(value: &str) -> Result<String, IdentError> {
    const KIND: &str = "build id";
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return Err(IdentError::new(KIND, "not a UUID (expected 36 characters)"));
    }
    for (i, b) in bytes.iter().enumerate() {
        let ok = match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        };
        if !ok {
            return Err(IdentError::new(KIND, "not a hyphenated UUID"));
        }
    }
    Ok(value.to_ascii_lowercase())
}

/// Validate an operation, goal, variant or token name.
///
/// Same character set as Farmfile identifiers (letters, digits, `_`, `-`),
/// at most [`MAX_NAME_LEN`] bytes, not starting with `-`. `kind` names the
/// value in the error (`"goal"`, `"variant"`, ...).
pub fn validate_name(kind: &'static str, value: &str) -> Result<(), IdentError> {
    check(
        kind,
        value,
        MAX_NAME_LEN,
        |c| c.is_alphanumeric() || matches!(c, '_' | '-'),
        "letters, digits, _ -",
        |c| c != '-',
    )
}

/// Validate a context (branch) name: `[A-Za-z0-9_-]`, at most
/// [`MAX_CTX_NAME_LEN`] bytes, not starting with `-`.
///
/// This is the output form of branch-name sanitizing (`/` already
/// rewritten to `_`).
pub fn validate_ctx_name(value: &str) -> Result<(), IdentError> {
    check(
        "context name",
        value,
        MAX_CTX_NAME_LEN,
        |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'),
        "A-Z a-z 0-9 _ -",
        |c| c != '-',
    )
}

/// Validate a field name: `[A-Za-z0-9._-]`, at most
/// [`MAX_FIELD_NAME_LEN`] bytes, not starting with `-` or `.`, no `..`.
pub fn validate_field_name(value: &str) -> Result<(), IdentError> {
    check(
        "field name",
        value,
        MAX_FIELD_NAME_LEN,
        |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'),
        "A-Z a-z 0-9 . _ -",
        |c| c != '-' && c != '.',
    )
}

/// Validate a profile name (`farm run --profile`): `[A-Za-z0-9_-]`, at
/// most [`MAX_PROFILE_NAME_LEN`] bytes, not starting with `-`.
///
/// farm's Farmfile grammar for `[profile.<name>]`, minus a leading `-`,
/// which would be read as an option.
pub fn validate_profile_name(value: &str) -> Result<(), IdentError> {
    check(
        "profile name",
        value,
        MAX_PROFILE_NAME_LEN,
        |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'),
        "A-Z a-z 0-9 _ -",
        |c| c != '-',
    )
}

/// A validated build id. Construct it with [`BuildId::parse`] (any valid
/// build id) or [`BuildId::parse_uuid`] (canonical UUID only).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BuildId(String);

impl BuildId {
    /// Validate with [`validate_build_id`].
    pub fn parse(value: &str) -> Result<Self, IdentError> {
        validate_build_id(value)?;
        Ok(Self(value.to_string()))
    }

    /// Validate with [`canonical_build_uuid`]; the stored form is
    /// canonical.
    pub fn parse_uuid(value: &str) -> Result<Self, IdentError> {
        canonical_build_uuid(value).map(Self)
    }

    /// The id as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for BuildId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<std::path::Path> for BuildId {
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

impl fmt::Display for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTILE: &[&str] = &[
        "",
        "..",
        "../..",
        "a/../b",
        "/etc",
        "a/b",
        "a\\b",
        "-rf",
        "--help",
        "a b",
        "a\nb",
        "a\0b",
        "*",
        ">",
        "a.b.>",
        "$(id)",
    ];

    #[test]
    fn build_id_accepts_uuid_and_readable_ids() {
        for ok in ["local", "0190f5c4-7b1e-7cc2-9d55-2f6c1a1e0b3a", "ci-42", "run_1.2"] {
            assert!(validate_build_id(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn build_id_rejects_hostile_values() {
        for bad in HOSTILE.iter().chain(&[".hidden", "a..b"]) {
            assert!(validate_build_id(bad).is_err(), "{bad:?}");
        }
        assert!(validate_build_id(&"a".repeat(MAX_BUILD_ID_LEN + 1)).is_err());
    }

    #[test]
    fn build_uuid_is_canonical() {
        assert_eq!(
            canonical_build_uuid("0190F5C4-7B1E-7CC2-9D55-2F6C1A1E0B3A").unwrap(),
            "0190f5c4-7b1e-7cc2-9d55-2f6c1a1e0b3a"
        );
        for bad in ["local", "0190f5c47b1e7cc29d552f6c1a1e0b3a", "0190f5c4-7b1e-7cc2-9d55-2f6c1a1e0b3g"] {
            assert!(canonical_build_uuid(bad).is_err(), "{bad}");
        }
        for bad in HOSTILE {
            assert!(BuildId::parse_uuid(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn names_follow_farmfile_identifiers() {
        for ok in ["build", "test-all", "lint_rs", "bäckerei", "_private"] {
            assert!(validate_name("goal", ok).is_ok(), "{ok}");
        }
        for bad in HOSTILE.iter().chain(&["a.b", "release:x"]) {
            assert!(validate_name("goal", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ctx_names() {
        for ok in ["_main", "feature_auth", "HEAD", "release-1"] {
            assert!(validate_ctx_name(ok).is_ok(), "{ok}");
        }
        for bad in HOSTILE.iter().chain(&["feature/auth", "bäck", "a.b"]) {
            assert!(validate_ctx_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_ctx_name(&"a".repeat(MAX_CTX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn field_names() {
        for ok in ["my-field", "a.b.c", "build_01"] {
            assert!(validate_field_name(ok).is_ok(), "{ok}");
        }
        for bad in HOSTILE.iter().chain(&[".a", "a..b"]) {
            assert!(validate_field_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn profile_names() {
        for ok in ["production", "dev_eu-1", "default"] {
            assert!(validate_profile_name(ok).is_ok(), "{ok}");
        }
        for bad in HOSTILE.iter().chain(&["a.b", "bäck", "dev/x"]) {
            assert!(validate_profile_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_profile_name(&"a".repeat(MAX_PROFILE_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn error_never_echoes_the_value() {
        let err = validate_build_id("../../secret-path").unwrap_err();
        assert!(!err.to_string().contains("secret-path"));
    }
}
