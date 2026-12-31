//! SPDX-License-Identifier: MIT OR Apache-2.0

//! What a run was asked to do: a goal, or an operation run directly
//! (farm ADR 0004 §6).
//!
//! "Goal" always means a name from the `[goal]` section, "operation" always
//! a label. Everything named after a run (log files, build id, history)
//! uses the *requested name*: the goal, or the operation run directly.

/// What a run was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// A goal of the `[goal]` section and the operations it lists.
    ///
    /// TODO(ADR 0004 step 2): the parser accepts one operation per goal.
    Goal { name: String, operations: Vec<String> },
    /// An operation run directly, without a goal.
    Operation(String),
}

impl Request {
    /// The requested name: the goal, or the operation run directly.
    pub fn name(&self) -> &str {
        match self {
            Self::Goal { name, .. } => name,
            Self::Operation(label) => label,
        }
    }

    /// The goal's name; `None` when an operation was run directly.
    pub fn goal(&self) -> Option<&str> {
        match self {
            Self::Goal { name, .. } => Some(name),
            Self::Operation(_) => None,
        }
    }

    /// The requested operations, in the order listed.
    pub fn operations(&self) -> &[String] {
        match self {
            Self::Goal { operations, .. } => operations,
            Self::Operation(label) => std::slice::from_ref(label),
        }
    }

    /// For the run summary: `Goal: test (operation test_workspace)`, or
    /// `Operation: compile`.
    pub fn describe(&self) -> String {
        match self {
            Self::Operation(label) => format!("Operation: {label}"),
            Self::Goal { name, operations } => match operations.as_slice() {
                [label] if label == name => format!("Goal: {name}"),
                [label] => format!("Goal: {name} (operation {label})"),
                many => format!("Goal: {name} (operations {})", many.join(", ")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(name: &str, operations: &[&str]) -> Request {
        Request::Goal { name: name.into(), operations: operations.iter().map(|o| o.to_string()).collect() }
    }

    #[test]
    fn a_goal_and_an_operation_of_the_same_name_differ() {
        let (g, o) = (goal("lint", &["lint"]), Request::Operation("lint".into()));
        assert_ne!(g, o);
        assert_eq!((g.name(), g.goal(), g.operations()), ("lint", Some("lint"), ["lint".to_string()].as_slice()));
        assert_eq!((o.name(), o.goal(), o.operations()), ("lint", None, ["lint".to_string()].as_slice()));
    }

    #[test]
    fn describe_names_the_operations_that_differ() {
        assert_eq!(goal("lint", &["lint"]).describe(), "Goal: lint");
        assert_eq!(goal("test", &["unit"]).describe(), "Goal: test (operation unit)");
        assert_eq!(goal("deploy", &["a", "b"]).describe(), "Goal: deploy (operations a, b)");
        assert_eq!(Request::Operation("unit".into()).describe(), "Operation: unit");
    }
}
