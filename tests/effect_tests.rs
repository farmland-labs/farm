//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for effect operations (farm ADR 0002): an
//! `[effect.deploy]` pulled in as a dependency is satisfied by a record of
//! this context or by its probe, and runs otherwise, so a fresh machine
//! does not fail. Only `--no-effects` refuses.

use std::fs;
use std::process::{Command, Output};

use tempfile::TempDir;

/// `deploy` appends to `deploys.log`, so tests can count deploys. The
/// probe compares the deployed copy with the artifact; `PROBE_EXIT` makes
/// it fail with that code, `BROKEN` makes the deploy not take, `FAIL`
/// makes it fail before deploying.
const FARMFILE: &str = "version: 1

[.b]
input: src.txt
output: b.guard
work: cp src.txt b.guard

[effect.deploy]
after: b
input: b.guard
work: sh -c '[ -z \"$FAIL\" ] || exit 1; echo x >> deploys.log; [ -n \"$BROKEN\" ] || cp b.guard deployed.txt'

[.postflight]
after: deploy
work: echo smoke >> smoke.log
";

const PROBE: &str = "probe: sh -c '[ -z \"$PROBE_EXIT\" ] || exit $PROBE_EXIT; cmp -s b.guard deployed.txt 2>/dev/null || exit 1'\n";

fn farm(dir: &TempDir, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
    cmd.current_dir(dir.path())
        .args(args)
        .env_remove("FARM_GOAL")
        .env_remove("FARM_VARIANT")
        .env_remove("FARM_TARGET")
        .env_remove("FARM_BUILD_ID")
        .env_remove("FARM_FARMFILE")
        .env_remove("FARM_NO_EFFECTS")
        .env_remove("FARM_WORKSPACE")
        .env_remove("FARM_CTX");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("farm runs")
}

fn run(dir: &TempDir, goal: &str, extra: &[&str]) -> Output {
    let mut args = vec!["run", "--non-interactive"];
    args.extend_from_slice(extra);
    args.push(goal);
    farm(dir, &args, &[])
}

fn setup(probe: bool) -> TempDir {
    let dir = TempDir::new().unwrap();
    let farmfile = if probe {
        FARMFILE.replace("cp b.guard deployed.txt'\n", &format!("cp b.guard deployed.txt'\n{PROBE}"))
    } else {
        FARMFILE.to_string()
    };
    fs::write(dir.path().join("Farmfile"), farmfile).unwrap();
    fs::write(dir.path().join("src.txt"), "v1").unwrap();
    dir
}

fn deploys(dir: &TempDir) -> usize {
    fs::read_to_string(dir.path().join("deploys.log")).map(|s| s.lines().count()).unwrap_or(0)
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn deploy_then_postflight_deploys_once() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &[]).status.success());
    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 1);
    assert!(dir.path().join("smoke.log").exists());
}

#[test]
fn changed_inputs_redeploy_before_postflight() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &[]).status.success());
    fs::write(dir.path().join("src.txt"), "v2").unwrap();

    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Effect: running: effect=deploy reason=\"its inputs or definition changed"), "stdout={stdout}");
    assert_eq!(deploys(&dir), 2);
    assert_eq!(fs::read_to_string(dir.path().join("deployed.txt")).unwrap(), "v2");
}

#[test]
fn a_fresh_context_deploys_then_runs_postflight() {
    let dir = setup(false);
    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 1);
    assert!(dir.path().join("smoke.log").exists());
}

#[test]
fn no_cache_ignores_records_so_the_effect_runs() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &[]).status.success());
    let out = run(&dir, "postflight", &["--no-cache"]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 2);
}

