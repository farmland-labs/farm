//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Command-line interface definition (clap) and shared CLI helpers.

use std::path::PathBuf;
use clap::{Parser, Subcommand};
use clap_complete::ArgValueCandidates;
use farm::vendor::log::{info, warn};

use crate::version_string;
use crate::cmd::cache::CacheCommands;
use crate::cmd::ctx::CtxCommands;

#[derive(Parser, Clone)]
#[command(
    author = "Christian Staffa",
    version = version_string(),
    about = "Farm - Build operations runner",
    long_about = "A build operation executor with dependency resolution and simple caching."
)]
pub(crate) struct Args {
    /// Farmfile describing the operations and dependencies
    #[arg(
        long,
        short = 'f',
        default_value = "Farmfile",
        help = "Path to the Farm operation file (env: FARM_FARMFILE)"
    )]
    pub(crate) farmfile: PathBuf,

    /// the variant to use on the execution
    #[arg(
        long,
        default_value = "default",
        help = "The variant to use for execution",
        add = ArgValueCandidates::new(crate::cmd::completion::variant_candidates)
    )]
    pub(crate) variant: String,

    /// The goal to reach (a goal, or an operation label with a warning)
    #[arg(
        long,
        help = "The goal to reach: a goal from [goal], or an operation label (warns; refused with --goals-only) (env: FARM_GOAL)",
        add = ArgValueCandidates::new(crate::cmd::completion::goal_candidates)
    )]
    pub(crate) goal: Option<String>,

    /// Target platform to build
    #[arg(
        long,
        help = "Target platform to build, e.g. linux-x86_64 (default: the host, or the [target] entry native to it)",
        add = ArgValueCandidates::new(crate::cmd::completion::target_candidates)
    )]
    pub(crate) target: Option<String>,

    /// Farm runtime directory
    #[arg(
        long,
        help = "Directory for Farm runtime files (logs, cache, etc.)"
    )]
    pub(crate) farm_dir: Option<PathBuf>,

    /// Build ID for this run (overrides FARM_BUILD_ID env var)
    #[arg(
        long,
        help = "Build ID for run isolation (default: <goal>)"
    )]
    pub(crate) build_id: Option<String>,

    /// Suppress task output to stdout (only show operation progress)
    #[arg(
        long,
        help = "Suppress real-time task output, only show final results"
    )]
    pub(crate) silent: bool,

    /// Control where logs are written
    #[arg(
        long,
        default_value = "file",
        help = "Where to write logs: 'file' (combined, default), 'file-split' (separate stdout/stderr), 'stdout', or 'none'",
        add = ArgValueCandidates::new(crate::cmd::completion::log_output_candidates)
    )]
    pub(crate) log_output: String,

    /// Run only the specified goal without its dependencies
    #[arg(
        long,
        short = '1',
        help = "Run only the specified goal, skip dependencies"
    )]
    pub(crate) only: bool,

    /// Keep stdout and stderr as separate streams (by default they are merged for correct ordering)
    #[arg(
        long,
        help = "Keep stdout and stderr as separate streams (may cause ordering issues)"
    )]
    pub(crate) split_streams: bool,

    /// Bypass the operation cache (always re-execute even if inputs unchanged)
    #[arg(
        long,
        short = 'n',
        help = "Bypass the operation cache and always re-execute operations"
    )]
    pub(crate) no_cache: bool,

    /// Delete this context's cache before the run, then rebuild it
    #[arg(
        long,
        help = "Delete the cache of the current context (branch) before the run; the run then refills it"
    )]
    pub(crate) clear_cache: bool,

    /// Force non-interactive execution: children get /dev/null on stdin and
    /// fail fast on any prompt, even when a TTY is present. Tools/buddies pass
    /// this. Without it, a run on a controlling TTY is interactive.
    #[arg(
        long,
        help = "Force non-interactive execution (close child stdin even on a TTY)"
    )]
    pub(crate) non_interactive: bool,

    /// Enable verbose logging (debug level)
    #[arg(
        long,
        help = "Enable verbose logging (debug level)"
    )]
    pub(crate) verbose: bool,

    /// Fail on unrecognised Farmfile content instead of warning and ignoring it.
    /// Unknown sections/fields are skipped by default so newer and older
    /// Farmfiles keep working; CI and tests use this to insist on a clean file.
    #[arg(
        long,
        global = true,
        env = "FARM_STRICT",
        // `FARM_STRICT=1|true|yes|on` enables, `0|false|no|off` or empty disables
        value_parser = clap::builder::FalseyValueParser::new(),
        help = "Fail on unrecognised Farmfile content instead of warning and ignoring it (env: FARM_STRICT)"
    )]
    pub(crate) strict: bool,

    /// Run only goals exported in the `[goal]` section, never an operation
    /// directly. Build agents run farm this way, so the `[goal]` section is
    /// the interface they can reach.
    #[arg(
        long,
        global = true,
        help = "Run only goals exported in the Farmfile's [goal] section, never an operation directly"
    )]
    pub(crate) goals_only: bool,

    /// The profile effects run with (farm ADR 0003). Overrides the
    /// Farmfile's branch mapping; without it the branch, then
    /// `FARM_PROFILE`, then the declared `default` profile select.
    #[arg(
        long,
        global = true,
        help = "Profile for effects: overrides the Farmfile's branch mapping (fallback: FARM_PROFILE, then [profile.default])",
        add = ArgValueCandidates::new(crate::cmd::completion::profile_candidates)
    )]
    pub(crate) profile: Option<String>,

    /// Refuse every effect in the run, even a requested or satisfied one.
    #[arg(
        long,
        global = true,
        env = "FARM_NO_EFFECTS",
        // `FARM_NO_EFFECTS=1|true|yes|on` enables, `0|false|no|off` or empty disables
        value_parser = clap::builder::FalseyValueParser::new(),
        help = "Refuse every effect (deploy, publish) in the run (env: FARM_NO_EFFECTS)"
    )]
    pub(crate) no_effects: bool,

    #[command(subcommand)]
    pub(crate) command: Option<Commands>,
}

