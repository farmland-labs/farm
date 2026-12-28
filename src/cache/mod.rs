//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Cache module for operation key computation and cache management
//!
//! Enables intelligent cache reuse by computing operation keys from:
//! - Input file patterns (hashed content)
//! - Command string
//! - Declared environment variables

mod fingerprint;
mod location;
mod operation_key;
mod lookup;
mod patterns;
mod store;
pub mod analyze;

pub use fingerprint::operation_fingerprint;
pub use location::{cache_dir, clear};
pub use operation_key::{KeyScope, OperationKey, compute_operation_key, hash_file_patterns};
pub use lookup::{CacheLookup, CacheResult};
pub use patterns::PatternSet;
pub use store::{CacheStore, CacheEntry, VcsMetadata};
pub use analyze::{
    check_dependency_declarations, 
    DependencyCheckResult, 
    DependencyWarning,
    WorkspaceSnapshot,
    SnapshotDiff,
    check_diff_coverage,
    prompt_continue,
};
