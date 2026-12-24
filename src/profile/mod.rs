//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Profiles: settings and secrets for effects (farm ADR 0003).
//!
//! A `[profile.<name>]` declares what effects get when it is active:
//! `env:` values and `secret:` names the caller provides. Operations never
//! see a profile: no profile `env:`, no `FARM_PROFILE`, and declared
//! secrets are removed from their environment. That keeps builds
//! profile-independent and deploy tokens out of build steps by accident;
//! it is not a security boundary (same user, same machine).
//!
//! Which profile is active is decided by [`select`]. Anything unclear
//! refuses effects instead of guessing.

mod select;

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

pub use select::{select, Inputs, Selection, Source};

use crate::env::CapturedEnv;
use crate::vendor::parse::parser::same_variable;
use crate::vendor::parse::{EnvValue, ProfileDecl};

/// Secret values shorter than this are not masked: they would mask
/// unrelated text.
pub const MIN_MASKED_LEN: usize = 4;

/// The profile a run uses, with what the engine needs from the Farmfile.
#[derive(Debug, Clone, Default)]
pub struct RunProfile {
    pub selection: Selection,
    /// The active profile's declaration.
    pub active: Option<ProfileDecl>,
    /// Secret names of every profile: removed from operations, and from
    /// effects unless the active profile declares them.
    pub secret_names: Vec<String>,
}

impl RunProfile {
    /// The run profile for `selection` among `profiles`.
    pub fn new(selection: Selection, profiles: &[ProfileDecl]) -> Self {
        let active = selection.name().and_then(|n| profiles.iter().find(|p| p.name == n)).cloned();
        let mut secret_names: Vec<String> = profiles.iter().flat_map(|p| p.secrets.iter().cloned()).collect();
        secret_names.sort();
        secret_names.dedup();
        Self { selection, active, secret_names }
    }

    /// Remove every declared secret from `env` (an operation's environment).
    pub fn strip_secrets(&self, env: &mut CapturedEnv) {
        env.map.retain(|k, _| {
            let k = k.to_string_lossy();
            !self.secret_names.iter().any(|s| same_variable(&k, s))
        });
    }

    /// Add what an effect gets on top of the operation environment `env`:
    /// the active profile's secrets (from the process environment), its
    /// literal `env:` values and `FARM_PROFILE`.
    pub fn add_effect_env(&self, env: &mut CapturedEnv) {
        let Some(profile) = &self.active else { return };
        for name in &profile.secrets {
            if let Some(value) = std::env::var_os(name) {
                env.map.insert(OsString::from(name), value);
            }
        }
        for (name, value) in &profile.env {
            // A bare name keeps the caller's value, which `env` has.
            if let EnvValue::Explicit(v) = value {
                env.map.insert(OsString::from(name), OsString::from(v));
            }
        }
        env.map.insert("FARM_PROFILE".into(), profile.name.clone().into());
    }

    /// What the profile adds to an effect's declared environment (and so
    /// to its key and slot): its `env:` and `FARM_PROFILE`. Secrets never.
    pub fn key_env(&self) -> Vec<(String, EnvValue)> {
        let Some(profile) = &self.active else { return Vec::new() };
        let mut out: Vec<(String, EnvValue)> = profile.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        out.push(("FARM_PROFILE".to_string(), EnvValue::Explicit(profile.name.clone())));
        out
    }

    /// Check, before anything runs, that the active profile's secrets are
    /// set, non-empty and not from a committed `.env` (farm ADR 0003 §4).
    pub fn check_secrets(&self, workspace: &Path) -> Result<(), String> {
        let Some(profile) = &self.active else { return Ok(()) };
        let missing: Vec<&str> = profile
            .secrets
            .iter()
            .filter(|s| std::env::var_os(s).is_none_or(|v| v.is_empty()))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "profile '{}' needs {}; set {} in the environment before the run",
                profile.name,
                missing.join(", "),
                if missing.len() == 1 { "it" } else { "them" }
            ));
        }
        let from_dotenv: Vec<&str> =
            profile.secrets.iter().filter(|s| crate::dotenv::loaded(s)).map(String::as_str).collect();
        if !from_dotenv.is_empty() && crate::dotenv::is_tracked(workspace) {
            return Err(format!(
                "{} {} from a .env file that git tracks; secrets must not be committed. \
                 Untrack .env or set {} in the environment",
                from_dotenv.join(", "),
                if from_dotenv.len() == 1 { "comes" } else { "come" },
                if from_dotenv.len() == 1 { "it" } else { "them" }
            ));
        }
        Ok(())
    }

    /// Values to mask in farm's output: every declared secret that is set,
    /// at least [`MIN_MASKED_LEN`] long. Returns the masked values and the
    /// names of secrets too short to mask.
    pub fn mask_values(&self) -> (Vec<String>, Vec<String>) {
        let mut values = Vec::new();
        let mut short = Vec::new();
        for name in &self.secret_names {
            let Some(value) = std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()) else { continue };
            if value.is_empty() {
                continue;
            }
            if value.len() < MIN_MASKED_LEN {
                short.push(name.clone());
            } else {
                values.push(value);
            }
        }
        (values, short)
    }
}

