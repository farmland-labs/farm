//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Loading a Farmfile: parse, report skipped content, enforce `--strict`.
//!
//! The parser is lenient for forward/backward compatibility: unknown sections,
//! fields and lines are skipped and returned as warnings. Here they are printed
//! to stderr (once per process), or, with `--strict` / `FARM_STRICT=1`, turned
//! into an error so CI and tests can insist on a clean Farmfile. The same
//! holds for goals no machine can run ([`check_hosts`]).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use farm::parser::ParsedPlan;

/// `--strict` / `FARM_STRICT`, set once from the parsed CLI arguments.
static STRICT: AtomicBool = AtomicBool::new(false);

/// Warnings are printed only once even if a command parses the Farmfile twice.
static REPORTED: AtomicBool = AtomicBool::new(false);

/// The renamed-variable hint is printed only once, too.
static GOAL_RENAME_REPORTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_strict(strict: bool) {
    STRICT.store(strict, Ordering::Relaxed);
}

/// Parse `content` (read from `path`). The error is a ready-to-print message.
pub(crate) fn parse_farmfile(path: &Path, content: &str) -> Result<ParsedPlan, String> {
    let plan = farm::vendor::parse::parse_plan(content)
        .map_err(|e| format!("❌ Failed to parse config file {}:\n{}", path.display(), e))?;

    // With a `[target]` section, FARM_TARGET is clearly meant as the
    // platform. Without one, it may be an old Farmfile reading the goal.
    if plan.targets.is_none()
        && mentions_farm_target(content)
        && !GOAL_RENAME_REPORTED.swap(true, Ordering::Relaxed)
    {
        eprintln!(
            "{}: {} uses FARM_TARGET, which is the target platform (here the host, as there is no [target] section); the goal is FARM_GOAL",
            warning_prefix(),
            path.display()
        );
    }

    if plan.warnings.is_empty() {
        return Ok(plan);
    }

    let lines: Vec<String> = plan
        .warnings
        .iter()
        .map(|w| format!("  {}:{}: {}", path.display(), w.line, w.message))
        .collect();

    if STRICT.load(Ordering::Relaxed) {
        return Err(format!(
            "❌ {} has {} unrecognised part(s) (strict mode: --strict / FARM_STRICT):\n{}",
            path.display(),
            lines.len(),
            lines.join("\n")
        ));
    }

    if !REPORTED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "{}: {} has {} unrecognised part(s), ignored (use --strict to fail):",
            warning_prefix(),
            path.display(),
            lines.len()
        );
        for line in &lines {
            eprintln!("{line}");
        }
    }

    Ok(plan)
}

/// Warn about goals no machine can run (farm ADR 0004 §5); an error in strict
/// mode. A warning otherwise, because the other goals are fine.
pub(crate) fn check_hosts(path: &Path, plan: &ParsedPlan) -> Result<(), String> {
    let conflicts = farm::plan::host_conflicts(plan);
    if conflicts.is_empty() {
        return Ok(());
    }
    if STRICT.load(Ordering::Relaxed) {
        let lines: Vec<String> = conflicts.iter().map(|c| format!("  {}", c.message())).collect();
        return Err(format!(
            "❌ {} has {} goal(s) no machine can run (strict mode: --strict / FARM_STRICT):\n{}",
            path.display(),
            lines.len(),
            lines.join("\n")
        ));
    }
    for conflict in &conflicts {
        eprintln!("{}: {}: {}", warning_prefix(), path.display(), conflict.message());
    }
    Ok(())
}

/// `warning`, in yellow on a colour terminal.
fn warning_prefix() -> &'static str {
    if std::io::IsTerminal::is_terminal(&std::io::stderr()) && std::env::var_os("NO_COLOR").is_none() {
        "\x1b[33mwarning\x1b[0m"
    } else {
        "warning"
    }
}

/// Whether the Farmfile refers to `FARM_TARGET` (as `$FARM_TARGET`,
/// `${FARM_TARGET}`, `%FARM_TARGET%` or by name), which used to hold the goal.
fn mentions_farm_target(content: &str) -> bool {
    content.match_indices("FARM_TARGET").any(|(i, _)| {
        let after = content[i + "FARM_TARGET".len()..].chars().next();
        !after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn farm_target_mentions() {
        assert!(mentions_farm_target("work: echo $FARM_TARGET"));
        assert!(mentions_farm_target("work: echo ${FARM_TARGET}/x"));
        assert!(mentions_farm_target("work: echo %FARM_TARGET%"));
        assert!(!mentions_farm_target("work: echo $FARM_GOAL"));
        assert!(!mentions_farm_target("work: echo $FARM_TARGET_DIR"));
    }
}