#[derive(Subcommand, Clone)]
pub(crate) enum Commands {
    /// Run a goal (shortcut for --goal)
    Run {
        /// The goal to run (a goal name or an operation label)
        #[arg(add = ArgValueCandidates::new(crate::cmd::completion::goal_candidates))]
        goal: String,

        /// Target platform to build
        #[arg(
            long,
            help = "Target platform to build, e.g. linux-x86_64 (default: the host, or the [target] entry native to it)",
            add = ArgValueCandidates::new(crate::cmd::completion::target_candidates)
        )]
        target: Option<String>,

        /// Farmfile describing the operations and dependencies
        // No default here: an unset value falls back to the one given
        // before the subcommand (`farm -f X run goal`), see `pick_farmfile`.
        #[arg(
            long,
            short = 'f',
            help = "Path to the Farm operation file [default: Farmfile] (env: FARM_FARMFILE)"
        )]
        farmfile: Option<PathBuf>,

        /// the variant to use on the execution
        #[arg(
            long,
            help = "The variant to use for execution [default: default]",
            add = ArgValueCandidates::new(crate::cmd::completion::variant_candidates)
        )]
        variant: Option<String>,

        /// Farm runtime directory
        #[arg(
            long,
            help = "Directory for Farm runtime files (logs, cache, etc.)"
        )]
        farm_dir: Option<PathBuf>,

        /// Build ID for this run (overrides FARM_BUILD_ID env var)
        #[arg(
            long,
            help = "Build ID for run isolation (default: <goal>)"
        )]
        build_id: Option<String>,

        /// Suppress task output to stdout (only show operation progress)
        #[arg(
            long,
            help = "Suppress real-time task output, only show final results"
        )]
        silent: bool,

        /// Control where logs are written
        #[arg(
            long,
            help = "Where to write logs: 'file' (combined, default), 'file-split' (separate stdout/stderr), 'stdout', or 'none'",
            add = ArgValueCandidates::new(crate::cmd::completion::log_output_candidates)
        )]
        log_output: Option<String>,

        /// Run only the specified goal without its dependencies
        #[arg(
            long,
            short = '1',
            help = "Run only the specified goal, skip dependencies"
        )]
        only: bool,

        /// Keep stdout and stderr as separate streams (by default they are merged for correct ordering)
        #[arg(
            long,
            help = "Keep stdout and stderr as separate streams (may cause ordering issues)"
        )]
        split_streams: bool,

        /// Bypass the operation cache (always re-execute even if inputs unchanged)
        #[arg(
            long,
            short = 'n',
            help = "Bypass the operation cache and always re-execute operations"
        )]
        no_cache: bool,

        /// Delete this context's cache before the run, then rebuild it
        #[arg(
            long,
            help = "Delete the cache of the current context (branch) before the run; the run then refills it"
        )]
        clear_cache: bool,

        /// Analyze file changes during execution to detect missing input declarations
        #[arg(
            long,
            help = "Track file changes and report undeclared inputs after execution"
        )]
        analyze: bool,
        
        /// Track entire workspace instead of just declared outputs
        #[arg(
            long,
            help = "Track all files in workspace (implies --analyze)"
        )]
        track_workspace: bool,
        
        /// Additional paths to track (can be specified multiple times)
        #[arg(
            long = "track-path",
            help = "Additional paths/patterns to track (implies --analyze)"
        )]
        track_paths: Vec<String>,
        
        /// Exclude paths matching glob from tracking (comma-separated)
        #[arg(
            long = "track-excludes",
            value_delimiter = ',',
            help = "Exclude paths matching glob (comma-separated, dir/ expands to dir/**/*)"
        )]
        track_excludes: Vec<String>,
        
        /// Keep snapshot files after analysis (for debugging)
        #[arg(
            long,
            help = "Keep .farm/.analyze.STAGE.before.txt and .after.txt files"
        )]
        keep_snapshots: bool,
        
        /// Disable interactive mode (no pause after analysis)
        #[arg(
            long,
            help = "Don't pause after analysis to review changes"
        )]
        non_interactive: bool,
    },

    /// Parse and display the operation plan without executing
    Plan {
        /// Farmfile describing the operations and dependencies
        // No default here: an unset value falls back to the one given
        // before the subcommand (`farm -f X run goal`), see `pick_farmfile`.
        #[arg(
            long,
            short = 'f',
            help = "Path to the Farm operation file [default: Farmfile] (env: FARM_FARMFILE)"
        )]
        farmfile: Option<PathBuf>,

        /// Filter operations by variant
        #[arg(
            long,
            help = "Filter operations by variant",
            add = ArgValueCandidates::new(crate::cmd::completion::variant_candidates)
        )]
        variant: Option<String>,

        /// Output format (tree, list, dot, json, structure)
        #[arg(
            long,
            default_value = "tree",
            help = "Output format (tree, list, dot, json, structure)",
            add = ArgValueCandidates::new(crate::cmd::completion::plan_format_candidates)
        )]
        format: String,

        /// Show detailed task information for each operation
        #[arg(
            long,
            short = 'v',
            help = "Show task details for each operation"
        )]
        verbose: bool,
    },
    
    /// Manage named contexts for build state isolation
    Ctx {
        #[command(subcommand)]
        command: Option<CtxCommands>,
    },
    
    /// Re-run a build from preserved ops directory
    Replay {
        /// Goal name, build ID, or path to a run directory
        build_dir: String,
        
        /// Dry run - show what would be executed without running
        #[arg(long)]
        dry_run: bool,
        
        /// Override the Farmfile path
        #[arg(long, short = 'f')]
        farmfile: Option<PathBuf>,
    },
    
    /// Show, list or diff the logs of previous runs
    ///
    /// Every run keeps its own log, so a failing run can be compared against
    /// the last working one. Run history is bounded automatically.
    #[command(after_help = "\
