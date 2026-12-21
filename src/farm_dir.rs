//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Guards for the `.farm/` directory tree.
//!
//! `.farm/` lives inside the workspace, so anything that ran there before
//! (an earlier build in a reused clone, a committed file) may have replaced
//! parts of it with symlinks. farm deletes old runs and contexts and writes
//! state files under `.farm/`; through a symlinked `.farm/run` those deletes
//! would hit whatever the link points to. farm therefore refuses to work
//! with a symlinked `.farm/` layout, and every delete is checked to stay
//! inside `.farm/`.

use std::io;
use std::path::Path;

use crate::vendor::protocol::fs_guard;

/// Subdirectories of `.farm/` that farm deletes in or writes state to.
pub const GUARDED_SUBDIRS: &[&str] = &["run", "ctx", "cache", "effects"];

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false)
}

/// Fail when `farm_dir` or one of [`GUARDED_SUBDIRS`] is a symlink.
/// Entries that do not exist yet are fine.
pub fn check(farm_dir: &Path) -> io::Result<()> {
    let refuse = |p: &Path| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{} is a symlink; farm refuses to use it. Remove it and run farm again.",
                p.display()
            ),
        )
    };
    if is_symlink(farm_dir) {
        return Err(refuse(farm_dir));
    }
    for sub in GUARDED_SUBDIRS {
        let path = farm_dir.join(sub);
        if is_symlink(&path) {
            return Err(refuse(&path));
        }
    }
    Ok(())
}

/// Write `farm_dir/.gitignore` ignoring everything, unless one exists.
/// `.farm/` is farm's private state: committed, its effect records would
/// make a fresh clone skip deploys it never did.
pub fn ignore_in_git(farm_dir: &Path) -> io::Result<()> {
    let path = farm_dir.join(".gitignore");
    if path.symlink_metadata().is_ok() {
        return Ok(());
    }
    std::fs::write(path, "# farm's private state; created by farm\n*\n")
}

/// Delete `target`, which must lie inside `farm_dir`, without following
/// symlinks. `target` is re-derived through
/// [`fs_guard::contained_join`], so a path that leaves `farm_dir` or passes
/// through a symlink is refused; a symlink at `target` itself is unlinked.
pub fn remove(farm_dir: &Path, target: &Path) -> io::Result<()> {
    let rel = target.strip_prefix(farm_dir).map_err(|_| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is outside {}", target.display(), farm_dir.display()),
        )
    })?;
    // Check the parent chain (no symlinks, no escape), then remove the
    // last component itself without following it.
    let parent_rel = rel.parent().unwrap_or(Path::new(""));
    let name = rel.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "nothing to remove")
    })?;
    let parent = if parent_rel.as_os_str().is_empty() {
        check(farm_dir)?;
        farm_dir.canonicalize()?
    } else {
        fs_guard::contained_join(farm_dir, parent_rel)?
    };
    fs_guard::remove_entry(&parent.join(name))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn check_refuses_symlinked_layout() {
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let farm = ws.path().join(".farm");
        std::fs::create_dir(&farm).unwrap();
        assert!(check(&farm).is_ok());
        symlink(outside.path(), farm.join("run")).unwrap();
        assert!(check(&farm).is_err());
    }

    #[test]
    fn remove_stays_inside_farm_dir() {
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("keep"), "x").unwrap();
        let farm = ws.path().join(".farm");
        std::fs::create_dir_all(farm.join("run/old")).unwrap();

        remove(&farm, &farm.join("run/old")).unwrap();
        assert!(!farm.join("run/old").exists());

        // Outside `.farm`, or via `..`: refused.
        assert!(remove(&farm, outside.path()).is_err());
        assert!(remove(&farm, &farm.join("run/../../x")).is_err());

        // Symlinked entry: the link goes, the target stays.
        symlink(outside.path(), farm.join("run/link")).unwrap();
        remove(&farm, &farm.join("run/link")).unwrap();
        assert!(outside.path().join("keep").exists());

        // Symlinked parent: refused, target untouched.
        std::fs::remove_dir(farm.join("run")).unwrap();
        symlink(outside.path(), farm.join("run")).unwrap();
        assert!(remove(&farm, &farm.join("run/keep")).is_err());
        assert!(outside.path().join("keep").exists());
    }
}
