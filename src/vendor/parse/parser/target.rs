//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Target section parser for Farmland configuration files
//!
//! The `[target]` section lists the platforms a project can build. Each
//! line is a target, optionally followed by the extra hosts (patterns
//! allowed) that can cross-build it. The native host is always allowed and
//! is never listed.
//!
//! ```text
//! [target]
//! linux-x86_64
//! linux-x86_64-musl
//! macos-x86_64:   macos-aarch64
//! windows-x86_64: linux-x86_64
//! wasi-wasm32:    linux-*, macos-*
//! ```
//!
//! Unlike other sections, every line here is significant: a line that is
//! not a valid target is an error, not a skipped line, because a skipped
//! target would silently change which platforms get built.

use crate::vendor::protocol::platform::{HostPattern, Platform};

use super::general::comment_line;
use super::lenient;
use crate::vendor::parse::plan::TargetDecl;

/// A `[target]` section that violates the grammar: where and why.
pub(crate) struct TargetError<'a> {
    pub at: &'a str,
    pub message: String,
}

/// Parse a `[target]` section. `None` if `input` does not start with the
/// `[target]` header.
pub(crate) fn target_section(input: &str) -> Option<Result<(&str, Vec<TargetDecl>), TargetError<'_>>> {
    let mut rest = input
        .strip_prefix("[target]")
        .and_then(|r| r.strip_prefix("\r\n").or_else(|| r.strip_prefix('\n')))?;

    let mut targets = Vec::new();
    loop {
        if lenient::at_section_end(rest) {
            break;
        }
        if let Some(next) = lenient::skip_blank_line(rest) {
            rest = next;
            continue;
        }
        if let Ok((next, _)) = comment_line(rest) {
            rest = next;
            continue;
        }
        let line = lenient::first_line(rest);
        match target_line(line) {
            Ok(target) => targets.push(target),
            Err(message) => return Some(Err(TargetError { at: rest, message })),
        }
        rest = rest.find('\n').map_or("", |i| &rest[i + 1..]);
    }
    Some(Ok((rest, targets)))
}

/// One line: `<target>` or `<target>: <host pattern>, <host pattern>`.
fn target_line(line: &str) -> Result<TargetDecl, String> {
    let (name, hosts) = match line.split_once(':') {
        Some((name, hosts)) => (name.trim(), Some(hosts)),
        None => (line.trim(), None),
    };
    let target = Platform::parse(name)
        .map_err(|e| format!("invalid target '{}' in [target] section: {}", lenient::excerpt(name), e.reason))?;

    let mut patterns: Vec<String> = Vec::new();
    for host in hosts.into_iter().flat_map(|h| h.split(',')).map(str::trim) {
        if host.is_empty() {
            continue;
        }
        let pattern = HostPattern::parse(host).map_err(|e| {
            format!("invalid host '{}' for target '{}' in [target] section: {}", lenient::excerpt(host), target, e.reason)
        })?;
        let pattern = pattern.to_string();
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    if hosts.is_some() && patterns.is_empty() {
        return Err(format!("target '{target}' has ':' but no hosts; remove the ':' or list the hosts that build it"));
    }
    if target.is_hostless() && patterns.is_empty() {
        return Err(format!("target '{target}' has no native host; list the hosts that build it"));
    }
    Ok(TargetDecl { name: target.to_string(), hosts: patterns })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Result<(&str, Vec<TargetDecl>), String> {
        target_section(input).expect("header").map_err(|e| e.message)
    }

    fn decl(name: &str, hosts: &[&str]) -> TargetDecl {
        TargetDecl { name: name.into(), hosts: hosts.iter().map(|h| h.to_string()).collect() }
    }

    #[test]
    fn parses_targets_and_host_lists() {
        let input = "[target]\nlinux-x86_64\n# comment\n\nlinux-x86_64-musl\nmacos-x86_64:   macos-aarch64\nwasi-wasm32: linux-*, osx-*\n[goal]\n";
        let (rest, targets) = parse(input).unwrap();
        assert_eq!(rest, "[goal]\n");
        assert_eq!(targets, vec![
            decl("linux-x86_64", &[]),
            decl("linux-x86_64-musl", &[]),
            decl("macos-x86_64", &["macos-aarch64"]),
            decl("wasi-wasm32", &["linux-*", "macos-*"]),
        ]);
    }

    #[test]
    fn aliases_are_normalized() {
        let (_, targets) = parse("[target]\ndarwin-arm64\nwin-x64: linux-amd64, linux-x86_64\n").unwrap();
        assert_eq!(targets, vec![
            decl("macos-aarch64", &[]),
            // Both hosts normalize to the same pattern: listed once.
            decl("windows-x86_64", &["linux-x86_64"]),
        ]);
    }

    #[test]
    fn hostless_target_needs_hosts() {
        let err = parse("[target]\nwasi-wasm32\n").unwrap_err();
        assert_eq!(err, "target 'wasi-wasm32' has no native host; list the hosts that build it");
        assert!(parse("[target]\nnone-thumbv7em: linux-x86_64\n").is_ok());
    }

    #[test]
    fn invalid_lines_are_errors() {
        assert!(parse("[target]\nlinux\n").unwrap_err().contains("invalid target 'linux'"));
        assert!(parse("[target]\nlinux-x86_64: linux-x86_64-musl\n").unwrap_err().contains("invalid host"));
        assert!(parse("[target]\nlinux-x86_64:\n").unwrap_err().contains("no hosts"));
        assert!(parse("[target]\n  linux-x86_64\n").is_ok(), "indentation is trimmed");
    }

    #[test]
    fn other_headers_are_not_a_target_section() {
        assert!(target_section("[targets]\nlinux-x86_64\n").is_none());
        assert!(target_section("[goal]\n").is_none());
    }
}
