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
