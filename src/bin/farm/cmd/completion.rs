//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Shell completion: `farm completions <shell>` and dynamic goal/operation names.
//!
//! The registration script printed by `farm completions <shell>` calls back into
//! `farm` (with `FARM_COMPLETE=<shell>` set) on every <TAB>, so goal and operation
//! names are read from the Farmfile in the current directory at completion time,
//! with their `help:` text as description (zsh, fish, powershell show it).
//!
//! ```text
//! bash:        echo 'source <(farm completions bash)' >> ~/.bashrc
//! zsh:         echo 'source <(farm completions zsh)'  >> ~/.zshrc
//! fish:        echo 'farm completions fish | source'  >> ~/.config/fish/config.fish
//! powershell:  farm completions powershell | Out-String | Invoke-Expression   # in $PROFILE
//! ```

use std::io::Write;
use std::path::PathBuf;

use clap::CommandFactory;
use clap_complete::env::Shells;
use clap_complete::{CompleteEnv, CompletionCandidate};

use farm::vendor::parse::{Plan, ProfileDecl};

use crate::cli::{resolve_farmfile, Args};

/// Env var that switches `farm` into completion mode (set by the registration script).
const COMPLETE_VAR: &str = "FARM_COMPLETE";

/// Answer a pending completion request and exit; no-op on a normal run.
///
/// Must run before anything is written to stdout.
pub(crate) fn complete_if_requested() {
    CompleteEnv::with_factory(Args::command)
        .var(COMPLETE_VAR)
        .complete();
}

/// Shell names accepted by `farm completions`.
pub(crate) fn shell_names() -> Vec<&'static str> {
    Shells::builtins().names().collect()
}

/// `farm completions <shell>`: print the registration script for `shell`.
pub(crate) fn handle_completions_command(shell: &str) -> Result<(), Box<dyn std::error::Error>> {
    let shells = Shells::builtins();
    let completer = shells
        .completer(shell)
        .ok_or_else(|| format!("Unsupported shell '{}'. Use one of: {}", shell, shell_names().join(", ")))?;

    let mut out = Vec::new();
    // `farm` resolved via PATH, so the script keeps working across upgrades.
    completer.write_registration(COMPLETE_VAR, "farm", "farm", "farm", &mut out)?;
    std::io::stdout().write_all(&out)?;
    Ok(())
}

/// The Farmfile in the current directory (`FARM_FARMFILE` respected), `None`
/// if there is none or it does not parse.
///
/// TODO: honor `-f/--farmfile` from the command line being completed; the
///       candidates API only sees the current word.
fn current_plan() -> Option<Plan> {
    let farmfile = resolve_farmfile(PathBuf::from("Farmfile"), false);
    let content = std::fs::read_to_string(&farmfile).ok()?;
    farm::vendor::parse::parse_plan(&content).ok()
}

/// Goal and operation names of the Farmfile. Empty without one.
pub(crate) fn goal_candidates() -> Vec<CompletionCandidate> {
    let Some(plan) = current_plan() else {
        return Vec::new();
    };

    let help_of = |label: &str| {
        plan.operations
            .iter()
            .find(|op| op.label == label)
            .and_then(|op| op.help.clone())
    };

    let mut goals: Vec<_> = plan.goals.iter().collect();
    goals.sort();
    let goal_candidates = goals.into_iter().map(|(goal, operations)| {
        let help = match operations.as_slice() {
            [operation] => help_of(operation),
            _ => None,
        }
        .unwrap_or_else(|| format!("→ {}", operations.join(", ")));
        CompletionCandidate::new(goal)
            .help(Some(help.into()))
            .tag(Some("goals".into()))
            .display_order(Some(0))
    });

    goal_candidates.chain(operations_of(&plan)).collect()
}

/// Operation names only, for commands that do not take a goal.
pub(crate) fn operation_candidates() -> Vec<CompletionCandidate> {
    current_plan().map(|plan| operations_of(&plan).collect()).unwrap_or_default()
}

fn operations_of(plan: &Plan) -> impl Iterator<Item = CompletionCandidate> + '_ {
    plan.operations.iter().map(|op| {
        CompletionCandidate::new(&op.label)
            .help(op.help.clone().map(Into::into))
            .tag(Some("operations".into()))
            .display_order(Some(1))
    })
}

/// Profiles of the Farmfile, described by the branches that select them.
pub(crate) fn profile_candidates() -> Vec<CompletionCandidate> {
    let Some(plan) = current_plan() else {
        return Vec::new();
    };
    plan.profiles
        .iter()
        .map(|p| {
            let help = if !p.branches.is_empty() {
                Some(format!("branches: {}", p.branches.join(", ")))
            } else if p.name == ProfileDecl::DEFAULT {
                Some("fallback profile".to_string())
            } else {
                None
            };
            CompletionCandidate::new(&p.name).help(help.map(Into::into))
        })
        .collect()
}

