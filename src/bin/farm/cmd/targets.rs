//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm targets`: the Farmfile's targets, the detected host, and which
//! targets this host can build.
//!
//! ```text
//! host: macos-aarch64
//!   macos-aarch64   native
//!   macos-x86_64    cross (allowed: macos-aarch64)
//!   linux-x86_64    not on this host (allowed: linux-x86_64)
//! ```

use std::path::PathBuf;

use farm::target::{allowed_hosts, buildability, Buildability};
use farm::vendor::parse::TargetDecl;
use farm::vendor::protocol::platform::{detect_host, Platform};

/// How `host` relates to `decl`, for display: `native`, `cross (allowed:
/// …)` or `not on this host (allowed: …)`.
pub(crate) fn describe(decl: &TargetDecl, host: &Platform) -> String {
    let allowed = || allowed_hosts(decl).map(|h| h.join(", ")).unwrap_or_default();
    match buildability(decl, host) {
        Ok(Buildability::Native) => "native".to_string(),
        Ok(Buildability::Cross) => format!("cross (allowed: {})", allowed()),
        Ok(Buildability::NotOnThisHost) => format!("not on this host (allowed: {})", allowed()),
        Err(e) => e,
    }
}

/// `farm targets`. Parses the Farmfile only; runs nothing from it.
// TODO: `--format json` for tools, once something needs it (Farmland reads
//       targets from `farm plan --format structure`).
pub(crate) fn handle_targets_command(farmfile: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let content = std::fs::read_to_string(&farmfile)
        .map_err(|e| format!("❌ Failed to read config file {}: {}", farmfile.display(), e))?;
    let plan = crate::cmd::farmfile::parse_farmfile(&farmfile, &content)?;
    let host = detect_host()?;

    println!("host: {host}");
    let Some(targets) = plan.targets else {
        println!("  {host:<20} native (no [target] section: only the host is built)");
        return Ok(());
    };
    let width = targets.iter().map(|t| t.name.len()).max().unwrap_or(0).max(20);
    for decl in &targets {
        println!("  {:<width$} {}", decl.name, describe(decl, &host));
    }
    Ok(())
}
