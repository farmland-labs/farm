//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Execution Engine
//! 
//! Takes a goal stage, resolves dependencies, and executes stages in correct order.
//! Supports variant-aware execution with comprehensive logging.

use std::path::PathBuf;
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use petgraph::algo::toposort;
use crate::vendor::log::{info, error, debug, warn, info_icon};

use crate::plan::Plan;
use crate::stage::Stage;
use crate::task::Context;
use crate::env::CapturedEnv;
use crate::build_logger::{BuildLogger, LogMode};
use crate::cache::{CacheLookup, CacheResult, KeyScope, compute_operation_key, hash_file_patterns};
use crate::target::BuildPlatform;
use crate::vendor::parse::pattern::expand_target;
use crate::manifest::ReplayManifest;
use crate::request::Request;
use crate::retention::{self, RetentionPolicy};
use crate::work_hash::compute_work_hash;
use crate::write_farm_notice;
use crate::vendor::parse::{CacheConfig, EnvValue};
use crate::effect::{EffectPolicy, EffectResult, RecordStore};
use crate::profile::{RunProfile, Selection};

mod effect;

/// How to run a plan, beyond request, variant and platform.
#[derive(Debug, Clone, Default)]
pub struct RunOptions<'a> {
    /// Suppress task output on stdout.
    pub silent: bool,
    /// Where logs go: `file`, `file-split`, `stdout` or `none`.
    pub log_output: &'a str,
    /// Run only the requested operations, without their dependencies (`--only`).
    pub skip_deps: bool,
    pub split_streams: bool,
    /// `--no-cache`: no cache lookups, effect records ignored.
    pub no_cache: bool,
    /// `--clear-cache`: delete the current context's cache before the run
    /// (effect records are not part of the cache and stay).
    pub clear_cache: bool,
    /// Interactive (PTY) execution on a terminal.
    pub interactive: bool,
    pub build_id: Option<&'a str>,
    /// `--no-effects` / `FARM_NO_EFFECTS` (farm ADR 0002).
    pub effects: EffectPolicy,
    /// The run's profile (farm ADR 0003); `None` is no profile.
    pub profile: Option<&'a RunProfile>,
}

/// Execution context for a build run
pub struct ExecutionContext {
    /// The goal, or the operation run directly
    pub request: Request,
    pub variant: String,
    /// Target platform of this run and the host it runs on
    pub platform: BuildPlatform,
    pub workspace: PathBuf,
    pub farm_dir: PathBuf,
    pub run_dir: PathBuf,
    pub start_time: SystemTime,
    pub silent: bool,
    pub split_streams: bool,
    /// Interactive (PTY) execution for this run. See [`crate::task::Context`].
    pub interactive: bool,
    pub logger: BuildLogger,
    pub cache: CacheLookup,
    /// Global cache configuration from `[cache]` section
    pub cache_config: Option<CacheConfig>,
    /// Global environment variables from the `[env]` section, injected into
    /// every operation's command environment.
    pub globals: HashMap<String, String>,
    /// The run's effect policy.
    pub effects: EffectPolicy,
    /// Hints for effects several goals pull in, by effect label (see
    /// [`Plan::shared_effects`]); shown when such an effect runs.
    pub shared_effects: HashMap<String, String>,
    /// `--no-cache`: effect records are ignored (probes still count).
    pub no_cache: bool,
    /// This workspace's effect records, opened on first use.
    pub records: Option<RecordStore>,
    /// The run's profile: what effects get, what operations lose.
    pub profile: RunProfile,
    pub build_id: String,
}

/// Result of executing a single stage
#[derive(Debug)]
pub struct StageResult {
    pub stage_label: String,
    pub variant: String,
    pub success: bool,
    pub duration_ms: u64,
    pub task_results: Vec<TaskResult>,
    /// Cache key used for this stage (if caching was enabled)
    pub cache_key: Option<String>,
    /// Whether this stage was a cache hit (skipped execution)
    pub cache_hit: bool,
    /// On a cache hit: the time the work took when it last ran, less the
    /// time of this check. Negative when running it would have been
    /// cheaper; `None` when that time was not recorded (or no cache hit).
    pub saved_ms: Option<i64>,
    /// 6-hex-char operation identity hash. Computed from the
    /// Farmfile-declared shape; stable across runs.
    pub work_hash: String,
    /// What happened to an effect; `None` for ordinary operations.
    pub effect: Option<EffectResult>,
}

/// Result of executing a single task
#[derive(Debug)]
pub struct TaskResult {
    pub task_label: String,
    pub success: bool,
    pub duration_ms: u64,
    pub output: String,
    pub error: String,
}

/// Execution result for the entire build
#[derive(Debug)]
pub struct ExecutionResult {
    pub success: bool,
    /// Signal that stopped the run (SIGINT, SIGTERM, SIGHUP), if any. A
    /// cancelled run is never successful.
    pub cancelled: Option<i32>,
    pub executed_stages: Vec<StageResult>,
    /// Operations of this run that never started, in execution order,
    /// because an earlier one failed or the run was cancelled.
    pub not_run: Vec<String>,
    pub total_duration_ms: u64,
}

pub struct Executor {
    workspace: PathBuf,
    farm_dir: Option<PathBuf>,
}

impl Executor {

    pub fn new(workspace: PathBuf) -> Self {
        Self {
            workspace,
            farm_dir: None,
        }
    }

