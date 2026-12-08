//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for `farm run --analyze` / `--track-workspace`.

use std::fs;
use std::process::Command;

use tempfile::TempDir;

/// A goal from the `[goal]` section resolves to its operation in analyze
/// mode too, exactly as in a normal run.
#[test]
fn track_workspace_resolves_goal_section() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("Farmfile"),
        "version: 1\n\n[goal]\nbuild: build_all\n\n[.build_all]\nwork: echo BUILT > built.txt\n",
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(dir.path())
        .args(["run", "build", "--track-workspace", "--keep-snapshots", "--non-interactive"])
        .env_remove("FARM_GOAL")
        .env_remove("FARM_VARIANT")
        .env_remove("FARM_TARGET")
        .env_remove("FARM_BUILD_ID")
        .env_remove("FARM_FARMFILE")
        .output()
        .expect("farm runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr={stderr}");
    assert!(!stderr.contains("not found in Farmfile"), "stderr={stderr}");
    assert!(dir.path().join("built.txt").exists(), "the operation ran");
}
