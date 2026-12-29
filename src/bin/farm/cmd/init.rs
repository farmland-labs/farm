//! SPDX-License-Identifier: MIT OR Apache-2.0

//! `farm init`: start a project with a Farmfile.
//!
//! Writes an example Farmfile (annotated, or `--minimal` without comments)
//! and adds `.farm/` to `.gitignore` next to it. The example is compiled
//! into the binary, so it always matches the parser of this farm version
//! (the tests parse both templates). It never overwrites a Farmfile;
//! `--stdout` prints the example and writes nothing.
//!
//! No project detection: adapting to Makefiles, package.json & co. belongs
//! outside farm, so a new ecosystem never needs a farm release.

use std::io::Write;
use std::path::{Path, PathBuf};

/// The annotated example (`{{farm_version}}` is filled in).
const EXAMPLE: &str = include_str!("../../../../templates/Farmfile.example");

/// The bare starting point for `--minimal`.
const MINIMAL: &str = include_str!("../../../../templates/Farmfile.minimal");

/// The `.gitignore` entry for farm's per-workspace state.
const GITIGNORE_ENTRY: &str = ".farm/";

/// The example's stand-in deploy: copy the build to `deployed.out`. farm
/// runs `work:`/`probe:` with `cmd /C` on Windows and `/bin/sh` elsewhere,
/// and a probe has to look at real state, so the commands are per platform.
#[cfg(not(windows))]
const DEPLOY_WORK: &str = "cp build.out deployed.out";
#[cfg(windows)]
const DEPLOY_WORK: &str = "copy /y build.out deployed.out >nul";

/// The example's probe: deployed when `deployed.out` equals the build.
/// Exit 0 yes, 1 no (a missing file is "no", never an error).
#[cfg(not(windows))]
const DEPLOY_PROBE: &str = "test -f deployed.out && cmp -s build.out deployed.out";
#[cfg(windows)]
const DEPLOY_PROBE: &str = "if exist deployed.out (fc /b build.out deployed.out >nul) else (exit 1)";

/// The Farmfile text `farm init` writes.
pub(crate) fn template(minimal: bool) -> String {
    if minimal {
        MINIMAL.to_string()
    } else {
        EXAMPLE
            .replace("{{farm_version}}", env!("CARGO_PKG_VERSION"))
            .replace("{{deploy_work}}", DEPLOY_WORK)
            .replace("{{deploy_probe}}", DEPLOY_PROBE)
    }
}

/// Whether `.gitignore` content already ignores the `.farm/` directory
/// (the usual spellings; patterns that only match by wildcard are not
/// recognised, which at worst adds a redundant line).
fn ignores_farm_dir(gitignore: &str) -> bool {
    gitignore.lines().map(str::trim).any(|l| {
        matches!(l, ".farm" | ".farm/" | "/.farm" | "/.farm/" | ".farm/*" | "/.farm/*" | ".farm/**" | "/.farm/**")
    })
}

/// `content` with the `.farm/` entry appended, or `None` when it is
/// already ignored.
fn with_gitignore_entry(content: &str) -> Option<String> {
    if ignores_farm_dir(content) {
        return None;
    }
    let mut out = content.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("# farm workspace state (cache, contexts, run logs)\n");
    out.push_str(GITIGNORE_ENTRY);
    out.push('\n');
    Some(out)
}

/// Add `.farm/` to `dir/.gitignore`, creating the file if needed. Returns
/// whether the file changed.
fn ensure_gitignore(dir: &Path) -> std::io::Result<bool> {
    let path = dir.join(".gitignore");
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    match with_gitignore_entry(&content) {
        Some(updated) => {
            std::fs::write(&path, updated)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// `farm init [--minimal] [--stdout]`.
pub(crate) fn handle_init_command(
    farmfile: PathBuf,
    minimal: bool,
    stdout: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let text = template(minimal);

    if stdout {
        std::io::stdout().write_all(text.as_bytes())?;
        return Ok(());
    }

    // `create_new`: refuse an existing Farmfile without a check-then-write race.
    let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&farmfile) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "❌ {} already exists; not overwriting it (`farm init --stdout` prints the example)",
                farmfile.display()
            )
            .into());
        }
        Err(e) => return Err(format!("❌ Failed to create {}: {}", farmfile.display(), e).into()),
    };
    file.write_all(text.as_bytes())?;
    println!("Created {}", farmfile.display());

    // `.farm/` lives in the directory farm runs in, normally the Farmfile's.
    let gitignore = farmfile.with_file_name(".gitignore");
    let dir = gitignore.parent().map(Path::to_path_buf).unwrap_or_default();
    let dir = if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir };
    match ensure_gitignore(&dir) {
        Ok(true) => println!("Added {GITIGNORE_ENTRY} to {}", gitignore.display()),
        Ok(false) => {}
        // The Farmfile is written; a missing ignore entry is no reason to fail.
        Err(e) => eprintln!("⚠️  Could not update {}: {e}", gitignore.display()),
    }

    let f = if farmfile == Path::new("Farmfile") {
        String::new()
    } else {
        format!(" -f {}", farmfile.display())
    };
    println!();
    println!("Next:");
    println!("  farm{f} plan          show the goals and what they run");
    println!("  farm{f} run test      run a goal (build runs first)");
    println!("Then replace the `echo` commands with your build.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both templates parse with this farm's parser, with no skipped parts
    /// (so `--strict` accepts them), and export the goals the next-step
    /// hint names.
    #[test]
    fn templates_parse_cleanly() {
        for minimal in [false, true] {
            let text = template(minimal);
            let plan = farm::vendor::parse::parse_plan(&text)
                .unwrap_or_else(|e| panic!("minimal={minimal}: {e}"));
            assert!(plan.warnings.is_empty(), "minimal={minimal}: {:?}", plan.warnings);
            for goal in ["build", "test"] {
                assert!(plan.goals.contains_key(goal), "minimal={minimal}: goal {goal} missing");
            }
        }
        // The example shows an effect with a probe.
        let plan = farm::vendor::parse::parse_plan(&template(false)).unwrap();
        let deploy = plan.operations.iter().find(|op| op.label == "deploy").expect("deploy");
        assert!(deploy.effect && deploy.probe.is_some(), "{deploy:?}");
        assert_eq!(plan.goals.get("deploy").map(String::as_str), Some("deploy"));
    }

    #[test]
    fn example_names_the_version_and_minimal_has_no_comments() {
        assert!(template(false).contains(env!("CARGO_PKG_VERSION")));
        assert!(!template(false).contains("{{"));
        assert!(!template(true).lines().any(|l| l.trim_start().starts_with("//")));
    }

    #[test]
    fn gitignore_entry_added_once() {
        let added = with_gitignore_entry("target/").unwrap();
        assert_eq!(added, "target/\n# farm workspace state (cache, contexts, run logs)\n.farm/\n");
        assert_eq!(with_gitignore_entry(&added), None);
        assert!(with_gitignore_entry("").unwrap().ends_with(".farm/\n"));
        for existing in [".farm", "/.farm/", "  .farm/  ", ".farm/**"] {
            assert_eq!(with_gitignore_entry(existing), None, "{existing}");
        }
        assert!(with_gitignore_entry(".farmer/").is_some());
    }
}