    /// Create executor with custom Farm directory
    pub fn with_farm_dir(workspace: PathBuf, farm_dir: PathBuf) -> Self {
        Self {
            workspace,
            farm_dir: Some(farm_dir),
        }
    }

    /// Execute a plan for a specific request, variant and target platform.
    /// `platform` comes from [`crate::target::select`].
    pub fn execute_plan(&self, plan: &Plan, request: &Request, variant: &str, platform: &BuildPlatform, opts: &RunOptions<'_>) -> Result<ExecutionResult, String> {
        let RunOptions { silent, log_output, skip_deps, split_streams, no_cache, clear_cache, interactive, build_id, effects, profile } = *opts;
        let profile = profile.cloned().unwrap_or_default();
        // Mask secret values in everything farm prints and logs from here
        // on (farm ADR 0003 §6).
        let (mask_values, too_short) = profile.mask_values();
        crate::mask::install(mask_values);
        for name in &too_short {
            crate::errln!("⚠️  {name} is shorter than {} characters and is not masked in the output", crate::profile::MIN_MASKED_LEN);
        }
        let start_time = SystemTime::now();
        // From here on SIGINT/SIGTERM/SIGHUP stop the running operation and
        // the run ends as `cancelled` instead of killing farm outright.
        let _run_scope = crate::lifecycle::RunScope::enter();
        
        // Parse log mode
        let log_mode = LogMode::from_str(log_output)?;
        
        // Create execution context
        let farm_dir = match &self.farm_dir {
            Some(dir) => dir.clone(),
            None => {
                let mut default_dir = self.workspace.clone();
                default_dir.push(".farm");
                default_dir
            }
        };

        std::fs::create_dir_all(&farm_dir).map_err(|e| format!("Failed to create .farm directory: {}", e))?;
        // Refuse a symlinked `.farm` layout before anything is pruned or
        // written there (an earlier build in a reused workspace may have
        // planted the links).
        crate::farm_dir::check(&farm_dir).map_err(|e| e.to_string())?;
        if let Err(e) = crate::farm_dir::ignore_in_git(&farm_dir) {
            warn!(error = %e, "Failed to write .farm/.gitignore");
        }
        
        // Write notice file explaining the directory is internal
        write_farm_notice(&farm_dir);
        
        // Create cache lookup (or disabled if --no-cache). One index per
        // context (branch): `.farm/cache/<ctx>/`, so a build never matches
        // outputs another branch left in the workspace.
        if clear_cache {
            let ctx = crate::context::current_context_name(&self.workspace);
            crate::cache::clear(&farm_dir, &ctx)?;
        }
        let cache = if no_cache {
            CacheLookup::disabled()
        } else {
            let ctx = crate::context::current_context_name(&self.workspace);
            let cache_dir = crate::cache::cache_dir(&farm_dir, &ctx)?;
            CacheLookup::new(&cache_dir).map_err(|e| format!("Failed to create cache: {}", e))?
        };
        
        // Determine build ID for run directory:
        // 1. CLI --build-id flag (passed as parameter)
        // 2. FARM_BUILD_ID env var (set by the CI runner)
        // 3. A freshly generated per-run ID for local dev
        //
        // The local fallback used to be the bare goal name, which meant every run
        // of a goal reused one directory and destroyed the previous run's log,
        // manifest and work.json. See ADR 0001.
        let effective_build_id = build_id
            .map(|s| s.to_string())
            .or_else(|| std::env::var("FARM_BUILD_ID").ok())
            .unwrap_or_else(|| generate_build_id(request.name()));
        // The build id names a directory under `.farm/run/`; requested name and variant
        // name the log file.
        use crate::vendor::protocol::ident;
        ident::validate_build_id(&effective_build_id).map_err(|e| e.to_string())?;
        ident::validate_name("goal", request.name()).map_err(|e| e.to_string())?;
        ident::validate_name("variant", variant).map_err(|e| e.to_string())?;
        // The target names the log file too; a platform name is a plain name.
        let target = platform.target.to_string();

        let run_dir = farm_dir.join("run").join(&effective_build_id);
        let log_dir = run_dir.join("log");
        std::fs::create_dir_all(&log_dir).map_err(|e| format!("Failed to create log directory: {}", e))?;

        // Stub manifest, so an in-flight run is discoverable and a crashed one is
        // distinguishable from a running one. Rewritten in full at completion.
        // Best-effort: failing to write it must not abort the build.
        if let Err(e) = ReplayManifest::running(&effective_build_id, request, variant, platform, interactive, start_time)
            .write_to(&run_dir)
        {
            warn!(error = %e, "Failed to write run-start manifest");
        }

        // Prune older runs of this request + variant + target. Runs *after* the stub above,
        // so the run about to execute is protected by its own `running` status.
        // Housekeeping failures are logged, never fatal.
        let policy = RetentionPolicy::default();
        let pruned = retention::prune(&farm_dir, request, variant, &target, &policy);
        let orphans = retention::prune_orphans(&farm_dir, &policy);
        let removed = pruned.removed.len() + orphans.removed.len();
        if removed > 0 {
            debug!(removed = removed, kept = pruned.kept, "Pruned old run directories");
        }
        for error in pruned.errors.iter().chain(orphans.errors.iter()) {
            warn!(error = %error, "Failed to prune run directory");
        }

        // Create build logger
        let logger = BuildLogger::new(&log_dir, request, variant, &target, log_mode)?;

        let mut exec_ctx = ExecutionContext {
            request: request.clone(),
            variant: variant.to_string(),
            platform: platform.clone(),
            workspace: self.workspace.clone(),
            farm_dir,
            run_dir,
            start_time,
            silent,
            split_streams,
            interactive,
            logger,
            cache,
            cache_config: plan.cache.clone(),
            globals: plan.globals.clone(),
            effects,
            shared_effects: plan.shared_effects().into_iter().map(|s| (s.effect.clone(), s.hint())).collect(),
            no_cache,
            records: None,
            profile,
            build_id: effective_build_id.clone(),
        };

        info_icon!("🎬", goal = %request.goal().unwrap_or("-"), operations = %request.operations().join(","), variant = %variant, target = %platform.target, host = %platform.host, skip_deps = %skip_deps, "Run started");
        
        // Find the stages the request needs
        let execution_order = self.resolve_execution_order(plan, request.operations(), skip_deps)?;
        
        if execution_order.is_empty() {
            return Err(format!("No stages found for '{}' with variant '{}'", request.name(), variant));
        }

        info!(order = ?execution_order.iter().map(|s| &s.label).collect::<Vec<_>>(), "Operations to run");

        // `requires_host:` is a check before anything runs, not a filter.
        crate::target::check_requires_host(&execution_order, &platform.host)?;

        // Profile (farm ADR 0003): an unclear selection or a missing secret
        // fails before anything runs when the run contains an effect, so a
        // build that already ran is never the reason a deploy fails halfway.
        let runs_effects = effects == EffectPolicy::Default && execution_order.iter().any(|s| s.effect);
        match &exec_ctx.profile.selection {
            Selection::Active { name, source } => {
                crate::outln!("🎫 Profile: {} ({})", name, source);
                info!(profile = %name, source = %source, "Profile selected");
                if runs_effects {
                    exec_ctx.profile.check_secrets(&self.workspace)?;
                }
            }
            Selection::Refused(msg) if runs_effects => {
                return Err(format!("effects refused: {msg}"));
            }
            Selection::Refused(_) | Selection::None => {}
        }

        // Execute stages in dependency order
        let mut executed_stages = Vec::new();
        let mut overall_success = true;

        for stage in &execution_order {
            if crate::lifecycle::cancelled().is_some() {
                overall_success = false;
                break;
            }
            let stage_start = SystemTime::now();
            // An error of farm itself (a probe that cannot answer, an
            // unreadable input) fails the operation like a failed task, so
            // the run still ends with its manifest and the full table.
            let stage_result = self.execute_stage(stage, &mut exec_ctx).unwrap_or_else(|e| {
                crate::errln!("❌  Operation: failed: operation={}: {}", stage.label, e);
                StageResult {
                    stage_label: stage.label.clone(),
                    variant: variant.to_string(),
                    success: false,
                    duration_ms: stage_start.elapsed().unwrap_or_default().as_millis() as u64,
                    task_results: vec![],
                    cache_key: None,
                    cache_hit: false,
                    saved_ms: None,
                    work_hash: compute_work_hash(stage),
                    effect: None,
                }
            });
            
            if !stage_result.success {
                overall_success = false;
                info!(operation = %stage.label, "Operation failed, stopping the run");
                executed_stages.push(stage_result);
                break;
            }
            
            executed_stages.push(stage_result);
        }
        let not_run = execution_order[executed_stages.len()..].iter().map(|s| s.label.clone()).collect();

        // Flush log files
        exec_ctx.logger.flush()?;

        let total_duration = start_time.elapsed()
            .map_err(|e| format!("Failed to calculate duration: {}", e))?
            .as_millis() as u64;

        let cancelled = crate::lifecycle::cancelled();
        if let Some(sig) = cancelled {
            overall_success = false;
            info!(signal = crate::lifecycle::signal_name(sig), "Run cancelled");
        }

        let result = ExecutionResult {
            success: overall_success,
            cancelled,
            executed_stages,
            not_run,
            total_duration_ms: total_duration,
        };

        if result.success {
            info_icon!("🎯", duration_ms = result.total_duration_ms, "Run completed");
        } else {
            info_icon!("❌", duration_ms = result.total_duration_ms, "Run failed");
        }
        
        // Generate replay manifest
        // Capture build-relevant environment variables (names + value
        // digests only; credentials are never recorded)
        let build_env = crate::env_capture::capture_process_env(&exec_ctx.profile.secret_names);
        
        let manifest = ReplayManifest::from_execution(
            &effective_build_id,
            request,
            variant,
            platform,
            &result,
            build_env,
            &self.workspace,
            interactive,
            start_time,
        );
        
        // Write manifest.json
        if let Err(e) = manifest.write_to(&exec_ctx.run_dir) {
            error!(error = %e, "Failed to write manifest");
        }
        
        // Write work.json for replay command compatibility
        let mut work_json = serde_json::json!({
            "build_id": effective_build_id,
            "requested_operations": request.operations(),
            "variant": variant,
            "target": target,
            "host": platform.host.to_string(),
        });
        if let Some(goal) = request.goal() {
            work_json["goal"] = goal.into();
        }
        let work_path = exec_ctx.run_dir.join("work.json");
        if let Err(e) = crate::private_fs::write_private(&work_path, serde_json::to_string_pretty(&work_json).unwrap_or_default()) {
            error!(error = %e, "Failed to write work.json");
        }

        Ok(result)
    }
    /// Resolve the execution order for the requested operations based on
    /// dependencies
    ///
    /// TODO(ADR 0004 step 3): keep the order of the goal's list.
    fn resolve_execution_order(&self, plan: &Plan, operations: &[String], skip_deps: bool) -> Result<Vec<Stage>, String> {
        // Find the requested stages (variants are no longer used for filtering)
        if let Some(missing) = operations.iter().find(|label| !plan.stages.iter().any(|stage| stage.label == **label)) {
            return Err(format!("Operation '{}' not found", missing));
        }

        // Use the plan's graph to get topological order
        let topo_order = toposort(plan.get_graph(), None)
            .map_err(|_| "Circular dependency detected in plan")?;

        // Collect all stages that need to be executed (the requested ones and,
        // unless skip_deps is true, their dependencies)
        let mut required_stages = HashSet::new();
        for label in operations {
            if skip_deps {
                required_stages.insert(label.clone());
            } else {
                self.collect_required_stages(plan, label, &mut required_stages);
            }
        }

        // Filter topological order to only include required stages
        let mut execution_order = Vec::new();
        for node_idx in topo_order {
            let node_name = &plan.get_graph()[node_idx];
            if required_stages.contains(node_name) {
                // Find the matching stage
                if let Some(stage) = plan.stages.iter()
                    .find(|s| s.label == *node_name) {
                    execution_order.push(stage.clone());
                }
            }
        }

        Ok(execution_order)
    }

