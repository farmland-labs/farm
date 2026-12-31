//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Effects inside [`Executor::execute_stage`] (farm ADR 0002): decide
//! before the tasks run, verify with the probe and write the record after.

use crate::cache::{compute_operation_key, KeyScope, OperationKey};
use crate::effect::{
    decide, run_probe, slot, Decision, EffectRecord, EffectResult, ProbeAnswer, RecordLookup, RecordStore, State,
    Unsatisfied,
};
use crate::env::CapturedEnv;
use crate::stage::Stage;
use crate::task::Context;
use crate::vendor::log::{info, info_icon, warn};

use super::{ExecutionContext, Executor};

/// An effect's key and the slot its record goes in.
pub(super) struct EffectKey {
    key: OperationKey,
    slot: String,
}

/// What [`Executor::effect_before`] decided.
pub(super) enum Before {
    /// Run the effect's tasks. `None` when its inputs match no files: it
    /// runs, but leaves no record.
    Run(Option<EffectKey>),
    /// Do not run it. A refusal carries the message that fails the run.
    Done(EffectResult, Option<String>),
}

impl Executor {
    /// Decide what happens to effect `stage` before its tasks run.
    pub(super) fn effect_before(
        &self,
        stage: &Stage,
        exec_ctx: &mut ExecutionContext,
        inputs: &[String],
        scope: &KeyScope<'_>,
        env: &CapturedEnv,
    ) -> Result<Before, String> {
        let label = stage.label.as_str();
        let requested = exec_ctx.request.operations().iter().any(|op| op == label);

        // `--no-effects` refuses before anything (not even the probe) runs.
        if let Decision::Refuse(msg) = decide(label, exec_ctx.effects, State::Unsatisfied(Unsatisfied::NoRecord)) {
            return Ok(refuse(msg));
        }
        // An unclear profile selection refuses effects (farm ADR 0003 §3).
        // The run checks this before it starts; this is the last line.
        if let crate::profile::Selection::Refused(why) = &exec_ctx.profile.selection {
            return Ok(refuse(format!("effect '{label}' refused: {why}")));
        }

        let key = self.effect_key(stage, exec_ctx, inputs, scope)?;
        let state = if let Some(probe) = &stage.probe {
            match self.probe(stage, probe.as_ref().as_ref(), exec_ctx, key.as_ref(), env)? {
                ProbeAnswer::Satisfied => State::Satisfied(EffectResult::SatisfiedByProbe),
                ProbeAnswer::NotSatisfied => State::Unsatisfied(Unsatisfied::ProbeSaysNo),
            }
        } else if exec_ctx.no_cache {
            State::Unsatisfied(Unsatisfied::RecordsIgnored)
        } else {
            match &key {
                None => State::Unsatisfied(Unsatisfied::NoKey),
                Some(k) => match records(exec_ctx)?.lookup(label, &k.key.key, &k.slot) {
                    RecordLookup::Matches => State::Satisfied(EffectResult::SatisfiedByRecord),
                    RecordLookup::Stale => State::Unsatisfied(Unsatisfied::InputsChanged),
                    RecordLookup::Missing => State::Unsatisfied(Unsatisfied::NoRecord),
                },
            }
        };

        Ok(match decide(label, exec_ctx.effects, state) {
            Decision::Skip(by) => {
                let how = if by == EffectResult::SatisfiedByProbe { "probe" } else { "record" };
                crate::outln!("⏭️  Effect: already done, skipping: effect={} by={}", label, how);
                if by == EffectResult::SatisfiedByRecord {
                    // Like a cache hit; the record cannot see a rollback
                    // done outside farm.
                    if requested {
                        crate::outln!("   Pass --no-cache to run it anyway.");
                    }
                    if stage.inputs.is_empty() {
                        crate::errln!("⚠️  {}", crate::plan::no_input_hint(label));
                    }
                }
                info_icon!("⏭", operation = %label, by = how, "Effect already done");
                Before::Done(by, None)
            }
            Decision::Run(why) => {
                if !requested {
                    crate::outln!("▶️  Effect: running: effect={} reason=\"{}\"", label, why.reason());
                }
                info!(operation = %label, reason = why.reason(), "Running effect");
                // farm cannot synchronize separate runs; point it out where
                // runs happen in parallel (pipelines, CI). `farm plan`
                // always shows it.
                if !exec_ctx.interactive {
                    if let Some(hint) = exec_ctx.shared_effects.get(label) {
                        crate::errln!("⚠️  {}", hint);
                        info!(operation = %label, "Effect shared by several goals");
                    }
                }
                // From here until the record is written, the effect's state
                // is unknown: a failed or cancelled run must not leave the
                // previous record behind.
                if let Some(k) = &key {
                    records(exec_ctx)?.remove(&k.slot)?;
                }
                Before::Run(key)
            }
            Decision::Refuse(msg) => refuse(msg),
        })
    }