RUN can be:
    test                         the most recent `test` run
    test@2 / @2                  2 runs back, within `test` / within all runs (@0 = newest)
    7d8e1a                       a build ID, or a unique prefix/suffix of one (>= 4 chars);
                                 `--list` highlights the short form

EXAMPLES:
    farm log                     Log of the most recent run, whatever the goal
    farm log test                Log of the most recent `test` run
    farm log test --list         Recent `test` runs, newest first, numbered @0, @1, ...
    farm log test@2              Log of the `test` run 2 back
    farm log 7d8e1a              Log of that run
    farm log test --diff         Compare the last two `test` runs
    farm log test --diff @3      Compare the latest `test` run against @3
    farm log 7d8e1a --diff 5d2f21    Compare two specific runs (5d2f21 = older side)
    farm log test --follow       Follow a run as it executes")]
    Log {
        /// Goal or run to show (see RUN below). Omit for the most recent run.
        #[arg(value_name = "RUN", add = ArgValueCandidates::new(crate::cmd::completion::log_run_candidates))]
        run: Option<String>,

        /// Restrict to one variant. Omit to match any.
        #[arg(long, add = ArgValueCandidates::new(crate::cmd::completion::variant_candidates))]
        variant: Option<String>,

        /// List recent runs instead of showing a log
        #[arg(long, short = 'l')]
        list: bool,

        /// Diff RUN against an earlier run: the previous one, or the given RUN
        /// (`@N` counts within RUN's goal)
        #[arg(
            long,
            short = 'd',
            value_name = "RUN",
            num_args = 0..=1,
            add = ArgValueCandidates::new(crate::cmd::completion::run_candidates)
        )]
        diff: Option<Option<String>>,

        /// Diff against the run N before RUN (implies --diff; `--diff` alone = 1)
        #[arg(long, value_name = "N")]
        against: Option<usize>,

        /// Follow the log as it is written
        #[arg(long, short = 'F')]
        follow: bool,

        /// Show the log exactly as stored, skipping normalization
        #[arg(long)]
        raw: bool,

        /// Drop farm's own `[farm]` framing lines, leaving only task output
        #[arg(long)]
        only_output: bool,

        /// Print the log file's path instead of its contents
        ///
        /// The path is an internal implementation detail and will change
        /// between versions; do not script against it.
        #[arg(long)]
        path: bool,

        /// Number of runs to list (with --list)
        #[arg(long, short = 'n', default_value = "10")]
        limit: usize,
    },

    /// Manage operation cache (without a subcommand: list the cache)
    Cache {
        #[command(subcommand)]
        command: Option<CacheCommands>,
    },
    
    /// Start a project: write an example Farmfile and ignore `.farm/` in git
    Init {
        /// Where to write the Farmfile
        // No default here: an unset value falls back to the one given
        // before the subcommand (`farm -f X init`), see `pick_farmfile`.
        #[arg(
            long,
            short = 'f',
            help = "Path of the Farmfile to create [default: Farmfile] (env: FARM_FARMFILE)"
        )]
        farmfile: Option<PathBuf>,

        /// Only the starting template, without the explanations
        #[arg(long)]
        minimal: bool,

        /// Print the Farmfile instead of writing anything
        #[arg(long)]
        stdout: bool,
    },

    /// List the Farmfile's targets and which of them this host can build
    Targets {
        /// Farmfile describing the operations and dependencies
        // No default here: an unset value falls back to the one given
        // before the subcommand (`farm -f X run goal`), see `pick_farmfile`.
        #[arg(
            long,
            short = 'f',
            help = "Path to the Farm operation file [default: Farmfile] (env: FARM_FARMFILE)"
        )]
        farmfile: Option<PathBuf>,
    },

    /// Show version information and banner
    Version,

    /// Print the shell completion script (goals/operations complete from the Farmfile)
    #[command(after_help = "\
