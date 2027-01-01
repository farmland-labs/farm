//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Effects several goals pull in (farm ADR 0002 §8). Run in parallel, for
//! example as pipeline stages on different machines, each of those goals
//! can run the effect at the same time. farm cannot synchronize separate
//! runs; it only points the case out.

use std::collections::{BTreeSet, HashSet};

use super::Plan;

/// An effect reached from more than one goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedEffect {
    /// The effect's operation label.
    pub effect: String,
    /// The goals that run it, sorted; operation labels when the Farmfile
    /// has no `[goal]` section.
    pub goals: Vec<String>,
}

impl SharedEffect {
    /// The hint shown by `farm plan` and when the effect runs.
    pub fn hint(&self) -> String {
        format!(
            "effect '{}' is pulled in by several goals ({}). Run in parallel, for example as \
             pipeline stages, they can run it at the same time; farm cannot prevent that. \
             Make '{}' safe to run concurrently (a lock, idempotent steps), or run it once before them.",
            self.effect,
            self.goals.join(", "),
            self.effect
        )
    }
}

impl Plan {
    /// Effects that more than one goal runs, in Farmfile order. Goals are
    /// the `[goal]` section, or the top-level operations without one.
    pub fn shared_effects(&self) -> Vec<SharedEffect> {
        let entries: Vec<(&str, String)> = if self.goals.is_empty() {
            self.top_level().into_iter().map(|op| (op, op.to_string())).collect()
        } else {
            // One entry per listed operation; the goal counts once below.
            self.goals
                .iter()
                .flat_map(|(goal, ops)| ops.iter().map(move |op| (op.as_str(), goal.clone())))
                .collect()
        };
        let reach: Vec<(String, HashSet<&str>)> =
            entries.into_iter().map(|(op, name)| (name, self.closure(op))).collect();

        self.stages
            .iter()
            .filter(|s| s.effect)
            .filter_map(|s| {
                let goals: BTreeSet<String> = reach
                    .iter()
                    .filter(|(_, ops)| ops.contains(s.label.as_str()))
                    .map(|(name, _)| name.clone())
                    .collect();
                (goals.len() > 1).then(|| SharedEffect { effect: s.label.clone(), goals: goals.into_iter().collect() })
            })
            .collect()
    }

    /// `label` and everything it runs first.
    pub(super) fn closure(&self, label: &str) -> HashSet<&str> {
        let mut seen = HashSet::new();
        let mut todo = vec![label];
        while let Some(op) = todo.pop() {
            if let Some(stage) = self.stages.iter().find(|s| s.label == op) {
                if seen.insert(stage.label.as_str()) {
                    todo.extend(stage.depends.iter().map(String::as_str));
                }
            }
        }
        seen
    }
}

#[cfg(test)]
mod tests {
    use crate::stage::Stage;
    use super::{Plan, SharedEffect};

    fn stage(label: &str, depends: &[&str], effect: bool) -> Stage {
        let mut s = Stage::new(label.to_string());
        s.depends = depends.iter().map(|d| d.to_string()).collect();
        s.effect = effect;
        s
    }

    fn plan(stages: Vec<Stage>, goals: &[(&str, &str)]) -> Plan {
        let mut plan = Plan::new();
        for s in stages {
            plan.add_stage(s).unwrap();
        }
        for (goal, op) in goals {
            plan.goals.insert(goal.to_string(), op.split(", ").map(str::to_string).collect());
            plan.goals_by_operation.insert(op.to_string(), goal.to_string());
        }
        plan
    }

    #[test]
    fn an_effect_under_two_goals_is_shared() {
        let plan = plan(
            vec![
                stage("b", &[], false),
                stage("deploy", &["b"], true),
                stage("postflight", &["deploy"], false),
                stage("smoke", &["deploy"], false),
            ],
            &[("postflight", "postflight"), ("smoke", "smoke"), ("deploy", "deploy")],
        );
        let shared = plan.shared_effects();
        assert_eq!(
            shared,
            vec![SharedEffect { effect: "deploy".into(), goals: vec!["deploy".into(), "postflight".into(), "smoke".into()] }]
        );
        assert!(shared[0].hint().contains("safe to run concurrently"));
    }

    #[test]
    fn an_effect_under_two_entries_of_one_goal_is_not_shared() {
        let stages = || vec![stage("deploy", &[], true), stage("a", &["deploy"], false), stage("b", &["deploy"], false)];
        assert!(plan(stages(), &[("all", "a, b")]).shared_effects().is_empty());
        let shared = plan(stages(), &[("all", "a, b"), ("b", "b")]).shared_effects();
        assert_eq!(shared[0].goals, ["all", "b"]);
    }

    #[test]
    fn a_chain_of_one_goal_is_not_shared() {
        let plan = plan(
            vec![stage("deploy", &[], true), stage("postflight", &["deploy"], false)],
            &[("postflight", "postflight")],
        );
        assert!(plan.shared_effects().is_empty());
    }

    #[test]
    fn without_goals_top_level_operations_count() {
        let plan = plan(
            vec![stage("deploy", &[], true), stage("a", &["deploy"], false), stage("c", &["deploy"], false)],
            &[],
        );
        assert_eq!(plan.shared_effects()[0].goals, vec!["a".to_string(), "c".to_string()]);
    }
}
