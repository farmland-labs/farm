//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Which profile is active (farm ADR 0003 §2), kept free of I/O so it can
//! be tested on its own.

use crate::vendor::parse::ProfileDecl;

/// What selection works from.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inputs<'a> {
    /// The Farmfile's profiles.
    pub profiles: &'a [ProfileDecl],
    /// `--profile`.
    pub cli: Option<&'a str>,
    /// `FARM_PROFILE` (empty counts as unset).
    pub env_profile: Option<&'a str>,
    /// `FARM_BRANCH` (empty counts as unset).
    pub env_branch: Option<&'a str>,
    /// git's current branch; `None` on a detached HEAD or without git.
    pub git_branch: Option<&'a str>,
}

/// Where the active profile came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// `--profile`.
    Cli,
    /// The branch matched the profile's `branches:`.
    Branch(String),
    /// `FARM_PROFILE`, for a branch no profile maps.
    Env,
    /// The declared `default` profile.
    Default,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Cli => f.write_str("--profile"),
            Source::Branch(b) => write!(f, "branch {b}"),
            Source::Env => f.write_str("FARM_PROFILE"),
            Source::Default => f.write_str("fallback"),
        }
    }
}

/// The outcome of selection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Selection {
    /// No profile: the Farmfile declares none and none was asked for.
    /// Effects run as before profiles existed.
    #[default]
    None,
    /// This declared profile is active.
    Active { name: String, source: Source },
    /// Effects are refused, for this reason. Operations still run.
    Refused(String),
}

impl Selection {
    /// The active profile's name.
    pub fn name(&self) -> Option<&str> {
        match self {
            Selection::Active { name, .. } => Some(name),
            _ => None,
        }
    }
}

