//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Running an effect's `probe:` (farm ADR 0002 §4).
//!
//! Exit 0 means the world is in the state the effect produces, 1 means it
//! is not, anything else (including a probe that could not start or was
//! cancelled) is an error that fails the run. The probe is meant to be
//! read-only; farm cannot enforce that.

use crate::task::{Callable, Context};

/// The probe's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeAnswer {
    Satisfied,
    NotSatisfied,
}

/// Run the probe of effect `label` and read its exit code.
pub fn run_probe(label: &str, probe: &dyn Callable, ctx: &Context) -> Result<ProbeAnswer, String> {
    let result = probe.run(ctx);
    if crate::lifecycle::cancelled().is_some() {
        return Err(format!("probe of effect '{label}' was cancelled"));
    }
    answer(label, result.success, result.exit_code)
}

fn answer(label: &str, success: bool, exit_code: Option<i32>) -> Result<ProbeAnswer, String> {
    match (success, exit_code) {
        (true, _) => Ok(ProbeAnswer::Satisfied),
        (false, Some(1)) => Ok(ProbeAnswer::NotSatisfied),
        (false, Some(code)) => Err(format!(
            "probe of effect '{label}' failed with exit code {code} (expected 0 = satisfied or 1 = not satisfied)"
        )),
        (false, None) => Err(format!("probe of effect '{label}' did not exit normally")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_follow_the_contract() {
        assert_eq!(answer("d", true, Some(0)), Ok(ProbeAnswer::Satisfied));
        assert_eq!(answer("d", false, Some(1)), Ok(ProbeAnswer::NotSatisfied));
        assert!(answer("d", false, Some(2)).unwrap_err().contains("exit code 2"));
        assert!(answer("d", false, None).is_err());
    }
}