#[test]
fn no_effects_refuses_even_a_requested_effect() {
    let dir = setup(false);
    let out = run(&dir, "deploy", &["--no-effects"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--no-effects"), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 0);

    let out = farm(&dir, &["run", "--non-interactive", "deploy"], &[("FARM_NO_EFFECTS", "1")]);
    assert!(!out.status.success());
    assert_eq!(deploys(&dir), 0);
}

#[test]
fn with_effects_is_gone() {
    let dir = setup(false);
    let out = run(&dir, "deploy", &["--with-effects"]);
    assert!(!out.status.success());
    assert_eq!(deploys(&dir), 0);
}

#[test]
fn an_effect_shared_by_several_goals_gets_a_hint() {
    let dir = setup(false);
    let farmfile = format!("{FARMFILE}\n[.smoke]\nafter: deploy\nwork: echo smoke\n");
    fs::write(dir.path().join("Farmfile"), farmfile).unwrap();

    let out = farm(&dir, &["plan"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("effect 'deploy' is pulled in by several goals (postflight, smoke)"), "stdout={stdout}");

    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert!(stderr(&out).contains("safe to run concurrently"), "stderr={}", stderr(&out));

    // No hint when it is skipped: nothing runs concurrently then.
    let out = run(&dir, "smoke", &[]);
    assert!(!stderr(&out).contains("safe to run concurrently"), "stderr={}", stderr(&out));
}

#[test]
fn a_satisfied_probe_skips_even_a_requested_effect() {
    let dir = setup(true);
    assert!(run(&dir, "deploy", &[]).status.success());
    assert_eq!(deploys(&dir), 1);
    // Reconcile: the probe says the artifact is deployed.
    assert!(run(&dir, "deploy", &[]).status.success());
    assert_eq!(deploys(&dir), 1);
}

#[test]
fn a_probe_counts_a_deploy_done_elsewhere() {
    let dir = setup(true);
    // Build b, then "deploy by hand": no record exists.
    assert!(run(&dir, "b", &[]).status.success());
    fs::copy(dir.path().join("b.guard"), dir.path().join("deployed.txt")).unwrap();
    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 0);
}

#[test]
fn a_deploy_that_did_not_take_fails_verification() {
    let dir = setup(true);
    let out = farm(&dir, &["run", "--non-interactive", "deploy"], &[("BROKEN", "1")]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("its probe reports the system is not in the expected state"), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 1);
}

#[test]
fn a_probe_exit_code_other_than_0_or_1_fails_the_run() {
    let dir = setup(true);
    let out = farm(&dir, &["run", "--non-interactive", "deploy"], &[("PROBE_EXIT", "7")]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("exit code 7"), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 0);
}

#[test]
fn the_manifest_reports_effect_outcomes() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &["--build-id", "first"]).status.success());
    assert!(run(&dir, "postflight", &["--build-id", "second"]).status.success());
    let read = |id: &str| fs::read_to_string(dir.path().join(".farm/run").join(id).join("manifest.json")).unwrap();
    assert!(read("first").contains("\"effect\": \"ran\""));
    assert!(read("second").contains("\"effect\": \"satisfied_by_record\""));
}

#[test]
fn plan_marks_effects() {
    let dir = setup(true);
    let out = farm(&dir, &["plan", "--format", "list"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("effect, probe:"), "stdout={stdout}");
    let out = farm(&dir, &["plan"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("deploy ep"), "stdout={stdout}");
}

#[test]
fn ctx_env_prints_the_workspace() {
    let dir = setup(false);
    assert!(run(&dir, "b", &[]).status.success());
    let out = farm(&dir, &["ctx", "env"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("export FARM_WORKSPACE="), "stdout={stdout} stderr={}", stderr(&out));
}

#[test]
fn reverting_the_definition_redeploys() {
    let dir = setup(false);
    let farmfile = |marker: &str| FARMFILE.replace("echo x >> deploys.log", &format!("echo {marker} >> deploys.log"));
    assert!(run(&dir, "deploy", &[]).status.success());
    fs::write(dir.path().join("Farmfile"), farmfile("y")).unwrap();
    assert!(run(&dir, "postflight", &[]).status.success());
    assert_eq!(deploys(&dir), 2);
    // Back to the first definition: the system runs the second one now.
    fs::write(dir.path().join("Farmfile"), FARMFILE).unwrap();
    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 3, "the revert must deploy again");
}

#[test]
fn after_changes_redeploy_output_changes_do_not() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &[]).status.success());
    // A new output pattern is not what is deployed.
    fs::write(dir.path().join("Farmfile"), FARMFILE.replace("[effect.deploy]\n", "[effect.deploy]\noutput: deploy.txt\n")).unwrap();
    assert!(run(&dir, "postflight", &[]).status.success());
    assert_eq!(deploys(&dir), 1);
    // A new prerequisite changes what the deploy starts from.
    let with_lint = format!("{}\n[.lint]\nwork: true\n", FARMFILE.replace("after: b\n", "after: b, lint\n"));
    fs::write(dir.path().join("Farmfile"), with_lint).unwrap();
    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 2);
}

