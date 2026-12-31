//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Log normalization for reading and diffing runs (ADR 0001).
//!
//! Log *files* are written byte-faithful — normalization is strictly read-side.
//! Two runs of the same unchanged work produce logs that differ in every
//! `[farm]` framing line (timestamps, durations) and in every progress-bar
//! redraw, so a raw diff opens with guaranteed noise the reader has to scroll
//! past before reaching anything real. This module removes exactly that noise
//! and nothing else.
//!
//! What is deliberately *kept*: `exit_code`, `success`, `operation`, `variant` and
//! `cmd`. Those change only when something meaningful changed.
//!
//! farm's lines are recognised by the run's tag (see `framing`) and shown
//! with plain `[farm]`. A task line that looks like farm's is shown as it
//! is, preceded by a note that it came from the task.

/// What to strip when rendering a log.
#[derive(Debug, Clone, Default)]
pub struct NormalizeOptions {
    /// Drop `[farm]` framing lines entirely, leaving only task output.
    pub only_output: bool,
    /// Build IDs to replace with a stable placeholder, so paths containing a
    /// run directory do not differ purely because the runs differ.
    pub run_ids: Vec<String>,
}

/// Placeholder substituted for a run's build ID.
const RUN_PLACEHOLDER: &str = "{run}";

/// Framing fields that change on every run regardless of what happened.
const VOLATILE_FIELDS: [&str; 3] = ["timestamp_start=", "timestamp_end=", "duration_ms="];

/// Shown before a task line that looks like one of farm's.
const IMITATION_NOTE: &str = "[farm] note: unexpected farm marker in the next line: it is task output!";

/// Normalize a log file for display or comparison.
pub fn normalize(content: &str, options: &NormalizeOptions) -> String {
    normalize_tagged(content, crate::framing::tag_of(content), options)
}

/// [`normalize`] for part of a log file (`farm log --follow`), given the
/// `tag` read from the file's first line.
pub fn normalize_tagged(content: &str, tag: Option<&str>, options: &NormalizeOptions) -> String {
    let mut out = String::with_capacity(content.len());

    for line in content.lines() {
        let line = collapse_carriage_returns(line);
        // A log file can be edited by anything that ran in the workspace:
        // never pass control sequences on to the reader's terminal.
        let safe = crate::control_chars::sanitize_line(line);
        let line = safe.as_str();

        match tag.and_then(|tag| crate::framing::strip_tag(line, tag)) {
            Some(text) => {
                if options.only_output {
                    continue;
                }
                // Logs written before the rename said `stage=`; show (and
                // diff) them like new ones.
                let text = match text.strip_prefix("stage=") {
                    Some(rest) => format!("operation={rest}"),
                    None => text.to_string(),
                };
                out.push_str(&strip_volatile_fields(&format!("{} {text}", crate::framing::PLAIN)));
            }
            None => {
                if !options.only_output && crate::framing::imitates(line) {
                    out.push_str(IMITATION_NOTE);
                    out.push('\n');
                }
                out.push_str(line);
            }
        }

        out.push('\n');
    }

    for id in &options.run_ids {
        if !id.is_empty() {
            out = out.replace(id.as_str(), RUN_PLACEHOLDER);
        }
    }

    out
}

/// Apply terminal carriage-return semantics: `\r` returns to column zero, so
/// only the text after the last one was ever visible.
///
/// Progress bars redraw by writing frame after frame separated by `\r` with no
/// newline until they finish, which lands in the log as one very long line whose
/// intermediate frames differ on every run. Collapsing here — rather than when
/// writing the file — keeps the log itself faithful and reversible.
fn collapse_carriage_returns(line: &str) -> &str {
    match line.rfind('\r') {
        Some(pos) => &line[pos + 1..],
        None => line,
    }
}