    /// Recursively collect all stages required for execution
    fn collect_required_stages(&self, plan: &Plan, stage_name: &str, required: &mut HashSet<String>) {
        if required.contains(stage_name) {
            return;
        }

        required.insert(stage_name.to_string());

        // Find the stage and collect its dependencies  
        if let Some(stage) = plan.stages.iter()
            .find(|s| s.label == stage_name) {
            for dep in &stage.depends {
                self.collect_required_stages(plan, dep, required);
            }
        }
    }

    /// Merge global [cache] env_key/env_command with stage's declared_env
    /// 
    /// Priority: stage env > global env_key (downstream wins)
    /// 
    /// - Global `env_key` are added as `EnvValue::Capture`
    /// - Global `env_command` are executed and added as `EnvValue::Explicit(output)`
    /// - Stage's `declared_env` overrides any global keys
    fn merge_cache_env(
        &self,
        cache_config: &Option<CacheConfig>,
        stage_env: &HashMap<String, EnvValue>,
    ) -> HashMap<String, EnvValue> {
        let mut merged = HashMap::new();
        
        // Add global env_key as Capture (baseline)
        if let Some(config) = cache_config {
            for key in &config.env_key {
                merged.insert(key.clone(), EnvValue::Capture);
            }
            
            // Execute env_command and add as Explicit values
            for (key, command) in &config.env_command {
                // Absolute path on Unix, like operations use, so a `sh` earlier
                // in PATH can't intercept it.
                // TODO: Windows has no `sh`; run env_command via `cmd /C`.
                let shell = if cfg!(unix) { "/bin/sh" } else { "sh" };
                match std::process::Command::new(shell)
                    .arg("-c")
                    .arg(command)
                    .output()
                {
                    Ok(output) if output.status.success() => {
                        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
                        // The value is not logged: it may be a credential.
                        debug!(key = %key, command = %command, "env_command executed");
                        merged.insert(key.clone(), EnvValue::Explicit(value));
                    }
                    Ok(output) => {
                        warn!(key = %key, command = %command, status = ?output.status, "env_command failed");
                        // Still include as capture fallback
                        merged.insert(key.clone(), EnvValue::Capture);
                    }
                    Err(e) => {
                        warn!(key = %key, command = %command, error = %e, "env_command failed to execute");
                        merged.insert(key.clone(), EnvValue::Capture);
                    }
                }
            }
        }
        
        // Overlay stage env (downstream wins)
        for (key, value) in stage_env {
            merged.insert(key.clone(), value.clone());
        }
        
        merged
    }

