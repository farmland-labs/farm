//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Farm - Build operations runner

use farm::vendor::log::info;

mod cli;
mod cmd;

use crate::cli::{Args, Commands, TopLevel, pick_farmfile};
use crate::cmd::cache::{CacheCommands, handle_cache_command};
use crate::cmd::ctx::handle_ctx_command;
use crate::cmd::log::handle_log_command;
use crate::cmd::plan::handle_plan_command;
use crate::cmd::replay::handle_replay_command;
use crate::cmd::execute::handle_execute_command;
use crate::cmd::analyze::handle_analyze_run;

/// Build version string with git info (rustc-style format)
/// Example: 1.0.0 (abc123def 2025-12-08)
fn version_string() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| {
        let git_sha = option_env!("FARM_GIT_SHA").unwrap_or("unknown");
        let git_date = option_env!("FARM_GIT_DATE").unwrap_or("unknown");
        // Built without a git checkout (e.g. `cargo install` from crates.io):
        // show just the version rather than "(unknown unknown)".
        if git_sha == "unknown" {
            env!("CARGO_PKG_VERSION").to_string()
        } else {
            format!("{} ({} {})", env!("CARGO_PKG_VERSION"), git_sha, git_date)
        }
    }).as_str()
}

/// Print the branded `farm` banner to stderr. Uses the Farmland palette
/// (blue/terracotta/lime) as a diagonal three-square stack with a terminal
/// prompt — matching `farm/assets/`. Honors `NO_COLOR`.
fn print_version_banner() {
    let v = version_string();

    if std::env::var_os("NO_COLOR").is_some() {
        eprintln!();
        eprintln!("   farm — Build operations runner");
        eprintln!("   {v}  ·  farmland.rocks/farm");
        eprintln!();
        return;
    }

    // 24-bit (truecolor) brand palette.
    let blue = "\x1b[38;2;58;110;191m";
    let rust = "\x1b[38;2;191;104;69m";
    let lime = "\x1b[38;2;159;191;35m";
    let dim = "\x1b[2m";
    let bold = "\x1b[1m";
    let rst = "\x1b[0m";

    eprintln!();
    eprintln!("   {blue}██████{rst}");
    eprintln!("   {blue}██{rst}{rust}██████{rst}    {bold}farm{rst} {dim}—{rst} Build operations runner");
    eprintln!("   {blue}██{rst}{rust}██{rst}{lime}██████{rst}  {dim}© Christian Staffa · farmland.rocks/farm{rst}");
    eprintln!("     {rust}██{rst}{lime}███{rst}{rust}█{rst}{lime}██{rst}  {bold}{v}{rst}");
    eprintln!("       {lime}██████{rst}");
    eprintln!();
}

/// Load .env file from the current workspace directory if it exists
/// Note: By default, dotenv does NOT override existing environment variables
/// Precedence: shell env > .env file
///
/// Only `<cwd>/.env` is read, never a parent directory's (see
/// [`farm::dotenv`]). The result is reported by [`report_dotenv`] once
/// logging is up.
fn load_dotenv() -> farm::dotenv::DotenvReport {
    match std::env::current_dir() {
        Ok(cwd) => farm::dotenv::load(&cwd),
        Err(_) => farm::dotenv::DotenvReport::default(),
    }
}

/// Report what [`load_dotenv`] did.
fn report_dotenv(report: &farm::dotenv::DotenvReport) {
    if let Some(path) = &report.path {
        info!(loaded = report.loaded, "Loaded environment variables from: {}", path.display());
    }
    if !report.denied.is_empty() {
        eprintln!(
            "Warning: ignored variables in .env that it may not set: {}",
            report.denied.join(", ")
        );
    }
    if let Some(e) = &report.error {
        eprintln!("Warning: failed to read .env: {}", e);
    }
}

