//! SPDX-License-Identifier: MIT OR Apache-2.0

//! End-to-end checks for the guarantees in `SECURITY.md` that unit tests
//! cannot show: they run the real `farm` binary in a scratch workspace.

use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
#[cfg(unix)]
use std::time::{Duration, Instant};

use tempfile::TempDir;

/// Clear leaked `FARM_*` env vars once per test process (see
/// `cache_integration_tests.rs`).
fn isolate_test_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for var in ["FARM_CTX", "FARM_WORKSPACE", "FARM_OPS_DIR", "FARM_BUILD_ID", "FARM_FARMFILE", "FARM_VARIANT", "FARM_TARGET"] {
            std::env::remove_var(var);
        }
    });
}

/// A workspace at `<tmp>/ws`, so tests can check that nothing escapes into
/// `<tmp>`.
struct Workspace {
    root: TempDir,
    dir: PathBuf,
}

impl Workspace {
    fn new(farmfile: &str) -> Self {
        isolate_test_env();
        let root = TempDir::new().unwrap();
        let dir = root.path().join("ws");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("Farmfile"), farmfile).unwrap();
        Self { root, dir }
    }

    fn farm(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
        cmd.current_dir(&self.dir).stdin(Stdio::null());
        cmd
    }

    fn run(&self, goal: &str, extra: &[&str]) -> Output {
        self.farm().args(["run", "--non-interactive", goal]).args(extra).output().unwrap()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    /// The manifest of the only run in the workspace.
    fn manifest(&self) -> serde_json::Value {
        let runs: Vec<_> = fs::read_dir(self.dir.join(".farm/run")).unwrap().flatten().collect();
        assert_eq!(runs.len(), 1, "expected exactly one run");
        let text = fs::read_to_string(runs[0].path().join("manifest.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// The log file of the only run in the workspace.
    fn log_file(&self) -> PathBuf {
        let run = fs::read_dir(self.dir.join(".farm/run")).unwrap().flatten().next().unwrap().path();
        fs::read_dir(run.join("log")).unwrap().flatten().next().unwrap().path()
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(&self.dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
}

#[cfg(unix)]
fn wait_for(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if fs::read_to_string(path).is_ok_and(|s| !s.trim().is_empty()) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// The buddy's credentials never reach a step, nor the manifest.
#[test]
fn buddy_credentials_never_reach_steps() {
    let ws = Workspace::new("version: 1\n\n[operation.show]\nwork: env > env.txt\n");
    let out = ws.farm()
        .args(["run", "--non-interactive", "show"])
        .env("FARM_BUDDY_API_KEY", "sk-not-for-steps-1234")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let env = ws.read("env.txt");
    assert!(env.contains("PATH="), "the step ran: {env}");
    assert!(!env.contains("FARM_BUDDY_") && !env.contains("sk-not-for-steps"), "{env}");
    assert!(!ws.manifest().to_string().contains("sk-not-for-steps"));
}

/// Ids that would leave `.farm/` are refused before anything is written.
#[test]
fn path_like_ids_are_refused() {
    let ws = Workspace::new("version: 1\n\n[operation.x]\nwork: echo ran > ran.txt\n");

    let out = ws.run("x", &["--build-id", "../../escaped"]);
    assert!(!out.status.success());
    assert!(!ws.root.path().join("escaped").exists() && !ws.dir.join("escaped").exists());
    assert_eq!(ws.read("ran.txt"), "", "no step ran");

    let out = ws.farm().args(["ctx", "run", "delete", "-b", "../..", "-y"]).output().unwrap();
    assert!(!out.status.success());
    assert!(ws.dir.join("Farmfile").exists(), "nothing outside .farm/run was deleted");
}

/// A symlinked `.farm/run` is refused, and nothing is written through it.
#[cfg(unix)]
#[test]
fn symlinked_farm_dir_is_refused() {
    let ws = Workspace::new("version: 1\n\n[operation.x]\nwork: echo ran > ran.txt\n");
    let outside = ws.root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(ws.dir.join(".farm")).unwrap();
    std::os::unix::fs::symlink(&outside, ws.dir.join(".farm/run")).unwrap();

    let out = ws.run("x", &[]);
    assert!(!out.status.success());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing written through the link");
    assert_eq!(ws.read("ran.txt"), "", "no step ran");
}

/// SIGTERM stops the step and what it started in the background, records
/// the run as cancelled and exits with 128 + 15.
#[cfg(unix)]
#[test]
fn sigterm_stops_the_build_and_records_it() {
    let ws = Workspace::new(
        "version: 1\n\n[operation.long]\nwork:\n    sleep 60 &\n    echo $! > bg.pid\n    sleep 60\n",
    );
    let mut child = ws.farm()
        .args(["run", "--non-interactive", "long"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(wait_for(&ws.dir.join("bg.pid"), Duration::from_secs(15)), "step started");
    let bg: i32 = ws.read("bg.pid").trim().parse().unwrap();

    // SAFETY: plain kill(2) on the child we spawned.
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGTERM) }, 0);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "farm did not stop");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(128 + libc::SIGTERM));
    assert_eq!(ws.manifest()["status"], "cancelled");

    // The background `sleep` is gone (reaped by init once its group died).
    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: signal 0 only checks that the process exists.
    while unsafe { libc::kill(bg, 0) } == 0 {
        assert!(Instant::now() < deadline, "background process {bg} still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A reader that goes away (`farm run … | head`) does not break the build.
#[cfg(unix)]
#[test]
fn closed_output_pipe_does_not_break_the_build() {
    let ws = Workspace::new(
        "version: 1\n\n[operation.many]\nwork:\n    seq 1 50000\n    echo ok > done.txt\n",
    );
    let script = format!("'{}' run --non-interactive many | head -n 1", env!("CARGO_BIN_EXE_farm"));
    let out = Command::new("sh").arg("-c").arg(script).current_dir(&ws.dir).output().unwrap();
    assert!(out.status.success());
    assert!(wait_for(&ws.dir.join("done.txt"), Duration::from_secs(15)), "the step finished");
    // `farm` may still be writing its manifest after `head` returned.
    let deadline = Instant::now() + Duration::from_secs(10);
    while ws.manifest()["status"] != "ok" {
        assert!(Instant::now() < deadline, "run not recorded as ok: {}", ws.manifest()["status"]);
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Each branch has its own cache: outputs another branch left on disk are
/// rebuilt, and switching back finds the branch's own entry.
#[test]
fn each_branch_has_its_own_cache() {
    let ws = Workspace::new(
        "version: 1\n\n[operation.build]\ninput: src/a.txt\noutput: out.txt\nwork:\n    echo run >> runs.log\n    cp src/a.txt out.txt\n",
    );
    fs::create_dir(ws.dir.join("src")).unwrap();
    fs::write(ws.dir.join("src/a.txt"), "same on every branch").unwrap();
    fs::write(ws.dir.join(".gitignore"), ".farm/\nruns.log\nout.txt\n").unwrap();
    ws.git(&["init", "-q"]);
    ws.git(&["add", "."]);
    ws.git(&["commit", "-q", "-m", "init"]);

    let runs = || ws.read("runs.log").lines().count();
    assert!(ws.run("build", &[]).status.success());
    assert!(ws.run("build", &[]).status.success());
    assert_eq!(runs(), 1, "second run on the same branch is a cache hit");

    ws.git(&["checkout", "-q", "-b", "other"]);
    assert!(ws.run("build", &[]).status.success());
    assert_eq!(runs(), 2, "another branch does not reuse the first branch's entry");

    ws.git(&["checkout", "-q", "-"]);
    assert!(ws.run("build", &[]).status.success());
    assert_eq!(runs(), 2, "back on the first branch, its own entry is used");
}

/// `farm log` removes control characters from a log file that was edited
/// afterwards; `--raw` shows the file as it is.
#[test]
fn farm_log_strips_control_characters_from_a_tampered_file() {
    let ws = Workspace::new("version: 1\n\n[operation.x]\nwork: echo hello\n");
    assert!(ws.run("x", &[]).status.success());
    let log = ws.log_file();
    let mut text = fs::read_to_string(&log).unwrap();
    text.push_str("\x1b]0;evil title\x07tampered\x1b[2J line\n");
    fs::write(&log, text).unwrap();

    let shown = ws.farm().arg("log").output().unwrap();
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(shown.contains("tampered"), "{shown}");
    assert!(!shown.contains('\x1b') && !shown.contains('\x07'), "{shown:?}");

    let raw = ws.farm().args(["log", "--raw"]).output().unwrap();
    assert!(String::from_utf8_lossy(&raw.stdout).contains("\x1b]0;evil title"));
}