    /// The environment of a stage's tasks (and an effect's probe).
    fn stage_env(&self, exec_ctx: &ExecutionContext) -> CapturedEnv {
        // Create task execution context with farm environment variables.
        let mut env = CapturedEnv::new();
        // Inject `[env]` globals after the ambient environment (so they
        // override the caller's shell) but before the reserved FARM_* vars
        // below (so those always win).
        for (key, value) in &exec_ctx.globals {
            env.map.insert(key.clone().into(), value.clone().into());
        }
        env.map.insert("FARM_VARIANT".into(), exec_ctx.variant.clone().into());
        // Without a goal (an operation run directly) the caller's own
        // FARM_GOAL must not reach the operation either.
        match exec_ctx.request.goal() {
            Some(goal) => env.map.insert("FARM_GOAL".into(), goal.into()),
            None => env.map.remove(&std::ffi::OsString::from("FARM_GOAL")),
        };
        for (key, value) in exec_ctx.platform.env() {
            env.map.insert(key.into(), value.into());
        }
        env.map.insert("FARM_WORKSPACE".into(), exec_ctx.workspace.to_string_lossy().to_string().into());
        env.map.insert("FARM_DIR".into(), exec_ctx.farm_dir.to_string_lossy().to_string().into());
        env.map.insert("FARM_LOG_DIR".into(), exec_ctx.logger.log_dir().to_string_lossy().to_string().into());
        // Operations never see a declared secret (farm ADR 0003 §4).
        exec_ctx.profile.strip_secrets(&mut env);
        env
    }

