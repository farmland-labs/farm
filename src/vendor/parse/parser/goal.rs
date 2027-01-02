//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Goal section parser for Farmland configuration files
//!
//! Goals define user-facing entry points that map to internal operations.
//! They decouple the public API from the internal dependency graph.

use std::fmt;

use super::lenient::{self, Skipped};
use nom::{
    IResult,
    bytes::complete::{tag, take_while1},
    character::complete::{char, line_ending, not_line_ending, space0},
    sequence::{delimited, terminated},
    multi::many0,
    combinator::map,
    branch::alt,
    Parser,
};

/// One line of the `[goal]` section, not checked yet: the entries of a list
/// may be empty or invalid (`a,,b`). [`super::parse_plan`] reports those
/// with their line, see farm ADR 0004 §1.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct GoalLine<'a> {
    /// The goal's name.
    pub name: &'a str,
    /// What follows the colon, split at commas and trimmed; the name itself
    /// for a bare name.
    pub operations: Vec<&'a str>,
    /// The input from this line to its end, to find the line number.
    pub at: &'a str,
}

/// `name: operation, operation`, without `at`: that is the rest of the file.
impl fmt::Debug for GoalLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.operations.join(", "))
    }
}

/// Valid characters of goal names and operation labels.
fn is_valid_identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Whether `name` is a valid operation label.
pub(crate) fn is_label(name: &str) -> bool {
    !name.is_empty() && name.chars().all(is_valid_identifier)
}

/// `goal_section` parses a complete goal mapping section.
/// 
/// Goals map user-friendly names to internal operation labels. A bare
/// name exports the operation of the same name (`build` is `build: build`).
/// A goal may list several operations, separated by commas.
/// 
/// # Examples
/// ```text
/// [goal]
/// build: build_website
/// test: run_all_tests
/// deploy: deploy_linux, deploy_windows
/// lint
/// ```
///
/// Unrecognised lines are skipped and returned as [`Skipped`]; an empty
/// section is valid.
pub(crate) fn goal_section(input: &str) -> IResult<&str, (Vec<GoalLine<'_>>, Vec<Skipped<'_>>)> {
    use nom::error::Error;
    use super::general::comment_line;

    // Parse [goal] header
    let mut goal_section_header = delimited(
        char('['),
        tag("goal"),
        terminated(char(']'), line_ending::<&str, Error<&str>>)
    );

    // Helper to skip empty lines and comments
    let mut skip_empty_and_comments = many0(alt((
        map(line_ending::<&str, Error<&str>>, |_| ()),
        map(comment_line, |_| ())
    )));

    // Parse the header
    let (mut input, _) = goal_section_header.parse(input)?;

    let mut goals = Vec::new();
    let mut skipped = Vec::new();

    loop {
        // Skip empty lines and comments
        let (new_input, _) = skip_empty_and_comments.parse(input)?;
        input = new_input;
        if let Some(new_input) = lenient::skip_blank_line(input) {
            input = new_input;
            continue;
        }

        // Try to parse a goal line: `goal_name: operation_label, ...` or `name`
        if let Ok((new_input, goal)) = goal_line(input) {
            goals.push(goal);
            input = new_input;
            continue;
        }

        // No more goal lines: next section, decorator or EOF
        if lenient::at_section_end(input) {
            break;
        }

        input = lenient::skip_unrecognised(input, "in [goal] section", &mut skipped);
    }

    Ok((input, (goals, skipped)))
}

