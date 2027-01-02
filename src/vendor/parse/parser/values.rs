//! SPDX-License-Identifier: MIT OR Apache-2.0

//! The parsed values of each section, logged at trace level as `key=value`
//! fields. Fields without a value are left out, and every line names what
//! it describes. Secrets appear by name; their values are never in a Farmfile.

use std::collections::HashMap;

use crate::vendor::log::trace;

use super::general::EnvValue;
use super::goal::GoalLine;
use crate::vendor::parse::plan::{CacheConfig, Operation, ProfileDecl, TargetDecl};
use crate::vendor::parse::task::Task;

pub(super) fn target(target: &TargetDecl) {
    trace!(name = target.name, hosts = list(&target.hosts), "Target");
}

pub(super) fn profile(profile: &ProfileDecl) {
    trace!(
        name = profile.name,
        branches = list(&profile.branches),
        env = env(&profile.env),
        secrets = list(&profile.secrets),
        "Profile"
    );
}

pub(super) fn goal(goal: &GoalLine) {
    trace!(name = goal.name, operations = list(&goal.operations), "Goal");
}

pub(super) fn cache(cache: &CacheConfig) {
    trace!(
        max_size = cache.max_size,
        ttl = cache.ttl,
        env_key = list(&cache.env_key),
        env_command = pairs(&cache.env_command),
        "Cache"
    );
}

pub(super) fn operation(op: &Operation) {
    trace!(
        name = op.label,
        effect = op.effect.then_some(true),
        after = list(&op.depends),
        input = list(&op.inputs),
        output = list(&op.outputs),
        env = env(&op.declared_env),
        requires_host = op.requires_host,
        "Operation"
    );
    for task in &op.tasks {
        let Task::Shell(task) = task;
        trace!(operation = op.label, "Work");
    }
    if let Some(probe) = &op.probe {
        trace!(operation = op.label, "Probe");
    }
    for (plugin, metadata) in &op.plugin_metadata {
        trace!(operation = op.label, plugin = plugin, values = pairs(metadata), "Plugin");
    }
}

/// `a, b`; `None`, so no field at all, when empty.
pub(super) fn list<S: AsRef<str>>(items: &[S]) -> Option<String> {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    (!items.is_empty()).then(|| items.join(", "))
}

/// `KEY=value, KEY=value`, sorted.
pub(super) fn pairs(map: &HashMap<String, String>) -> Option<String> {
    let mut items: Vec<String> = map.iter().map(|(key, value)| format!("{key}={value}")).collect();
    items.sort();
    list(&items)
}

/// `KEY=value` for values of the Farmfile, `KEY` for captured ones, sorted.
fn env(map: &HashMap<String, EnvValue>) -> Option<String> {
    let mut items: Vec<String> = map
        .iter()
        .map(|(key, value)| match value {
            EnvValue::Explicit(value) => format!("{key}={value}"),
            EnvValue::Capture => key.clone(),
        })
        .collect();
    items.sort();
    list(&items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_values_have_no_field() {
        assert_eq!(list::<&str>(&[]), None);
        assert_eq!(pairs(&HashMap::new()), None);
        assert_eq!(env(&HashMap::new()), None);
    }

    #[test]
    fn values_are_short_and_sorted() {
        assert_eq!(list(&["a", "b"]).as_deref(), Some("a, b"));
        let map = HashMap::from([
            ("B".to_string(), EnvValue::Capture),
            ("A".to_string(), EnvValue::Explicit("1".to_string())),
        ]);
        assert_eq!(env(&map).as_deref(), Some("A=1, B"));
    }
}