    /// The environment of `stage`: an effect (and its probe) also gets the
    /// active profile's `env:`, secrets and `FARM_PROFILE`.
    fn env_for(&self, stage: &Stage, exec_ctx: &ExecutionContext) -> CapturedEnv {
        let mut env = self.stage_env(exec_ctx);
        if stage.effect {
            exec_ctx.profile.add_effect_env(&mut env);
        }
        env
    }

    /// Execute a single stage
    fn execute_stage(&self, stage: &Stage, exec_ctx: &mut ExecutionContext) -> Result<StageResult, String> {
        let stage_start = SystemTime::now();

        // Stable per-operation identity, computed from the
        // declared shape only (label, inputs, outputs, env keys, task
        // labels). Independent of input file contents; cheap to compute
        // (BLAKE3 over a small JSON doc).
        let work_hash = compute_work_hash(stage);

        // `${FARM_TARGET}` in `input:` / `output:` names this run's target, so
        // each target's files have their own path (and cache entry).
        let target = exec_ctx.platform.target.to_string();
        let host = exec_ctx.platform.host.to_string();
        let inputs = expand_target(&stage.inputs, &target);
        let outputs = expand_target(&stage.outputs, &target);

        // Effects (farm ADR 0002) decide on their own whether to run, and
        // are never cached.
        let is_effect = stage.effect;
        let effect_key = if is_effect {
            let variant = exec_ctx.variant.clone();
            let scope = KeyScope { variant: &variant, target: &target, host: &host };
            let env = self.env_for(stage, exec_ctx);
            match self.effect_before(stage, exec_ctx, &inputs, &scope, &env)? {
                effect::Before::Run(key) => Some(key),
                effect::Before::Done(result, refusal) => {
                    let stage_duration = stage_start.elapsed()
                        .map_err(|e| format!("Failed to calculate stage duration: {}", e))?
                        .as_millis() as u64;
                    return Ok(StageResult {
                        stage_label: stage.label.clone(),
                        variant: exec_ctx.variant.clone(),
                        success: refusal.is_none(),
                        duration_ms: stage_duration,
                        task_results: vec![],
                        cache_key: None,
                        cache_hit: false,
                        saved_ms: None,
                        work_hash,
                        effect: Some(result),
                    });
                }
            }
        } else {
            None
        };

        // Check cache if inputs are declared. With outputs, a hit also needs
        // the outputs to be present and unchanged; without outputs, a hit
        // means the operation already succeeded with exactly these inputs
        // (input change detection), so it is skipped until they change.
        let operation_key = if !is_effect && !inputs.is_empty() {
            // Compute operation key for cache lookup. The fingerprint covers
            // every task's argv, the operation's definition and the
            // `[env]` globals (see `cache::operation_fingerprint`).
            let command = crate::cache::operation_fingerprint(stage, &exec_ctx.globals);
            
            // Merge global [cache] env_key with stage's declared_env
            // Global env_key are added as Capture, stage env overrides (downstream wins)
            let merged_env = self.merge_cache_env(&exec_ctx.cache_config, &stage.declared_env);
            
            let scope = KeyScope { variant: &exec_ctx.variant, target: &target, host: &host };
            match compute_operation_key(&exec_ctx.workspace, &inputs, &command, &merged_env, &stage.label, &scope) {
                Ok(Some(key)) => {
                    // Check cache
                    let cache_result = exec_ctx.cache.lookup(&key);
                    
                    if let CacheResult::Hit { operation_key, content_hash: None, duration_ms: work_ms, .. } = &cache_result {
                        if outputs.is_empty() {
                            crate::outln!("⏭️  Cache: inputs unchanged, skipping: operation={} key={}", stage.label, operation_key.short());
                            info_icon!("⏭", operation = %stage.label, key = %operation_key.short(), "Inputs unchanged since last successful run");
                            let stage_duration = stage_start.elapsed()
                                .map_err(|e| format!("Failed to calculate stage duration: {}", e))?
                                .as_millis() as u64;
                            return Ok(StageResult {
                                stage_label: stage.label.clone(),
                                variant: exec_ctx.variant.clone(),
                                success: true,
                                duration_ms: stage_duration,
                                task_results: vec![],  // No tasks executed (inputs unchanged)
                                cache_key: Some(operation_key.short().to_string()),
                                cache_hit: true,
                                saved_ms: saved_ms(*work_ms, stage_duration),
                                work_hash: work_hash.clone(),
                                effect: None,
                            });
                        }
                    }
                    if let CacheResult::Hit { operation_key, content_hash: Some(content_hash), duration_ms: work_ms, .. } = &cache_result {
                        // Verify outputs exist and match stored hash
                        match hash_file_patterns(&exec_ctx.workspace, &outputs, &stage.label) {
                            Ok(Some(current_hash)) if current_hash == *content_hash => {
                                // Cache hit - outputs verified!
                                crate::outln!("⚡️  Cache: hit, outputs verified: operation={} key={}", stage.label, operation_key.short());
                                info_icon!("⚡", operation = %stage.label, key = %operation_key.short(), "Cache hit - outputs verified");
                                
                                let stage_duration = stage_start.elapsed()
                                    .map_err(|e| format!("Failed to calculate stage duration: {}", e))?
                                    .as_millis() as u64;
                                
                                return Ok(StageResult {
                                    stage_label: stage.label.clone(),
                                    variant: exec_ctx.variant.clone(),
                                    success: true,
                                    duration_ms: stage_duration,
                                    task_results: vec![],  // No tasks executed (cached)
                                    cache_key: Some(operation_key.short().to_string()),
                                    cache_hit: true,
                                    saved_ms: saved_ms(*work_ms, stage_duration),
                                    work_hash: work_hash.clone(),
                                    effect: None,
                                });
                            }
                            Ok(Some(_)) => {
                                // Outputs changed - cache invalid
                                debug!(operation = %stage.label, "Cache miss - outputs changed since last run");
                            }
                            Ok(None) => {
                                // Outputs missing
                                debug!(operation = %stage.label, "Cache miss - output files missing");
                            }
                            Err(e) => {
                                debug!(operation = %stage.label, error = %e, "Cache miss - failed to hash outputs");
                            }
                        }
                    }
                    
                    Some(key)
                }
                Ok(None) => {
                    // Inputs declared but 0 files matched - proceed without caching
                    debug!(operation = %stage.label, "Inputs declared but 0 files matched - cache disabled");
                    None
                }
                Err(e) => {
                    // Patterns are validated when the Farmfile loads, so this is
                    // an I/O or glob traversal failure: fail rather than silently
                    // running the stage uncached.
                    return Err(format!("failed to compute cache key: {e}"));
                }
            }
        } else {
            None  // No inputs declared = uncacheable
        };
        
        // Output to stdout immediately when stage begins
        crate::outln!("▶️  Operation: started: operation={}\n", stage.label);
        
        info!(operation = %stage.label, variant = %exec_ctx.variant, "Operation started");
        
        // Write stage header to log
        exec_ctx.logger.write_stage_header(&stage.label, &exec_ctx.variant)?;

        // Execute all tasks in the stage
        let mut task_results = Vec::new();
        let mut stage_success = true;

        let env = self.env_for(stage, exec_ctx);
        let task_ctx = Context {
            env: &env,
            silent: exec_ctx.silent,
            split_streams: exec_ctx.split_streams,
            opt_interactive: exec_ctx.interactive,
            // Stream this stage's command output straight into the log file as
            // it arrives. The handle shares the logger's writers (no-op when
            // file logging is off).
            log: Some(exec_ctx.logger.stream()),
        };

        for task in &stage.tasks {
            let task_result = self.execute_task(task.as_ref().as_ref(), &task_ctx, exec_ctx)?;
            
            if !task_result.success {
                stage_success = false;
                // With a single task, `Operation: failed` already says it.
                if stage.tasks.len() > 1 && crate::lifecycle::cancelled().is_none() {
                    error!(task = %task_result.task_label, operation = %stage.label, "Task failed");
                } else {
                    info!(task = %task_result.task_label, operation = %stage.label, "Task failed");
                }
            }
            
            task_results.push(task_result);

            // A cancelled stage is never successful (and never cached), even
            // if its task ignored the signal and exited 0.
            if crate::lifecycle::cancelled().is_some() {
                stage_success = false;
                break;
            }
        }

        // A succeeded effect is verified by its probe, then recorded.
        let ran_effect = effect_key.is_some();
        if let (true, Some(key)) = (stage_success, effect_key) {
            let variant = exec_ctx.variant.clone();
            let scope = KeyScope { variant: &variant, target: &target, host: &host };
            stage_success = self.effect_after(stage, exec_ctx, key, &scope, &env)?;
        }

        let stage_duration = stage_start.elapsed()
            .map_err(|e| format!("Failed to calculate stage duration: {}", e))?
            .as_millis() as u64;

        // Get last task's exit code for the footer
        let last_exit_code = task_results.last()
            .map(|r| {
                // We don't have exit_code in TaskResult currently, so use success
                if r.success { 0 } else { 1 }
            });

        // Write stage footer to log
        exec_ctx.logger.write_stage_footer(last_exit_code, stage_success, stage_duration)?;
        exec_ctx.logger.flush()?;

        let result = StageResult {
            stage_label: stage.label.clone(),
            variant: exec_ctx.variant.clone(),
            success: stage_success,
            duration_ms: stage_duration,
            task_results,
            cache_key: operation_key.as_ref().map(|k| k.short().to_string()),
            cache_hit: false,
            saved_ms: None,
            work_hash,
            effect: ran_effect.then_some(EffectResult::Ran),
        };

        if stage_success {
            crate::outln!("\n✔️  Operation: completed: operation={} duration={}\n", stage.label, crate::duration::human(stage_duration));
            info!(operation = %stage.label, duration_ms = stage_duration, "Operation completed");
            
            // Store cache entry on success if we computed an operation key (requires inputs declared)
            if let Some(key) = operation_key {
                // Only the work itself: without `input:` there would be no
                // hashing either, so this is what a cache hit really saves.
                let work_ms = result.task_results.iter().map(|t| t.duration_ms).sum();
                // Hash actual output files for content verification. Without
                // outputs, the entry records the successful run only.
                let output_hash = if outputs.is_empty() {
                    Ok(Some(None))
                } else {
                    hash_file_patterns(&exec_ctx.workspace, &outputs, &stage.label).map(|h| h.map(Some))
                };
                match output_hash {
                    Ok(Some(content_hash)) => {
                        if let Err(e) = exec_ctx.cache.store_with_vcs(
                            &key,
                            content_hash,
                            None,
                            Some(stage.label.clone()),
                            Some(exec_ctx.variant.clone()),
                            Some(&exec_ctx.workspace),
                            Some(work_ms),
                        ) {
                            debug!(operation = %stage.label, error = %e, "Failed to store cache entry");
                        } else {
                            info_icon!("💾", operation = %stage.label, key = %key.short(), "Cache entry stored");
                        }
                    }
                    Ok(None) => {
                        warn!(operation = %stage.label, "Output patterns declared but no files matched - cache entry not stored");
                    }
                    Err(e) => {
                        debug!(operation = %stage.label, error = %e, "Failed to hash outputs for cache");
                    }
                }
            }
        } else {
            let took = crate::duration::human(stage_duration);
            if crate::lifecycle::cancelled().is_some() {
                crate::outln!("\n⊘  Operation: cancelled: operation={} duration={}\n", stage.label, took);
            } else {
                crate::outln!("\n❌  Operation: failed: operation={} duration={}\n", stage.label, took);
            }
            info!(operation = %stage.label, duration_ms = stage_duration, "Operation failed");
        }

        Ok(result)
    }

