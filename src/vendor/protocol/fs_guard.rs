//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Path containment for files the orchestrator and `farm` create or delete
//! inside a workspace, a clone or the `.farm/` tree.
//!
//! Relative paths that come from repository content (`.gitmodules`) or from
//! the network (token names) must never reach outside their base directory.
//! A previous build can also leave symlinks behind that point anywhere, so
//! every existing component is checked with `symlink_metadata` and symlinks
//! are refused rather than followed.
//!
//! The checks are not atomic: a process that changes the tree between the
//! check and the use can still win the race. Callers stop builds before they
//! clean up a workspace, which keeps that window closed in practice.
// TODO: use `openat`-style descriptor-relative operations (e.g. `cap-std`)
// to make containment race-free.

use std::io;
use std::path::{Component, Path, PathBuf};

fn denied(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg.into())
}

/// Join `rel` onto `base` and guarantee the result stays inside `base`.
///
/// Rejects absolute paths, drive prefixes, `..` components and any existing
/// component (including `base` itself) that is a symlink. Components that do
/// not exist yet are allowed, so the result can be used to create a file.
/// The returned path is built from the canonical form of `base`.
pub fn contained_join(base: &Path, rel: impl AsRef<Path>) -> io::Result<PathBuf> {
    let rel = rel.as_ref();
    if base.symlink_metadata()?.file_type().is_symlink() {
        return Err(denied(format!("{} is a symlink", base.display())));
    }
    let canonical_base = base.canonicalize()?;

    let mut out = canonical_base.clone();
    let mut exists = true;
    for component in rel.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => continue,
            Component::ParentDir => return Err(denied("path contains `..`")),
            Component::RootDir | Component::Prefix(_) => {
                return Err(denied("path is not relative"));
            }
        }
        if exists {
            match out.symlink_metadata() {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(denied(format!("{} is a symlink", out.display())));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => exists = false,
                Err(e) => return Err(e),
            }
        }
    }
    if out == canonical_base || !out.starts_with(&canonical_base) {
        return Err(denied("path does not name an entry inside the base directory"));
    }
    Ok(out)
}

/// Remove a directory entry without following symlinks: a symlink is
/// unlinked (its target is left alone), a directory is removed
/// recursively, anything else is unlinked.
pub fn remove_entry(path: &Path) -> io::Result<()> {
    let file_type = path.symlink_metadata()?.file_type();
    if file_type.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn joins_plain_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let joined = contained_join(&base, "a/b/c.token").unwrap();
        assert_eq!(joined, base.join("a/b/c.token"));
    }

    #[test]
    fn rejects_escapes() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../x", "a/../../x", "/etc/passwd", "", "."] {
            assert!(contained_join(dir.path(), bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rejects_symlinked_components() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), dir.path().join("link")).unwrap();
        assert!(contained_join(dir.path(), "link").is_err());
        assert!(contained_join(dir.path(), "link/victim").is_err());
    }

    #[test]
    fn rejects_symlinked_base() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let base = dir.path().join("run");
        symlink(outside.path(), &base).unwrap();
        assert!(contained_join(&base, "x").is_err());
    }

    #[test]
    fn remove_entry_unlinks_symlink_not_target() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("keep"), "x").unwrap();
        let link = dir.path().join("link");
        symlink(outside.path(), &link).unwrap();
        remove_entry(&link).unwrap();
        assert!(!link.exists());
        assert!(outside.path().join("keep").exists());
    }
}
