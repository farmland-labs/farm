//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for target platforms: the `[target]` section,
//! `--target`, host lists, `requires_host:`, the `FARM_TARGET*` /
//! `FARM_HOST*` environment, `${FARM_TARGET}` paths, the cache key and the
//! run layout. All checks must happen before any operation runs.
//!
//! The expectations are relative to the machine running the tests (its
//! detected host), so they hold on any host.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use farm::vendor::protocol::platform::{detect_host, Platform};
use tempfile::TempDir;

fn host() -> Platform {
    detect_host().expect("test machine is a known host")
}

/// Same os, other arch: never native here.
fn other_arch() -> Platform {
    let host = host();
    let arch = if host.arch() == "aarch64" { "x86_64" } else { "aarch64" };
    Platform::parse(&format!("{}-{}", host.os(), arch)).unwrap()
}

fn farm(workspace: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_farm"))
        .current_dir(workspace)
        .args(args)
        .env_remove("FARM_GOAL")
        .env_remove("FARM_VARIANT")
        .env_remove("FARM_TARGET")
        .env_remove("FARM_BUILD_ID")
        .env_remove("FARM_FARMFILE")
        .output()
        .expect("farm runs")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn workspace(farmfile: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), farmfile).unwrap();
    dir
}

const SHOW_ENV: &str = r#"[.show]
work: echo "T=$FARM_TARGET OS=$FARM_TARGET_OS ARCH=$FARM_TARGET_ARCH ABI=[$FARM_TARGET_ABI] H=$FARM_HOST HOS=$FARM_HOST_OS HARCH=$FARM_HOST_ARCH CROSS=$FARM_CROSS"
"#;

