//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm run` execution command.

use farm::vendor::log::{info, warn};

use crate::cli::Args;

/// Handle the `farm cache` command.
pub(crate) fn handle_execute_command(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    // Read and parse the Farmfile
    let content = std::fs::read_to_string(&args.farmfile)
        .map_err(|e| format!("❌ Failed to read config file {}: {}", args.farmfile.display(), e))?;
    
    let parsed_plan = match crate::cmd::farmfile::parse_farmfile(&args.farmfile, &content) {
        Ok(plan) => plan,
        Err(e) => {
            // Display our rich error message with line numbers and context
            farm::errln!("{}", e);
            std::process::exit(1);
        }
    };

    let plan = farm::plan::Plan::from_parsed(parsed_plan);
    info!("Parsed plan with {} operations", plan.stages.len());
    
    // Resolve variant with precedence: CLI arg > env var > default
    let variant = if args.variant != "default" {
        // CLI argument was explicitly set (not default)
        if let Ok(env_variant) = std::env::var("FARM_VARIANT") {
            warn!("FARM_VARIANT environment variable set to '{}' but command-line argument '--variant {}' takes precedence", 
                  env_variant, args.variant);
        }
        args.variant.clone()
    } else if let Ok(env_variant) = std::env::var("FARM_VARIANT") {
        info!("Using variant from FARM_VARIANT environment variable: {}", env_variant);
        env_variant
    } else {
        args.variant.clone()
    };
    
    // Resolve goal with precedence: CLI arg > env var > none
    let goal = if args.goal.is_some() {
        if let Ok(env_goal) = std::env::var("FARM_GOAL") {
            warn!("FARM_GOAL environment variable set to '{}' but command-line argument '--goal {}' takes precedence", 
                  env_goal, args.goal.as_ref().unwrap());
        }
        args.goal
    } else if let Ok(env_goal) = std::env::var("FARM_GOAL") {
        info!("Using goal from FARM_GOAL environment variable: {}", env_goal);
        Some(env_goal)
    } else {
        None
    };
    
    // Check if goal is specified
    let goal = match goal {
        Some(goal) => goal,
        None => {
            // No goal specified - this is an identity/no-op operation
            info!("No goal specified, performing identity operation");
            farm::outln!("✅ Farm operation completed successfully!");
            farm::outln!("   Farmfile: {}", args.farmfile.display());
            farm::outln!("   Goal: (none)  Variant: {}  Duration: 0ms", variant);
            farm::outln!("   Farmfile validated successfully with {} operations available", plan.stages.len());
            farm::outln!("   Available operations:");
            for stage in &plan.stages {
                farm::outln!("     - {}", stage.label);
            }
            return Ok(());
        }
    };
    
    // Resolve goal: a goal name maps to its operation label; an operation
    // label runs directly with a warning, unless --goals-only.
    let resolved_goal = match crate::cmd::goal::resolve(
        plan.goals(),
        |label| plan.stages.iter().any(|s| s.label == label),
        &goal,
        args.goals_only,
    ) {
        Ok(label) => label,
        Err(e) => {
            farm::errln!("❌ {}", e);
            std::process::exit(1);
        }
    };
    if resolved_goal != goal {
        info!("Resolved goal '{}' to operation '{}'", goal, resolved_goal);
    }
    let goal = resolved_goal;

    // Target platform: checked against the grammar, the `[target]` section
    // and this host before anything runs.
    let platform = farm::vendor::protocol::platform::detect_host()
        .map_err(|e| e.to_string())
        .and_then(|host| farm::target::select(plan.targets.as_deref(), args.target.as_deref(), &host));
    let platform = match platform {
        Ok(platform) => platform,
        Err(e) => {
            farm::errln!("❌ {}", e);
            std::process::exit(1);
        }
    };
    let target_info = if platform.is_cross() {
        format!("{} (cross, on {})", platform.target, platform.host)
    } else {
        platform.target.to_string()
    };
    
    // Create executor with current directory as workspace
    let workspace = std::env::current_dir()?;
    // Profile (farm ADR 0003): --profile, else the branch, else FARM_PROFILE,
    // else the declared `default`.
    let profile = farm::profile::select_for_run(&plan.profiles, args.profile.as_deref(), &workspace);
    let executor = match args.farm_dir {
        Some(farm_dir) => farm::engine::Executor::with_farm_dir(workspace, farm_dir),
        None => farm::engine::Executor::new(workspace),
    };
    
    // Validate log_output argument
    if !["file", "file-split", "stdout", "none"].contains(&args.log_output.as_str()) {
        farm::errln!("❌ Invalid --log-output value: '{}'. Must be 'file', 'file-split', 'stdout', or 'none'", args.log_output);
        std::process::exit(1);
    }
    
    // Resolve interactive execution: on by default, but only when farm is
    // actually attached to a controlling TTY (stdin+stdout), and never when a
    // tool/buddy passed --non-interactive. The TTY guard is belt-and-suspenders:
    // head-less runs (farm-buddy/CI) land non-interactive automatically, and a
    // missing TTY can't be inherited anyway.
    let interactive = !args.non_interactive
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout());

    // A PTY exposes a single merged stream, so per-stream splitting is
    // impossible in interactive mode. Fail loudly rather than silently ignore.
    if interactive && args.split_streams {
        farm::errln!("❌ --split-streams cannot be combined with interactive execution (a PTY merges stdout and stderr).");
        farm::errln!("   Pass --non-interactive to keep streams split.");
        std::process::exit(1);
    }

    // Execute the plan (skip_deps=true when --only/-1 is specified)
    let effects = if args.no_effects {
        farm::effect::EffectPolicy::NoEffects
    } else {
        farm::effect::EffectPolicy::Default
    };
    let opts = farm::engine::RunOptions {
        silent: args.silent,
        log_output: &args.log_output,
        skip_deps: args.only,
        split_streams: args.split_streams,
        no_cache: args.no_cache,
        clear_cache: args.clear_cache,
        interactive,
        build_id: args.build_id.as_deref(),
        effects,
        profile: Some(&profile),
    };
    match executor.execute_plan(&plan, &goal, &variant, &platform, &opts) {
        Ok(result) => {
            if let Some(sig) = result.cancelled {
                farm::errln!("⊘ Farm operation cancelled ({})", farm::lifecycle::signal_name(sig));
                farm::errln!("   Duration: {}ms", result.total_duration_ms);
                std::process::exit(farm::lifecycle::exit_code(sig));
            }
            if result.success {
                farm::outln!("✅ Farm operation completed successfully!");
                farm::outln!("   Farmfile: {}  Goal: {}  Variant: {}  Target: {}", args.farmfile.display(), goal, variant, target_info);
                farm::outln!("   Executed operations in {}ms", result.total_duration_ms);
                for stage_result in &result.executed_stages {
                    let key_info = stage_result.cache_key.as_ref()
                        .map(|k| {
                            if args.no_cache {
                                format!(" key={} (cache disabled)", k)
                            } else {
                                format!(" key={}", k)
                            }
                        })
                        .unwrap_or_default();
                    use farm::effect::EffectResult;
                    let status = if stage_result.cache_hit {
                        "⚡"
                    } else if matches!(stage_result.effect, Some(EffectResult::SatisfiedByRecord | EffectResult::SatisfiedByProbe)) {
                        "⏭ (effect already done)"
                    } else if stage_result.success {
                        "✓"
                    } else {
                        "✗"
                    };
                    farm::outln!("    - {} ({}): {} {}ms{}", 
                             stage_result.stage_label,
                             stage_result.variant,
                             status,
                             stage_result.duration_ms,
                             key_info);
                }
            } else {
                farm::errln!("❌ Farm operation failed");
                farm::errln!("   Farmfile: {}", args.farmfile.display());
                farm::errln!("   Duration: {}ms", result.total_duration_ms);
                std::process::exit(1);
            }
        }
        Err(e) => {
            farm::errln!("❌ Farm operation failed: {}", e);
            std::process::exit(1);
        }
    }

    Ok(())
}

