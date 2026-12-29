//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Real-binary tests for shell completion: option values come from the
//! Farmfile, and every fixed value offered is one farm accepts.

use std::fs;
use std::process::Command;

use tempfile::TempDir;

const FARMFILE: &str = "version: 2

[goal]
ship: build

[variant]
debug
release

[profile.production]
branches: master, release/*

[profile.default]

[.build]
help: Build it
work: echo build
";

fn farm(dir: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_farm"));
    cmd.current_dir(dir.path());
    for var in ["FARM_FARMFILE", "FARM_PROFILE", "FARM_VARIANT", "FARM_STRICT", "FARM_NO_EFFECTS"] {
        cmd.env_remove(var);
    }
    cmd
}

fn project() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Farmfile"), FARMFILE).unwrap();
    dir
}

/// `(value, description)` offered for the last, empty word of `words`.
fn complete(dir: &TempDir, words: &[&str]) -> Vec<(String, String)> {
    let out = farm(dir)
        .env("FARM_COMPLETE", "zsh")
        .env("_CLAP_COMPLETE_INDEX", (words.len() + 1).to_string())
        .args(["--", "farm"])
        .args(words)
        .arg("")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            let (value, help) = l.split_once(':').unwrap_or((l, ""));
            (value.to_string(), help.replace('\\', ""))
        })
        .collect()
}

fn values(dir: &TempDir, words: &[&str]) -> Vec<String> {
    complete(dir, words).into_iter().map(|(v, _)| v).collect()
}

#[test]
fn profiles_complete_from_the_farmfile() {
    let dir = project();
    for words in [&["--profile"][..], &["run", "--profile"], &["plan", "--profile"]] {
        let mut got = complete(&dir, words);
        got.sort();
        assert_eq!(got.len(), 2, "{words:?}: {got:?}");
        assert_eq!(got[0], ("default".into(), "fallback profile".into()));
        assert_eq!(got[1], ("production".into(), "branches: master, release/*".into()));
    }
}

#[test]
fn variants_complete_with_the_built_in_default() {
    let dir = project();
    for words in [&["--variant"][..], &["run", "--variant"], &["plan", "--variant"], &["log", "--variant"]] {
        let mut got = values(&dir, words);
        got.sort();
        assert_eq!(got, ["debug", "default", "release"], "{words:?}");
    }
}

#[test]
fn cache_commands_offer_operations_not_goals() {
    let dir = project();
    let got = values(&dir, &["cache", "remove", "--operation"]);
    assert_eq!(got, ["build"]);
    let got = values(&dir, &["cache", "check"]);
    assert!(got.contains(&"build".to_string()) && !got.contains(&"ship".to_string()), "{got:?}");
}

#[test]
fn every_offered_plan_format_and_log_mode_is_accepted() {
    let dir = project();
    let formats = values(&dir, &["plan", "--format"]);
    assert_eq!(formats, ["tree", "list", "dot", "json", "structure"]);
    for format in formats {
        let out = farm(&dir).args(["plan", "--format", &format]).output().unwrap();
        assert!(out.status.success(), "{format}: {}", String::from_utf8_lossy(&out.stderr));
    }
    let modes = values(&dir, &["run", "--log-output"]);
    assert_eq!(modes, ["file", "file-split", "stdout", "none"]);
    for mode in modes {
        assert!(farm::build_logger::LogMode::from_str(&mode).is_ok(), "{mode}");
    }
}

#[test]
fn no_farmfile_is_not_an_error() {
    let dir = TempDir::new().unwrap();
    assert!(values(&dir, &["--profile"]).is_empty());
    assert_eq!(values(&dir, &["--variant"]), ["default"]);
}
