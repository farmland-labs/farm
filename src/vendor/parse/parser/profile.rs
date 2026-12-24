//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Profile section parser (farm ADR 0003).
//!
//! A `[profile.<name>]` section declares the settings and secrets effects
//! get when the profile is active. Operations never see a profile.
//!
//! ```text
//! [profile.production]
//! branches: master, release/*
//! env:
//!     DEPLOY_URL=https://k8s.prod.example.com
//!     REGION
//! secret: KUBE_TOKEN, REGISTRY_TOKEN
//! ```
//!
//! Unknown fields are skipped with a warning, like in operations; a known
//! field with an invalid value is an error, because a skipped branch
//! pattern or secret would silently change where and how effects deploy.

use std::collections::HashMap;

use glob::{MatchOptions, Pattern};
use nom::combinator::cut;
use nom::{IResult, Parser};

use super::general::{env_line, header_keyword, header_name, parse_list_field};
use super::lenient::{self, Skipped};
use crate::vendor::parse::plan::ProfileDecl;

/// Fields a profile understands.
const KNOWN_FIELDS: &[&str] = &["branches", "env", "secret"];

/// Longest profile name, as for goals and variants.
const MAX_NAME: usize = 128;

/// `[profile.<name>]`: the name. Once `[profile.` matched, a bad name is a
/// hard error, not an unknown section: a skipped profile would silently
/// change how effects deploy.
fn profile_header(input: &str) -> IResult<&str, &str> {
    let (input, _) = header_keyword("profile", input)?;
    cut(header_name).parse(input)
}

/// Parse a `[profile.<name>]` section: its syntax only, see
/// [`validate_profile`] for the rules on names and values.
pub(crate) fn profile_section(input: &str) -> IResult<&str, (ProfileDecl, Vec<Skipped<'_>>)> {
    let (rest, name) = profile_header(input)?;
    let mut profile = ProfileDecl {
        name: name.to_string(),
        branches: Vec::new(),
        env: HashMap::new(),
        secrets: Vec::new(),
    };
    let what = format!("profile '{name}'");
    let (rest, skipped) = lenient::section_body(rest, KNOWN_FIELDS, &what, |line| {
        if let Ok((next, patterns)) = parse_list_field("branches:", line) {
            profile.branches = patterns;
            return Some(next);
        }
        if let Ok((next, env)) = env_line(line) {
            profile.env = env;
            return Some(next);
        }
        if let Ok((next, names)) = parse_list_field("secret:", line) {
            profile.secrets = names;
            return Some(next);
        }
        None
    })?;
    Ok((rest, (profile, skipped)))
}

/// The rules a parsed profile must follow: name grammar, branch patterns,
/// secret names, and no secret set in `env:` or a reserved `FARM_*` name.
pub(crate) fn validate_profile(profile: &ProfileDecl) -> Result<(), String> {
    let name = &profile.name;
    check_profile_name(name)?;
    for pattern in &profile.branches {
        check_branch_pattern(pattern).map_err(|e| format!("profile '{name}': {e}"))?;
    }
    if let Some(secret) = profile.secrets.iter().find(|s| !is_variable_name(s)) {
        return Err(format!("profile '{name}': '{}' is not a variable name", lenient::excerpt(secret)));
    }
    if let Some(dup) = duplicate(&profile.secrets) {
        return Err(format!("profile '{name}' lists secret '{dup}' twice"));
    }
    if let Some(secret) = profile.secrets.iter().find(|s| profile.env.keys().any(|k| same_variable(k, s))) {
        return Err(format!("profile '{name}' sets secret '{secret}' in env:; secrets come from the caller"));
    }
    if let Some(var) = profile.env.keys().chain(&profile.secrets).find(|v| is_reserved(v)) {
        return Err(format!("profile '{name}' may not set '{var}': FARM_* variables are reserved"));
    }
    Ok(())
}

/// `[A-Za-z0-9_-]{1,128}`, the rule for goals and variants.
fn check_profile_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= MAX_NAME
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if valid {
        Ok(())
    } else {
        Err(format!("invalid profile name '{}': use [A-Za-z0-9_-], at most {MAX_NAME} characters", lenient::excerpt(name)))
    }
}

fn check_branch_pattern(pattern: &str) -> Result<(), String> {
    if pattern.starts_with('!') {
        return Err(format!("branch pattern '{pattern}' cannot exclude; list the branches that match"));
    }
    Pattern::new(pattern).map(|_| ()).map_err(|e| format!("invalid branch pattern '{pattern}': {}", e.msg))
}

/// `true` when branch glob `pattern` matches `branch`: `*` stays within
/// one path segment, `**` crosses `/`.
pub fn branch_matches(pattern: &str, branch: &str) -> bool {
    let options = MatchOptions { case_sensitive: true, require_literal_separator: true, require_literal_leading_dot: false };
    Pattern::new(pattern).is_ok_and(|p| p.matches_with(branch, options))
}