#[test]
fn no_section_builds_the_host() {
    let host = host();
    let ws = workspace(&format!("version: 1\n\n{SHOW_ENV}"));
    let out = farm(ws.path(), &["run", "show", "--no-cache"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let expected = format!(
        "T={host} OS={} ARCH={} ABI=[] H={host} HOS={} HARCH={} CROSS=0",
        host.os(), host.arch(), host.os(), host.arch()
    );
    assert!(stdout(&out).contains(&expected), "{}", stdout(&out));

    // `--target` naming the host is fine; anything else is not.
    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", &host.to_string()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", &other_arch().to_string()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no [target] section"), "{}", stderr(&out));
    assert!(!stdout(&out).contains("T="), "nothing ran");
}

#[test]
fn section_default_and_errors() {
    let host = host();
    let other = other_arch();
    let ws = workspace(&format!("version: 1\n\n[target]\n{host}\n{other}\n\n{SHOW_ENV}"));

    // Without --target: the one native entry.
    let out = farm(ws.path(), &["run", "show", "--no-cache"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains(&format!("T={host} ")), "{}", stdout(&out));

    // Listed, but not buildable here and no host list: refused before running.
    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", &other.to_string()]);
    assert!(!out.status.success());
    let expected = format!("{other} cannot be built on {host} (allowed hosts: {other})");
    assert!(stderr(&out).contains(&expected), "{}", stderr(&out));
    assert!(!stdout(&out).contains("T="), "nothing ran");

    // Not listed at all.
    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", "wasi-wasm32"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("not in the Farmfile's [target] section"), "{}", stderr(&out));

    // Not a platform name.
    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", "--evil"]);
    assert!(!out.status.success());
}

#[test]
fn several_native_entries_need_a_choice() {
    let host = host();
    let ws = workspace(&format!("version: 1\n\n[target]\n{host}\n{host}-musl\n\n{SHOW_ENV}"));

    let out = farm(ws.path(), &["run", "show", "--no-cache"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("several targets are native"), "{}", stderr(&out));

    // The abi never makes a build cross.
    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", &format!("{host}-musl")]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains(&format!("T={host}-musl ")), "{}", stdout(&out));
    assert!(stdout(&out).contains("ABI=[musl]") && stdout(&out).contains("CROSS=0"), "{}", stdout(&out));
}

#[test]
fn host_list_allows_cross_and_hostless_targets() {
    let host = host();
    let other = other_arch();
    let ws = workspace(&format!(
        "version: 1\n\n[target]\n{host}\n{other}: {}-*\nwasi-wasm32: *\n\n{SHOW_ENV}",
        host.os()
    ));

    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", &other.to_string()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains(&format!("T={other} ")) && stdout(&out).contains("CROSS=1"), "{}", stdout(&out));
    assert!(stdout(&out).contains(&format!("(cross, on {host})")), "{}", stdout(&out));

    let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", "wasi-wasm32"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("T=wasi-wasm32 OS=wasi ARCH=wasm32") && stdout(&out).contains("CROSS=1"));
}

#[test]
fn hostless_target_without_hosts_is_a_parse_error() {
    let ws = workspace(&format!("version: 1\n\n[target]\nwasi-wasm32\n\n{SHOW_ENV}"));
    let out = farm(ws.path(), &["run", "show", "--no-cache"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("'wasi-wasm32' has no native host; list the hosts that build it"), "{}", stderr(&out));
}

#[test]
fn requires_host_fails_before_anything_runs() {
    let ws = workspace(
        "version: 1\n\n\
         [.prepare]\nwork: touch prepared\n\n\
         [.sign]\nrequires_host: none-*\nafter: prepare\nwork: touch signed\n\n\
         [.anywhere]\nrequires_host: *\nwork: touch anywhere\n",
    );
    let out = farm(ws.path(), &["run", "sign", "--no-cache"]);
    assert!(!out.status.success());
    let expected = format!("operation 'sign' requires host none-*, but this host is {}", host());
    assert!(stderr(&out).contains(&expected), "{}", stderr(&out));
    assert!(!ws.path().join("prepared").exists(), "a dependency must not run either");

    // Not part of the run: no check. A matching pattern runs.
    let out = farm(ws.path(), &["run", "prepare", "--no-cache"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let out = farm(ws.path(), &["run", "anywhere", "--no-cache"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(ws.path().join("anywhere").exists());
}

/// `${FARM_TARGET}` gives each target its own output path, and the target
/// is part of the cache key: building one target never reuses another's
/// entry, and both stay warm.
#[test]
fn target_paths_and_cache_key() {
    let host = host();
    let ws = workspace(&format!(
        "version: 1\n\n[target]\n{host}\nwasi-wasm32: *\n\n\
         [.build]\ninput: src.txt\noutput: dist/${{FARM_TARGET}}/out.txt\n\
         work: mkdir -p dist/$FARM_TARGET && echo built > dist/$FARM_TARGET/out.txt && echo BUILT\n"
    ));
    fs::write(ws.path().join("src.txt"), "same inputs").unwrap();

    let native = farm(ws.path(), &["run", "build"]);
    assert!(native.status.success() && stdout(&native).contains("BUILT"), "{}", stderr(&native));
    let wasm = farm(ws.path(), &["run", "build", "--target", "wasi-wasm32"]);
    assert!(stdout(&wasm).contains("BUILT"), "another target is no cache hit: {}", stdout(&wasm));
    assert!(ws.path().join(format!("dist/{host}/out.txt")).exists());
    assert!(ws.path().join("dist/wasi-wasm32/out.txt").exists());

    let again = farm(ws.path(), &["run", "build"]);
    assert!(again.status.success());
    assert!(stdout(&again).contains("Cache: hit") && !stdout(&again).contains("BUILT"), "{}", stdout(&again));
}

#[test]
fn run_layout_records_target_and_host() {
    let host = host();
    let ws = workspace(&format!("version: 1\n\n[target]\n{host}\nwasi-wasm32: *\n\n{SHOW_ENV}"));
    for target in [host.to_string(), "wasi-wasm32".to_string()] {
        let out = farm(ws.path(), &["run", "show", "--no-cache", "--target", &target]);
        assert!(out.status.success(), "{}", stderr(&out));
    }

    let runs = farm::runs::find_runs(&ws.path().join(".farm"), "show", None);
    assert_eq!(runs.len(), 2, "one history per goal × variant × target");
    for run in &runs {
        let manifest = run.manifest.as_ref().unwrap();
        assert_eq!(manifest.host, host.to_string());
        let log = run.log_dir().join(format!("show_default_{}.log", manifest.target));
        assert!(log.exists(), "{}", log.display());
        assert_eq!(run.combined_log().as_deref(), Some(log.as_path()));
    }
    let wasm = runs.iter().find(|r| r.target() == Some("wasi-wasm32")).unwrap();
    assert_eq!(wasm.manifest.as_ref().unwrap().platform_label(), format!("wasi-wasm32 on {host}"));
}

#[test]
fn targets_command_lists_what_this_host_can_build() {
    let host = host();
    let other = other_arch();
    let ws = workspace(&format!(
        "version: 1\n\n[target]\n{host}\n{other}\nwasi-wasm32: {}-*\n\n{SHOW_ENV}",
        host.os()
    ));
    let out = farm(ws.path(), &["targets"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with(&format!("host: {host}\n")), "{text}");
    let line = |name: &str| text.lines().find(|l| l.trim_start().starts_with(name)).unwrap_or("").to_string();
    assert!(line(&host.to_string()).ends_with("native"), "{text}");
    assert!(line(&other.to_string()).ends_with(&format!("not on this host (allowed: {other})")), "{text}");
    assert!(line("wasi-wasm32").ends_with(&format!("cross (allowed: {}-*)", host.os())), "{text}");

    let ws = workspace(&format!("version: 1\n\n{SHOW_ENV}"));
    let out = farm(ws.path(), &["targets"]);
    assert!(stdout(&out).contains("no [target] section"), "{}", stdout(&out));
}
