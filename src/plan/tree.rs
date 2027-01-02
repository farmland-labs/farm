//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm plan` tree: each top-level goal (nothing depends on it) with the
//! operations it runs underneath, in `after:` order.
//!
//! ```text
//! all      -> build-all    # Build all release targets
//! ├─ audit                 # Check known vulnerabilities
//! └─ linux -> build-linux  # Build linux release targets
//!    ├─ build-linux-amd64 io
//!    └─ build-linux-arm64 io
//! ```
//!
//! A line reads goal, its flags, the operation behind it (left out when
//! both have the same name) and its help. The columns are aligned across
//! the tree. The flags tell whether the operation can be skipped:
//!
//! - `i`: `input:` declared, `o`: `output:` declared, `-` for the missing
//!   one; no letters when neither is. `io` is cached, `i-` runs when its
//!   inputs change, `-o` and no letters always run.
//! - `*`: needed by several goals; expanded at its first appearance and
//!   marked afterwards.

use std::collections::HashSet;

use colored::*;

use super::Plan;

/// Explains the flags, printed above the tree.
const LEGEND: &str = "   flags: i input, o output (io = cached, i- = runs when inputs change, otherwise always runs), e effect (ep = with probe), * expanded above\n";

/// One printed line, before alignment.
struct Row {
    /// Tree connectors in front of the name.
    tree: String,
    /// Goal name, or the operation label when no goal names it.
    name: String,
    /// `true` when `name` is a goal.
    is_goal: bool,
    /// The operation, when it differs from `name`.
    operation: Option<String>,
    /// Cache flags, `io` / `i-` / `-o` / empty, plus `*` when expanded above.
    flags: String,
    help: Option<String>,
    /// Task commands in verbose mode, with their tree prefix.
    commands: Vec<String>,
}

impl Row {
    /// Uncolored width of the name column.
    fn name_width(&self) -> usize {
        let flags = if self.flags.is_empty() { 0 } else { 1 + self.flags.len() };
        self.tree.chars().count() + self.name.chars().count() + flags
    }

    /// Uncolored text of the operation column.
    fn operation_column(&self) -> String {
        self.operation.as_deref().map(|op| format!("-> {op}")).unwrap_or_default()
    }
}

impl Plan {
    /// Operations nothing depends on, in Farmfile order.
    pub(super) fn top_level(&self) -> Vec<&str> {
        let depended_on: HashSet<&str> =
            self.stages.iter().flat_map(|s| s.depends.iter().map(String::as_str)).collect();
        self.stages
            .iter()
            .map(|s| s.label.as_str())
            .filter(|label| *label != "root" && !depended_on.contains(label))
            .collect()
    }

    /// What `label` runs first, in `after:` order.
    fn dependencies_of(&self, label: &str) -> Vec<&str> {
        self.stages
            .iter()
            .find(|s| s.label == label)
            .map(|s| s.depends.iter().map(String::as_str).filter(|d| *d != "root").collect())
            .unwrap_or_default()
    }

    fn collect_rows(&self, label: &str, tree: String, below: String, verbose: bool, expanded: &mut HashSet<String>, rows: &mut Vec<Row>) {
        let stage = self.stages.iter().find(|s| s.label == label);
        let goal = self.goals_by_operation.get(label);
        let seen = !expanded.insert(label.to_string());
        let children = if seen { Vec::new() } else { self.dependencies_of(label) };

        let commands = match (verbose && !seen, stage) {
            (true, Some(stage)) => {
                let bar = if children.is_empty() { "  " } else { "│ " };
                let indent = format!("{below}{bar}   ");
                stage
                    .tasks
                    .iter()
                    .flat_map(|t| t.label().lines().map(|l| format!("{indent}{l}")).collect::<Vec<_>>())
                    .collect()
            }
            _ => Vec::new(),
        };
        rows.push(Row {
            tree,
            name: goal.cloned().unwrap_or_else(|| label.to_string()),
            is_goal: goal.is_some(),
            operation: goal.filter(|g| g.as_str() != label).map(|_| label.to_string()),
            flags: format!("{}{}", stage.map_or("", |s| s.flags()), if seen { "*" } else { "" }),
            help: stage.and_then(|s| s.help.clone()),
            commands,
        });

        self.collect_children(&children, &below, verbose, expanded, rows);
    }