/// `[A-Za-z_][A-Za-z0-9_]*`
fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `true` when `a` and `b` name the same environment variable: names are
/// case-insensitive on Windows.
pub fn same_variable(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// `FARM_*` variables are farm's own.
fn is_reserved(name: &str) -> bool {
    let prefix = name.get(..5).unwrap_or_default();
    same_variable(prefix, "FARM_")
}

fn duplicate(names: &[String]) -> Option<&str> {
    names
        .iter()
        .enumerate()
        .find(|(i, n)| names[..*i].iter().any(|m| same_variable(m, n)))
        .map(|(_, n)| n.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vendor::parse::parser::EnvValue;

    /// Parse and validate, as the plan parser does.
    fn parse(input: &str) -> Result<(&str, ProfileDecl), String> {
        let (rest, (profile, _)) = profile_section(input).map_err(|e| format!("syntax: {e:?}"))?;
        validate_profile(&profile)?;
        Ok((rest, profile))
    }

    #[test]
    fn parses_branches_env_and_secrets() {
        let input = "[profile.production]\nbranches: master, release/*\nenv:\n    DEPLOY_URL=https://k8s.example.com/x\n    REGION\nsecret: KUBE_TOKEN, REGISTRY_TOKEN\n\n[.build]\n";
        let (rest, p) = parse(input).unwrap();
        assert_eq!(rest, "[.build]\n");
        assert_eq!(p.name, "production");
        assert_eq!(p.branches, vec!["master", "release/*"]);
        assert_eq!(p.env.get("DEPLOY_URL"), Some(&EnvValue::Explicit("https://k8s.example.com/x".into())));
        assert_eq!(p.env.get("REGION"), Some(&EnvValue::Capture));
        assert_eq!(p.secrets, vec!["KUBE_TOKEN", "REGISTRY_TOKEN"]);
    }

    #[test]
    fn multi_line_branches_and_empty_sections() {
        let (_, p) = parse("[profile.development]\nbranches:\n    dev/*\n    feature/**\n").unwrap();
        assert_eq!(p.branches, vec!["dev/*", "feature/**"]);
        let (rest, p) = parse("[profile.default]\n# comment\n\n[profile.x]\n").unwrap();
        assert_eq!(rest, "[profile.x]\n");
        assert!(p.branches.is_empty() && p.env.is_empty() && p.secrets.is_empty());
    }

    #[test]
    fn branch_globs() {
        assert!(branch_matches("dev/*", "dev/x"));
        assert!(!branch_matches("dev/*", "dev/x/y"));
        assert!(branch_matches("dev/**", "dev/x/y"));
        assert!(branch_matches("**", "master"));
        assert!(branch_matches("**", "dev/x/y"));
        assert!(branch_matches("master", "master"));
        assert!(!branch_matches("master", "master2"));
        assert!(!branch_matches("Master", "master"));
    }

    #[test]
    fn a_bad_header_is_a_syntax_error_not_an_unknown_section() {
        assert!(matches!(profile_section("[profile.a b]\n"), Err(nom::Err::Failure(_))));
        assert!(matches!(profile_section("[profile.]\n"), Err(nom::Err::Failure(_))));
        assert!(parse("[profile.bäckerei]\n").unwrap_err().contains("invalid profile name"));
    }

    #[test]
    fn invalid_values_are_errors() {
        assert!(matches!(profile_section("[profile.p]\nenv: URL=$(id)\n"), Err(nom::Err::Failure(_))));
        assert!(matches!(profile_section("[profile.p]\nbranches: dev branch\n"), Err(nom::Err::Failure(_))));
        assert!(parse("[profile.p]\nbranches: !dev/*\n").unwrap_err().contains("cannot exclude"));
        assert!(parse("[profile.p]\nsecret: KUBE-TOKEN\n").unwrap_err().contains("not a variable name"));
        assert!(parse("[profile.p]\nsecret: A, A\n").unwrap_err().contains("twice"));
        assert!(parse("[profile.p]\nenv: TOKEN=x\nsecret: TOKEN\n").unwrap_err().contains("secrets come from the caller"));
        assert!(parse("[profile.p]\nenv: FARM_GOAL=x\n").unwrap_err().contains("reserved"));
        assert!(parse("[profile.p]\nsecret: FARM_TOKEN\n").unwrap_err().contains("reserved"));
    }

    #[test]
    fn unknown_fields_are_skipped() {
        let (_, (p, skipped)) = profile_section("[profile.p]\nbranches: main\nsecret_cmd: vault\n").unwrap();
        assert_eq!(p.branches, vec!["main"]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].message, "unknown field 'secret_cmd' in profile 'p'");
    }

    #[test]
    fn other_headers_are_not_profiles() {
        assert!(matches!(profile_section("[profile]\n"), Err(nom::Err::Error(_))));
        assert!(matches!(profile_section("[.profile]\n"), Err(nom::Err::Error(_))));
    }
}
