//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Build Graph/DAG
//! Represents the build process as a directed acyclic graph (DAG).
//! Would need to represent the dependency tree (prepare -> build -> test)
//! Could use something like petgraph crate for dependency resolution
//! Validates that there are no circular dependencies

mod hints;
mod hosts;
mod order;
mod shared;
mod tree;

use std::collections::HashMap;
use std::sync::Arc;
use petgraph::graph::DiGraph;
use crate::vendor::parse::{CacheConfig, ProfileDecl, TargetDecl};
pub use hints::no_input_hint;
pub use hosts::{host_conflicts, HostConflict};
pub use shared::SharedEffect;
pub use crate::{env::CapturedEnv, stage::Stage, task::{Task as RuntimeTask, Exec}};

pub type Variant = String;
pub type Label = String;
pub type Tag = String;
pub type Shell = String;

/// The task that runs `command` (a `work:` line or block, or a `probe:`).
pub fn shell_exec(command: &str) -> Exec {
    // Run shell commands through a shell to support variable expansion
    // On Unix: /bin/sh -c "command"
    // On Windows: cmd /C "command"
    //
    // Multi-line scripts (bare `work:` blocks) run with `-e` so a
    // failing line fails the operation instead of being silently
    // followed by the next line (Makefile-recipe semantics).
    // TODO: Windows `cmd /C` does not run multi-line scripts; needs a
    //       temp .cmd file or PowerShell for multi-line `work:` blocks.
    #[cfg(unix)]
    let args = if command.contains('\n') {
        vec!["/bin/sh", "-e", "-c", command]
    } else {
        vec!["/bin/sh", "-c", command]
    };
    #[cfg(windows)]
    let args = vec!["cmd", "/C", command];

    Exec::from(args)
}


#[derive(Debug)]
pub struct Plan {
    pub env: CapturedEnv,
    pub globals: HashMap<String, String>,
    pub variants: Vec<Variant>,
    pub stages: Vec<Stage>,
    /// Goal name -> operation labels mapping (for resolving goals to operations)
    goals: HashMap<String, Vec<String>>,
    /// Operation label -> goal name mapping (for display), for goals with
    /// one operation
    goals_by_operation: HashMap<String, String>,
    /// Global cache configuration from `[cache]` section
    pub cache: Option<CacheConfig>,
    /// Targets from the `[target]` section; `None` without one (the only
    /// target is then the host). See [`crate::target`].
    pub targets: Option<Vec<TargetDecl>>,
    /// `[profile.<name>]` sections (farm ADR 0003), in declaration order.
    pub profiles: Vec<ProfileDecl>,
    graph: DiGraph<String, ()>,
}

impl Default for Plan {
    fn default() -> Self {
        Self::new()
    }
}

impl Plan {

    pub fn new() -> Self {
        Self {
            env: CapturedEnv::new(),
            globals: HashMap::new(),
            variants: Vec::new(),
            stages: Vec::new(),
            goals: HashMap::new(),
            goals_by_operation: HashMap::new(),
            cache: None,
            targets: None,
            profiles: Vec::new(),
            graph: DiGraph::new(),
        }
    }

    /// Convert from a parsed plan (from Farmfile) to a runtime execution plan
    pub fn from_parsed(parsed: crate::parser::ParsedPlan) -> Self {
        let mut plan = Self::new();
        
        plan.globals = parsed.globals;
        plan.variants = parsed.variants;
        plan.cache = parsed.cache;
        plan.targets = parsed.targets;
        plan.profiles = parsed.profiles;
        
        // Store both mappings for goal resolution and display
        plan.goals = parsed.goals.clone();
        for (goal_name, operations) in &parsed.goals {
            if let [operation_label] = operations.as_slice() {
                plan.goals_by_operation.insert(operation_label.clone(), goal_name.clone());
            }
        }
        
        // Convert parsed operations to runtime stages
        for parsed_operation in parsed.operations {
            let mut stage = Stage::new(parsed_operation.label.clone());
            stage.depends = parsed_operation.depends;
            stage.help = parsed_operation.help;
            stage.inputs = parsed_operation.inputs;
            stage.outputs = parsed_operation.outputs;
            stage.declared_env = parsed_operation.declared_env;
            stage.requires_host = parsed_operation.requires_host;
            stage.effect = parsed_operation.effect;
            if let Some(probe) = &parsed_operation.probe {
                stage.probe = Some(Arc::new(Box::new(shell_exec(probe))));
            }
            
            // Convert tasks
            for parsed_task in parsed_operation.tasks {
                match parsed_task {
                    crate::parser::ParsedTask::Shell(shell_task) => {
                        stage.add_task(shell_exec(&shell_task.command));
                    }
                }
            }
            
            // Add stage to plan (this will handle graph building)
            let _ = plan.add_stage(stage);
        }
        
        plan
    }