#[test]
fn an_effect_without_input_gets_a_hint() {
    let dir = setup(false);
    fs::write(dir.path().join("Farmfile"), FARMFILE.replace("after: b\ninput: b.guard\n", "after: b\n")).unwrap();
    let out = farm(&dir, &["plan"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("effect 'deploy' has no input:"), "stdout={stdout}");

    assert!(run(&dir, "deploy", &[]).status.success());
    let out = run(&dir, "postflight", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert!(stderr(&out).contains("has no input:"), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 1);
}

#[test]
fn a_requested_effect_that_is_done_is_skipped_unless_no_cache() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &[]).status.success());
    let out = run(&dir, "deploy", &[]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("--no-cache to run it anyway"));
    assert_eq!(deploys(&dir), 1);

    assert!(run(&dir, "deploy", &["--no-cache"]).status.success());
    assert_eq!(deploys(&dir), 2);
}

#[test]
fn a_failed_deploy_forgets_the_previous_record() {
    let dir = setup(false);
    assert!(run(&dir, "deploy", &[]).status.success());
    fs::write(dir.path().join("src.txt"), "v2").unwrap();
    let out = farm(&dir, &["run", "--non-interactive", "deploy"], &[("FAIL", "1")]);
    assert!(!out.status.success());
    // Back to v1: the failed attempt may have changed the system.
    fs::write(dir.path().join("src.txt"), "v1").unwrap();
    assert!(run(&dir, "postflight", &[]).status.success());
    assert_eq!(deploys(&dir), 2);
}

#[test]
fn contexts_share_the_records() {
    let dir = setup(false);
    assert!(farm(&dir, &["run", "--non-interactive", "deploy"], &[("FARM_CTX", "main")]).status.success());
    let out = farm(&dir, &["run", "--non-interactive", "postflight"], &[("FARM_CTX", "feature")]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert_eq!(deploys(&dir), 1);
}

#[test]
fn the_farm_dir_is_ignored_by_git() {
    let dir = setup(false);
    assert!(run(&dir, "b", &[]).status.success());
    assert!(fs::read_to_string(dir.path().join(".farm/.gitignore")).unwrap().contains('*'));
}

#[test]
fn switching_branches_redeploys_each_time() {
    let dir = setup(false);
    let postflight = |ctx: &str| farm(&dir, &["run", "--non-interactive", "postflight"], &[("FARM_CTX", ctx)]);
    // main deploys v1.
    assert!(postflight("main").status.success());
    // feature has other sources: it deploys v2, never main's state.
    fs::write(dir.path().join("src.txt"), "v2").unwrap();
    assert!(postflight("feature").status.success());
    assert_eq!(fs::read_to_string(dir.path().join("deployed.txt")).unwrap(), "v2");
    // Back on main: v2 is deployed now, so main deploys v1 again.
    fs::write(dir.path().join("src.txt"), "v1").unwrap();
    assert!(postflight("main").status.success());
    assert_eq!(fs::read_to_string(dir.path().join("deployed.txt")).unwrap(), "v1");
    assert_eq!(deploys(&dir), 3);
}
