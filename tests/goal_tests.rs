//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for goals: the `[goal]` section is a Farmfile's public
//! interface. `farm run <operation>` still works locally, with a warning;
//! `--goals-only` (how build agents run farm) accepts goals only.

use std::fs;
use std::process::{Command, Output};

use tempfile::TempDir;

const FARMFILE: &str = "version: 1\n\n[goal]\nbuild: build_all\nlint\n\n\
[.build_all]\nwork: echo BUILT > built.txt\n\n\
[.lint]\nwork: echo LINTED > linted.txt\n\n\
[.compile]\nwork: echo COMPILED > compiled.txt\n";

fn farm(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(dir.path())
        .args(args)
        .env_remove("FARM_GOAL")
        .env_remove("FARM_VARIANT")
        .env_remove("FARM_TARGET")
        .env_remove("FARM_BUILD_ID")
        .env_remove("FARM_FARMFILE")
        .output()
        .expect("farm runs")
}

fn setup() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), FARMFILE).unwrap();
    dir
}

#[test]
fn goals_run_with_goals_only() {
    let dir = setup();
    let out = farm(&dir, &["run", "--goals-only", "--non-interactive", "build"]);
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    assert!(dir.path().join("built.txt").exists());

    // A bare `[goal]` line exports the operation of the same name.
    let out = farm(&dir, &["run", "--goals-only", "--non-interactive", "lint"]);
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    assert!(dir.path().join("linted.txt").exists());
}

#[test]
fn an_operation_runs_locally_with_a_warning() {
    let dir = setup();
    let out = farm(&dir, &["run", "--non-interactive", "compile"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr={stderr}");
    assert!(stderr.contains("not exported as a goal"), "stderr={stderr}");
    assert!(dir.path().join("compiled.txt").exists());
}

#[test]
fn goals_only_refuses_operations() {
    let dir = setup();
    for args in [
        vec!["run", "--goals-only", "--non-interactive", "compile"],
        vec!["run", "--goals-only", "--non-interactive", "build_all"],
        vec!["run", "compile", "--goals-only", "--track-workspace", "--non-interactive"],
    ] {
        let out = farm(&dir, &args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?} must fail");
        assert!(stderr.contains("not a goal"), "{args:?} stderr={stderr}");
    }
    assert!(!dir.path().join("compiled.txt").exists(), "nothing ran");
    assert!(!dir.path().join("built.txt").exists(), "nothing ran");
}

/// Goal and operation are recorded apart, and everything named after the run
/// uses the requested name (farm ADR 0004 §6).
#[test]
fn runs_are_recorded_under_the_requested_name() {
    let dir = setup();
    let farm_dir = dir.path().join(".farm");
    let run = |name: &str| {
        let out = farm(&dir, &["run", "--non-interactive", name]);
        assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let json = |path: std::path::PathBuf| -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    };

    assert!(run("build").contains("Goal: build (operation build_all)"));
    let goal = farm::runs::latest(&farm_dir).unwrap();
    assert!(goal.build_id.starts_with("build-"), "{}", goal.build_id);
    assert!(goal.combined_log().unwrap().file_name().unwrap().to_str().unwrap().starts_with("build_default_"));
    let manifest = json(goal.dir.join("manifest.json"));
    assert_eq!(manifest["goal"], "build");
    assert_eq!(manifest["requested_operations"], serde_json::json!(["build_all"]));
    assert_eq!(manifest["work_hash"], manifest["operations"][0]["work_hash"]);
    assert_ne!(manifest["work_hash"], "");
    assert!(manifest.get("goal_name").is_none());
    let work = json(goal.dir.join("work.json"));
    assert_eq!((&work["goal"], &work["requested_operations"][0]), (&"build".into(), &"build_all".into()));

    assert!(run("build_all").contains("Operation: build_all"));
    let direct = farm::runs::latest(&farm_dir).unwrap();
    assert!(direct.build_id.starts_with("build_all-"), "{}", direct.build_id);
    assert!(json(direct.dir.join("manifest.json")).get("goal").is_none());
    assert!(json(direct.dir.join("work.json")).get("goal").is_none());

    // Both replay under the name they were run by.
    for (id, name) in [(&goal.build_id, "Goal:       build\n"), (&direct.build_id, "Operation:  build_all\n")] {
        let out = farm(&dir, &["replay", id]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && stderr.contains(name), "stderr={stderr}");
    }
}

/// `deploy` lists operations that share `build`; `first` requires a later
/// entry of `wrong_order`. Every operation appends its name to `order.txt`.
const LISTS: &str = "version: 3\n\n[goal]\ndeploy: linux, windows\nreversed: windows, linux\n\
wrong_order: first, second\nstops: linux, broken, windows\nhosts: linux, elsewhere\n\n\
[.build]\nwork: echo build >> order.txt\n\n\
[.sign]\nwork: echo sign >> order.txt\n\n\
[.windows]\nafter: build, sign\nwork: echo windows >> order.txt\n\n\
[.linux]\nafter: build\nwork: echo linux >> order.txt\n\n\
[.first]\nafter: second\nwork: echo first >> order.txt\n\n\
[.second]\nwork: echo second >> order.txt\n\n\
[.broken]\nwork: false\n\n\
[.elsewhere]\nrequires_host: wasi-*\nwork: echo elsewhere >> order.txt\n";

fn setup_lists() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), LISTS).unwrap();
    dir
}

