//! SPDX-License-Identifier: MIT OR Apache-2.0

//! What an operation runs, as one unambiguous string for the cache key.
//!
//! The key used to hash the task labels joined with `"; "` (each label
//! itself `argv.join(" ")`), so different argv splits and task splits
//! produced the same key, and the `[env]` globals and the rest of the
//! operation's definition were not covered at all. The fingerprint is a
//! JSON document instead: every task's argv as an array of strings, the
//! operation's definition (label, inputs, outputs, dependencies) and the
//! `[env]` globals in sorted order. JSON quoting keeps every element's
//! boundaries, so no two different operations share a fingerprint.
//!
//! The fingerprint is hashed into the key's `command_hash`.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::stage::Stage;

/// Bumped whenever the fingerprint's shape changes, so entries written by
/// an older farm never match.
const VERSION: u32 = 2;

#[derive(Serialize)]
struct Fingerprint<'a> {
    v: u32,
    label: &'a str,
    inputs: &'a [String],
    outputs: &'a [String],
    depends: &'a [String],
    tasks: Vec<Vec<String>>,
    globals: BTreeMap<&'a str, &'a str>,
    /// Effects only (farm ADR 0002), so ordinary operations keep their keys:
    /// the probe's argv, or an empty array without a probe.
    #[serde(skip_serializing_if = "Option::is_none")]
    effect_probe: Option<Vec<String>>,
}

/// The fingerprint of `stage` run with the Farmfile's `[env]` `globals`.
pub fn operation_fingerprint(stage: &Stage, globals: &HashMap<String, String>) -> String {
    let fingerprint = Fingerprint {
        v: VERSION,
        label: &stage.label,
        inputs: &stage.inputs,
        // An effect's outputs are not what it deploys: changing them must
        // not redeploy (farm ADR 0002 §2).
        outputs: if stage.effect { &[] } else { &stage.outputs },
        depends: &stage.depends,
        tasks: stage.tasks.iter().map(|t| t.argv()).collect(),
        globals: globals.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect(),
        effect_probe: stage.effect.then(|| stage.probe.as_ref().map(|p| p.argv()).unwrap_or_default()),
    };
    serde_json::to_string(&fingerprint)
        .expect("Fingerprint serializes infallibly: only strings, arrays and maps")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::Exec;

    fn stage(tasks: &[&[&str]]) -> Stage {
        let mut s = Stage::new("build".into());
        s.inputs.push("src/**".into());
        s.outputs.push("out".into());
        for argv in tasks {
            s.add_task(Exec::from(argv.to_vec()));
        }
        s
    }

    fn fp(s: &Stage) -> String {
        operation_fingerprint(s, &HashMap::new())
    }

    #[test]
    fn argv_and_task_splits_are_distinct() {
        // Same `join(" ")` / `join("; ")` text, different commands.
        assert_ne!(fp(&stage(&[&["a b", "c"]])), fp(&stage(&[&["a", "b c"]])));
        assert_ne!(fp(&stage(&[&["x; y"]])), fp(&stage(&[&["x"], &["y"]])));
    }

    #[test]
    fn globals_and_definition_are_covered() {
        let s = stage(&[&["make"]]);
        let mut globals = HashMap::new();
        let base = operation_fingerprint(&s, &globals);
        globals.insert("CFLAGS".to_string(), "-O2".to_string());
        assert_ne!(base, operation_fingerprint(&s, &globals));

        let mut other = stage(&[&["make"]]);
        other.outputs.push("extra".into());
        assert_ne!(base, fp(&other));
    }

    #[test]
    fn globals_order_does_not_matter() {
        let s = stage(&[&["make"]]);
        let a: HashMap<_, _> = [("A", "1"), ("B", "2")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let b: HashMap<_, _> = [("B", "2"), ("A", "1")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        assert_eq!(operation_fingerprint(&s, &a), operation_fingerprint(&s, &b));
    }
}
