//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Effects declared without `input:` (farm ADR 0002 §7). Their key then
//! covers only the definition, so a new artifact does not make them run
//! again: they run once per definition.

use super::Plan;

/// The hint for effect `label` without `input:`.
pub fn no_input_hint(label: &str) -> String {
    format!(
        "effect '{label}' has no input:, so it runs again only when its definition changes. \
         Declare what it deploys (the artifact) as input:."
    )
}

impl Plan {
    /// Effects without `input:`, in Farmfile order.
    pub fn effects_without_input(&self) -> Vec<&str> {
        self.stages.iter().filter(|s| s.effect && s.inputs.is_empty()).map(|s| s.label.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::stage::Stage;
    use super::Plan;

    #[test]
    fn only_effects_without_input_are_listed() {
        let mut plan = Plan::new();
        for (label, effect, input) in [("a", true, false), ("b", true, true), ("c", false, false)] {
            let mut s = Stage::new(label.into());
            s.effect = effect;
            if input {
                s.inputs.push("dist/app".into());
            }
            plan.add_stage(s).unwrap();
        }
        assert_eq!(plan.effects_without_input(), vec!["a"]);
    }
}