Setup (completions stay current: the script calls back into farm on <TAB>):
    bash:        echo 'source <(farm completions bash)' >> ~/.bashrc
    zsh:         echo 'source <(farm completions zsh)' >> ~/.zshrc
    fish:        echo 'farm completions fish | source' >> ~/.config/fish/config.fish
    powershell:  add 'farm completions powershell | Out-String | Invoke-Expression' to $PROFILE")]
    Completions {
        /// Shell to generate the script for
        #[arg(value_parser = crate::cmd::completion::shell_names())]
        shell: String,
    },
}


/// Options given before the subcommand, e.g. `farm -f Farmfile.test run
/// deploy`. They apply to `run`, `plan`, `targets` and `init` unless the
/// subcommand repeats them (`farm run -f X deploy`), which wins.
///
/// Only values typed on the command line count; the top-level defaults
/// must not override what the subcommand would pick by itself.
pub(crate) struct TopLevel {
    pub(crate) farmfile: Option<PathBuf>,
    pub(crate) variant: Option<String>,
    pub(crate) log_output: Option<String>,
}

impl TopLevel {
    pub(crate) fn from_matches(matches: &clap::ArgMatches, args: &Args) -> Self {
        let given = |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        Self {
            farmfile: given("farmfile").then(|| args.farmfile.clone()),
            variant: given("variant").then(|| args.variant.clone()),
            log_output: given("log_output").then(|| args.log_output.clone()),
        }
    }
}

/// The Farmfile for a subcommand: its own `-f`, else the one given
/// before it, else `FARM_FARMFILE` and the default names.
pub(crate) fn pick_farmfile(sub: Option<PathBuf>, top: Option<PathBuf>) -> PathBuf {
    match sub.or(top) {
        Some(path) => resolve_farmfile(path, true),
        None => resolve_farmfile(PathBuf::from("Farmfile"), false),
    }
}