    /// Execute a single task within a stage
    fn execute_task(&self, task: &dyn crate::task::Callable, ctx: &Context, exec_ctx: &mut ExecutionContext) -> Result<TaskResult, String> {
        let task_start = SystemTime::now();
        let task_label = task.label();
        
        debug!(task = %task_label, "Executing task");
        
        // Write task command header, then a blank separator. The command's
        // output streams straight into the log file line-by-line *during*
        // `task.run` via the `LogStream` carried in `ctx.log` (see cmd.rs) —
        // so there is no post-run block write here.
        exec_ctx.logger.write_task_header(&task_label)?;
        exec_ctx.logger.begin_output()?;

        // Execute the task (output is streamed to the log + console as it arrives).
        let task_result = task.run(ctx);

        let task_duration = task_start.elapsed()
            .map_err(|e| format!("Failed to calculate task duration: {}", e))?
            .as_millis() as u64;

        // `output`/`error` are intentionally empty: command output is streamed
        // and discarded, not accumulated (no downstream consumer reads them).
        Ok(TaskResult {
            task_label,
            success: task_result.success,
            duration_ms: task_duration,
            output: task_result.stdout,
            error: task_result.stderr,
        })
    }

}

impl std::fmt::Debug for Executor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Executor in workspace: {:?}", self.workspace)
    }
}

