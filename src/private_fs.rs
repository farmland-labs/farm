//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Owner-only file and directory creation for `.farm/`.
//!
//! Run manifests and logs can hold output that a tool printed (tokens, paths,
//! internal hostnames). On a shared host they must not be readable by other
//! users, so `.farm/` is kept at `0700` and the files farm writes at `0600`.
//! On non-Unix platforms these helpers fall back to the default permissions.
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

/// Open `path` for writing with truncation, owner-only (`0600`).
///
/// A file that already exists with wider permissions is tightened too.
pub fn create_private(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// Write `contents` to `path`, owner-only (`0600`).
pub fn write_private(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    use std::io::Write;
    let mut file = create_private(path)?;
    file.write_all(contents.as_ref())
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
}
