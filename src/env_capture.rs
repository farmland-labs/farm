//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Environment capture for the replay manifest.
//!
//! The manifest records *which* build-relevant variables were set and a
//! SHA-256 digest of each value, never the value itself. `farm replay` can
//! still tell that a variable changed, but `manifest.json` cannot leak a
//! token, and variables whose name looks like a credential are left out
//! entirely.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

/// Name prefixes of variables that influence a build.
const CAPTURE_PREFIXES: &[&str] = &["FARM_", "RUST_", "CARGO_", "CC", "CXX", "LD"];

/// Exact names of variables that influence a build.
const CAPTURE_NAMES: &[&str] = &["PATH", "HOME", "USER"];

/// Prefix of the variables owned by `farm-buddy`. Never captured.
pub const BUDDY_ENV_PREFIX: &str = "FARM_BUDDY_";

/// Name fragments that mark a variable as a credential. Never captured.
const SECRET_NAME_FRAGMENTS: &[&str] = &["TOKEN", "KEY", "SECRET", "PASS", "CRED", "AUTH"];

/// Prefix of a captured value digest.
pub const DIGEST_PREFIX: &str = "sha256:";

/// True when `name` looks like it holds a credential.
pub fn is_secret_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with(BUDDY_ENV_PREFIX)
        || SECRET_NAME_FRAGMENTS.iter().any(|f| upper.contains(f))
}

/// True when `name` is build-relevant and safe to record.
pub fn is_captured(name: &str) -> bool {
    let relevant = CAPTURE_PREFIXES.iter().any(|p| name.starts_with(p))
        || CAPTURE_NAMES.contains(&name);
    relevant && !is_secret_name(name)
}

/// Digest of an env value as stored in the manifest (`sha256:<hex>`).
pub fn digest_value(value: &str) -> String {
    let hash = Sha256::digest(value.as_bytes());
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("{DIGEST_PREFIX}{hex}")
}

/// Capture the build-relevant variables of `vars` as `name → digest`.
pub fn capture<I>(vars: I) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (String, String)>,
{
    vars.into_iter()
        .filter(|(k, _)| is_captured(k))
        .map(|(k, v)| {
            let digest = digest_value(&v);
            (k, digest)
        })
        .collect()
}

/// Capture the build-relevant variables of the current process, leaving
/// out `secrets` (a profile's declared secrets, farm ADR 0003 §5) whatever
/// their name: not even a digest of a secret is recorded.
pub fn capture_process_env(secrets: &[String]) -> BTreeMap<String, String> {
    let is_secret = |k: &str| secrets.iter().any(|s| crate::vendor::parse::parser::same_variable(k, s));
    capture(std::env::vars().filter(|(k, _)| !is_secret(k)))
}

/// Remove every `FARM_BUDDY_*` variable from this process, so neither the
/// operations farm runs nor anything farm records can see the buddy's
/// credentials. Call it once at startup, before any thread is spawned.
pub fn scrub_buddy_env() {
    let names: Vec<_> = std::env::vars_os()
        .filter(|(k, _)| k.to_string_lossy().starts_with(BUDDY_ENV_PREFIX))
        .map(|(k, _)| k)
        .collect();
    for name in names {
        std::env::remove_var(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn values_are_digested_never_stored() {
        let env = capture(vars(&[("FARM_VARIANT", "release"), ("PATH", "/usr/bin")]));
        assert_eq!(env.len(), 2);
        for value in env.values() {
            assert!(value.starts_with(DIGEST_PREFIX));
            assert!(!value.contains("release") && !value.contains("/usr/bin"));
        }
        assert_eq!(env["FARM_VARIANT"], digest_value("release"));
    }

    #[test]
    fn credentials_are_never_captured() {
        let env = capture(vars(&[
            ("FARM_BUDDY_API_KEY", "fbk_live_secret"),
            ("FARM_BUDDY_API_KEY_FILE", "/home/u/.config/farmland/buddy.priv.key"),
            ("FARM_BUDDY_TENANT", "acme"),
            ("CARGO_REGISTRY_TOKEN", "cio_secret"),
            ("CARGO_REGISTRIES_MY_TOKEN", "secret"),
            ("FARM_DEPLOY_PASSWORD", "secret"),
            ("RUST_LOG", "debug"),
        ]));
        assert_eq!(env.keys().collect::<Vec<_>>(), vec!["RUST_LOG"]);
    }

    #[test]
    fn unrelated_variables_are_ignored() {
        let env = capture(vars(&[("EDITOR", "vim"), ("SHELL", "/bin/zsh")]));
        assert!(env.is_empty());
    }
}