/// Parse a single goal line: `goal_name: operation_label`, a list
/// `goal_name: label, label`, or a bare `name`, which exports the operation
/// `name` under the same name.
fn goal_line(input: &str) -> IResult<&str, GoalLine<'_>> {
    use nom::error::Error;
    
    let at = input;
    let (input, goal_name) = take_while1(is_valid_identifier).parse(input)?;
    let (input, _) = space0.parse(input)?;
    if let Ok((input, _)) = line_ending::<&str, Error<&str>>.parse(input) {
        return Ok((input, GoalLine { name: goal_name, operations: vec![goal_name], at }));
    }
    let (input, _) = char(':').parse(input)?;
    let (input, _) = space0.parse(input)?;
    let (rest, value) = not_line_ending::<&str, Error<&str>>.parse(input)?;
    let operations: Vec<&str> = value.split(',').map(str::trim).collect();
    // A comma makes it a list, whose errors are reported. Anything else that
    // is not one label is an unrecognised line.
    if let [label] = operations.as_slice() {
        if !is_label(label) {
            return Err(nom::Err::Error(Error::new(input, nom::error::ErrorKind::TakeWhile1)));
        }
    }
    let (input, _) = line_ending::<&str, Error<&str>>.parse(rest)?;
    
    Ok((input, GoalLine { name: goal_name, operations, at }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The operations of goal `name`.
    fn ops<'a>(goals: &'a [GoalLine<'a>], name: &str) -> &'a [&'a str] {
        &goals.iter().find(|g| g.name == name).expect("goal").operations
    }

    #[test]
    fn test_goal_section_lists() {
        let input = "[goal]\ndeploy: linux, windows ,mac\nbad: a,,b,\nlint\n";
        let (remaining, (goals, skipped)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert!(skipped.is_empty());
        assert_eq!(ops(&goals, "deploy"), ["linux", "windows", "mac"]);
        assert_eq!(ops(&goals, "bad"), ["a", "", "b", ""], "kept for the error message");
        assert_eq!(ops(&goals, "lint"), ["lint"]);
        assert!(goals[1].at.starts_with("bad: a"));
        assert_eq!(format!("{:?}", goals[0]), "deploy: linux, windows, mac", "not the rest of the input");
    }

    #[test]
    fn test_goal_section_single() {
        let input = "[goal]\nbuild: build_website\n";
        let (remaining, (goals, _)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert_eq!(goals.len(), 1);
        assert_eq!(ops(&goals, "build"), ["build_website"]);
    }

    #[test]
    fn test_goal_section_multiple() {
        let input = "[goal]\nbuild: build_website\ntest: run_tests\ndeploy: deploy_prod\n";
        let (remaining, (goals, _)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert_eq!(goals.len(), 3);
        assert_eq!(ops(&goals, "build"), ["build_website"]);
        assert_eq!(ops(&goals, "test"), ["run_tests"]);
        assert_eq!(ops(&goals, "deploy"), ["deploy_prod"]);
    }

    #[test]
    fn test_goal_section_with_comments() {
        let input = "[goal]\n# Main build goal\nbuild: build_website\n# Testing goal\ntest: run_tests\n";
        let (remaining, (goals, _)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert_eq!(goals.len(), 2);
        assert_eq!(ops(&goals, "build"), ["build_website"]);
        assert_eq!(ops(&goals, "test"), ["run_tests"]);
    }

    #[test]
    fn test_goal_section_with_empty_lines() {
        let input = "[goal]\nbuild: build_website\n\ntest: run_tests\n";
        let (remaining, (goals, _)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert_eq!(goals.len(), 2);
    }

    #[test]
    fn test_goal_section_with_hyphens_underscores() {
        let input = "[goal]\nbuild-all: build_all_targets\nrun_tests: test-suite\n";
        let (remaining, (goals, _)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert_eq!(ops(&goals, "build-all"), ["build_all_targets"]);
        assert_eq!(ops(&goals, "run_tests"), ["test-suite"]);
    }

    #[test]
    fn test_goal_section_empty_is_valid() {
        let input = "[goal]\n";
        let (remaining, (goals, skipped)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert!(goals.is_empty() && skipped.is_empty());
    }

    #[test]
    fn test_goal_section_skips_unrecognised_and_resumes() {
        let input = "[goal]\nbuild: compile\n%%% corrupted\ndeploy ship\ntest: run_tests\n[.next]\n";
        let (remaining, (goals, skipped)) = goal_section(input).unwrap();
        assert_eq!(remaining, "[.next]\n");
        assert_eq!(goals.len(), 2, "lines after the junk are still parsed");
        assert_eq!(ops(&goals, "test"), ["run_tests"]);
        let messages: Vec<_> = skipped.iter().map(|s| s.message.as_str()).collect();
        assert_eq!(messages, vec![
            "unrecognised line '%%% corrupted' in [goal] section",
            "unrecognised line 'deploy ship' in [goal] section",
        ]);
    }

    #[test]
    fn test_goal_section_bare_name_exports_same_operation() {
        let input = "[goal]\nbuild\ntest: run_tests\nlint  \n";
        let (remaining, (goals, skipped)) = goal_section(input).unwrap();
        assert_eq!(remaining, "");
        assert!(skipped.is_empty());
        assert_eq!(ops(&goals, "build"), ["build"]);
        assert_eq!(ops(&goals, "lint"), ["lint"]);
        assert_eq!(ops(&goals, "test"), ["run_tests"]);
    }

    #[test]
    fn test_goal_section_invalid_header() {
        let input = "[goals]\nbuild: build_website\n";
        assert!(goal_section(input).is_err(), "Should fail with wrong header name");
    }

    #[test]
    fn test_goal_section_leaves_next_section() {
        let input = "[goal]\nbuild: build_website\n[operation.test]\nwork: cargo test\n";
        let (remaining, (goals, _)) = goal_section(input).unwrap();
        assert_eq!(remaining, "[operation.test]\nwork: cargo test\n");
        assert_eq!(goals.len(), 1);
        assert_eq!(ops(&goals, "build"), ["build_website"]);
    }
}
