//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests for the Farmfile `[env]` section: environment variables
//! declared there must be injected into every operation's command.

use std::fs;
use std::process::Command;
use tempfile::TempDir;

/// Clear leaked `FARM_*` env vars that an external launcher may have set, so
/// the spawned `farm` subprocess operates against our `TempDir`.
fn isolate_test_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for var in [
            "FARM_CTX",
            "FARM_WORKSPACE",
            "FARM_OPS_DIR",
            "FARM_BUILD_ID",
            "FARM_FARMFILE",
            "FARM_VARIANT",
            "FARM_GOAL",
        ] {
            std::env::remove_var(var);
        }
    });
}

#[test]
fn test_env_section_value_reaches_operation() {
    isolate_test_env();
    let temp_dir = TempDir::new().unwrap();
    let workspace = temp_dir.path();

    let farmfile = r#"version: 1

[env]
GREETING=hello_from_farm_env

[operation.greet]
work: echo "msg=$GREETING"
"#;
    fs::write(workspace.join("Farmfile"), farmfile).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .args(["run", "greet", "--no-cache"])
        .output()
        .expect("Failed to execute farm");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "farm run should succeed. stdout={stdout}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("msg=hello_from_farm_env"),
        "operation should see the [env] value. stdout={stdout}"
    );
}

#[test]
fn test_env_section_overrides_ambient_shell() {
    isolate_test_env();
    let temp_dir = TempDir::new().unwrap();
    let workspace = temp_dir.path();

    let farmfile = r#"version: 1

[env]
GREETING=from_farmfile

[operation.greet]
work: echo "msg=$GREETING"
"#;
    fs::write(workspace.join("Farmfile"), farmfile).unwrap();

    // The caller's shell sets GREETING to something else; the Farmfile must win.
    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .env("GREETING", "from_shell")
        .args(["run", "greet", "--no-cache"])
        .output()
        .expect("Failed to execute farm");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "farm run should succeed. stdout={stdout}");
    assert!(
        stdout.contains("msg=from_farmfile"),
        "[env] should override the ambient shell value. stdout={stdout}"
    );
    assert!(
        !stdout.contains("msg=from_shell"),
        "ambient shell value should not win. stdout={stdout}"
    );
}

#[test]
fn test_env_section_does_not_override_reserved_farm_vars() {
    isolate_test_env();
    let temp_dir = TempDir::new().unwrap();
    let workspace = temp_dir.path();

    // A user trying to set FARM_GOAL via [env] must not clobber the
    // reserved value farm injects for the running operation.
    let farmfile = r#"version: 1

[env]
FARM_GOAL=hacked

[goal]
display: show

[operation.show]
work: echo "goal=$FARM_GOAL"
"#;
    fs::write(workspace.join("Farmfile"), farmfile).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .args(["run", "display", "--no-cache"])
        .output()
        .expect("Failed to execute farm");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "farm run should succeed. stdout={stdout}");
    assert!(
        stdout.contains("goal=display"),
        "reserved FARM_GOAL must reflect the requested goal, not [env]. stdout={stdout}"
    );

    // An operation run directly has no goal: neither `[env]` nor the
    // caller's own FARM_GOAL may pass for one.
    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .env("FARM_GOAL", "ambient")
        .args(["run", "show", "--no-cache"])
        .output()
        .expect("Failed to execute farm");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "farm run should succeed. stdout={stdout}");
    assert!(stdout.lines().any(|l| l.trim() == "goal="), "stdout={stdout}");
}

/// The goal is `FARM_GOAL`; `FARM_TARGET` is the target platform. Without
/// a `[target]` section that is the host, and a Farmfile reading
/// `FARM_TARGET` gets a warning (it may still mean the goal there).
#[test]
fn test_farm_target_is_no_longer_the_goal() {
    isolate_test_env();
    let temp_dir = TempDir::new().unwrap();
    let workspace = temp_dir.path();

    let farmfile = r#"version: 1

[operation.show]
work: echo "goal=$FARM_GOAL target=[$FARM_TARGET] host=[$FARM_HOST]"
"#;
    fs::write(workspace.join("Farmfile"), farmfile).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .env_remove("FARM_TARGET")
        .args(["run", "show", "--no-cache"])
        .output()
        .expect("Failed to execute farm");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "farm run should succeed. stderr={stderr}");
    let host = farm::vendor::protocol::platform::detect_host().unwrap();
    assert!(stdout.contains(&format!("goal= target=[{host}] host=[{host}]")), "stdout={stdout}");
    assert!(stderr.contains("uses FARM_TARGET") && stderr.contains("FARM_GOAL"), "stderr={stderr}");

    // With a `[target]` section, FARM_TARGET clearly is the platform: no warning.
    let farmfile = format!("version: 1\n\n[target]\n{host}\n\n[operation.show]\nwork: echo \"target=$FARM_TARGET\"\n");
    fs::write(workspace.join("Farmfile"), farmfile).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .args(["run", "show", "--no-cache"])
        .output()
        .expect("Failed to execute farm");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stderr={stderr}");
    assert!(!stderr.contains("uses FARM_TARGET"), "stderr={stderr}");
}