/// git's current branch in `workspace`; `None` on a detached HEAD, outside
/// a repository, or without git.
pub fn git_branch(workspace: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(workspace)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // A detached HEAD answers "HEAD".
    (!branch.is_empty() && branch != "HEAD").then_some(branch)
}

/// Select the profile for a run in `workspace` from `--profile`, the
/// environment and git.
pub fn select_for_run(profiles: &[ProfileDecl], cli: Option<&str>, workspace: &Path) -> RunProfile {
    let env_profile = std::env::var("FARM_PROFILE").ok();
    let env_branch = std::env::var("FARM_BRANCH").ok();
    // Only ask git when the answer can matter.
    let git = if profiles.is_empty() || cli.is_some() { None } else { git_branch(workspace) };
    let selection = select(Inputs {
        profiles,
        cli,
        env_profile: env_profile.as_deref(),
        env_branch: env_branch.as_deref(),
        git_branch: git.as_deref(),
    });
    RunProfile::new(selection, profiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn profiles() -> Vec<ProfileDecl> {
        let mut env = HashMap::new();
        env.insert("DEPLOY_URL".to_string(), EnvValue::Explicit("https://prod".into()));
        env.insert("REGION".to_string(), EnvValue::Capture);
        vec![
            ProfileDecl { name: "production".into(), branches: vec![], env, secrets: vec!["P_TOKEN_T1".into()] },
            ProfileDecl { name: "development".into(), branches: vec![], env: HashMap::new(), secrets: vec!["D_TOKEN_T1".into()] },
        ]
    }

    fn active(name: &str) -> RunProfile {
        RunProfile::new(Selection::Active { name: name.into(), source: Source::Cli }, &profiles())
    }

    fn env_of(pairs: &[(&str, &str)]) -> CapturedEnv {
        let mut env = CapturedEnv { map: HashMap::new() };
        for (k, v) in pairs {
            env.map.insert((*k).into(), (*v).into());
        }
        env
    }

    #[test]
    fn operations_lose_every_declared_secret() {
        let mut env = env_of(&[("P_TOKEN_T1", "a"), ("D_TOKEN_T1", "b"), ("PATH", "/bin")]);
        active("production").strip_secrets(&mut env);
        assert_eq!(env.map.len(), 1);
        assert!(env.map.contains_key(&OsString::from("PATH")));
    }

    #[test]
    fn effects_get_the_active_profile_only() {
        std::env::set_var("P_TOKEN_T1", "prod-secret");
        std::env::set_var("D_TOKEN_T1", "dev-secret");
        let run = active("production");
        let mut env = env_of(&[]);
        run.strip_secrets(&mut env);
        run.add_effect_env(&mut env);
        let get = |k: &str| env.map.get(&OsString::from(k)).map(|v| v.to_string_lossy().into_owned());
        assert_eq!(get("P_TOKEN_T1").as_deref(), Some("prod-secret"));
        assert_eq!(get("D_TOKEN_T1"), None, "another profile's secret");
        assert_eq!(get("DEPLOY_URL").as_deref(), Some("https://prod"));
        assert_eq!(get("FARM_PROFILE").as_deref(), Some("production"));
    }

    #[test]
    fn the_key_covers_env_and_name_but_no_secret() {
        let key = active("production").key_env();
        let names: Vec<&str> = key.iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"DEPLOY_URL") && names.contains(&"REGION") && names.contains(&"FARM_PROFILE"));
        assert!(!names.contains(&"P_TOKEN_T1"));
        assert!(RunProfile::default().key_env().is_empty(), "no profile: keys as before");
    }

    #[test]
    fn missing_secrets_fail_before_the_run() {
        std::env::remove_var("D_TOKEN_T1_MISSING");
        let mut p = profiles();
        p[1].secrets = vec!["D_TOKEN_T1_MISSING".into()];
        let run = RunProfile::new(Selection::Active { name: "development".into(), source: Source::Cli }, &p);
        let err = run.check_secrets(Path::new(".")).unwrap_err();
        assert!(err.contains("profile 'development' needs D_TOKEN_T1_MISSING"), "{err}");
        assert!(RunProfile::default().check_secrets(Path::new(".")).is_ok());
    }
}
