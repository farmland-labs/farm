//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Effect records: what this workspace did (farm ADR 0002 §3).
//!
//! A record says "effect `label` succeeded for key `key`". It only ever
//! lets farm skip an effect. Records live in `.farm/effects/`, one store
//! per workspace, not per farm context: the outside world is shared by all
//! contexts (branches), and staging and prod are told apart by the
//! effect's `env:` values in its slot. `.farm/` is internal and ignored by
//! git, so a Farmfile cannot ship a record that skips its own deploy. There is no way to
//! import records: across machines the probe decides.
//!
//! The store keeps one record per **slot**: where the effect lands, that is
//! its label, declared environment, variant, target and host. Neither the
//! inputs nor the definition are part of it. A new record replaces the old
//! one in its slot, because the outside world holds one state per slot:
//! after deploying A and then B, a checkout of A must not count A as
//! deployed, and after changing `work:`, deploying and reverting, the
//! reverted definition must not count as deployed either.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cache::{KeyScope, OperationKey};
use crate::vendor::log::warn;
use crate::vendor::protocol::fs_guard;

/// Bumped when the file's shape changes; other versions are ignored.
const VERSION: u32 = 3;

/// At most this many records are kept; beyond it the oldest go. One record
/// per slot keeps the file small (effects × `env:` values × variants ×
/// targets), but renamed effects and changing `env:` values leave records
/// behind. Dropping one is safe: the effect then counts as not done.
const MAX_RECORDS: usize = 1024;

/// One successful effect.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectRecord {
    pub label: String,
    /// The effect key (inputs, definition, env, variant, target, host).
    pub key: String,
    /// Where the effect lands, see [`slot`].
    pub slot: String,
    pub variant: String,
    pub target: String,
    pub build_id: String,
    /// RFC 3339 time the effect finished.
    pub finished_at: String,
    pub farm_version: String,
}

/// What the store knows about an effect key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordLookup {
    /// A record for exactly this key.
    Matches,
    /// The slot's record is for another key (inputs or definition).
    Stale,
    /// No record in this slot.
    Missing,
}

/// The slot of an effect: where it lands, its label, declared environment
/// and scope, without inputs and definition.
pub fn slot(label: &str, key: &OperationKey, scope: &KeyScope<'_>) -> String {
    let mut hasher = Sha256::new();
    for part in [label, &key.env_hash, scope.variant, scope.target, scope.host] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hex::encode(hasher.finalize())
}

/// `records.json`, shaped like the cache index: `version` and the entries
/// by slot.
#[derive(Debug, Default, Serialize, Deserialize)]
struct RecordFile {
    version: u32,
    entries: BTreeMap<String, EffectRecord>,
}

/// The effect records of one workspace.
#[derive(Debug)]
pub struct RecordStore {
    path: PathBuf,
    /// Taken while the file is read, changed and written, so concurrent
    /// runs in this workspace do not drop each other's records.
    lock_path: PathBuf,
    /// Records by slot, as last read.
    entries: BTreeMap<String, EffectRecord>,
}

impl RecordStore {
    /// Open the records below the `.farm` directory `farm_dir`. A missing
    /// file is an empty store; an unreadable or foreign one is logged and
    /// treated as empty (records only skip work, so losing them is safe).
    ///
    /// The lock covers runs sharing this `.farm` directory only. Runs in
    /// other workspaces, or on other machines, that deploy to the same
    /// place are not seen: farm is not a distributed state manager, and
    /// only a probe sees their effects.
    pub fn open(farm_dir: &Path) -> Result<Self, String> {
        let dir = Path::new("effects");
        let path = fs_guard::contained_join(farm_dir, dir.join("records.json"))
            .map_err(|e| format!("effect records refused: {e}"))?;
        let lock_path = fs_guard::contained_join(farm_dir, dir.join("records.lock"))
            .map_err(|e| format!("effect records refused: {e}"))?;
        let entries = read(&path)?;
        Ok(Self { path, lock_path, entries })
    }

    /// What the store knows about effect `label` with `key` in `slot`.
    pub fn lookup(&self, label: &str, key: &str, slot: &str) -> RecordLookup {
        match self.entries.get(slot).filter(|r| r.label == label) {
            Some(r) if r.key == key => RecordLookup::Matches,
            Some(_) => RecordLookup::Stale,
            None => RecordLookup::Missing,
        }
    }

    /// Add `record`, replacing the one in its slot, and save.
    pub fn insert(&mut self, record: EffectRecord) -> Result<(), String> {
        self.update(|entries| {
            entries.insert(record.slot.clone(), record);
            while entries.len() > MAX_RECORDS {
                // RFC 3339 times in UTC sort as text.
                let oldest = entries
                    .iter()
                    .min_by(|a, b| a.1.finished_at.cmp(&b.1.finished_at))
                    .map(|(slot, _)| slot.clone())
                    .expect("store is not empty");
                entries.remove(&oldest);
            }
        })
    }

    /// Forget the record in `slot`, before the effect runs: if it fails or
    /// is cancelled, the system's state is unknown and must not count as
    /// done.
    pub fn remove(&mut self, slot: &str) -> Result<(), String> {
        self.update(|entries| {
            entries.remove(slot);
        })
    }

