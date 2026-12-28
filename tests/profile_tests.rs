//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for profiles (farm ADR 0003): the branch selects a
//! profile, effects get its settings and secrets, operations get neither,
//! secrets are masked, and anything unclear fails before the run.

#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

const TOKEN: &str = "supersecret-123";

/// `b` records what an operation sees, `deploy` what an effect sees.
const FARMFILE: &str = "version: 2

[profile.production]
branches: master
env: DEPLOY_URL=https://prod.example.com/api
secret: DEPLOY_TOKEN

[profile.development]
branches: dev/*
env: DEPLOY_URL=https://dev.example.com

[.b]
work: sh -c 'echo \"op:${DEPLOY_TOKEN:-none}:${FARM_PROFILE:-none}:${DEPLOY_URL:-none}\" >> ops.log'

[effect.deploy]
after: b
input: src.txt
work: sh -c 'echo \"$FARM_PROFILE $DEPLOY_URL\" >> deploys.log; echo \"token is $DEPLOY_TOKEN\"'
";

fn setup(farmfile: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), farmfile).unwrap();
    fs::write(dir.path().join("src.txt"), "v1").unwrap();
    dir
}

fn farm(dir: &TempDir, goal: &str, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
    cmd.current_dir(dir.path()).args(["run", "--non-interactive", goal]);
    for var in [
        "FARM_GOAL", "FARM_VARIANT", "FARM_TARGET", "FARM_BUILD_ID", "FARM_FARMFILE", "FARM_NO_EFFECTS",
        "FARM_WORKSPACE", "FARM_CTX", "FARM_PROFILE", "FARM_BRANCH", "DEPLOY_TOKEN", "DEPLOY_URL",
    ] {
        cmd.env_remove(var);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("farm runs")
}

fn read(dir: &TempDir, file: &str) -> String {
    fs::read_to_string(dir.path().join(file)).unwrap_or_default()
}

fn out(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// Every build log under `.farm/run/`.
fn logs(dir: &Path) -> String {
    let mut text = String::new();
    for run in fs::read_dir(dir.join(".farm/run")).into_iter().flatten().flatten() {
        for log in fs::read_dir(run.path().join("log")).into_iter().flatten().flatten() {
            text.push_str(&fs::read_to_string(log.path()).unwrap_or_default());
        }
    }
    text
}

fn git(dir: &TempDir, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir.path())
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git runs")
        .status
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn effects_get_the_profile_operations_do_not() {
    let dir = setup(FARMFILE);
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "master"), ("DEPLOY_TOKEN", TOKEN)]);
    assert!(o.status.success(), "{}", out(&o));
    assert_eq!(read(&dir, "ops.log"), "op:none:none:none\n", "an operation sees no secret, profile or setting");
    assert_eq!(read(&dir, "deploys.log"), "production https://prod.example.com/api\n");
    assert!(out(&o).contains("Profile: production (branch master)"), "{}", out(&o));
}

#[test]
fn secrets_are_masked_in_output_and_logs() {
    let dir = setup(FARMFILE);
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "master"), ("DEPLOY_TOKEN", TOKEN)]);
    assert!(o.status.success(), "{}", out(&o));
    assert!(out(&o).contains("token is ***"), "{}", out(&o));
    assert!(!out(&o).contains(TOKEN));
    let logs = logs(dir.path());
    assert!(logs.contains("token is ***"), "{logs}");
    assert!(!logs.contains(TOKEN));
    for entry in walk(&dir.path().join(".farm")) {
        let text = fs::read(&entry).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&text).contains(TOKEN), "secret in {}", entry.display());
    }
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn a_missing_secret_fails_before_anything_runs() {
    let dir = setup(FARMFILE);
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "master")]);
    assert!(!o.status.success());
    assert!(out(&o).contains("profile 'production' needs DEPLOY_TOKEN"), "{}", out(&o));
    assert_eq!(read(&dir, "ops.log"), "", "the build did not run");
}

#[test]
fn an_unmapped_branch_refuses_effects_but_builds() {
    let dir = setup(FARMFILE);
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "hotfix")]);
    assert!(!o.status.success());
    assert!(out(&o).contains("no profile maps branch 'hotfix'"), "{}", out(&o));
    assert_eq!(read(&dir, "ops.log"), "");

    let o = farm(&dir, "b", &[("FARM_BRANCH", "hotfix")]);
    assert!(o.status.success(), "a run without effects needs no profile: {}", out(&o));

    // A declared `default` catches unmapped branches.
    let dir = setup(&FARMFILE.replace("[.b]", "[profile.default]\nenv: DEPLOY_URL=http://localhost\n\n[.b]"));
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "hotfix")]);
    assert!(o.status.success(), "{}", out(&o));
    assert_eq!(read(&dir, "deploys.log"), "default http://localhost\n");
}

#[test]
fn farm_profile_does_not_override_the_branch() {
    let dir = setup(FARMFILE);
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "dev/x"), ("FARM_PROFILE", "production"), ("DEPLOY_TOKEN", TOKEN)]);
    assert!(!o.status.success());
    assert!(out(&o).contains("FARM_PROFILE says 'production'"), "{}", out(&o));
    assert_eq!(read(&dir, "deploys.log"), "");
}

#[test]
fn records_are_kept_per_profile() {
    let dir = setup(FARMFILE);
    let dev = [("FARM_BRANCH", "dev/x")];
    let prod = [("FARM_BRANCH", "master"), ("DEPLOY_TOKEN", TOKEN)];
    assert!(farm(&dir, "deploy", &dev).status.success());
    assert!(farm(&dir, "deploy", &prod).status.success(), "production is another place");
    assert!(farm(&dir, "deploy", &dev).status.success());
    assert_eq!(
        read(&dir, "deploys.log"),
        "development https://dev.example.com\nproduction https://prod.example.com/api\n",
        "development is still deployed: its record was not replaced by production's"
    );
}

#[test]
fn the_checked_out_branch_selects_and_a_committed_env_cannot_hold_secrets() {
    let dir = setup(FARMFILE);
    git(&dir, &["init", "-q", "-b", "master"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let o = farm(&dir, "deploy", &[("DEPLOY_TOKEN", TOKEN)]);
    assert!(o.status.success(), "{}", out(&o));
    assert!(out(&o).contains("Profile: production (branch master)"));

    // A stale FARM_BRANCH does not redirect the deploy.
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "dev/x"), ("DEPLOY_TOKEN", TOKEN)]);
    assert!(!o.status.success());
    assert!(out(&o).contains("FARM_BRANCH is 'dev/x' but the checkout is on branch 'master'"), "{}", out(&o));

    // An untracked .env may hold the token; a committed one may not.
    fs::write(dir.path().join(".env"), format!("DEPLOY_TOKEN={TOKEN}\n")).unwrap();
    fs::write(dir.path().join("src.txt"), "v2").unwrap();
    let o = farm(&dir, "deploy", &[]);
    assert!(o.status.success(), "untracked .env: {}", out(&o));
    git(&dir, &["add", ".env"]);
    let o = farm(&dir, "deploy", &[]);
    assert!(!o.status.success());
    assert!(out(&o).contains("DEPLOY_TOKEN comes from a .env file that git tracks"), "{}", out(&o));
}

#[test]
fn env_cannot_select_a_profile() {
    let dir = setup(FARMFILE);
    fs::write(dir.path().join(".env"), "FARM_PROFILE=production\nFARM_BRANCH=master\n").unwrap();
    let o = farm(&dir, "deploy", &[("DEPLOY_TOKEN", TOKEN)]);
    assert!(!o.status.success(), "{}", out(&o));
    assert!(out(&o).contains("no branch to select a profile by"), "{}", out(&o));
}

#[test]
fn without_profiles_nothing_changes() {
    let farmfile = "version: 1\n\n[effect.deploy]\ninput: src.txt\nwork: sh -c 'echo d >> deploys.log'\n";
    let dir = setup(farmfile);
    assert!(farm(&dir, "deploy", &[("FARM_BRANCH", "anything")]).status.success());
    assert_eq!(read(&dir, "deploys.log"), "d\n");

    // An orchestrator may always pass `--profile default`.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
    let o = cmd
        .current_dir(dir.path())
        .args(["run", "--non-interactive", "--no-cache", "--profile", "default", "deploy"])
        .env_remove("FARM_PROFILE")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", out(&o));

    // Asking for another profile after a branch switch refuses effects.
    let o = farm(&dir, "deploy", &[("FARM_PROFILE", "staging")]);
    assert!(!o.status.success());
    assert!(out(&o).contains("declares no profiles"), "{}", out(&o));
}

#[test]
fn profiles_need_version_2() {
    let dir = setup(&FARMFILE.replace("version: 2", "version: 1"));
    let o = farm(&dir, "deploy", &[("FARM_BRANCH", "dev/x")]);
    assert!(!o.status.success());
    assert!(out(&o).contains("needs 'version: 2'"), "{}", out(&o));
}
