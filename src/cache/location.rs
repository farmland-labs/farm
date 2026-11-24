//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Where the cache index lives.
//!
//! By default the index is `.farm/cache/` inside the workspace. A tool that
//! builds different branches, or different repositories, in one workspace
//! sets `FARM_CACHE_DIR` to keep a separate index per branch outside it
//! (farm-buddy does). A `.env` file cannot set it.

use std::path::{Path, PathBuf};

/// Environment variable naming the cache directory.
pub const CACHE_DIR_ENV: &str = "FARM_CACHE_DIR";

/// The cache directory for the `.farm` directory `farm_dir`: `$FARM_CACHE_DIR`
/// when set (absolute path, created `0700`, never a symlink), otherwise
/// `farm_dir/cache`.
pub fn cache_dir(farm_dir: &Path) -> Result<PathBuf, String> {
    let Some(value) = std::env::var_os(CACHE_DIR_ENV).filter(|v| !v.is_empty()) else {
        return Ok(farm_dir.join("cache"));
    };
    let dir = PathBuf::from(value);
    if !dir.is_absolute() {
        return Err(format!("{CACHE_DIR_ENV} must be an absolute path"));
    }
    if dir.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{CACHE_DIR_ENV} is a symlink; farm refuses to use it"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {CACHE_DIR_ENV}: {e}"))?;
    crate::private_fs::restrict_dir(&dir).map_err(|e| format!("cannot restrict {CACHE_DIR_ENV}: {e}"))?;
    Ok(dir)
}