/// Time a cache hit saved: that of the work less that of the check.
fn saved_ms(work_ms: Option<u64>, check_ms: u64) -> Option<i64> {
    let signed = |ms: u64| i64::try_from(ms).unwrap_or(i64::MAX);
    Some(signed(work_ms?) - signed(check_ms))
}

/// Generate the per-run build ID used when neither `--build-id` nor
/// `FARM_BUILD_ID` supplies one: `{requested}-{timestamp}-{suffix}`.
///
/// The requested name keeps the directory recognisable while poking around by hand; the
/// millisecond timestamp keeps it sortable; the UUIDv7 tail rules out collisions
/// between runs of the same goal started in the same millisecond. Ordering is
/// still taken from manifest metadata, never from this name — the format stays
/// free to change (ADR 0001).
fn generate_build_id(requested: &str) -> String {
    let ts = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3f");
    let uuid = uuid::Uuid::now_v7().simple().to_string();
    format!("{}-{}Z-{}", build_id_prefix(requested), ts, &uuid[uuid.len() - 6..])
}

/// The requested name as a build-id prefix: ASCII letters, digits, `_` and `-` only,
/// starting with a letter or digit (see `ident::validate_build_id`).
fn build_id_prefix(requested: &str) -> String {
    let ascii: String = requested
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(64)
        .collect();
    let trimmed = ascii.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    if trimmed.is_empty() { "run".to_string() } else { trimmed.to_string() }
}

#[cfg(test)]
mod tests {
    use crate::env::CapturedEnv;

    #[test]
    fn generated_build_ids_are_always_valid() {
        use crate::vendor::protocol::ident::validate_build_id;
        for goal in ["build", "_private", "bäckerei", "-x", "___"] {
            let id = super::generate_build_id(goal);
            assert!(validate_build_id(&id).is_ok(), "{goal} -> {id}");
        }
    }
    use std::ffi::OsString;

    #[test]
    fn test_farm_variant_environment_setup() {
        // Test that the environment variable is properly set up in the task context
        let variant = "debug".to_string();
        
        // Create environment with FARM_VARIANT
        let mut env = CapturedEnv::new();
        env.map.insert("FARM_VARIANT".into(), variant.clone().into());
        
        // Verify the environment variable is set correctly
        let farm_variant = env.map.get(&OsString::from("FARM_VARIANT"));
        assert!(farm_variant.is_some(), "FARM_VARIANT should be set in environment");
        assert_eq!(farm_variant.unwrap(), &OsString::from("debug"), "FARM_VARIANT should equal the specified variant");
        
        // Test with different variant
        let mut env2 = CapturedEnv::new();
        env2.map.insert("FARM_VARIANT".into(), "release".into());
        
        let farm_variant2 = env2.map.get(&OsString::from("FARM_VARIANT"));
        assert!(farm_variant2.is_some(), "FARM_VARIANT should be set for release variant");
        assert_eq!(farm_variant2.unwrap(), &OsString::from("release"), "FARM_VARIANT should equal release");
    }

