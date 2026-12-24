//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Loading of the workspace `.env` file.
//!
//! Only `<cwd>/.env` is read. Parent directories are never searched: a `.env`
//! further up (a shared `/tmp`, an operator's home directory) belongs to
//! someone else and must not reach the operations farm runs. Variables that
//! are already set win over the file, and a few variables that change how
//! processes load code or how farm resolves its own paths can never be set
//! from it.

use std::path::{Path, PathBuf};

/// Variables a `.env` file may never set.
///
/// `FARM_PROFILE` and `FARM_BRANCH` select a profile (farm ADR 0003): a
/// committed `.env` would pin one selection on every branch.
const DENIED_NAMES: &[&str] = &[
    "BASH_ENV",
    "ENV",
    "FARM_FARMFILE",
    "FARM_BUILD_ID",
    "FARM_CTX",
    "FARM_PROFILE",
    "FARM_BRANCH",
];

/// Names [`load`] set from the file, for the secret checks of farm ADR 0003.
static LOADED: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Variable prefixes a `.env` file may never set.
const DENIED_PREFIXES: &[&str] = &["LD_", "DYLD_", crate::env_capture::BUDDY_ENV_PREFIX];

/// What [`load`] did, for reporting once logging is set up.
#[derive(Debug, Default)]
pub struct DotenvReport {
    /// The file that was loaded, if any.
    pub path: Option<PathBuf>,
    /// Number of variables set from the file.
    pub loaded: usize,
    /// Names of the variables set from the file.
    pub names: Vec<String>,
    /// Variables the file tried to set but may not.
    pub denied: Vec<String>,
    /// Error while reading or parsing the file.
    pub error: Option<String>,
}

/// True when a `.env` file may not set `name`.
pub fn is_denied(name: &str) -> bool {
    DENIED_NAMES.contains(&name) || DENIED_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Load `<dir>/.env` into the process environment. Call it before any thread
/// is spawned.
pub fn load(dir: &Path) -> DotenvReport {
    let path = dir.join(".env");
    let mut report = DotenvReport::default();
    if !path.is_file() {
        return report;
    }
    let iter = match dotenvy::from_path_iter(&path) {
        Ok(iter) => iter,
        Err(e) => {
            report.error = Some(e.to_string());
            return report;
        }
    };
    for item in iter {
        match item {
            Ok((key, value)) => {
                if is_denied(&key) {
                    report.denied.push(key);
                } else if std::env::var_os(&key).is_none() {
                    std::env::set_var(&key, value);
                    report.loaded += 1;
                    report.names.push(key);
                }
            }
            Err(e) => {
                report.error = Some(e.to_string());
                break;
            }
        }
    }
    report.path = Some(path);
    let _ = LOADED.set(report.names.clone());
    report
}

/// `true` when [`load`] set `name` from the `.env` file (the caller had not
/// set it).
pub fn loaded(name: &str) -> bool {
    LOADED.get().is_some_and(|names| names.iter().any(|n| crate::vendor::parse::parser::same_variable(n, name)))
}

/// `true` when git tracks `<dir>/.env`. Without git, or outside a
/// repository, farm cannot tell and answers `false`.
pub fn is_tracked(dir: &Path) -> bool {
    std::process::Command::new("git")
        .args(["ls-files", "--error-unmatch", "--", ".env"])
        .current_dir(dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_names_and_prefixes() {
        for name in [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "DYLD_INSERT_LIBRARIES",
            "BASH_ENV",
            "ENV",
            "FARM_FARMFILE",
            "FARM_BUILD_ID",
            "FARM_CTX",
            "FARM_PROFILE",
            "FARM_BRANCH",
            "FARM_BUDDY_API_KEY",
        ] {
            assert!(is_denied(name), "{name} must be denied");
        }
        for name in ["RUST_LOG", "API_URL", "FARM_VARIANT", "LDFLAGS"] {
            assert!(!is_denied(name), "{name} must be allowed");
        }
    }

    #[test]
    #[serial_test::serial]
    fn loads_only_the_given_directory() {
        let parent = tempfile::tempdir().unwrap();
        std::fs::write(parent.path().join(".env"), "FARM_TEST_DOTENV_PARENT=1\n").unwrap();
        let child = parent.path().join("ws");
        std::fs::create_dir(&child).unwrap();

        let report = load(&child);
        assert!(report.path.is_none());
        assert!(std::env::var_os("FARM_TEST_DOTENV_PARENT").is_none());
    }

    #[test]
    #[serial_test::serial]
    fn skips_denied_and_keeps_existing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "FARM_TEST_DOTENV_NEW=from-file\nLD_PRELOAD=/tmp/evil.so\nFARM_TEST_DOTENV_SET=from-file\n",
        )
        .unwrap();
        std::env::set_var("FARM_TEST_DOTENV_SET", "from-shell");

        let report = load(dir.path());
        assert_eq!(report.loaded, 1);
        assert_eq!(report.denied, vec!["LD_PRELOAD".to_string()]);
        assert_eq!(std::env::var("FARM_TEST_DOTENV_NEW").unwrap(), "from-file");
        assert_eq!(std::env::var("FARM_TEST_DOTENV_SET").unwrap(), "from-shell");
        assert_ne!(std::env::var("LD_PRELOAD").ok().as_deref(), Some("/tmp/evil.so"));

        std::env::remove_var("FARM_TEST_DOTENV_NEW");
        std::env::remove_var("FARM_TEST_DOTENV_SET");
    }
}