fn main() {
    // Shell completion requests (`FARM_COMPLETE=<shell> farm ...`) are answered
    // and exit here, before anything touches stdout.
    crate::cmd::completion::complete_if_requested();

    if let Err(e) = run() {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    // 0. Drop farm-buddy's credentials before anything can read or record
    //    them (operations inherit this process's environment).
    farm::env_capture::scrub_buddy_env();

    // 1. Load .env file (allows RUST_LOG and other env vars)
    let dotenv_report = load_dotenv();
    
    // 2. Parse CLI arguments
    let matches = <Args as clap::CommandFactory>::command().get_matches();
    let args = <Args as clap::FromArgMatches>::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    let top = TopLevel::from_matches(&matches, &args);
    crate::cmd::farmfile::set_strict(args.strict);
    
    // 3. Initialize logging
    // The run's own output (`farm::outln!`) already tells what happens, so
    // log events are opt-in with RUST_LOG or --verbose; without a terminal
    // (CI, pipes) warnings and errors still show.
    let is_interactive = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let rust_log_set = std::env::var("RUST_LOG").is_ok();
    
    if args.verbose {
        farm::vendor::log::init_with_default("farm=debug,warn");
    } else if rust_log_set {
        // RUST_LOG is set, let farm::log handle it
        farm::vendor::log::init_with_default("farm=info,warn");
    } else if is_interactive {
        // Interactive terminal without RUST_LOG - no logs at all
        // Errors/warnings are shown via eprintln, not tracing
        farm::vendor::log::init_with_default("off");
    } else {
        farm::vendor::log::init_with_default("warn");
    }
    report_dotenv(&dotenv_report);

    // `farm run` must survive a closed stdout (it still has to clean up and
    // write its manifest) and uses `farm::outln!`; every other command just
    // exits when its reader goes away.
    let is_build_run = match &args.command {
        Some(Commands::Run { analyze, track_workspace, track_paths, .. }) => {
            !(*analyze || *track_workspace || !track_paths.is_empty())
        }
        _ => false,
    };
    if !is_build_run {
        farm::console::default_sigpipe();
    }

    match args.command {
        Some(Commands::Run { goal, target, farmfile, variant, farm_dir, build_id, silent, log_output, only, split_streams, no_cache, clear_cache, analyze, track_workspace, track_paths, track_excludes, keep_snapshots, non_interactive }) => {
            // The subcommand's own options win; options given before
            // `run` (`farm -f X run goal`) fill in the rest.
            let farmfile = pick_farmfile(farmfile, top.farmfile);

            let run_args = Args {
                farmfile,
                variant: variant.or(top.variant).unwrap_or_else(|| "default".to_string()),
                goal: Some(goal),
                target: target.or(args.target),
                farm_dir: farm_dir.or(args.farm_dir),
                build_id: build_id.or(args.build_id),
                silent: silent || args.silent,
                log_output: log_output.or(top.log_output).unwrap_or_else(|| "file".to_string()),
                only: only || args.only,
                split_streams: split_streams || args.split_streams,
                no_cache: no_cache || args.no_cache,
                clear_cache: clear_cache || args.clear_cache,
                non_interactive: non_interactive || args.non_interactive,
                verbose: args.verbose,
                strict: args.strict,
                goals_only: args.goals_only,
                no_effects: args.no_effects,
                profile: args.profile.clone(),
                command: None,
            };
            
            // Handle analyze mode (--analyze, --track-workspace, or --track-path implies analyze)
            if analyze || track_workspace || !track_paths.is_empty() {
                // Force no-cache in analyze mode - we need actual execution to track file changes
                let mut analyze_args = run_args;
                if !analyze_args.no_cache {
                    println!("ℹ️  Analyze mode implies --no-cache (need actual execution to track changes)");
                    analyze_args.no_cache = true;
                }
                let pause = !analyze_args.non_interactive;
                return handle_analyze_run(analyze_args, track_workspace, track_paths, track_excludes, pause, keep_snapshots);
            }
            
            handle_execute_command(run_args)
        }
        Some(Commands::Plan { farmfile, variant, format, verbose }) => {
            let farmfile = pick_farmfile(farmfile, top.farmfile);
            handle_plan_command(farmfile, variant.or(top.variant), format, verbose, args.profile.as_deref())
        }
        Some(Commands::Ctx { command }) => {
            match command {
                Some(cmd) => handle_ctx_command(cmd),
                None => {
                    // Show current context name (like `git branch`)
                    use farm::context;
                    match context::find_workspace() {
                        Ok(workspace) => {
                            println!("{}", context::current_context_name(&workspace));
                            Ok(())
                        }
                        Err(_) => {
                            eprintln!("No workspace found. Initialize with: farm ctx init --name <name>");
                            std::process::exit(1);
                        }
                    }
                }
            }
        }
        Some(Commands::Replay { build_dir, dry_run, farmfile }) => {
            handle_replay_command(&build_dir, dry_run, farmfile)
        }
        Some(Commands::Log { run, variant, list, diff, against, follow, raw, only_output, path, limit }) => {
            handle_log_command(crate::cmd::log::LogArgs {
                run, variant, list, diff, against, follow, raw, only_output, path, limit,
            })
        }
        Some(Commands::Cache { command }) => {
            // `farm cache` alone lists the cache, like `farm cache list`.
            handle_cache_command(command.unwrap_or(CacheCommands::List { format: "short".to_string() }))
        }
        Some(Commands::Completions { shell }) => {
            crate::cmd::completion::handle_completions_command(&shell)
        }
        Some(Commands::Init { farmfile, minimal, stdout }) => {
            let farmfile = pick_farmfile(farmfile, top.farmfile);
            crate::cmd::init::handle_init_command(farmfile, minimal, stdout)
        }
        Some(Commands::Targets { farmfile }) => {
            let farmfile = pick_farmfile(farmfile, top.farmfile);
            crate::cmd::targets::handle_targets_command(farmfile)
        }
        Some(Commands::Version) => {
            if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                print_version_banner();
            } else {
                // Non-interactive: emit a plain, parseable version line on stdout.
                println!("farm {}", version_string());
            }
            Ok(())
        }
        None => {
            // No subcommand: default to `plan` (like running `farm plan`)
            let farmfile = pick_farmfile(None, top.farmfile);
            handle_plan_command(farmfile, top.variant, "tree".to_string(), false, args.profile.as_deref())
        }
    }
}

