//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Where the cache index lives: `.farm/cache/<context>/`.
//!
//! The index is kept per farm context, i.e. per branch (see `context`). A
//! workspace that builds several branches one after another (a reused CI
//! clone, a developer switching branches) therefore never matches an entry
//! written by another branch: outputs that another branch left on disk do
//! not hash to this branch's entries, so the operation runs again.

use std::path::{Path, PathBuf};

use crate::vendor::protocol::{fs_guard, ident};

/// Cache directory for context `ctx` below the `.farm` directory
/// `farm_dir`. The context name is validated, and the path may not pass
/// through a symlink. Not created here (`CacheStore::new` does).
pub fn cache_dir(farm_dir: &Path, ctx: &str) -> Result<PathBuf, String> {
    ident::validate_ctx_name(ctx).map_err(|e| e.to_string())?;
    let rel = Path::new("cache").join(ctx);
    if farm_dir.symlink_metadata().is_err() {
        // No `.farm` yet: nothing to read, nothing to escape through.
        return Ok(farm_dir.join(rel));
    }
    fs_guard::contained_join(farm_dir, &rel).map_err(|e| format!("cache directory refused: {e}"))
}

/// Delete the cache of context `ctx` (`--clear-cache`). Only that
/// context's directory goes; other branches' caches and the effect records
/// stay. The delete may not leave `.farm/` (no symlinks on the way).
pub fn clear(farm_dir: &Path, ctx: &str) -> Result<(), String> {
    let dir = cache_dir(farm_dir, ctx)?;
    if dir.symlink_metadata().is_err() {
        return Ok(());
    }
    fs_guard::remove_entry(&dir).map_err(|e| format!("cache could not be cleared: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_directory_per_context() {
        let ws = tempfile::tempdir().unwrap();
        let farm = ws.path().join(".farm");
        std::fs::create_dir(&farm).unwrap();
        let main = cache_dir(&farm, "main").unwrap();
        let feature = cache_dir(&farm, "feature_x").unwrap();
        assert_ne!(main, feature);
        assert!(main.ends_with("cache/main"));
        assert!(cache_dir(&farm, "../x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_context_cache_is_refused() {
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let farm = ws.path().join(".farm");
        std::fs::create_dir_all(farm.join("cache")).unwrap();
        std::os::unix::fs::symlink(outside.path(), farm.join("cache/main")).unwrap();
        assert!(cache_dir(&farm, "main").is_err());
    }

    #[test]
    fn clear_removes_only_this_context() {
        let ws = tempfile::tempdir().unwrap();
        let farm = ws.path().join(".farm");
        let main = farm.join("cache").join("main");
        let other = farm.join("cache").join("feature_x");
        let effects = farm.join("effects");
        for d in [&main, &other, &effects] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("entry"), "x").unwrap();
        }
        clear(&farm, "main").unwrap();
        assert!(!main.exists());
        assert!(other.join("entry").exists());
        assert!(effects.join("entry").exists());
        // Clearing again (nothing there) is fine.
        clear(&farm, "main").unwrap();
    }
}