    pub fn get_graph(&self) -> &DiGraph<String, ()> {
        &self.graph
    }

    /// Adds new variants to the global variants list in the plan.
    pub fn add_variants(&mut self, variants: Vec<Variant>) -> Result<(), String> {
        let new_variants: Vec<_> = variants.into_iter()
            .filter(|v| !self.variants.contains(v))
            .collect();
        self.variants.extend(new_variants);
        Ok(())
    }

    /// The goals of the plan (`[goal]` section): goal name → operation labels.
    pub fn goals(&self) -> &HashMap<String, Vec<String>> {
        &self.goals
    }

    /// Returns the number of goals defined in the plan
    pub fn goals_count(&self) -> usize {
        self.goals.len()
    }

    pub fn add_stage(&mut self, stage: Stage) -> Result<(), String> {
        // Check if stage with same label already exists
        for existing_stage in &self.stages {
            if existing_stage.label == stage.label {
                return Err(format!(
                    "Stage '{}' already exists", 
                    stage.label
                ));
            }
        }

        // Add node to graph if it doesn't exist yet
        let node_exists = self.graph.node_indices()
            .any(|i| self.graph[i] == stage.label);
        
        if !node_exists {
            self.graph.add_node(stage.label.clone());
        }

        // Add dependencies to graph
        let mut dependencies = stage.get_depends();
        
        // Add implicit root dependency if no explicit dependencies and not root stage itself
        if dependencies.is_empty() && stage.label != "root" {
            dependencies.push("root".to_string());
        }
        
        // Update the stage's depends field to include implicit dependencies
        let mut updated_stage = stage;
        if !dependencies.is_empty() && updated_stage.depends.is_empty() && updated_stage.label != "root" {
            updated_stage.depends = vec!["root".to_string()];
        }
        
        for dep in &dependencies {
            // Ensure dependency node exists
            let dep_node_exists = self.graph.node_indices()
                .any(|i| self.graph[i] == *dep);
            if !dep_node_exists {
                self.graph.add_node(dep.clone());
            }
            
            let from_node = self.graph.node_indices().find(|i| self.graph[*i] == *dep);
            let to_node = self.graph.node_indices().find(|i| self.graph[*i] == updated_stage.label);

            if let (Some(from_node), Some(to_node)) = (from_node, to_node) {
                // Only add edge if it doesn't already exist
                if self.graph.find_edge(from_node, to_node).is_none() {
                    self.graph.add_edge(from_node, to_node, ());
                }
            }
        }

        self.stages.push(updated_stage);
        Ok(())
    }