    /// After the effect's tasks succeeded: verify with the probe and write
    /// the record. `false` when the probe says the effect did not take.
    pub(super) fn effect_after(
        &self,
        stage: &Stage,
        exec_ctx: &mut ExecutionContext,
        key: Option<EffectKey>,
        scope: &KeyScope<'_>,
        env: &CapturedEnv,
    ) -> Result<bool, String> {
        if let Some(probe) = &stage.probe {
            if self.probe(stage, probe.as_ref().as_ref(), exec_ctx, key.as_ref(), env)? == ProbeAnswer::NotSatisfied {
                let msg = format!(
                    "effect '{}' ran, but its probe reports the system is not in the expected state",
                    stage.label
                );
                crate::errln!("❌  {}", msg);
                info!(operation = %stage.label, "{}", msg);
                return Ok(false);
            }
        }
        let Some(key) = key else {
            return Ok(true);
        };
        let record = EffectRecord {
            label: stage.label.clone(),
            key: key.key.key.clone(),
            slot: key.slot,
            variant: scope.variant.to_string(),
            target: scope.target.to_string(),
            build_id: exec_ctx.build_id.clone(),
            finished_at: chrono::Utc::now().to_rfc3339(),
            farm_version: crate::VERSION.to_string(),
        };
        // The effect already happened: a lost record only means it counts
        // as not done next time.
        match records(exec_ctx).and_then(|store| store.insert(record)) {
            Ok(()) => info!(operation = %stage.label, key = %key.key.short(), "Effect record written"),
            Err(e) => warn!(operation = %stage.label, error = %e, "Failed to write effect record"),
        }
        Ok(true)
    }

    /// The effect's key: like an operation's cache key, over its inputs,
    /// definition (including the probe), declared env, profile and scope.
    fn effect_key(
        &self,
        stage: &Stage,
        exec_ctx: &ExecutionContext,
        inputs: &[String],
        scope: &KeyScope<'_>,
    ) -> Result<Option<EffectKey>, String> {
        let command = crate::cache::operation_fingerprint(stage, &exec_ctx.globals);
        let mut env = self.merge_cache_env(&exec_ctx.cache_config, &stage.declared_env);
        // The profile's `env:` and name are part of where the effect lands
        // (key and slot); its secrets never are (farm ADR 0003 §5).
        env.extend(exec_ctx.profile.key_env());
        let key = compute_operation_key(&exec_ctx.workspace, inputs, &command, &env, &stage.label, scope)
            .map_err(|e| format!("Effect '{}': failed to compute its key: {}", stage.label, e))?;
        Ok(key.map(|key| EffectKey { slot: slot(&stage.label, &key, scope), key }))
    }

    /// Run the probe, logged like a task, with `FARM_EFFECT` and
    /// `FARM_EFFECT_KEY` set.
    fn probe(
        &self,
        stage: &Stage,
        probe: &dyn crate::task::Callable,
        exec_ctx: &mut ExecutionContext,
        key: Option<&EffectKey>,
        env: &CapturedEnv,
    ) -> Result<ProbeAnswer, String> {
        let mut env = env.clone();
        env.map.insert("FARM_EFFECT".into(), stage.label.clone().into());
        if let Some(k) = key {
            env.map.insert("FARM_EFFECT_KEY".into(), k.key.key.clone().into());
        }
        crate::outln!("🔎  Effect: probing: effect={}", stage.label);
        exec_ctx.logger.write_task_header(&format!("[probe] {}", probe.label()))?;
        exec_ctx.logger.begin_output()?;
        let ctx = Context {
            env: &env,
            silent: exec_ctx.silent,
            split_streams: exec_ctx.split_streams,
            // A probe answers with its exit code; it never prompts.
            opt_interactive: false,
            log: Some(exec_ctx.logger.stream()),
        };
        let answer = run_probe(&stage.label, probe, &ctx)?;
        info!(operation = %stage.label, satisfied = answer == ProbeAnswer::Satisfied, "Probe finished");
        Ok(answer)
    }
}

/// The records of this workspace, opened on first use.
fn records(exec_ctx: &mut ExecutionContext) -> Result<&mut RecordStore, String> {
    if exec_ctx.records.is_none() {
        exec_ctx.records = Some(RecordStore::open(&exec_ctx.farm_dir)?);
    }
    Ok(exec_ctx.records.as_mut().expect("opened above"))
}

fn refuse(msg: String) -> Before {
    crate::errln!("❌ {}", msg);
    info!("{}", msg);
    Before::Done(EffectResult::Refused, Some(msg))
}
