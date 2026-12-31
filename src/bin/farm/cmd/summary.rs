//! SPDX-License-Identifier: MIT OR Apache-2.0

//! The table of operations at the end of `farm run`.

use farm::duration;
use farm::effect::EffectResult;
use farm::engine::{ExecutionResult, StageResult};

/// Symbol (padded to two columns: ⚡ is a wide character, the others are
/// not) and word for what happened to an operation. `flags`: see
/// [`farm::stage::Stage::flags`].
fn status(result: &StageResult, flags: &str, cancelled: bool) -> (&'static str, &'static str) {
    match result.effect {
        Some(EffectResult::Refused) => return ("✗ ", "refused"),
        Some(EffectResult::SatisfiedByRecord | EffectResult::SatisfiedByProbe) => return ("⏭ ", "already done"),
        Some(EffectResult::Ran) | None => {}
    }
    match (result.success, result.cache_hit) {
        (false, _) if cancelled => ("⊘ ", "cancelled"),
        (false, _) => ("✗ ", "failed"),
        (true, false) => ("✓ ", "ran"),
        // A hit verified the outputs; without any, only the inputs count.
        (true, true) if flags == "io" => ("⚡", "cached"),
        (true, true) => ("⏭ ", "unchanged"),
    }
}

/// Every operation of the run in execution order, one aligned row each,
/// including those that never started. `flags` gives an operation's declared
/// flags (see [`farm::stage::Stage::flags`]).
pub(crate) fn table(run: &ExecutionResult, flags: impl Fn(&str) -> &'static str) -> Vec<String> {
    // An empty cell would look like a mistake.
    let shown = |label: &str| Some(flags(label)).filter(|f| !f.is_empty()).unwrap_or("--");
    let none = || "-".to_string();
    let started = run.executed_stages.iter().map(|r| {
        let (symbol, word) = status(r, flags(&r.stage_label), run.cancelled.is_some());
        let saved = match r.saved_ms {
            Some(ms) => duration::signed(ms),
            None if r.cache_hit => "?".to_string(),
            None => none(),
        };
        let key = r.cache_key.as_deref().unwrap_or("-");
        (symbol, r.stage_label.as_str(), word, duration::human(r.duration_ms), saved, key, shown(&r.stage_label))
    });
    let not_run = run.not_run.iter().map(|label| ("○ ", label.as_str(), "not run", none(), none(), "-", shown(label)));
    let rows: Vec<_> = started.chain(not_run).collect();
    if rows.is_empty() {
        return Vec::new();
    }
    let width = |title: &str, cells: &dyn Fn(usize) -> usize| (0..rows.len()).map(cells).fold(title.len(), usize::max);
    let name = width("OPERATION", &|i| rows[i].1.len());
    let word = width("STATUS", &|i| rows[i].2.len());
    let time = width("TIME", &|i| rows[i].3.len());
    let saved = width("SAVED", &|i| rows[i].4.len());

    let mut lines =
        vec![format!("      {:name$}  FLAGS  {:word$}  {:>time$}  {:>saved$}  KEY", "OPERATION", "STATUS", "TIME", "SAVED")];
    lines.extend(rows.iter().map(|(symbol, label, status, took, gain, key, flags)| {
        format!("   {symbol} {label:name$}  {flags:5}  {status:word$}  {took:>time$}  {gain:>saved$}  {key}")
    }));
    lines
}

/// What the run's cache hits saved in total, losses subtracted. `None`
/// without a hit whose saving is known.
pub(crate) fn total_saved(run: &ExecutionResult) -> Option<i64> {
    run.executed_stages.iter().filter_map(|r| r.saved_ms).reduce(|a, b| a + b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(label: &str, ms: u64, key: Option<&str>, saved_ms: Option<i64>, hit: bool, success: bool) -> StageResult {
        StageResult {
            stage_label: label.into(),
            variant: "default".into(),
            success,
            duration_ms: ms,
            task_results: vec![],
            cache_key: key.map(Into::into),
            cache_hit: hit,
            saved_ms,
            work_hash: String::new(),
            effect: None,
        }
    }

    fn run(executed_stages: Vec<StageResult>, not_run: &[&str]) -> ExecutionResult {
        ExecutionResult {
            success: not_run.is_empty(),
            cancelled: None,
            executed_stages,
            not_run: not_run.iter().map(|s| s.to_string()).collect(),
            total_duration_ms: 0,
        }
    }

    #[test]
    fn columns_line_up_and_cover_the_whole_run() {
        let results = vec![
            result("setup_env", 155, Some("f967cb88313f"), None, true, true),
            result("build_workspace", 44_247, Some("997eb37d9f82"), Some(192_000), true, true),
            result("lint", 125_000, None, None, false, true),
            result("test", 7, None, None, false, false),
        ];
        assert_eq!(
            table(&run(results, &["package"]), |label| match label {
                "setup_env" => "i-",
                "build_workspace" => "io",
                "package" => "ep",
                _ => "",
            }),
            [
                "      OPERATION        FLAGS  STATUS        TIME   SAVED  KEY",
                "   ⏭  setup_env        i-     unchanged   0.155s       ?  f967cb88313f",
                "   ⚡ build_workspace  io     cached     44.247s  3m 12s  997eb37d9f82",
                "   ✓  lint             --     ran         2m 05s       -  -",
                "   ✗  test             --     failed      0.007s       -  -",
                "   ○  package          ep     not run          -       -  -",
            ]
        );
    }

    #[test]
    fn a_loss_is_negative_and_an_unknown_saving_is_marked() {
        let results = vec![
            result("setup", 155, Some("f967cb88313f"), Some(-149), true, true),
            result("package", 20, Some("5fe234e240c1"), None, true, true),
            result("build", 10, Some("997eb37d9f82"), Some(100), true, true),
            result("test", 7, None, None, false, true),
        ];
        let run = run(results, &[]);
        let saved = |line: &String| line.split_whitespace().nth(5).unwrap().to_string();
        let lines = table(&run, |_| "i-");
        assert_eq!(lines[1..].iter().map(saved).collect::<Vec<_>>(), ["-0.149s", "?", "0.100s", "-"]);
        assert_eq!(total_saved(&run), Some(-49));
    }

    #[test]
    fn effects_say_what_happened() {
        let mut done = result("deploy", 3, None, None, false, true);
        done.effect = Some(EffectResult::SatisfiedByRecord);
        assert_eq!(status(&done, "", false).1, "already done");
        done.effect = Some(EffectResult::Ran);
        assert_eq!(status(&done, "", false).1, "ran");
        done.effect = Some(EffectResult::Refused);
        done.success = false;
        assert_eq!(status(&done, "", false).1, "refused");
    }

    #[test]
    fn the_operation_a_signal_stopped_is_cancelled() {
        let stopped = result("build", 3, None, None, false, false);
        assert_eq!(status(&stopped, "", true).1, "cancelled");
        let done = result("setup", 3, None, None, false, true);
        assert_eq!(status(&done, "", true).1, "ran");
    }

    #[test]
    fn nothing_ran_prints_nothing() {
        assert!(table(&run(vec![], &[]), |_| "").is_empty());
    }
}
