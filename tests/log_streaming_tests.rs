//! SPDX-License-Identifier: MIT OR Apache-2.0


//! Integration tests: command output is streamed line-by-line into the build
//! log file (merged combined log, and separated streams in split mode).

/// Read the combined log of the most recent run of `goal`.
///
/// Run directories are per-invocation since ADR 0001, so their names are
/// generated; tests resolve them through the manifest rather than assuming
/// `.farm/run/{goal}/`.
fn latest_log(workspace: &std::path::Path, goal: &str) -> String {
    let run = farm::runs::find_runs(&workspace.join(".farm"), goal, None)
        .into_iter()
        .next()
        .expect("run should be recorded");
    let path = run.combined_log().expect("combined log should exist");
    std::fs::read_to_string(path).expect("combined log should be readable")
}

/// Split-stream log pair (`*_stdout.log`, `*_stderr.log`) of the most recent
/// run of `goal`.
fn latest_split_logs(workspace: &std::path::Path, goal: &str, variant: &str) -> (String, String) {
    let run = farm::runs::find_runs(&workspace.join(".farm"), goal, None)
        .into_iter()
        .next()
        .expect("run should be recorded");
    let read = |suffix: &str| {
        // `<goal>_<variant>_<target>`, from the run's manifest
        let stem = run.log_stem().expect("manifest names the log");
        assert!(stem.starts_with(&format!("{goal}_{variant}_")), "{stem}");
        let path = run.log_dir().join(format!("{stem}_{suffix}.log"));
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{} log should exist at {}: {}", suffix, path.display(), e))
    };
    (read("stdout"), read("stderr"))
}

use std::fs;
use std::process::Command;
use tempfile::TempDir;

/// Clear leaked `FARM_*` env vars that an external launcher may have set, so
/// the spawned `farm` subprocess operates against our `TempDir` and the run
/// directory is keyed on the goal name (`greet`) as expected.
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
fn test_output_streams_into_combined_log_in_order() {
    isolate_test_env();
    let temp = TempDir::new().unwrap();
    let ws = temp.path();

    let farmfile = r#"version: 1

[operation.greet]
work: printf 'line1\nline2\nline3\n'
"#;
    fs::write(ws.join("Farmfile"), farmfile).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(ws)
        .args(["run", "greet", "--no-cache"])
        .output()
        .expect("run farm");
    assert!(
        output.status.success(),
        "farm run should succeed. stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let log = latest_log(ws, "greet");

    for line in ["line1", "line2", "line3"] {
        assert!(log.contains(line), "log missing {line}:\n{log}");
    }
    let (p1, p2, p3) = (
        log.find("line1").unwrap(),
        log.find("line2").unwrap(),
        log.find("line3").unwrap(),
    );
    assert!(p1 < p2 && p2 < p3, "streamed lines out of order:\n{log}");

    // Streamed merged output carries no per-stream framing, but keeps the
    // surrounding [farm] header/footer.
    assert!(!log.contains("[stdout]"), "merged log must not be framed:\n{log}");
    let tag = farm::framing::tag_of(&log).expect("log opens with the run's tag");
    assert!(log.contains(&format!("{tag} operation=greet")), "missing stage header:\n{log}");
    assert!(log.contains("exit_code=0 success=true"), "missing footer:\n{log}");
}

#[test]
fn test_split_mode_separates_streams_into_files() {
    isolate_test_env();
    let temp = TempDir::new().unwrap();
    let ws = temp.path();

    let farmfile = r#"version: 1

[operation.greet]
work: echo OUTLINE; echo ERRLINE 1>&2
"#;
    fs::write(ws.join("Farmfile"), farmfile).unwrap();

    // file-split picks the two-file layout; split-streams keeps stdout/stderr
    // on separate capture threads so each lands in its own file.
    let output = Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(ws)
        .args([
            "run",
            "greet",
            "--no-cache",
            "--log-output",
            "file-split",
            "--split-streams",
        ])
        .output()
        .expect("run farm");
    assert!(
        output.status.success(),
        "farm run should succeed. stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let (stdout_log, stderr_log) = latest_split_logs(ws, "greet", "default");

    // The cmd header (written to both files) echoes the full command, so both
    // markers appear once there. Correct separation means the *output* line
    // adds exactly one more occurrence to its own file: OUTLINE → 2 in stdout
    // (header + output), 1 in stderr (header only); ERRLINE the mirror.
    assert_eq!(stdout_log.matches("OUTLINE").count(), 2, "OUTLINE should appear in stdout header+output:\n{stdout_log}");
    assert_eq!(stdout_log.matches("ERRLINE").count(), 1, "ERRLINE must not stream into the stdout file:\n{stdout_log}");
    assert_eq!(stderr_log.matches("ERRLINE").count(), 2, "ERRLINE should appear in stderr header+output:\n{stderr_log}");
    assert_eq!(stderr_log.matches("OUTLINE").count(), 1, "OUTLINE must not stream into the stderr file:\n{stderr_log}");
    assert!(!stdout_log.contains("[stdout]"), "no framing markers in streamed files:\n{stdout_log}");
}
