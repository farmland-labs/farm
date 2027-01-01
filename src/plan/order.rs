//! SPDX-License-Identifier: MIT OR Apache-2.0

//! The order a run executes operations in (farm ADR 0004 §2).
//!
//! The requested operations run in the order listed, each after what it
//! requires (`after:`). `after:` wins over the list: when an entry requires
//! a later one, the later one runs first.

use std::collections::HashSet;

use petgraph::algo::toposort;

use super::Plan;
use crate::stage::Stage;

impl Plan {
    /// Resolve the execution order for the requested `operations` based on
    /// dependencies. With `only`, their dependencies are left out; `after:`
    /// still decides the order between the operations themselves.
    pub fn run_order(&self, operations: &[String], only: bool) -> Result<Vec<Stage>, String> {
        // Find the requested stages (variants are no longer used for filtering)
        if let Some(missing) = operations.iter().find(|label| !self.stages.iter().any(|stage| stage.label == **label)) {
            return Err(format!("Operation '{}' not found", missing));
        }

        // Use the plan's graph to get topological order
        let topo_order = toposort(self.get_graph(), None)
            .map_err(|_| "Circular dependency detected in plan")?;

        // One entry after the other: what it requires, then the entry,
        // without what already runs for an earlier one.
        let mut execution_order: Vec<Stage> = Vec::new();
        let mut placed: HashSet<&str> = HashSet::new();
        for label in operations {
            let required = self.closure(label);
            // Filter topological order to only include required stages
            for node_idx in &topo_order {
                let node_name = self.get_graph()[*node_idx].as_str();
                if !required.contains(node_name) || (only && !operations.iter().any(|op| op == node_name)) {
                    continue;
                }
                // Find the matching stage
                if let Some(stage) = self.stages.iter().find(|s| s.label == node_name) {
                    if placed.insert(node_name) {
                        execution_order.push(stage.clone());
                    }
                }
            }
        }

        Ok(execution_order)
    }
}

#[cfg(test)]
mod tests {
    use crate::plan::Plan;
    use crate::stage::Stage;

    fn plan(stages: &[(&str, &[&str])]) -> Plan {
        let mut plan = Plan::new();
        for (label, depends) in stages {
            let mut stage = Stage::new(label.to_string());
            stage.depends = depends.iter().map(|d| d.to_string()).collect();
            plan.add_stage(stage).unwrap();
        }
        plan
    }

    fn order(plan: &Plan, operations: &[&str], only: bool) -> Vec<String> {
        let operations: Vec<String> = operations.iter().map(|o| o.to_string()).collect();
        plan.run_order(&operations, only).unwrap().into_iter().map(|s| s.label).collect()
    }

    /// The example of the ADR, in both list orders.
    #[test]
    fn entries_run_in_list_order_after_what_they_require() {
        let plan = plan(&[("sign", &[]), ("windows", &["build", "sign"]), ("linux", &["build"]), ("build", &[])]);
        assert_eq!(order(&plan, &["linux", "windows"], false), ["build", "linux", "sign", "windows"]);
        let reversed = order(&plan, &["windows", "linux"], false);
        assert_eq!(reversed[2..], ["windows", "linux"], "{reversed:?}");
        assert_eq!(order(&plan, &["windows"], false).len(), 3, "a list order is not a dependency");
    }

    #[test]
    fn after_wins_over_the_list() {
        let plan = plan(&[("a", &["x"]), ("x", &["b"]), ("b", &[])]);
        assert_eq!(order(&plan, &["a", "b"], false), ["b", "x", "a"]);
        // `--only`: without `x`, but `a` still runs after `b`.
        assert_eq!(order(&plan, &["a", "b"], true), ["b", "a"]);
    }

    #[test]
    fn only_runs_every_listed_operation() {
        let plan = plan(&[("build", &[]), ("a", &["build"]), ("b", &["build"])]);
        assert_eq!(order(&plan, &["b", "a"], true), ["b", "a"]);
        assert_eq!(order(&plan, &["a"], true), ["a"]);
        assert!(plan.run_order(&["nope".to_string()], true).is_err());
    }
}