/// Variants of the Farmfile's `[variant]` section, plus the built-in `default`.
pub(crate) fn variant_candidates() -> Vec<CompletionCandidate> {
    let mut variants = current_plan().map(|plan| plan.variants).unwrap_or_default();
    if !variants.iter().any(|v| v == "default") {
        variants.insert(0, "default".to_string());
    }
    variants.into_iter().map(CompletionCandidate::new).collect()
}

/// `--log-output` modes, see [`farm::build_logger::LogMode::from_str`].
pub(crate) fn log_output_candidates() -> Vec<CompletionCandidate> {
    described(&[
        ("file", "one combined log file (default)"),
        ("file-split", "separate files for stdout and stderr"),
        ("stdout", "no log files, print to stdout"),
        ("none", "no logs"),
    ])
}

/// `farm plan --format` values.
pub(crate) fn plan_format_candidates() -> Vec<CompletionCandidate> {
    described(&[
        ("tree", "dependency tree (default)"),
        ("list", "flat list"),
        ("dot", "Graphviz graph"),
        ("json", "the plan as JSON"),
        ("structure", "names only"),
    ])
}

/// `farm cache list --format` values.
pub(crate) fn cache_format_candidates() -> Vec<CompletionCandidate> {
    described(&[("short", "short operation keys (default)"), ("long", "full operation keys")])
}

/// `--format` values of the `farm ctx` commands that print a context or run.
pub(crate) fn ctx_format_candidates() -> Vec<CompletionCandidate> {
    described(&[("human", "readable text (default)"), ("json", "JSON")])
}

/// `farm ctx branch show --format` values.
pub(crate) fn branch_format_candidates() -> Vec<CompletionCandidate> {
    described(&[("human", "readable text (default)"), ("json", "JSON"), ("name", "the context name only")])
}

/// `farm ctx env --format` values.
pub(crate) fn env_format_candidates() -> Vec<CompletionCandidate> {
    described(&[("export", "POSIX shell exports (default)"), ("fish", "fish syntax"), ("json", "JSON")])
}

/// Fixed values with a description, kept in the given order.
fn described(values: &[(&'static str, &'static str)]) -> Vec<CompletionCandidate> {
    values
        .iter()
        .enumerate()
        .map(|(i, (value, help))| {
            CompletionCandidate::new(*value).help(Some((*help).into())).display_order(Some(i))
        })
        .collect()
}

/// Target platforms of the Farmfile's `[target]` section, described by how
/// this host relates to them (native / cross / not on this host). Empty
/// without a section or a Farmfile.
pub(crate) fn target_candidates() -> Vec<CompletionCandidate> {
    let Some(plan) = current_plan() else {
        return Vec::new();
    };
    let host = farm::vendor::protocol::platform::detect_host().ok();
    plan.targets
        .unwrap_or_default()
        .iter()
        .map(|decl| {
            let help = host.as_ref().map(|h| crate::cmd::targets::describe(decl, h));
            CompletionCandidate::new(&decl.name).help(help.map(Into::into))
        })
        .collect()
}

/// How many recent runs completion offers.
const RUN_CANDIDATES: usize = 20;

/// Recent runs as their short ID (see `farm log --list`), described by goal,
/// status, start time and duration, newest first. Falls back to the full build
/// ID where two runs share a short ID.
pub(crate) fn run_candidates() -> Vec<CompletionCandidate> {
    let Ok(farm_dir) = crate::cmd::log::farm_dir() else {
        return Vec::new();
    };
    let runs = farm::runs::list_runs(&farm_dir);
    let recent = &runs[..runs.len().min(RUN_CANDIDATES)];

    recent
        .iter()
        .enumerate()
        .map(|(i, run)| {
            let short = run.short_id();
            let unique = runs.iter().filter(|r| r.build_id.ends_with(short)).count() == 1;
            let value = if unique { short } else { run.build_id.as_str() };
            let help = format!(
                "{} {} {} {}",
                run.requested().unwrap_or("?"),
                crate::cmd::log::status_word(run),
                crate::cmd::log::started_local(run),
                crate::cmd::log::duration(run),
            );
            CompletionCandidate::new(value)
                .help(Some(help.into()))
                .tag(Some("runs".into()))
                // Keep newest-first order rather than the shell's alphabetical sort.
                .display_order(Some(2 + i))
        })
        .collect()
}

/// `farm log RUN`: goals and operations, then recent runs.
pub(crate) fn log_run_candidates() -> Vec<CompletionCandidate> {
    let mut candidates = goal_candidates();
    candidates.extend(run_candidates());
    candidates
}
