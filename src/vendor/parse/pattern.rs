//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Include / exclude semantics of `input:` and `output:` patterns.
//!
//! A pattern prefixed with `!` is an exclude. A file is selected when it matches
//! at least one include pattern and no exclude pattern. Order does not matter
//! (unlike `.gitignore`, a later include cannot re-include an excluded file).
//!
//! ```text
//! // nothing under firmware/ is hashed
//! input:
//!     **/*.rs
//!     !firmware/**
//! ```
//!
//! The parser keeps patterns as written (with the `!`), so declaration order and
//! the work hash stay stable; consumers split them with [`split_patterns`].
//!
//! `${FARM_TARGET}` is the only expansion: it is replaced by the target
//! platform of the run ([`expand_target`]), so each target's outputs get
//! their own path. Any other `$` is rejected, so `$HOME` or `${OUT}` can't
//! be mistaken for an expansion that never happens.

/// Prefix marking an exclude pattern.
pub const EXCLUDE_PREFIX: char = '!';

/// The one variable expanded in `input:` / `output:` patterns.
pub const TARGET_VAR: &str = "${FARM_TARGET}";

/// Replace [`TARGET_VAR`] in every pattern with `target`.
pub fn expand_target(patterns: &[String], target: &str) -> Vec<String> {
    patterns.iter().map(|p| p.replace(TARGET_VAR, target)).collect()
}

/// Patterns of one `input:` / `output:` list, split into includes and excludes
/// (excludes without their `!` prefix).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitPatterns<'a> {
    pub includes: Vec<&'a str>,
    pub excludes: Vec<&'a str>,
}

/// Split patterns into includes and excludes, preserving declaration order.
pub fn split_patterns(patterns: &[String]) -> SplitPatterns<'_> {
    let mut split = SplitPatterns::default();
    for pattern in patterns {
        match pattern.strip_prefix(EXCLUDE_PREFIX) {
            Some(exclude) => split.excludes.push(exclude),
            None => split.includes.push(pattern),
        }
    }
    split
}

/// `true` if the pattern is an exclude (`!`-prefixed).
pub fn is_exclude(pattern: &str) -> bool {
    pattern.starts_with(EXCLUDE_PREFIX)
}

/// Validate one pattern list; `field` is the Farmfile field name for messages.
///
/// Every pattern must be valid glob syntax (an exclude ending in `/` is checked
/// as `dir/**`, the form it is compiled to), and a list with excludes but no
/// includes selects nothing, which is always a mistake.
pub fn validate_patterns(field: &str, patterns: &[String]) -> Result<(), String> {
    if let Some(pattern) = patterns.iter().find(|p| p.replace(TARGET_VAR, "").contains('$')) {
        return Err(format!(
            "'{field}' pattern '{pattern}' uses '$'; only {TARGET_VAR} is expanded in patterns"
        ));
    }
    let split = split_patterns(patterns);
    for include in &split.includes {
        glob::Pattern::new(include)
            .map_err(|e| format!("invalid '{field}' pattern '{include}': {e}"))?;
    }
    for exclude in &split.excludes {
        let normalized = match exclude.strip_suffix('/') {
            Some(dir) => format!("{dir}/**"),
            None => exclude.to_string(),
        };
        glob::Pattern::new(&normalized)
            .map_err(|e| format!("invalid '{field}' exclude pattern '!{exclude}': {e}"))?;
    }
    if split.includes.is_empty() && !split.excludes.is_empty() {
        return Err(format!(
            "'{field}' has only exclude patterns ({}); add at least one include pattern",
            patterns.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_target_var() {
        let patterns = s(&["dist/${FARM_TARGET}/app", "!dist/${FARM_TARGET}/*.d", "src/**"]);
        assert!(validate_patterns("output", &patterns).is_ok());
        assert_eq!(
            expand_target(&patterns, "linux-x86_64"),
            s(&["dist/linux-x86_64/app", "!dist/linux-x86_64/*.d", "src/**"])
        );
        for bad in ["$HOME/x", "dist/${OUT}", "dist/$FARM_TARGET/app"] {
            let err = validate_patterns("output", &s(&[bad])).unwrap_err();
            assert!(err.contains("only ${FARM_TARGET}"), "{bad}: {err}");
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn test_split_patterns() {
        let patterns = s(&["src/**", "!src/gen/**", "Cargo.toml", "!**/*.bak"]);
        let split = split_patterns(&patterns);
        assert_eq!(split.includes, vec!["src/**", "Cargo.toml"]);
        assert_eq!(split.excludes, vec!["src/gen/**", "**/*.bak"]);
    }

    #[test]
    fn test_validate_patterns() {
        assert!(validate_patterns("input", &s(&[])).is_ok());
        assert!(validate_patterns("input", &s(&["src/**"])).is_ok());
        assert!(validate_patterns("input", &s(&["src/**", "!src/gen/**"])).is_ok());

        let err = validate_patterns("output", &s(&["!dist/**"])).unwrap_err();
        assert!(err.contains("'output' has only exclude patterns"), "{err}");
    }

    #[test]
    fn test_validate_patterns_rejects_bad_glob_syntax() {
        assert!(validate_patterns("input", &s(&["**", "!firmware/", "!build/**/*.o"])).is_ok());

        let err = validate_patterns("input", &s(&["**", "!firmware/**.*"])).unwrap_err();
        assert!(err.contains("invalid 'input' exclude pattern '!firmware/**.*'"), "{err}");

        let err = validate_patterns("output", &s(&["dist/**.bin"])).unwrap_err();
        assert!(err.contains("invalid 'output' pattern 'dist/**.bin'"), "{err}");

        let err = validate_patterns("input", &s(&["src/[abc"])).unwrap_err();
        assert!(err.contains("invalid 'input' pattern 'src/[abc'"), "{err}");
    }
}
