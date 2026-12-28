//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Owner-only file and directory creation for `.farm/`.
//!
//! Run manifests and logs can hold output that a tool printed (tokens, paths,
//! internal hostnames). On a shared host they must not be readable by other
//! users, so `.farm/` is kept at `0700` and the files farm writes at `0600`.
//! On non-Unix platforms these helpers fall back to the default permissions.
//!
//! Writes never follow a symlink at the destination: an earlier build in a
//! reused workspace could have planted one to redirect farm's writes.
// TODO: Windows: restrict `.farm/` with an owner-only ACL.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// Restrict an existing directory to its owner (`0700`).
pub fn restrict_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Remove `path` if it exists. A symlink is unlinked, never followed.
fn remove_existing(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Create `path` exclusively, owner-only (`0600`).
fn create_new_private(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Create `path` for writing, owner-only (`0600`), replacing any existing
/// file.
///
/// An existing entry is removed first and the file is then created
/// exclusively, so a symlink planted at `path` (by an earlier build in the
/// same workspace) is replaced, never written through, and an old file's
/// wider permissions do not carry over.
pub fn create_private(path: &Path) -> io::Result<File> {
    remove_existing(path)?;
    create_new_private(path)
}

/// Write `contents` to `path`, owner-only (`0600`), atomically.
///
/// The data goes to a temporary file in the same directory, which is then
/// renamed over `path`. Readers never see a half-written file, and a
/// symlink at `path` is replaced rather than followed.
pub fn write_private(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    use std::io::Write;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!(
        ".{}.{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        nanos
    ));
    let result = (|| {
        let mut file = create_new_private(&tmp)?;
        file.write_all(contents.as_ref())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn write_private_creates_owner_only_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manifest.json");
        write_private(&path, "{}").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
    }

    #[test]
    fn write_private_tightens_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("build.log");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, "new").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn restrict_dir_sets_0700() {
        let dir = tempfile::tempdir().unwrap();
        let farm = dir.path().join(".farm");
        std::fs::create_dir(&farm).unwrap();
        std::fs::set_permissions(&farm, std::fs::Permissions::from_mode(0o755)).unwrap();
        restrict_dir(&farm).unwrap();
        assert_eq!(mode(&farm), 0o700);
    }

    #[test]
    fn writes_replace_symlinks_instead_of_following_them() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();

        let manifest = dir.path().join("manifest.json");
        std::os::unix::fs::symlink(&victim, &manifest).unwrap();
        write_private(&manifest, "{}").unwrap();
        assert!(!std::fs::symlink_metadata(&manifest).unwrap().file_type().is_symlink());

        let log = dir.path().join("build.log");
        std::os::unix::fs::symlink(&victim, &log).unwrap();
        drop(create_private(&log).unwrap());
        assert!(!std::fs::symlink_metadata(&log).unwrap().file_type().is_symlink());

        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    }
}