/// Select the profile for a run: `--profile`, else the branch, else
/// `FARM_PROFILE`, else the declared `default`. Anything unclear refuses
/// effects instead of guessing.
pub fn select(i: Inputs<'_>) -> Selection {
    let nonempty = |v: Option<&str>| v.filter(|s| !s.is_empty()).map(str::to_string);
    let env_profile = nonempty(i.env_profile);
    let env_branch = nonempty(i.env_branch);
    let declared = |name: &str| i.profiles.iter().any(|p| p.name == name);
    let undeclared = |name: &str, how: &str| {
        Selection::Refused(if i.profiles.is_empty() {
            format!("{how} asks for profile '{name}', but the Farmfile declares no profiles")
        } else {
            format!("{how} asks for profile '{name}', which the Farmfile does not declare")
        })
    };

    if let Some(name) = i.cli {
        return if declared(name) {
            Selection::Active { name: name.to_string(), source: Source::Cli }
        } else if name == ProfileDecl::DEFAULT && i.profiles.is_empty() {
            // An orchestrator that always passes `--profile default` keeps
            // working with Farmfiles that never adopted profiles.
            Selection::None
        } else {
            undeclared(name, "--profile")
        };
    }

    if i.profiles.is_empty() {
        return match env_profile {
            Some(name) if name != ProfileDecl::DEFAULT => undeclared(&name, "FARM_PROFILE"),
            _ => Selection::None,
        };
    }

    // The checked-out branch wins; FARM_BRANCH is for a detached HEAD.
    let branch = match (i.git_branch, env_branch.as_deref()) {
        (Some(git), Some(env)) if git != env => {
            return Selection::Refused(format!(
                "FARM_BRANCH is '{env}' but the checkout is on branch '{git}'; unset FARM_BRANCH or use --profile"
            ));
        }
        (Some(git), _) => Some(git.to_string()),
        (None, env) => env.map(str::to_string),
    };

    let matching: Vec<&str> = match &branch {
        Some(b) => i.profiles.iter().filter(|p| p.matches(b)).map(|p| p.name.as_str()).collect(),
        None => Vec::new(),
    };
    match (matching.as_slice(), env_profile) {
        ([_, _, ..], _) => Selection::Refused(format!(
            "branch '{}' matches profiles {}; make the branches: patterns distinct or use --profile",
            branch.unwrap_or_default(),
            matching.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ")
        )),
        ([one], Some(env)) if *one != env => Selection::Refused(format!(
            "branch '{}' maps to profile '{one}', but FARM_PROFILE says '{env}'; use --profile to override",
            branch.unwrap_or_default()
        )),
        ([one], _) => Selection::Active { name: one.to_string(), source: Source::Branch(branch.unwrap_or_default()) },
        ([], Some(env)) if declared(&env) => Selection::Active { name: env, source: Source::Env },
        ([], Some(env)) => undeclared(&env, "FARM_PROFILE"),
        ([], None) if declared(ProfileDecl::DEFAULT) => {
            Selection::Active { name: ProfileDecl::DEFAULT.to_string(), source: Source::Default }
        }
        ([], None) => Selection::Refused(match branch {
            Some(b) => format!(
                "no profile maps branch '{b}'; declare [profile.default], add the branch to a profile, or use --profile"
            ),
            None => "no branch to select a profile by; declare [profile.default] or use --profile".to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn profile(name: &str, branches: &[&str]) -> ProfileDecl {
        ProfileDecl {
            name: name.into(),
            branches: branches.iter().map(|b| b.to_string()).collect(),
            env: HashMap::new(),
            secrets: vec![],
        }
    }

    fn farmfile() -> Vec<ProfileDecl> {
        vec![profile("production", &["master", "release/*"]), profile("development", &["dev/*"])]
    }

    fn active(name: &str, source: Source) -> Selection {
        Selection::Active { name: name.into(), source }
    }

    fn refused(s: Selection) -> String {
        match s {
            Selection::Refused(msg) => msg,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn the_branch_selects() {
        let p = farmfile();
        let i = Inputs { profiles: &p, git_branch: Some("dev/x"), ..Default::default() };
        assert_eq!(select(i), active("development", Source::Branch("dev/x".into())));
        let i = Inputs { profiles: &p, git_branch: Some("release/1.2"), ..Default::default() };
        assert_eq!(select(i).name(), Some("production"));
    }

    #[test]
    fn cli_overrides_the_branch_and_must_be_declared() {
        let p = farmfile();
        let i = Inputs { profiles: &p, cli: Some("production"), git_branch: Some("dev/x"), ..Default::default() };
        assert_eq!(select(i), active("production", Source::Cli));
        let i = Inputs { profiles: &p, cli: Some("staging"), ..Default::default() };
        assert!(refused(select(i)).contains("does not declare"));
    }

    #[test]
    fn farm_profile_only_fills_gaps() {
        let p = farmfile();
        let i = Inputs { profiles: &p, env_profile: Some("production"), git_branch: Some("dev/x"), ..Default::default() };
        assert!(refused(select(i)).contains("FARM_PROFILE says 'production'"));
        let i = Inputs { profiles: &p, env_profile: Some("development"), git_branch: Some("dev/x"), ..Default::default() };
        assert_eq!(select(i).name(), Some("development"), "agreeing is fine");
        let i = Inputs { profiles: &p, env_profile: Some("production"), git_branch: Some("hotfix"), ..Default::default() };
        assert_eq!(select(i), active("production", Source::Env));
        let i = Inputs { profiles: &p, env_profile: Some(""), git_branch: Some("dev/x"), ..Default::default() };
        assert_eq!(select(i).name(), Some("development"), "empty counts as unset");
    }

    #[test]
    fn farm_branch_only_without_a_checked_out_branch() {
        let p = farmfile();
        let i = Inputs { profiles: &p, env_branch: Some("master"), ..Default::default() };
        assert_eq!(select(i).name(), Some("production"));
        let i = Inputs { profiles: &p, env_branch: Some("master"), git_branch: Some("dev/x"), ..Default::default() };
        assert!(refused(select(i)).contains("FARM_BRANCH is 'master'"));
        let i = Inputs { profiles: &p, env_branch: Some("dev/x"), git_branch: Some("dev/x"), ..Default::default() };
        assert_eq!(select(i).name(), Some("development"));
    }

    #[test]
    fn ambiguous_branches_are_refused() {
        let p = vec![profile("production", &["**"]), profile("development", &["dev/*"])];
        let i = Inputs { profiles: &p, git_branch: Some("dev/x"), ..Default::default() };
        assert!(refused(select(i)).contains("matches profiles 'production', 'development'"));
    }

    #[test]
    fn unmapped_branches_need_a_default() {
        let mut p = farmfile();
        let i = Inputs { profiles: &p, git_branch: Some("hotfix"), ..Default::default() };
        assert!(refused(select(i)).contains("no profile maps branch 'hotfix'"));
        let i = Inputs { profiles: &p, ..Default::default() };
        assert!(refused(select(i)).contains("no branch"));
        p.push(profile("default", &[]));
        let i = Inputs { profiles: &p, git_branch: Some("hotfix"), ..Default::default() };
        assert_eq!(select(i), active("default", Source::Default));
        let i = Inputs { profiles: &p, ..Default::default() };
        assert_eq!(select(i).name(), Some("default"), "no git");
    }

    #[test]
    fn without_profiles_nothing_changes_unless_one_is_asked_for() {
        let i = Inputs { git_branch: Some("dev/x"), ..Default::default() };
        assert_eq!(select(i), Selection::None);
        let i = Inputs { git_branch: Some("dev/x"), env_branch: Some("master"), ..Default::default() };
        assert_eq!(select(i), Selection::None, "a stale FARM_BRANCH does not matter without profiles");
        let i = Inputs { cli: Some("default"), ..Default::default() };
        assert_eq!(select(i), Selection::None, "--profile default from an orchestrator");
        let i = Inputs { env_profile: Some("default"), ..Default::default() };
        assert_eq!(select(i), Selection::None);
        let i = Inputs { cli: Some("staging"), ..Default::default() };
        assert!(refused(select(i)).contains("declares no profiles"));
        let i = Inputs { env_profile: Some("staging"), ..Default::default() };
        assert!(refused(select(i)).contains("declares no profiles"), "an exported FARM_PROFILE after a branch switch");
    }

    #[test]
    fn default_must_be_declared_once_profiles_exist() {
        let p = farmfile();
        let i = Inputs { profiles: &p, cli: Some("default"), ..Default::default() };
        assert!(refused(select(i)).contains("does not declare"));
    }
}