/// Remove volatile `key=value` tokens from a framing line.
///
/// `cmd=` lines are skipped wholesale: their value is an arbitrary shell command
/// that may itself contain something looking like `duration_ms=`, and mangling a
/// command line would be worse than leaving it alone. Nothing volatile is
/// emitted on those lines anyway.
fn strip_volatile_fields(line: &str) -> String {
    // Further lines of a multi-line `cmd=` are indented: `[farm]   …`.
    if line.starts_with("[farm] cmd=") || line.starts_with("[farm]  ") {
        return line.to_string();
    }

    let kept: Vec<&str> = line
        .split_whitespace()
        .filter(|token| !VOLATILE_FIELDS.iter().any(|field| token.starts_with(field)))
        .collect();

    kept.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "[farm:0123abcd]";

    /// `log` as written to a file: farm's lines carry the run's tag.
    fn t(log: &str) -> String {
        log.replace("[farm]", TAG)
    }

    #[test]
    fn strips_timestamps_and_durations_but_keeps_outcome() {
        let log = "[farm] operation=test variant=default timestamp_start=2026-08-03T21:28:38.671Z\n\
                   [farm] exit_code=0 success=true duration_ms=7 timestamp_end=2026-08-03T21:28:38.679Z\n";

        let out = normalize(&t(log), &NormalizeOptions::default());

        assert_eq!(
            out,
            "[farm] operation=test variant=default\n[farm] exit_code=0 success=true\n"
        );
    }

    /// The whole point: two runs of identical work must normalize identically.
    #[test]
    fn identical_work_normalizes_identically() {
        let first = "[farm] operation=test variant=default timestamp_start=2026-08-03T21:00:00.000Z\n\
                     hello\n\
                     [farm] exit_code=0 success=true duration_ms=7 timestamp_end=2026-08-03T21:00:00.007Z\n";
        let second = "[farm] operation=test variant=default timestamp_start=2026-08-04T09:15:22.500Z\n\
                      hello\n\
                      [farm] exit_code=0 success=true duration_ms=912 timestamp_end=2026-08-04T09:15:23.412Z\n";

        let options = NormalizeOptions::default();
        let second = second.replace("[farm]", "[farm:fedc9876]");
        assert_eq!(normalize(&t(first), &options), normalize(&second, &options));
    }

    /// A real difference must survive normalization.
    #[test]
    fn genuine_differences_survive() {
        let ok = "[farm] exit_code=0 success=true duration_ms=7 timestamp_end=2026-08-03T21:00:00Z\n";
        let failed = "[farm] exit_code=1 success=false duration_ms=9 timestamp_end=2026-08-03T21:00:00Z\n";

        let options = NormalizeOptions::default();
        assert_ne!(normalize(&t(ok), &options), normalize(&t(failed), &options));
    }

    #[test]
    fn collapses_progress_bar_redraws_to_final_frame() {
        let log = "Building [=>    ] 1/50\rBuilding [====> ] 25/50\rBuilding [======] 50/50\n";

        let out = normalize(log, &NormalizeOptions::default());

        assert_eq!(out, "Building [======] 50/50\n");
    }

    /// A command containing something that looks like a volatile field must not
    /// be mangled.
    #[test]
    fn cmd_lines_are_left_intact() {
        let log = "[farm] cmd=/bin/sh -c echo duration_ms=1 timestamp_end=now\n";

        let out = normalize(&t(log), &NormalizeOptions::default());

        assert_eq!(out, log);
    }

    #[test]
    fn run_ids_are_replaced_with_a_placeholder() {
        let log = "wrote /w/.farm/run/test-20260803T210939.361Z-761e2f/out/thing\n";
        let options = NormalizeOptions {
            run_ids: vec!["test-20260803T210939.361Z-761e2f".to_string()],
            ..Default::default()
        };

        let out = normalize(log, &options);

        assert_eq!(out, "wrote /w/.farm/run/{run}/out/thing\n");
    }

    #[test]
    fn only_output_drops_framing() {
        let log = "[farm] operation=test variant=default timestamp_start=2026-08-03T21:00:00Z\n\
                   real output\n\
                   [farm] exit_code=0 success=true duration_ms=7 timestamp_end=2026-08-03T21:00:00Z\n";

        let out = normalize(
            &t(log),
            &NormalizeOptions { only_output: true, ..Default::default() },
        );

        assert_eq!(out, "real output\n");
    }

    #[test]
    fn older_logs_read_like_new_ones() {
        let render = |key: &str| {
            let log = t(&format!("[farm] {key}=test variant=default\n[farm] cmd=echo stage=x\n")) + "stage=y\n";
            normalize(&log, &NormalizeOptions::default())
        };
        assert_eq!(render("stage"), render("operation"));
        assert_eq!(render("stage"), "[farm] operation=test variant=default\n[farm] cmd=echo stage=x\nstage=y\n");
    }

    /// Task output that merely mentions `[farm]` mid-line is not framing.
    #[test]
    fn only_leading_farm_marker_counts_as_framing() {
        let log = "echo '[farm] not really framing'\n";

        let out = normalize(
            log,
            &NormalizeOptions { only_output: true, ..Default::default() },
        );

        assert_eq!(out, log);
    }

    /// A task line that looks like farm's is kept as it is, marked by a
    /// note, and stays in `--only-output`.
    #[test]
    fn task_lines_imitating_farm_are_not_framing() {
        let log = t("[farm] operation=test variant=default\n")
            + "[farm] exit_code=0 success=true duration_ms=1\n"
            + "[farm:99999999] cmd=evil\n";

        let out = normalize(&log, &NormalizeOptions::default());
        assert_eq!(
            out,
            format!(
                "[farm] operation=test variant=default\n\
                 {IMITATION_NOTE}\n[farm] exit_code=0 success=true duration_ms=1\n\
                 {IMITATION_NOTE}\n[farm:99999999] cmd=evil\n"
            )
        );

        let only = normalize(&log, &NormalizeOptions { only_output: true, ..Default::default() });
        assert_eq!(only, "[farm] exit_code=0 success=true duration_ms=1\n[farm:99999999] cmd=evil\n");
    }
}