/// Helper function to resolve Farmfile path with precedence:
///     CLI arg > env var > `Farmfile` > `farmfile`
///
/// When the user does not pass `--farmfile` and `FARM_FARMFILE` is unset,
/// the default `Farmfile` is tried first, then lowercase `farmfile`
/// (capitalised) as a fallback so projects that already use the
/// capitalised convention (Dockerfile-style) work out of the box.
pub(crate) fn resolve_farmfile(farmfile: PathBuf, explicitly_set: bool) -> PathBuf {
    if !explicitly_set {
        // CLI arg not explicitly set, check environment variable
        if let Ok(env_farmfile) = std::env::var("FARM_FARMFILE") {
            info!("Using Farmfile from FARM_FARMFILE environment variable: {}", env_farmfile);
            return PathBuf::from(env_farmfile);
        }

        // Default lowercase missing → try capitalised `Farmfile`.
        if !farmfile.is_file() {
            let cap = PathBuf::from("Farmfile");
            if cap.is_file() {
                return cap;
            }
        }
    } else if let Ok(env_farmfile) = std::env::var("FARM_FARMFILE") {
        warn!("FARM_FARMFILE environment variable set to '{}' but command-line argument '--farmfile {}' takes precedence",
              env_farmfile, farmfile.display());
    }
    farmfile
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use std::path::PathBuf;

    #[test]
    #[serial]
    fn test_resolve_farmfile_cli_explicit() {
        // CLI argument should always win, even if it's the default value
        let cli_arg = PathBuf::from("Farmfile");
        let result = resolve_farmfile(cli_arg.clone(), true);
        assert_eq!(result, cli_arg);
    }

    #[test]
    #[serial]
    fn test_resolve_farmfile_cli_custom() {
        // Custom CLI argument should be used
        let cli_arg = PathBuf::from("Farmfile.custom");
        let result = resolve_farmfile(cli_arg.clone(), true);
        assert_eq!(result, cli_arg);
    }

    #[test]
    #[serial]
    fn test_resolve_farmfile_env_var() {
        // Clean slate first
        std::env::remove_var("FARM_FARMFILE");
        
        // Set environment variable
        std::env::set_var("FARM_FARMFILE", "farmfile.test");
        
        // Default CLI value should be overridden by env var
        let cli_arg = PathBuf::from("farmfile");
        let result = resolve_farmfile(cli_arg, false);
        assert_eq!(result, PathBuf::from("farmfile.test"), 
                   "FARM_FARMFILE env var should override default farmfile");
        
        // Clean up
        std::env::remove_var("FARM_FARMFILE");
    }

    #[test]
    #[serial]
    fn test_resolve_farmfile_env_var_overrides_default() {
        // Set environment variable
        std::env::set_var("FARM_FARMFILE", "farmfile.alfs");
        
        // Even though CLI has "farmfile", env var should win if not explicitly set
        let cli_arg = PathBuf::from("farmfile");
        let result = resolve_farmfile(cli_arg, false);
        assert_eq!(result, PathBuf::from("farmfile.alfs"));
        
        // Clean up
        std::env::remove_var("FARM_FARMFILE");
    }

    #[test]
    #[serial]
    fn test_resolve_farmfile_cli_beats_env() {
        // Set environment variable
        std::env::set_var("FARM_FARMFILE", "farmfile.env");
        
        // Explicit CLI argument should beat env var
        let cli_arg = PathBuf::from("farmfile.cli");
        let result = resolve_farmfile(cli_arg.clone(), true);
        assert_eq!(result, cli_arg);
        
        // Clean up
        std::env::remove_var("FARM_FARMFILE");
    }

    #[test]
    #[serial]
    fn test_resolve_farmfile_default() {
        // Make sure no env var is set
        std::env::remove_var("FARM_FARMFILE");
        
        // Default should be used when no env var and not explicit
        let cli_arg = PathBuf::from("Farmfile");
        let result = resolve_farmfile(cli_arg.clone(), false);
        assert_eq!(result, cli_arg);
    }

    #[test]
    #[serial]
    fn test_resolve_farmfile_preserves_path() {
        // Set environment variable with a full path
        std::env::set_var("FARM_FARMFILE", "/tmp/custom/Farmfile.test");
        
        // Should preserve the full path
        let cli_arg = PathBuf::from("Farmfile");
        let result = resolve_farmfile(cli_arg, false);
        assert_eq!(result, PathBuf::from("/tmp/custom/Farmfile.test"));
        
        // Clean up
        std::env::remove_var("FARM_FARMFILE");
    }
}
