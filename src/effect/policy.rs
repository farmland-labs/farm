//! SPDX-License-Identifier: MIT OR Apache-2.0

//! What happens to an effect in a run: the decision table of farm ADR 0002
//! §5, kept free of I/O so it can be tested on its own.

use serde::{Deserialize, Serialize};

/// The run's effect policy, from `--no-effects` / `FARM_NO_EFFECTS`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EffectPolicy {
    /// Effects run unless they are already done.
    #[default]
    Default,
    /// `--no-effects`: every effect is refused, even a requested or a
    /// satisfied one.
    NoEffects,
}

/// What happened to an effect, as written to the manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectResult {
    /// The effect's work ran (and its probe, if any, confirmed it).
    Ran,
    /// Skipped: this farm context did it before for the same key.
    SatisfiedByRecord,
    /// Skipped: the probe reports the system is in the expected state.
    SatisfiedByProbe,
    /// Not run: refused by `--no-effects`.
    Refused,
}

/// Why an effect counts as not done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsatisfied {
    /// This farm context has no record for it.
    NoRecord,
    /// The last record is for other inputs or another definition.
    InputsChanged,
    /// The probe says the system is not in the expected state.
    ProbeSaysNo,
    /// Its inputs match no files, so it has no key.
    NoKey,
    /// `--no-cache`: records are ignored.
    RecordsIgnored,
}

impl Unsatisfied {
    /// Short reason, logged when the effect runs.
    pub fn reason(self) -> &'static str {
        match self {
            Unsatisfied::NoRecord => "it has not run in this context",
            Unsatisfied::InputsChanged => "its inputs or definition changed since it last ran",
            Unsatisfied::ProbeSaysNo => "its probe reports the system is not in the expected state",
            Unsatisfied::NoKey => "its inputs match no files",
            Unsatisfied::RecordsIgnored => "records are ignored with --no-cache",
        }
    }
}

/// Whether the effect is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Done; the result says how that is known.
    Satisfied(EffectResult),
    Unsatisfied(Unsatisfied),
}

/// What to do with the effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Skip it with this result.
    Skip(EffectResult),
    /// Run its work.
    Run(Unsatisfied),
    /// Refuse it, failing the run with this message.
    Refuse(String),
}

/// The decision for effect `label` (farm ADR 0002 §5): skip it when it is
/// done, run it otherwise, wherever it is in the graph. Only `--no-effects`
/// refuses.
pub fn decide(label: &str, policy: EffectPolicy, state: State) -> Decision {
    if policy == EffectPolicy::NoEffects {
        return Decision::Refuse(format!(
            "effect '{label}' refused: effects are disabled for this run (--no-effects)"
        ));
    }
    match state {
        State::Satisfied(by) => Decision::Skip(by),
        State::Unsatisfied(why) => Decision::Run(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: State = State::Unsatisfied(Unsatisfied::NoRecord);
    const BY_RECORD: State = State::Satisfied(EffectResult::SatisfiedByRecord);

    #[test]
    fn satisfied_effects_are_skipped() {
        assert_eq!(decide("d", EffectPolicy::Default, BY_RECORD), Decision::Skip(EffectResult::SatisfiedByRecord));
        let probe = State::Satisfied(EffectResult::SatisfiedByProbe);
        assert_eq!(decide("d", EffectPolicy::Default, probe), Decision::Skip(EffectResult::SatisfiedByProbe));
    }

    #[test]
    fn unsatisfied_effects_run() {
        assert_eq!(decide("d", EffectPolicy::Default, NO), Decision::Run(Unsatisfied::NoRecord));
        let changed = State::Unsatisfied(Unsatisfied::InputsChanged);
        assert_eq!(decide("d", EffectPolicy::Default, changed), Decision::Run(Unsatisfied::InputsChanged));
    }

    #[test]
    fn no_effects_refuses_everything() {
        for state in [NO, BY_RECORD] {
            assert!(matches!(decide("d", EffectPolicy::NoEffects, state), Decision::Refuse(_)));
        }
    }
}