    /// Debug function to dump the plan graph with dependencies in a readable format
    pub fn debug_dump_graph(&self) {
        use crate::vendor::log::debug;
        
        debug!("=== Plan Graph Debug Dump ===");
        debug!("Stages: {}", self.stages.len());
        debug!("Graph nodes: {}", self.graph.node_count());
        debug!("Graph edges: {}", self.graph.edge_count());
        
        // Print all stages
        debug!("--- Stages ---");
        for (i, stage) in self.stages.iter().enumerate() {
            debug!("  {}: {} (depends: {:?})", 
                   i, stage.label, stage.depends);
        }
        
        // Print graph structure
        debug!("--- Dependencies Graph ---");
        for node_idx in self.graph.node_indices() {
            let node_name = &self.graph[node_idx];
            let dependencies: Vec<String> = self.graph
                .neighbors_directed(node_idx, petgraph::Direction::Incoming)
                .map(|dep_idx| self.graph[dep_idx].clone())
                .collect();
            
            let dependents: Vec<String> = self.graph
                .neighbors_directed(node_idx, petgraph::Direction::Outgoing)
                .map(|dep_idx| self.graph[dep_idx].clone())
                .collect();
            
            if dependencies.is_empty() && dependents.is_empty() {
                debug!("  {} (no dependencies, no dependents)", node_name);
            } else {
                debug!("  {} <- {:?} -> {:?}", node_name, dependencies, dependents);
            }
        }
        
        // Print DOT format for visualization tools
        debug!("--- DOT Format (for visualization) ---");
        debug!("\n{:?}", petgraph::dot::Dot::with_config(&self.graph, &[petgraph::dot::Config::EdgeNoLabel]));
        
        debug!("=== End Graph Debug Dump ===");
    }

    /// Pretty print the plan graph in a tree-like format
    pub fn pretty_print_graph(&self) -> String {
        self.pretty_print_graph_colored(false)
    }

    /// Pretty print the plan graph in a tree-like format with optional colors
    pub fn pretty_print_graph_colored(&self, use_colors: bool) -> String {
        format!("📋 Plan Dependency Graph (goal → dependencies; runs bottom-up):\n{}", self.render_tree(false, use_colors))
    }

    pub fn pretty_print_graph_verbose(&self) -> String {
        self.pretty_print_graph_verbose_colored(true) // verbose always uses colors when available
    }

    pub fn pretty_print_graph_verbose_colored(&self, use_colors: bool) -> String {
        format!("📋 Plan Dependency Graph (goal → dependencies; runs bottom-up, verbose):\n{}", self.render_tree(true, use_colors))
    }

}

