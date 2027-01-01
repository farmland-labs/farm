//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm plan` command.

use std::path::{Path, PathBuf};

use crate::cmd::structure;
use farm::vendor::log::info;
use colored::*;

pub(crate) fn handle_plan_command(farmfile: PathBuf, variant: Option<String>, format: String, verbose: bool, profile: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    // Machine output for untrusted Farmfiles: own reading and checks.
    if format == "structure" {
        return handle_structure(&farmfile);
    }

    // Read and parse the Farmfile
    let content = std::fs::read_to_string(&farmfile)
        .map_err(|e| format!("❌ Failed to read config file {}: {}", farmfile.display(), e))?;
    
    info!("Reading Farmfile: {}", farmfile.display());
    
    let plan = match crate::cmd::farmfile::parse_farmfile(&farmfile, &content)
        .and_then(|plan| crate::cmd::farmfile::check_hosts(&farmfile, &plan).map(|()| plan))
    {
        Ok(plan) => plan,
        Err(e) => {
            // Display our rich error message with line numbers and context
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    info!("Parsed plan with {} operations and {} variants", 
                   plan.operations.len(), plan.variants.len());
    
    if let Some(ref variant_filter) = variant {
        info!("Filtering by variant: {}", variant_filter);
    }
    
    info!("Displaying plan in '{}' format (verbose: {})", format, verbose);

    // Convert parser plan to runtime plan to get proper dependency graph
    let runtime_plan = farm::plan::Plan::from_parsed(plan.clone());
    
    // Build goals lookup: operation -> goal name, for goals with one operation
    let goals_by_operation: std::collections::HashMap<&str, &str> = plan.goals.iter()
        .filter_map(|(goal, ops)| match ops.as_slice() {
            [op] => Some((op.as_str(), goal.as_str())),
            _ => None,
        })
        .collect();
    
    // `[target]` names, or the host when there is no section
    let targets_str = match &plan.targets {
        Some(targets) => targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "),
        None => "host only (no [target] section)".to_string(),
    };

    // Check if we should use colors (TTY check)
    let use_colors = std::io::IsTerminal::is_terminal(&std::io::stdout());
    
    match format.as_str() {
        "tree" => {
            // Show header information from parser plan
            let variants_str = if plan.variants.is_empty() { 
                "default".to_string() 
            } else { 
                plan.variants.join(", ") 
            };
            
            // Format values with bold if terminal supports it
            let farmfile_val = if use_colors { farmfile.display().to_string().bold().to_string() } else { farmfile.display().to_string() };
            let variants_val = if use_colors { variants_str.bold().to_string() } else { variants_str };
            let targets_val = if use_colors { targets_str.bold().to_string() } else { targets_str.clone() };
            let ops_val = if use_colors { plan.operations.len().to_string().bold().to_string() } else { plan.operations.len().to_string() };
            let goals_val = if use_colors { plan.goals.len().to_string().bold().to_string() } else { plan.goals.len().to_string() };
            
            println!("📋 Farmland Plan:");
            println!();
            println!("   Farmfile:   {}", farmfile_val);
            println!("   Variants:   {}", variants_val);
            println!("   Targets:    {}", targets_val);
            println!("   Operations: {}", ops_val);
            println!("   Goals:      {}", goals_val);
            print_profile(&plan.profiles, profile);
            println!();
            
            if verbose {
                println!("{}", runtime_plan.pretty_print_graph_verbose_colored(use_colors));
            } else {
                println!("{}", runtime_plan.pretty_print_graph_colored(use_colors));
            }
            print_shared_effects(&runtime_plan);
        }
        "list" => {
            let variants_str = if plan.variants.is_empty() { 
                "default".to_string() 
            } else { 
                plan.variants.join(", ") 
            };
            
            // Format values with bold if terminal supports it
            let farmfile_val = if use_colors { farmfile.display().to_string().bold().to_string() } else { farmfile.display().to_string() };
            let variants_val = if use_colors { variants_str.bold().to_string() } else { variants_str };
            let targets_val = if use_colors { targets_str.bold().to_string() } else { targets_str.clone() };
            let ops_val = if use_colors { plan.operations.len().to_string().bold().to_string() } else { plan.operations.len().to_string() };
            let goals_val = if use_colors { plan.goals.len().to_string().bold().to_string() } else { plan.goals.len().to_string() };
            
            println!("📋 Farmland Plan:");
            println!();
            println!("   Farmfile:   {}", farmfile_val);
            println!("   Variants:   {}", variants_val);
            println!("   Targets:    {}", targets_val);
            println!("   Operations: {}", ops_val);
            println!("   Goals:      {}", goals_val);
            print_profile(&plan.profiles, profile);
            println!();
            // Goals with several operations (farm ADR 0004); the others are
            // shown at their operation below
            let mut lists: Vec<_> = plan.goals.iter().filter(|(_, ops)| ops.len() > 1).collect();
            lists.sort();
            for (goal, ops) in &lists {
                let goal = if use_colors { goal.yellow().bold().to_string() } else { goal.to_string() };
                println!("  {} -> {}", goal, ops.join(", "));
            }
            if !lists.is_empty() {
                println!();
            }
            for (i, stage) in plan.operations.iter().enumerate() {
                let depends_str = if stage.depends.is_empty() {
                    "none".to_string()
                } else {
                    stage.depends.join(", ")
                };
                
                // `  # <help>` suffix from the operation's `help:` line
                let help_str = match stage.help.as_deref() {
                    Some(help) if use_colors => format!("  {}", format!("# {help}").dimmed()),
                    Some(help) => format!("  # {help}"),
                    None => String::new(),
                };

                // `goal -> operation`, or just the goal when both share a name (bold)
                if let Some(goal_name) = goals_by_operation.get(stage.label.as_str()) {
                    let goal = if use_colors { goal_name.yellow().bold().to_string() } else { goal_name.to_string() };
                    let op = if *goal_name == stage.label { String::new() } else { format!(" -> {}", stage.label) };
                    println!("  {}. {}{} (depends: {}){}", i + 1, goal, op, depends_str, help_str);
                } else {
                    println!("  {}. {} (depends: {}){}", i + 1, stage.label, depends_str, help_str);
                }
                if !stage.tasks.is_empty() {
                    println!("     work: {} task(s)", stage.tasks.len());
                }
                if let Some(pattern) = &stage.requires_host {
                    println!("     requires host: {}", pattern);
                }
                if stage.effect {
                    // `farm run` skips it when it is already done
                    match &stage.probe {
                        Some(probe) => println!("     effect, probe: {}", probe.lines().next().unwrap_or_default()),
                        None => println!("     effect"),
                    }
                }
                println!();
            }
            print_shared_effects(&runtime_plan);
        }
        "dot" => {
            use petgraph::dot::{Dot, Config};
            println!("{:?}", Dot::with_config(plan.get_graph(), &[Config::EdgeNoLabel]));
        }
        "json" => {
            let json = serde_json::to_string_pretty(&plan)
                .map_err(|e| format!("Failed to serialize plan to JSON: {}", e))?;
            println!("{}", json);
        }
        _ => {
            return Err(format!("Unknown format: {}. Use 'tree', 'list', 'dot', 'json', or 'structure'", format).into());
        }
    }
    
    Ok(())
}

/// The declared profiles and the one `farm run` would use here (farm ADR
/// 0003 §2). Nothing without profiles and no profile asked for.
fn print_profile(profiles: &[farm::vendor::parse::ProfileDecl], cli: Option<&str>) {
    use farm::profile::Selection;
    let workspace = std::env::current_dir().unwrap_or_default();
    let run = farm::profile::select_for_run(profiles, cli, &workspace);
    if !profiles.is_empty() {
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        println!("   Profiles:   {}", names.join(", "));
    }
    match &run.selection {
        Selection::Active { name, source } => println!("   Profile:    {name} ({source})"),
        Selection::Refused(why) => println!("   Profile:    none, effects refused: {why}"),
        Selection::None => {}
    }
}

/// Hints for effects without `input:` (farm ADR 0002 §7) and effects
/// several goals pull in (§8).
fn print_shared_effects(plan: &farm::plan::Plan) {
    for label in plan.effects_without_input() {
        println!("⚠️  {}", farm::plan::no_input_hint(label));
    }
    for shared in plan.shared_effects() {
        println!("⚠️  {}", shared.hint());
    }
}

/// `farm plan --format structure`: names only, see [`crate::cmd::structure`].
fn handle_structure(farmfile: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let (bytes, content) = structure::read_farmfile(farmfile)
        .map_err(|e| format!("❌ {}: {}", farmfile.display(), e))?;
    let plan = match crate::cmd::farmfile::parse_farmfile(farmfile, &content) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let structure = structure::structure(&bytes, &plan)
        .map_err(|e| format!("❌ {}: {}", farmfile.display(), e))?;
    println!("{}", serde_json::to_string(&structure)?);
    Ok(())
}