    /// The rows of `children`, below a row whose own prefix is `below`.
    fn collect_children(&self, children: &[&str], below: &str, verbose: bool, expanded: &mut HashSet<String>, rows: &mut Vec<Row>) {
        for (i, child) in children.iter().enumerate() {
            let last = i + 1 == children.len();
            let (connector, indent) = if last { ("└─ ", "   ") } else { ("├─ ", "│  ") };
            self.collect_rows(child, format!("{below}{connector}"), format!("{below}{indent}"), verbose, expanded, rows);
        }
    }

    /// The tree as text, colored when `use_colors`.
    pub(super) fn render_tree(&self, verbose: bool, use_colors: bool) -> String {
        let mut rows = Vec::new();
        let mut expanded = HashSet::new();
        // Goals with several operations first (farm ADR 0004): the goal, then
        // its operations in the order they run. Other goals are shown at
        // their operation.
        let mut lists: Vec<_> = self.goals.iter().filter(|(_, ops)| ops.len() > 1).collect();
        lists.sort();
        for (goal, operations) in &lists {
            rows.push(Row {
                tree: String::new(),
                name: goal.to_string(),
                is_goal: true,
                operation: None,
                flags: String::new(),
                help: None,
                commands: Vec::new(),
            });
            let in_order: Vec<String> = match self.run_order(operations, true) {
                Ok(stages) => stages.into_iter().map(|s| s.label).collect(),
                Err(_) => operations.to_vec(),
            };
            let children: Vec<&str> = in_order.iter().map(String::as_str).collect();
            self.collect_children(&children, "", verbose, &mut expanded, &mut rows);
        }
        for label in self.top_level() {
            // Already shown below a goal's list.
            if expanded.contains(label) {
                continue;
            }
            self.collect_rows(label, String::new(), String::new(), verbose, &mut expanded, &mut rows);
        }
        if rows.is_empty() {
            return "  (empty graph)\n".to_string();
        }

        // The operation column lines up across the rows that have one, the
        // help column across the rows with help; plain leaves do not widen
        // either.
        let name_width = rows
            .iter()
            .filter(|r| !r.operation_column().is_empty())
            .map(Row::name_width)
            .max()
            .unwrap_or(0);
        let before_help = |row: &Row| match row.operation_column().chars().count() {
            0 => row.name_width(),
            n => name_width + 1 + n,
        };
        let help_at = rows.iter().filter(|r| r.help.is_some()).map(before_help).max().unwrap_or(0);

        let mut out = if use_colors { LEGEND.dimmed().to_string() } else { LEGEND.to_string() };
        out.push('\n');
        for row in &rows {
            let name = match (row.is_goal, use_colors) {
                (true, true) => row.name.yellow().bold().to_string(),
                _ => row.name.clone(),
            };
            let flags = if use_colors { row.flags.dimmed().to_string() } else { row.flags.clone() };
            let op = row.operation_column();
            let sep = if row.flags.is_empty() { "" } else { " " };
            let mut line = format!("{}{name}{sep}{flags}", row.tree);
            if !op.is_empty() {
                line.push_str(&" ".repeat(name_width - row.name_width() + 1));
                line.push_str(&op);
            }
            if let Some(help) = &row.help {
                let help = format!("# {help}");
                line.push_str(&" ".repeat(help_at - before_help(row) + 2));
                line.push_str(&if use_colors { help.dimmed().to_string() } else { help });
            }
            out.push_str(&line);
            out.push('\n');
            for cmd in &row.commands {
                out.push_str(cmd);
                out.push('\n');
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::stage::Stage;
    use super::Plan;

    fn stage(label: &str, depends: &[&str], help: Option<&str>) -> Stage {
        let mut s = Stage::new(label.to_string());
        s.depends = depends.iter().map(|d| d.to_string()).collect();
        s.help = help.map(str::to_string);
        s
    }

    fn plan(stages: Vec<Stage>, goals: &[(&str, &str)]) -> Plan {
        let mut plan = Plan::new();
        for s in stages {
            plan.add_stage(s).unwrap();
        }
        for (goal, op) in goals {
            let ops: Vec<String> = op.split(", ").map(str::to_string).collect();
            if ops.len() == 1 {
                plan.goals_by_operation.insert(op.to_string(), goal.to_string());
            }
            plan.goals.insert(goal.to_string(), ops);
        }
        plan
    }

    #[test]
    fn goals_are_shown_top_down_with_all_dependencies() {
        let io = |mut s: Stage, i: bool, o: bool| {
            if i { s.inputs = vec!["src/**".into()]; }
            if o { s.outputs = vec!["dist/x".into()]; }
            s
        };
        let plan = plan(
            vec![
                stage("audit", &[], Some("Check deps")),
                io(stage("win-amd64", &[], None), false, true),
                stage("build-windows", &["win-amd64"], Some("Windows")),
                io(stage("lin-amd64", &[], None), true, true),
                stage("build-linux", &["lin-amd64"], Some("Linux")),
                stage("build-all", &["audit", "build-linux", "build-windows"], Some("Everything")),
                io(stage("clean", &[], None), true, false),
            ],
            &[("audit", "audit"), ("all", "build-all"), ("windows", "build-windows"), ("linux", "build-linux")],
        );
        let expected = "   flags: i input, o output (io = cached, i- = runs when inputs change, otherwise always runs), e effect (ep = with probe), * expanded above

all        -> build-all      # Everything
├─ audit                     # Check deps
├─ linux   -> build-linux    # Linux
│  └─ lin-amd64 io
└─ windows -> build-windows  # Windows
   └─ win-amd64 -o
clean i-
";
        assert_eq!(plan.render_tree(false, false), expected);
    }

    #[test]
    fn a_goal_with_several_operations_lists_them_in_run_order() {
        let plan = plan(
            vec![
                stage("build", &[], None),
                stage("linux", &["build"], Some("Linux")),
                stage("windows", &["build"], None),
                stage("lint", &[], None),
            ],
            &[("deploy", "windows, linux"), ("lin", "linux")],
        );
        let expected = "   flags: i input, o output (io = cached, i- = runs when inputs change, otherwise always runs), e effect (ep = with probe), * expanded above

deploy
├─ windows
│  └─ build
└─ lin -> linux  # Linux
   └─ build *
lint
";
        assert_eq!(plan.render_tree(false, false), expected);
    }

    #[test]
    fn shared_operations_are_expanded_once() {
        let plan = plan(
            vec![
                stage("prepare", &[], None),
                stage("build", &["prepare"], None),
                stage("test", &["build"], None),
                stage("package", &["build"], None),
                stage("deploy", &["package", "test"], None),
            ],
            &[],
        );
        let expected = "   flags: i input, o output (io = cached, i- = runs when inputs change, otherwise always runs), e effect (ep = with probe), * expanded above

deploy
├─ package
│  └─ build
│     └─ prepare
└─ test
   └─ build *
";
        assert_eq!(plan.render_tree(false, false), expected);
    }

    #[test]
    fn verbose_lists_commands() {
        let mut build = stage("build", &[], Some("Build"));
        build.add_task(crate::task::Exec::from(vec!["sh", "-c", "cargo build\n&& cargo doc"]));
        let plan = plan(vec![build, stage("test", &["build"], None)], &[]);
        let out = plan.render_tree(true, false);
        let expected = "   flags: i input, o output (io = cached, i- = runs when inputs change, otherwise always runs), e effect (ep = with probe), * expanded above

test
└─ build  # Build
        sh -c cargo build
        && cargo doc
";
        assert_eq!(out, expected, "every command line is indented");
    }
}
