//! SPDX-License-Identifier: MIT OR Apache-2.0

//! The name given to `farm run`: a goal or an operation.
//!
//! Goals (the `[goal]` section) are a Farmfile's public interface: what
//! others, such as a build service, may run. Operations are internal. A
//! developer can still run an operation directly, with a warning that it is
//! not exported. With `--goals-only` (how a build agent runs farm), only
//! goals are accepted.

use std::collections::HashMap;

use farm::request::Request;

/// What to run for `name`, or why `name` cannot run.
///
/// `goals` maps goal names to their operation labels; `is_operation` says whether
/// a label is an operation of the Farmfile.
pub(crate) fn resolve(
    goals: &HashMap<String, Vec<String>>,
    is_operation: impl Fn(&str) -> bool,
    name: &str,
    goals_only: bool,
) -> Result<Request, String> {
    if let Some(operations) = goals.get(name) {
        return Ok(Request::Goal { name: name.to_string(), operations: operations.clone() });
    }
    if !is_operation(name) {
        return Err(format!("'{name}' is neither a goal nor an operation in the Farmfile"));
    }
    if goals_only {
        return Err(format!(
            "'{name}' is an operation, not a goal: only goals exported in the Farmfile's [goal] section can run here (add `{name}` to [goal])"
        ));
    }
    farm::errln!(
        "⚠️  '{name}' is not exported as a goal; running the operation directly. Add `{name}` to the [goal] section to make it part of the Farmfile's interface."
    );
    Ok(Request::Operation(name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goals() -> HashMap<String, Vec<String>> {
        HashMap::from([("build".to_string(), vec!["build_all".to_string()])])
    }

    fn is_op(label: &str) -> bool {
        matches!(label, "build_all" | "compile")
    }

    #[test]
    fn goals_resolve_to_their_operation() {
        let build = Request::Goal { name: "build".into(), operations: vec!["build_all".into()] };
        assert_eq!(resolve(&goals(), is_op, "build", true).unwrap(), build);
        assert_eq!(resolve(&goals(), is_op, "build", false).unwrap(), build);
    }

    #[test]
    fn operations_run_only_without_goals_only() {
        assert_eq!(resolve(&goals(), is_op, "compile", false).unwrap(), Request::Operation("compile".into()));
        let err = resolve(&goals(), is_op, "compile", true).unwrap_err();
        assert!(err.contains("not a goal"), "{err}");
    }

    #[test]
    fn unknown_names_fail() {
        assert!(resolve(&goals(), is_op, "deploy", false).is_err());
        assert!(resolve(&goals(), is_op, "deploy", true).is_err());
    }
}
