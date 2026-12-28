//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Effect operations (farm ADR 0002).
//!
//! An `[effect.name]` changes the world outside the workspace (deploy,
//! publish). Whether requested directly or pulled in as a dependency, it
//! is not run again when it is done: this farm context has a [`records`]
//! entry for the same key (like a cache hit; `--no-cache` ignores records),
//! or its probe says so. Otherwise it runs, so a run on a fresh machine does
//! not fail. Only `--no-effects` refuses effects.
//!
//! `--no-effects` guards against accidents, not against a hostile
//! Farmfile: `work:` runs arbitrary code either way.
//!
//! farm cannot keep two farm runs from running the same effect at once
//! (two pipeline stages pulling in one deploy): see
//! [`crate::plan::Plan::shared_effects`] for the hint, and the effect
//! itself for the fix (a lock, idempotent steps).

mod policy;
mod probe;
mod records;

pub use policy::{decide, Decision, EffectPolicy, EffectResult, State, Unsatisfied};
pub use probe::{run_probe, ProbeAnswer};
pub use records::{slot, EffectRecord, RecordLookup, RecordStore};