/// Runs farm; returns whether it succeeded, what ran, and its output.
fn run_order(dir: &TempDir, args: &[&str]) -> (bool, Vec<String>, String) {
    let _ = fs::remove_file(dir.path().join("order.txt"));
    let out = farm(dir, &[&["run", "--non-interactive"], args].concat());
    let ran = fs::read_to_string(dir.path().join("order.txt")).unwrap_or_default();
    let output = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), ran.lines().map(str::to_string).collect(), output)
}

#[test]
fn a_goal_runs_its_operations_in_list_order() {
    let dir = setup_lists();
    let (ok, ran, output) = run_order(&dir, &["--goals-only", "deploy"]);
    assert!(ok, "{output}");
    assert_eq!(ran, ["build", "linux", "sign", "windows"]);
    assert!(output.contains("Goal: deploy (operations linux, windows)"), "{output}");

    let (ok, ran, output) = run_order(&dir, &["reversed"]);
    assert!(ok, "{output}");
    assert_eq!(ran.len(), 4, "shared operations run once: {ran:?}");
    assert_eq!(ran[2..], ["windows", "linux"]);

    // `after:` wins over the list.
    assert_eq!(run_order(&dir, &["wrong_order"]).1, ["second", "first"]);
    // The order is not a dependency.
    assert_eq!(run_order(&dir, &["linux"]).1, ["build", "linux"]);
}

#[test]
fn only_runs_all_listed_operations_without_dependencies() {
    let dir = setup_lists();
    assert_eq!(run_order(&dir, &["--only", "deploy"]).1, ["linux", "windows"]);
    assert_eq!(run_order(&dir, &["--only", "wrong_order"]).1, ["second", "first"]);
}

#[test]
fn a_goal_stops_at_the_first_failure() {
    let dir = setup_lists();
    let (ok, ran, output) = run_order(&dir, &["stops"]);
    assert!(!ok, "{output}");
    assert_eq!(ran, ["build", "linux"]);
    // Not everything ran, so the run's work has no baseline hash.
    let run = farm::runs::latest(&dir.path().join(".farm")).unwrap();
    assert_eq!(run.manifest.unwrap().work_hash, "");
}

#[test]
fn a_host_mismatch_in_a_later_entry_fails_before_anything_runs() {
    let dir = setup_lists();
    let (ok, ran, output) = run_order(&dir, &["hosts"]);
    assert!(!ok && ran.is_empty(), "{ran:?} {output}");
    assert!(output.contains("elsewhere"), "{output}");
}

#[test]
fn a_list_needs_version_3() {
    let dir = setup_lists();
    fs::write(dir.path().join("Farmfile"), LISTS.replace("version: 3", "version: 2")).unwrap();
    let (ok, ran, output) = run_order(&dir, &["deploy"]);
    assert!(!ok && ran.is_empty(), "{output}");
    assert!(output.contains("needs 'version: 3'"), "{output}");
}

const TWO_HOSTS: &str = "version: 3\n\n[goal]\nship: linux, windows\nlint\n\n\
[.linux]\nrequires_host: linux-*\nwork: echo x\n\n\
[.windows]\nrequires_host: windows-*\nwork: echo x\n\n\
[.lint]\nwork: echo LINTED > linted.txt\n";

#[test]
fn a_goal_no_machine_can_run_is_a_warning_and_strict_an_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), TWO_HOSTS).unwrap();
    for args in [&["plan"][..], &["run", "--non-interactive", "lint"]] {
        let out = farm(&dir, args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "stderr={stderr}");
        assert_eq!(stderr.matches("goal 'ship' cannot run on any machine").count(), 1, "stderr={stderr}");
    }
    fs::remove_file(dir.path().join("linted.txt")).unwrap();
    for args in [&["--strict", "plan"][..], &["--strict", "run", "--non-interactive", "lint"]] {
        let out = farm(&dir, args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("1 goal(s) no machine can run"));
    }
    assert!(!dir.path().join("linted.txt").exists(), "strict fails before anything runs");

    // Structure output reports the patterns and leaves the decision to its reader.
    let out = farm(&dir, &["--strict", "plan", "--format", "structure"]);
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
}