impl std::fmt::Display for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Plan with {} stages", self.stages.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_add_duplicate_stage_labels() {
        let mut plan = Plan::new();
        
        // Create two stages with same label
        let stage1 = Stage::new("build".to_string());
        let stage2 = Stage::new("build".to_string());
        
        // First should be added successfully, second should fail
        assert!(plan.add_stage(stage1).is_ok());
        let result = plan.add_stage(stage2);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("already exists"));
        
        assert_eq!(plan.stages.len(), 1);
    }

    #[test]
    fn test_add_stage_with_same_label() {
        let mut plan = Plan::new();
        
        // Create two stages with same label
        let stage1 = Stage::new("build".to_string());
        let stage2 = Stage::new("build".to_string());
        
        // First should be added successfully
        assert!(plan.add_stage(stage1).is_ok());
        
        // Second should fail due to duplicate label
        let result = plan.add_stage(stage2);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("already exists"));
        
        assert_eq!(plan.stages.len(), 1);
    }

    #[test]
    fn test_add_stages_with_different_labels() {
        let mut plan = Plan::new();
        
        // Create stages with different labels
        let stage1 = Stage::new("build".to_string());
        let stage2 = Stage::new("test".to_string());
        
        // Both should be added successfully (different labels)
        assert!(plan.add_stage(stage1).is_ok());
        assert!(plan.add_stage(stage2).is_ok());
        
        assert_eq!(plan.stages.len(), 2);
    }

    #[test]
    fn test_debug_graph_functions() {
        let mut plan = Plan::new();
        
        // Create a simple dependency chain: prepare -> build -> test
        let prepare = Stage::new("prepare".to_string());

        
        let mut build = Stage::new("build".to_string());

        build.depends = vec!["prepare".to_string()];
        
        let mut test = Stage::new("test".to_string());

        test.depends = vec!["build".to_string()];
        
        plan.add_stage(prepare).unwrap();
        plan.add_stage(build).unwrap();
        plan.add_stage(test).unwrap();
        
        // Test debug dump (this will only output if logging is enabled)
        plan.debug_dump_graph();
        
        // Test pretty print
        let graph_str = plan.pretty_print_graph();
        println!("Graph output:\n{}", graph_str);
        
        // Verify the graph contains our stages
        assert!(graph_str.contains("prepare"));
        assert!(graph_str.contains("build"));
        assert!(graph_str.contains("test"));
        // Variants are no longer displayed in graphs
    }

    #[test]
    fn test_debug_graph_with_logger() {
        // Initialize logger for this test
        let _ = env_logger::builder().is_test(true).try_init();
        
        let mut plan = Plan::new();
        
        // Create a more complex dependency scenario
        let prepare = Stage::new("prepare".to_string());

        
        let mut build = Stage::new("build".to_string());

        build.depends = vec!["prepare".to_string()];
        
        let mut test = Stage::new("test".to_string());

        test.depends = vec!["prepare".to_string(), "build".to_string()];
        
        plan.add_stage(prepare).unwrap();
        plan.add_stage(build).unwrap();
        plan.add_stage(test).unwrap();
        
        // This should output debug logs
        plan.debug_dump_graph();
        
        // Also test pretty print
        let graph_str = plan.pretty_print_graph();
        println!("Complete dependency graph:\n{}", graph_str);
        
        // Verify structure
        assert_eq!(plan.stages.len(), 3);
        assert!(graph_str.contains("prepare"));
    }

    #[test]
    fn test_pretty_print_complex_graph() {
        let mut plan = Plan::new();
        
        // Create a more complex dependency scenario with multiple branches
        let prepare = Stage::new("prepare".to_string());

        
        let mut build = Stage::new("build".to_string());

        build.depends = vec!["prepare".to_string()];
        
        let mut test = Stage::new("test".to_string());

        test.depends = vec!["build".to_string()];
        
        let mut package = Stage::new("package".to_string());

        package.depends = vec!["build".to_string()];
        
        let mut deploy = Stage::new("deploy".to_string());

        deploy.depends = vec!["package".to_string(), "test".to_string()];
        
        plan.add_stage(prepare).unwrap();
        plan.add_stage(build).unwrap();
        plan.add_stage(test).unwrap();
        plan.add_stage(package).unwrap();
        plan.add_stage(deploy).unwrap();
        
        let graph_str = plan.pretty_print_graph();
        println!("Complex dependency graph:\n{}", graph_str);
        
        // Verify the graph contains all our stages
        assert!(graph_str.contains("prepare"));
        assert!(graph_str.contains("build"));
        assert!(graph_str.contains("test"));
        assert!(graph_str.contains("package"));
        assert!(graph_str.contains("deploy"));
        // Variants are no longer displayed in graphs
    }

    #[test]
    fn test_pretty_print_multiple_roots() {
        let mut plan = Plan::new();
        
        // Create multiple root nodes to test tree formatting
        let prepare_a = Stage::new("prepare-a".to_string());

        
        let prepare_b = Stage::new("prepare-b".to_string());

        
        let mut build_a = Stage::new("build-a".to_string());

        build_a.depends = vec!["prepare-a".to_string()];
        
        let mut build_b = Stage::new("build-b".to_string());

        build_b.depends = vec!["prepare-b".to_string()];
        
        let mut final_stage = Stage::new("final".to_string());

        final_stage.depends = vec!["build-a".to_string(), "build-b".to_string()];
        
        plan.add_stage(prepare_a).unwrap();
        plan.add_stage(prepare_b).unwrap();
        plan.add_stage(build_a).unwrap();
        plan.add_stage(build_b).unwrap();
        plan.add_stage(final_stage).unwrap();
        
        let graph_str = plan.pretty_print_graph();
        println!("Multiple roots dependency graph:\n{}", graph_str);
        
        // Verify the graph contains all our stages
        assert!(graph_str.contains("prepare-a"));
        assert!(graph_str.contains("prepare-b"));
        assert!(graph_str.contains("build-a"));
        assert!(graph_str.contains("build-b"));
        assert!(graph_str.contains("final"));
    }
}