    /// Read, change and write the file under the lock.
    fn update(&mut self, change: impl FnOnce(&mut BTreeMap<String, EffectRecord>)) -> Result<(), String> {
        let dir = self.path.parent().expect("records path has a parent");
        std::fs::create_dir_all(dir).map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.lock_path)
            .map_err(|e| format!("failed to open effect records lock: {e}"))?;
        lock.lock().map_err(|e| format!("failed to lock effect records: {e}"))?;
        let mut entries = read(&self.path)?;
        change(&mut entries);
        let file = RecordFile { version: VERSION, entries };
        let json = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        // Write next to the file and rename, so a crash never leaves half a file.
        let tmp = self.path.with_extension("json.tmp");
        crate::private_fs::write_private(&tmp, json).map_err(|e| format!("failed to write effect records: {e}"))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("failed to write effect records: {e}"))?;
        self.entries = file.entries;
        // Dropping the file releases the lock.
        drop(lock);
        Ok(())
    }
}

/// The entries in `path`; none when it is missing, unreadable or foreign.
fn read(path: &Path) -> Result<BTreeMap<String, EffectRecord>, String> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<RecordFile>(&bytes) {
            Ok(file) if file.version == VERSION => Ok(file.entries),
            Ok(file) => {
                warn!(version = file.version, "Ignoring effect records of another version");
                Ok(BTreeMap::new())
            }
            Err(e) => {
                warn!(error = %e, "Ignoring unreadable effect records");
                Ok(BTreeMap::new())
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("failed to read effect records: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(label: &str, key: &str, slot: &str) -> EffectRecord {
        EffectRecord {
            label: label.into(),
            key: key.into(),
            slot: slot.into(),
            variant: "default".into(),
            target: "t".into(),
            build_id: "b".into(),
            finished_at: "2026-12-17T00:00:00Z".into(),
            farm_version: "0".into(),
        }
    }

    fn farm_dir() -> tempfile::TempDir {
        let ws = tempfile::tempdir().unwrap();
        std::fs::create_dir(ws.path().join(".farm")).unwrap();
        ws
    }

    #[test]
    fn records_survive_reopening_and_replace_their_slot() {
        let ws = farm_dir();
        let farm = ws.path().join(".farm");
        let mut store = RecordStore::open(&farm).unwrap();
        assert_eq!(store.lookup("deploy", "k1", "s"), RecordLookup::Missing);
        store.insert(record("deploy", "k1", "s")).unwrap();

        let mut store = RecordStore::open(&farm).unwrap();
        assert_eq!(store.lookup("deploy", "k1", "s"), RecordLookup::Matches);
        assert_eq!(store.lookup("deploy", "k2", "s"), RecordLookup::Stale);
        assert_eq!(store.lookup("deploy", "k1", "other"), RecordLookup::Missing);

        // Deploying other inputs replaces the record: the old ones are gone.
        store.insert(record("deploy", "k2", "s")).unwrap();
        let store = RecordStore::open(&farm).unwrap();
        assert_eq!(store.lookup("deploy", "k1", "s"), RecordLookup::Stale);
        assert_eq!(store.lookup("deploy", "k2", "s"), RecordLookup::Matches);
    }

    #[test]
    fn the_oldest_records_go_beyond_the_cap() {
        let ws = farm_dir();
        let farm = ws.path().join(".farm");
        let mut store = RecordStore::open(&farm).unwrap();
        for i in 0..=MAX_RECORDS {
            let mut r = record("deploy", "k", &format!("s{i}"));
            r.finished_at = format!("2026-12-17T00:00:{:02}.{i:04}Z", i % 60);
            store.insert(r).unwrap();
        }
        let store = RecordStore::open(&farm).unwrap();
        assert_eq!(store.entries.len(), MAX_RECORDS);
        assert_eq!(store.lookup("deploy", "k", "s0"), RecordLookup::Missing, "the oldest went");
        assert_eq!(store.lookup("deploy", "k", &format!("s{MAX_RECORDS}")), RecordLookup::Matches);
    }

    #[test]
    fn a_removed_record_counts_as_missing() {
        let ws = farm_dir();
        let farm = ws.path().join(".farm");
        let mut store = RecordStore::open(&farm).unwrap();
        store.insert(record("deploy", "k", "s")).unwrap();
        store.remove("s").unwrap();
        assert_eq!(RecordStore::open(&farm).unwrap().lookup("deploy", "k", "s"), RecordLookup::Missing);
    }

    #[test]
    fn concurrent_stores_keep_each_others_records() {
        let ws = farm_dir();
        let farm = ws.path().join(".farm");
        // Both opened before either writes, as two runs would.
        let mut a = RecordStore::open(&farm).unwrap();
        let mut b = RecordStore::open(&farm).unwrap();
        a.insert(record("deploy", "k", "s1")).unwrap();
        b.insert(record("publish", "k", "s2")).unwrap();
        let store = RecordStore::open(&farm).unwrap();
        assert_eq!(store.lookup("deploy", "k", "s1"), RecordLookup::Matches);
        assert_eq!(store.lookup("publish", "k", "s2"), RecordLookup::Matches);
    }

    #[test]
    fn unreadable_records_count_as_none() {
        let ws = farm_dir();
        let farm = ws.path().join(".farm");
        let dir = farm.join("effects");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("records.json"), b"not json").unwrap();
        let store = RecordStore::open(&farm).unwrap();
        assert_eq!(store.lookup("deploy", "k", "s"), RecordLookup::Missing);
    }
}
