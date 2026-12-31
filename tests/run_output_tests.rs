//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for what `farm run` prints: the requested goal and its
//! operation are told apart, and every run ends with the operations table.

use std::fs;
use std::process::{Command, Output};

use tempfile::TempDir;

const FARMFILE: &str = "version: 2

[goal]
test: test_workspace
bad: after_broken
slow: slow
unclear: after_deploy

[.setup]
input: a.txt
work: echo setup

[.test_workspace]
after: setup
work: echo testing

[.broken]
after: setup
work: exit 3

[.after_broken]
after: broken
work: echo never

[.slow]
input: a.txt
work: sleep 1

[effect.deploy]
after: setup
probe: exit 7
work: echo deployed

[.after_deploy]
after: deploy
work: echo never
";

fn run(dir: &TempDir, goal: &str) -> Output {
    run_logged(dir, goal, None)
}

fn run_logged(dir: &TempDir, goal: &str, rust_log: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
    cmd.current_dir(dir.path()).args(["run", "--non-interactive", goal]);
    for var in ["FARM_GOAL", "FARM_VARIANT", "FARM_BUILD_ID", "FARM_FARMFILE", "FARM_CTX", "FARM_PROFILE", "RUST_LOG"] {
        cmd.env_remove(var);
    }
    if let Some(level) = rust_log {
        cmd.env("RUST_LOG", level);
    }
    cmd.output().unwrap()
}

fn project() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), FARMFILE).unwrap();
    fs::write(dir.path().join("a.txt"), "a").unwrap();
    dir
}

#[test]
fn goal_and_operation_are_told_apart() {
    let out = run_logged(&project(), "test", Some("farm=info"));
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("goal=test operation=test_workspace"), "{stderr}");
    assert!(!stderr.contains("stage="), "{stderr}");
    assert!(stdout.contains("Goal: test (operation test_workspace)"), "{stdout}");
    assert!(stdout.contains("✅ Run: completed: duration="), "{stdout}");
}

/// The row of `name` in the final table.
fn row(output: &str, name: &str) -> String {
    let table = output.split("OPERATION").nth(1).unwrap_or_default();
    table.lines().find(|l| l.split_whitespace().nth(1) == Some(name)).unwrap_or_default().to_string()
}

#[test]
fn log_events_do_not_repeat_the_output() {
    let dir = project();
    let out = run(&dir, "test");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    let out = run(&dir, "test");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn a_failed_run_lists_every_planned_operation() {
    let dir = project();
    run(&dir, "test");
    let out = run(&dir, "bad");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.contains("❌ Run: failed: duration="), "{stderr}");
    assert!(!stderr.contains("Task failed"), "{stderr}");
    assert!(row(&stderr, "setup").contains("unchanged"), "{stderr}");
    assert!(row(&stderr, "broken").contains("failed"), "{stderr}");
    assert!(row(&stderr, "after_broken").contains("not run"), "{stderr}");
}

/// farm's own errors (here: a probe that cannot answer) end the run the
/// same way as a failed command.
#[test]
fn an_error_of_farm_itself_ends_with_the_table_too() {
    let out = run(&project(), "unclear");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.contains("Operation: failed: operation=deploy: "), "{stderr}");
    assert!(row(&stderr, "deploy").contains("failed"), "{stderr}");
    assert!(row(&stderr, "after_deploy").contains("not run"), "{stderr}");
}

#[test]
fn a_cache_hit_shows_the_time_it_saved() {
    let dir = project();
    let first = run(&dir, "slow");
    assert!(!String::from_utf8_lossy(&first.stdout).contains("saved="));
    let out = run(&dir, "slow");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let run_line = stdout.lines().find(|l| l.contains("Run: completed")).unwrap_or_default();
    assert!(run_line.contains(" saved="), "{stdout}");
    let row = row(&stdout, "slow");
    let columns: Vec<&str> = row.split_whitespace().collect();
    assert_eq!(columns[2], "unchanged", "{stdout}");
    assert_ne!(columns[4], "-", "{stdout}");
}

#[test]
fn logs_are_found_by_goal_and_by_operation() {
    let dir = project();
    run(&dir, "test");
    run(&dir, "test");
    let log = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
        let out = cmd.current_dir(dir.path()).arg("log").args(args).env_remove("RUST_LOG").output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let by_goal = log(&["test"]);
    assert!(by_goal.starts_with("[farm] log goal=test operation=test_workspace "), "{by_goal}");
    assert_eq!(by_goal, log(&["test_workspace"]));
    assert_eq!(log(&["test", "--list"]).lines().count(), 2);
    assert_eq!(log(&["test", "--list"]), log(&["test_workspace", "--list"]));
}
