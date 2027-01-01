//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Goals no machine can run (farm ADR 0004 §5). A run happens on one host,
//! so that host must match the `requires_host:` pattern of every operation
//! in it. Patterns that exclude each other make a goal impossible to run.

use std::collections::{HashMap, HashSet};

use crate::parser::{ParsedOperation, ParsedPlan};
use crate::vendor::protocol::platform::HostPattern;

/// A goal with two operations that need different hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConflict {
    pub goal: String,
    /// The first two operations that exclude each other, in Farmfile order,
    /// each with its `requires_host:` pattern.
    pub operations: [(String, String); 2],
}

impl HostConflict {
    /// The warning shown by `farm plan` and `farm run`.
    pub fn message(&self) -> String {
        let [(a, a_host), (b, b_host)] = &self.operations;
        format!(
            "goal '{}' cannot run on any machine: '{a}' requires host {a_host}, '{b}' requires {b_host}. \
             Put them in separate goals.",
            self.goal
        )
    }
}

/// The goals of `plan` no host can run, sorted by name, each with the first
/// conflict found. Covers the listed operations and what they require.
pub fn host_conflicts(plan: &ParsedPlan) -> Vec<HostConflict> {
    // Most Farmfiles have no operations that exclude each other at all.
    if first_conflict(plan.operations.iter()).is_none() {
        return Vec::new();
    }
    let by_label: HashMap<&str, &ParsedOperation> =
        plan.operations.iter().map(|op| (op.label.as_str(), op)).collect();
    let mut conflicts: Vec<HostConflict> = plan
        .goals
        .iter()
        .filter_map(|(goal, operations)| {
            let mut runs = HashSet::new();
            let mut todo: Vec<&str> = operations.iter().map(String::as_str).collect();
            while let Some(label) = todo.pop() {
                if runs.insert(label) {
                    todo.extend(by_label.get(label).iter().flat_map(|op| op.depends.iter().map(String::as_str)));
                }
            }
            let operations = first_conflict(plan.operations.iter().filter(|op| runs.contains(op.label.as_str())))?;
            Some(HostConflict { goal: goal.clone(), operations })
        })
        .collect();
    conflicts.sort_by(|a, b| a.goal.cmp(&b.goal));
    conflicts
}

/// The first operation whose pattern excludes an earlier one's. Patterns
/// exclude each other when they name a different os or a different arch, so
/// the first operation naming each is all there is to compare with.
fn first_conflict<'a>(operations: impl Iterator<Item = &'a ParsedOperation>) -> Option<[(String, String); 2]> {
    let mut os: Option<(&str, HostPattern)> = None;
    let mut arch: Option<(&str, HostPattern)> = None;
    for op in operations {
        // The parser has checked the pattern.
        let Some(pattern) = op.requires_host.as_deref().and_then(|p| HostPattern::parse(p).ok()) else { continue };
        let differs = |a: Option<&str>, b: Option<&str>| matches!((a, b), (Some(a), Some(b)) if a != b);
        let earlier = os
            .as_ref()
            .filter(|(_, p)| differs(p.os(), pattern.os()))
            .or(arch.as_ref().filter(|(_, p)| differs(p.arch(), pattern.arch())));
        if let Some((label, earlier)) = earlier {
            return Some([(label.to_string(), earlier.to_string()), (op.label.clone(), pattern.to_string())]);
        }
        if os.is_none() && pattern.os().is_some() {
            os = Some((&op.label, pattern.clone()));
        }
        if arch.is_none() && pattern.arch().is_some() {
            arch = Some((&op.label, pattern));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(label, requires_host, after)`, all under the goal `g: <goal>`.
    fn conflicts(goal: &str, operations: &[(&str, &str, &str)]) -> Vec<HostConflict> {
        let mut content = format!("version: 3\n\n[goal]\ng: {goal}\n");
        for (label, host, after) in operations {
            content.push_str(&format!("\n[.{label}]\nwork: x\n"));
            if !host.is_empty() {
                content.push_str(&format!("requires_host: {host}\n"));
            }
            if !after.is_empty() {
                content.push_str(&format!("after: {after}\n"));
            }
        }
        host_conflicts(&crate::vendor::parse::parse_plan(&content).unwrap())
    }

    #[test]
    fn entries_for_different_hosts_conflict() {
        let found = conflicts("a, b", &[("a", "linux-*", ""), ("b", "windows-*", "")]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].operations, [("a".into(), "linux-*".into()), ("b".into(), "windows-*".into())]);
        let message = found[0].message();
        assert!(message.contains("goal 'g'") && message.contains("'a' requires host linux-*"), "{message}");
        // The arch alone is enough.
        assert_eq!(conflicts("a, b", &[("a", "*-x86_64", ""), ("b", "linux-arm64", "")]).len(), 1);
    }

    #[test]
    fn required_operations_count() {
        let operations = [("a", "linux-*", "pre"), ("pre", "", "deep"), ("deep", "macos-*", "")];
        assert_eq!(conflicts("a", &operations).len(), 1);
    }

    /// Compatible with each of two patterns, which exclude each other.
    #[test]
    fn a_wildcard_between_two_hosts_does_not_hide_the_conflict() {
        let operations = [("a", "*-aarch64", ""), ("b", "linux-*", ""), ("c", "macos-*", "")];
        let found = conflicts("a, b, c", &operations);
        assert_eq!(found[0].operations[0].0, "b");
        assert_eq!(found[0].operations[1].0, "c");
    }

    #[test]
    fn hosts_that_fit_together_do_not_conflict() {
        let operations = [("a", "*-arm64", ""), ("b", "darwin-*", ""), ("c", "macos-aarch64", ""), ("d", "*", ""), ("e", "", "")];
        assert!(conflicts("a, b, c, d, e", &operations).is_empty());
        // Different hosts, but not in one goal.
        assert!(conflicts("a", &[("a", "linux-*", ""), ("b", "windows-*", "")]).is_empty());
    }
}
