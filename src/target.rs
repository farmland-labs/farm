//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Target selection: which platform a run builds, and whether this host
//! may build it.
//!
//! - No `[target]` section: the only target is the host. `--target` other
//!   than the host is an error.
//! - `[target]` present: `--target` must be one of the listed names.
//!   Without `--target`, the one listed target native to the host is used;
//!   none or several is an error that lists the choices.
//! - The host must then be the target's native host or match one of its
//!   listed host patterns.
//! - Every operation the run executes must match its `requires_host:`.
//!
//! All checks run before any operation does.

use crate::stage::Stage;
use crate::vendor::parse::TargetDecl;
use crate::vendor::protocol::platform::{HostPattern, Platform};

/// The target a run builds and the host it runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlatform {
    pub target: Platform,
    pub host: Platform,
}

impl BuildPlatform {
    /// A native build of the host itself (no `[target]` section, no `--target`).
    pub fn native(host: Platform) -> Self {
        Self { target: host.clone(), host }
    }

    /// `true` unless the target's os and arch are the host's.
    pub fn is_cross(&self) -> bool {
        !self.target.is_native_on(&self.host)
    }

    /// The `FARM_TARGET*` / `FARM_HOST*` / `FARM_CROSS` variables every
    /// operation gets. No compiler-specific forms: a project maps these
    /// names in its own scripts.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        vec![
            ("FARM_TARGET", self.target.to_string()),
            ("FARM_TARGET_OS", self.target.os().to_string()),
            ("FARM_TARGET_ARCH", self.target.arch().to_string()),
            ("FARM_TARGET_ABI", self.target.abi().unwrap_or_default().to_string()),
            ("FARM_HOST", self.host.to_string()),
            ("FARM_HOST_OS", self.host.os().to_string()),
            ("FARM_HOST_ARCH", self.host.arch().to_string()),
            ("FARM_CROSS", if self.is_cross() { "1" } else { "0" }.to_string()),
        ]
    }
}

/// How a declared target relates to a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buildability {
    Native,
    /// A listed host pattern matches.
    Cross,
    /// This host can't build it.
    NotOnThisHost,
}

/// Can `host` build `decl`?
pub fn buildability(decl: &TargetDecl, host: &Platform) -> Result<Buildability, String> {
    let target = parse_declared(&decl.name)?;
    if target.is_native_on(host) {
        return Ok(Buildability::Native);
    }
    for pattern in &decl.hosts {
        if parse_pattern(pattern)?.matches(host) {
            return Ok(Buildability::Cross);
        }
    }
    Ok(Buildability::NotOnThisHost)
}

/// The hosts that can build `decl`: its native host (none for a hostless
/// target), then its listed host patterns.
pub fn allowed_hosts(decl: &TargetDecl) -> Result<Vec<String>, String> {
    let target = parse_declared(&decl.name)?;
    Ok(target.native_host().map(|h| h.to_string()).into_iter().chain(decl.hosts.iter().cloned()).collect())
}

/// Pick the target for a run (see the module docs for the rules).
pub fn select(
    targets: Option<&[TargetDecl]>,
    requested: Option<&str>,
    host: &Platform,
) -> Result<BuildPlatform, String> {
    let requested = requested
        .map(|r| Platform::parse(r).map_err(|e| format!("--target {}: {}", r, e)))
        .transpose()?;

    let Some(targets) = targets else {
        return match requested {
            None => Ok(BuildPlatform::native(host.clone())),
            Some(t) if t == *host => Ok(BuildPlatform::native(host.clone())),
            Some(t) => Err(format!(
                "--target {t} is not this host ({host}); the Farmfile has no [target] section, so only the host can be built"
            )),
        };
    };

    let names = || targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ");
    let decl = match requested {
        Some(t) => targets
            .iter()
            .find(|d| d.name == t.to_string())
            .ok_or_else(|| format!("target {t} is not in the Farmfile's [target] section (declared: {})", names()))?,
        None => {
            let native: Vec<&TargetDecl> = targets
                .iter()
                .filter(|d| parse_declared(&d.name).is_ok_and(|t| t.is_native_on(host)))
                .collect();
            match native.as_slice() {
                [one] => *one,
                [] => {
                    return Err(format!(
                        "no target in the Farmfile's [target] section is native to this host ({host}); choose one with --target: {}",
                        names()
                    ))
                }
                several => {
                    let list = several.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
                    return Err(format!(
                        "several targets are native to this host ({host}): {list}; choose one with --target"
                    ));
                }
            }
        }
    };

    if buildability(decl, host)? == Buildability::NotOnThisHost {
        return Err(format!(
            "{} cannot be built on {host} (allowed hosts: {})",
            decl.name,
            allowed_hosts(decl)?.join(", ")
        ));
    }
    Ok(BuildPlatform { target: parse_declared(&decl.name)?, host: host.clone() })
}