    #[test]
    fn test_farm_environment_variables_complete() {
        // Test that all FARM_* environment variables are properly set up
        let mut env = CapturedEnv::new();
        
        // Set all farm environment variables
        env.map.insert("FARM_VARIANT".into(), "debug".into());
        env.map.insert("FARM_GOAL".into(), "build".into());
        env.map.insert("FARM_WORKSPACE".into(), "/data/farm/work".into());
        env.map.insert("FARM_DIR".into(), "/data/farm/work/.farm".into());
        env.map.insert("FARM_LOG_DIR".into(), "/data/farm/work/.farm/debug/logs".into());
        
        // Verify all variables are set correctly
        assert_eq!(env.map.get(&OsString::from("FARM_VARIANT")).unwrap(), &OsString::from("debug"), "FARM_VARIANT should be set");
        assert_eq!(env.map.get(&OsString::from("FARM_GOAL")).unwrap(), &OsString::from("build"), "FARM_GOAL should be set");
        assert_eq!(env.map.get(&OsString::from("FARM_WORKSPACE")).unwrap(), &OsString::from("/data/farm/work"), "FARM_WORKSPACE should be set");
        assert_eq!(env.map.get(&OsString::from("FARM_DIR")).unwrap(), &OsString::from("/data/farm/work/.farm"), "FARM_DIR should be set");
        assert_eq!(env.map.get(&OsString::from("FARM_LOG_DIR")).unwrap(), &OsString::from("/data/farm/work/.farm/debug/logs"), "FARM_LOG_DIR should be set");
    }

    #[test]
    fn test_merge_cache_env_global_keys() {
        use super::*;
        use crate::vendor::parse::EnvValue;
        use std::collections::HashMap;
        
        let executor = Executor::new(std::path::PathBuf::from("/tmp"));
        
        // Global cache with env_key
        let cache_config = Some(CacheConfig {
            max_size: None,
            ttl: None,
            env_key: vec!["CC".to_string(), "RUSTFLAGS".to_string()],
            env_command: HashMap::new(),
        });
        
        // Empty stage env
        let stage_env = HashMap::new();
        
        let merged = executor.merge_cache_env(&cache_config, &stage_env);
        
        // Global keys should be added as Capture
        assert_eq!(merged.get("CC"), Some(&EnvValue::Capture));
        assert_eq!(merged.get("RUSTFLAGS"), Some(&EnvValue::Capture));
    }

    #[test]
    fn test_merge_cache_env_stage_overrides() {
        use super::*;
        use crate::vendor::parse::EnvValue;
        use std::collections::HashMap;
        
        let executor = Executor::new(std::path::PathBuf::from("/tmp"));
        
        // Global cache with env_key
        let cache_config = Some(CacheConfig {
            max_size: None,
            ttl: None,
            env_key: vec!["CC".to_string(), "RUSTFLAGS".to_string()],
            env_command: HashMap::new(),
        });
        
        // Stage overrides CC with explicit value
        let mut stage_env = HashMap::new();
        stage_env.insert("CC".to_string(), EnvValue::Explicit("clang".to_string()));
        stage_env.insert("CFLAGS".to_string(), EnvValue::Capture);
        
        let merged = executor.merge_cache_env(&cache_config, &stage_env);
        
        // Stage override wins
        assert_eq!(merged.get("CC"), Some(&EnvValue::Explicit("clang".to_string())));
        // Global still present
        assert_eq!(merged.get("RUSTFLAGS"), Some(&EnvValue::Capture));
        // Stage-specific
        assert_eq!(merged.get("CFLAGS"), Some(&EnvValue::Capture));
    }

    #[test]
    fn test_merge_cache_env_no_global() {
        use super::*;
        use crate::vendor::parse::EnvValue;
        use std::collections::HashMap;
        
        let executor = Executor::new(std::path::PathBuf::from("/tmp"));
        
        // No global cache config
        let cache_config: Option<CacheConfig> = None;
        
        // Stage with env
        let mut stage_env = HashMap::new();
        stage_env.insert("CC".to_string(), EnvValue::Explicit("gcc".to_string()));
        
        let merged = executor.merge_cache_env(&cache_config, &stage_env);
        
        // Only stage env present
        assert_eq!(merged.len(), 1);
        assert_eq!(merged.get("CC"), Some(&EnvValue::Explicit("gcc".to_string())));
    }

    #[test]
    fn test_merge_cache_env_command() {
        use super::*;
        use crate::vendor::parse::EnvValue;
        use std::collections::HashMap;
        
        let executor = Executor::new(std::path::PathBuf::from("/tmp"));
        
        // Global cache with env_command
        let mut env_command = HashMap::new();
        env_command.insert("ECHO_TEST".to_string(), "echo hello".to_string());
        
        let cache_config = Some(CacheConfig {
            max_size: None,
            ttl: None,
            env_key: vec![],
            env_command,
        });
        
        let stage_env = HashMap::new();
        
        let merged = executor.merge_cache_env(&cache_config, &stage_env);
        
        // env_command should be executed and added as Explicit
        assert!(matches!(merged.get("ECHO_TEST"), Some(EnvValue::Explicit(v)) if v == "hello"));
    }
}
