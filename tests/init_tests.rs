//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm init`: the written Farmfile runs, existing files are kept.

use std::path::Path;
use std::process::{Command, Output};

fn farm(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_farm"))
        .args(args)
        .current_dir(dir)
        .env_remove("FARM_FARMFILE")
        .env_remove("FARM_WORKSPACE")
        .output()
        .expect("run farm")
}

fn ok(out: &Output) {
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn init_then_plan_and_run() {
    for minimal in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut args = vec!["init"];
        if minimal {
            args.push("--minimal");
        }
        ok(&farm(dir.path(), &args));

        // Strict: the example must not rely on the parser skipping anything.
        ok(&farm(dir.path(), &["--strict", "plan"]));
        let run = farm(dir.path(), &["run", "test", "--non-interactive"]);
        ok(&run);

        let gitignore = std::fs::read_to_string(dir.path().join(".gitignore")).unwrap();
        assert_eq!(gitignore.lines().filter(|l| *l == ".farm/").count(), 1, "{gitignore}");
    }
}

/// The example's deploy runs once; afterwards its probe says it is done,
/// even with `--no-cache` (records ignored), until the deployed copy
/// differs from the build.
#[test]
fn example_deploy_uses_its_probe() {
    let dir = tempfile::tempdir().unwrap();
    ok(&farm(dir.path(), &["init"]));
    let deploy = |extra: &[&str]| {
        let mut args = vec!["run", "deploy", "--non-interactive"];
        args.extend_from_slice(extra);
        let out = farm(dir.path(), &args);
        ok(&out);
        String::from_utf8_lossy(&out.stdout).contains("already done (probe)")
    };

    assert!(!deploy(&[]), "first run deploys");
    assert!(dir.path().join("deployed.out").exists());
    assert!(deploy(&[]), "second run is done by probe");
    assert!(deploy(&["--no-cache"]), "probe counts without records");

    std::fs::write(dir.path().join("deployed.out"), "other\n").unwrap();
    assert!(!deploy(&["--no-cache"]), "a different deployed copy redeploys");
    assert_eq!(
        std::fs::read(dir.path().join("deployed.out")).unwrap(),
        std::fs::read(dir.path().join("build.out")).unwrap()
    );
}

#[test]
fn init_keeps_an_existing_farmfile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Farmfile"), "mine\n").unwrap();
    std::fs::write(dir.path().join(".gitignore"), "target/\n").unwrap();

    let out = farm(dir.path(), &["init"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already exists"));
    assert_eq!(std::fs::read_to_string(dir.path().join("Farmfile")).unwrap(), "mine\n");
    // Nothing else touched either.
    assert_eq!(std::fs::read_to_string(dir.path().join(".gitignore")).unwrap(), "target/\n");
}

#[test]
fn init_stdout_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let out = farm(dir.path(), &["init", "--stdout", "--minimal"]);
    ok(&out);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("version: 2"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn init_with_farmfile_path_ignores_next_to_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    ok(&farm(dir.path(), &["init", "-f", "sub/Farmfile.ci"]));
    assert!(dir.path().join("sub/Farmfile.ci").exists());
    assert!(dir.path().join("sub/.gitignore").exists());
    assert!(!dir.path().join(".gitignore").exists());
}