/// Fail if an operation about to run has a `requires_host:` this host
/// does not match. A check, not a filter: nothing is skipped.
pub fn check_requires_host(stages: &[Stage], host: &Platform) -> Result<(), String> {
    for stage in stages {
        if let Some(pattern) = &stage.requires_host {
            if !parse_pattern(pattern)?.matches(host) {
                return Err(format!(
                    "operation '{}' requires host {pattern}, but this host is {host}",
                    stage.label
                ));
            }
        }
    }
    Ok(())
}

/// Names in a parsed plan are already canonical; parsing again only turns
/// them into typed values.
fn parse_declared(name: &str) -> Result<Platform, String> {
    Platform::parse(name).map_err(|e| format!("target {name}: {e}"))
}

fn parse_pattern(pattern: &str) -> Result<HostPattern, String> {
    HostPattern::parse(pattern).map_err(|e| format!("host {pattern}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Platform {
        Platform::parse(s).unwrap()
    }

    fn decl(name: &str, hosts: &[&str]) -> TargetDecl {
        TargetDecl { name: name.into(), hosts: hosts.iter().map(|h| h.to_string()).collect() }
    }

    fn uc2() -> Vec<TargetDecl> {
        vec![decl("linux-x86_64", &[]), decl("linux-aarch64", &[]), decl("macos-aarch64", &[])]
    }

    #[test]
    fn no_section_builds_only_the_host() {
        let host = p("macos-aarch64");
        assert_eq!(select(None, None, &host).unwrap(), BuildPlatform::native(host.clone()));
        assert_eq!(select(None, Some("darwin-arm64"), &host).unwrap().target, host);
        let err = select(None, Some("linux-x86_64"), &host).unwrap_err();
        assert!(err.contains("no [target] section"), "{err}");
    }

    #[test]
    fn section_default_is_the_one_native_target() {
        let host = p("macos-aarch64");
        let chosen = select(Some(&uc2()), None, &host).unwrap();
        assert_eq!(chosen.target, host);
        assert!(!chosen.is_cross());
    }

    #[test]
    fn section_errors_list_the_choices() {
        let host = p("linux-x86_64");
        let none = select(Some(&[decl("macos-aarch64", &[])]), None, &host).unwrap_err();
        assert!(none.contains("no target") && none.contains("macos-aarch64"), "{none}");

        let both = [decl("linux-x86_64", &[]), decl("linux-x86_64-musl", &[])];
        let several = select(Some(&both), None, &host).unwrap_err();
        assert!(several.contains("several") && several.contains("linux-x86_64-musl"), "{several}");
        assert_eq!(select(Some(&both), Some("linux-x86_64-musl"), &host).unwrap().target, p("linux-x86_64-musl"));

        let unlisted = select(Some(&uc2()), Some("windows-x86_64"), &host).unwrap_err();
        assert!(unlisted.contains("not in the Farmfile's [target] section"), "{unlisted}");

        assert!(select(Some(&uc2()), Some("not a platform"), &host).unwrap_err().starts_with("--target"));
    }

    #[test]
    fn host_list_allows_cross_builds() {
        let mac = p("macos-aarch64");
        let uc2_cross = select(Some(&uc2()), Some("linux-x86_64"), &mac).unwrap_err();
        assert_eq!(uc2_cross, "linux-x86_64 cannot be built on macos-aarch64 (allowed hosts: linux-x86_64)");

        let uc4 = [decl("macos-aarch64", &[]), decl("macos-x86_64", &["macos-aarch64"])];
        let chosen = select(Some(&uc4), Some("macos-x86_64"), &mac).unwrap();
        assert!(chosen.is_cross());
        assert_eq!(buildability(&uc4[1], &mac).unwrap(), Buildability::Cross);

        let wasm = decl("wasi-wasm32", &["linux-*", "macos-*"]);
        assert_eq!(allowed_hosts(&wasm).unwrap(), vec!["linux-*", "macos-*"]);
        assert_eq!(buildability(&wasm, &mac).unwrap(), Buildability::Cross);
        assert_eq!(buildability(&decl("linux-x86_64", &[]), &mac).unwrap(), Buildability::NotOnThisHost);
    }

    #[test]
    fn env_names_target_and_host() {
        let bp = BuildPlatform { target: p("linux-x86_64-musl"), host: p("linux-x86_64") };
        let env: std::collections::HashMap<_, _> = bp.env().into_iter().collect();
        assert_eq!(env["FARM_TARGET"], "linux-x86_64-musl");
        assert_eq!(env["FARM_TARGET_ABI"], "musl");
        assert_eq!(env["FARM_HOST_ARCH"], "x86_64");
        assert_eq!(env["FARM_CROSS"], "0", "abi is ignored for native");
    }

    #[test]
    fn requires_host_is_checked() {
        let mut sign = Stage::new("sign_mac".into());
        sign.requires_host = Some("macos-*".into());
        let stages = [Stage::new("build".into()), sign];
        assert!(check_requires_host(&stages, &p("macos-aarch64")).is_ok());
        assert_eq!(
            check_requires_host(&stages, &p("linux-x86_64")).unwrap_err(),
            "operation 'sign_mac' requires host macos-*, but this host is linux-x86_64"
        );
    }
}
