# ADR 0002 — Effect Operations, Records and Probes

- **Status:** Draft — implemented 2026-12-17 except the plan decisions (see Rollout)
- **Date:** 2026-12-15 (revised 2026-12-18: unsatisfied effects run, parallel hint)
- **Deciders:** haai

## Context

A Farmfile chain often ends in steps that change the world outside the
workspace:

```ini
[.a]          build
[.b]          build, output: b.guard
[.deploy]     after: b     work: ./deploy.sh
[.postflight] after: deploy work: ./smoke.sh
```

`farm run deploy` builds and deploys. `farm run postflight` afterwards
deploys **again**, because `after:` pulls `deploy` into the run and
`deploy` declares no `input:`, so farm runs it every time
([src/engine.rs:452-545](../../src/engine.rs#L452-L545)).

Today an operation's cache behaviour is inferred from its fields:

| Declared | Behaviour |
| --- | --- |
| no `input:` | always runs |
| `input:`, no `output:` | skipped while the inputs are unchanged since the last success |
| `input:` and `output:` | cached; a hit also needs the outputs present and unchanged |

None of these fits a deploy:

1. **Always running** redeploys whenever anything downstream runs.
2. **Skipping on unchanged inputs** turns on silently once someone adds
   `input: b.guard`. Farm's own analyzer suggests exactly that: it warns
   that the operation "has no input declared" and that it should list
   `b.guard` as input ([src/cache/analyze.rs:52-76](../../src/cache/analyze.rs#L52-L76)).
   Worse, "unchanged inputs" is a fact about this workspace, not about the
   deployed system. After a rollback, or a deploy from another machine,
   farm would skip a deploy that is needed.
3. **Caching** makes no sense: the result is not a file farm can restore.

Removing `after: deploy` from `postflight` is not a fix. It breaks the
chain: `postflight` would then run against whatever happens to be
deployed, and a fresh checkout's `farm run postflight` would not deploy
the build it is about to verify.

The underlying point: `postflight` does not need deploy to **run** in
this run. It needs **this artifact to be deployed**. The dependency is on
a state of the world, not on an execution.

## Decision

### 1. Effect operations are a declaration kind

An operation that changes the world outside the workspace is declared
with the `effect` keyword, the same way as `[operation.name]`:

```ini
[effect.deploy]
after: b
input: b.guard
input: deploy.sh
input: deploy/staging.env          # sourced by deploy.sh, see 2
env: DEPLOY_ENV
work: ./deploy.sh
probe: ./deployed-version.sh       # optional, see 4

[.postflight]
after: deploy                      # the chain stays intact
work: ./smoke.sh
```

**Why a keyword and not a field.** The two candidates were a binary
field (`effect: true`) and an open one (`kind: effect`).

- `effect: true` reads as a flag on an ordinary operation, but an effect
  behaves differently in every respect below: how it is satisfied, its
  cache, its probe, what the analyzer says. A flag buried among
  `input:` lines hides that.
- `kind:` invites unrelated values over time (`kind: test`,
  `kind: slow`) until it means nothing in particular.
- A keyword is visible in the section header, in `farm plan`, in
  completions and in diffs. The grammar already has two forms for the
  header (`[operation.x]` and `[.x]`), so `[effect.x]` fits. Each kind
  is added deliberately to the grammar, so it cannot drift. Fields that
  only make sense for effects (`probe:`) are checked against it.

An effect has no short form. Being explicit is the point.

### 2. How an effect is satisfied

An effect has a **key**, computed like an operation's cache key: its
inputs' contents, its definition, the `[env]` globals, variant, target,
host and declared `env:` values.

What of the definition counts is what changes the deployment or what it
starts from:

| Field | In the key | Why |
| --- | --- | --- |
| `work:`, `probe:` | yes | how it deploys and checks |
| `input:` patterns and contents | yes | what it deploys |
| `env:` values, `[env]` globals | yes | where and with which settings |
| `after:` | yes | a changed prerequisite changes the state the deploy starts from |
| `output:` | **no** | not what is deployed; changing it must not redeploy |
| `help:`, comments, other operations | no | the Farmfile as a file is not hashed |

An effect without `input:` has a key that covers only its definition: it
runs once, then again only when the definition changes. farm warns
about that (§7).

`env:` keeps its existing meaning: it does not make variables visible
(operations inherit the environment anyway), it names the variables that
change the meaning of the result, and their values go into the key. For
an effect that matters: without `env: DEPLOY_ENV`, a deploy to staging
and a deploy to prod would share a key.

Files a script reads on its own (a `.env` that `deploy.sh` sources)
belong in `input:`, so a change to them changes the key. Farm adds no
separate mechanism for per-operation environments: the workspace `.env`
and `[env]` cover the shared part, and each `work:` line is its own
process with no shell in between, so anything else is the script's job.

| | Without `probe:` | With `probe:` |
| --- | --- | --- |
| Done when | a **record** for the same key exists | the probe says so (reconcile) |
| `--no-cache` | records ignored: runs | probe still decides |

This holds whether the effect is **requested directly** (`farm run
deploy`) or **pulled in as a dependency** (`farm run postflight`). An
effect is not run again just because something downstream runs, nor
because it is named: a `deploy` pipeline stage that lands on the
workspace that already deployed this key skips, like a cache hit.

A record cannot see a rollback done outside farm. `--no-cache` runs the
effect anyway, and `farm run deploy` says so when a record skips it. A
probe sees the real state and needs neither.

`--no-cache` ignores records for every effect in the run, dependencies
included: `farm run postflight --no-cache` redeploys. That is the plain
meaning of "trust nothing farm remembered", and effects are expected to
be idempotent, so a redeploy of the same artifact is safe. An
orchestrator offering "rebuild without cache" for a stage should know
that this includes the stage's effects.

An earlier revision always ran a requested effect without a probe ("the
user asked for it"). That made a `deploy` stage redeploy on every run,
and treated a named effect differently from a named operation, which a
cache hit skips.

### 3. Records are local farm state

When an effect succeeds, farm writes a **record**: label, key, variant,
target, build ID, time and farm version. Records:

- **belong to the workspace**, not to a farm context (`farm ctx`).
  Contexts follow the git branch, but the outside world is shared: after
  `main` deploys v1 and `feature` deploys v2 to staging, `main` must not
  count v1 as deployed. Staging and prod are told apart by the effect's
  `env:` values, which are part of its slot;
- **are kept in farm's runtime directory** (`.farm/effects/`), which is
  internal; farm writes `.farm/.gitignore` so it is not committed, and a
  Farmfile cannot ship a record that skips its own deploy;
- **are reflected in `manifest.json`**: each effect's outcome (ran,
  satisfied by record or probe, refused) is listed with the operations
  of the run.

A record only ever lets farm **skip** an effect. It never fakes an
output.

Records are kept in one `records.json` per workspace, shaped like the cache
index: `version` and `entries` by slot. With one record per slot the
file stays small (effects × `env:` values × variants × targets); renamed
effects and changing `env:` values leave records behind, so it keeps at
most 1024, dropping the oldest. A dropped record only means the effect
counts as not done.

The store keeps **one record per slot**: where the effect lands, that is
its label, declared environment, variant, target and host. Neither the
inputs nor the definition are part of the slot. A new record replaces
the old one in its slot, because the outside world holds one state per
slot: after deploying A and then B, a checkout of A must not count A as
deployed. Likewise, after changing `work:`, deploying and reverting the
change, the reverted definition must not count as deployed: its old
record was replaced by the deploy in between.

The record is **removed before the effect runs** and written again only
when it succeeds (and its probe, if any, confirms it). A failed or
cancelled (Ctrl-C) effect leaves the system in an unknown state, so it
leaves no record: the next run runs the effect again.

Changes to `records.json` happen under a file lock (`records.lock`), so
concurrent runs in one workspace keep each other's records. The lock
covers one `.farm` directory only. Runs in other workspaces (another
checkout, `--farm-dir`) or on other machines that deploy to the same
place are not seen. farm is not a distributed state manager: effects
that can run concurrently from several places must be idempotent or
guard themselves, and a probe is how farm sees their result.

Records answer "did *this* workspace do it?". They are what makes
`farm run deploy` followed by `farm run postflight` work on one machine.
They are deliberately **not** a way to tell another machine what
happened, and there is no way to import them: across machines, the
answer comes from the probe, which looks at the real state (4). Records
also go stale when the world changes behind farm's back (a manual
rollback), which is the same gap the probe closes.

### 4. Probes: reconcile against the real state

`probe:` names a command that answers "is the world in the state this
effect would produce?" It works like Terraform's plan, Kubernetes
reconciliation or Ansible's check mode: check the real state first, act
only on a difference.

**Contract.**

- Exit `0` means satisfied, `1` means not satisfied, anything else is an
  error that fails the run.
- The probe runs with the effect's environment plus `FARM_EFFECT` (the
  label) and `FARM_EFFECT_KEY` (the key). It reads its inputs itself and
  can compare, for example, the deployed version with the artifact's
  hash.
- It runs non-interactively (stdin closed), even when the run is
  interactive: it answers with its exit code, never with a prompt.
- It must be read-only. Farm cannot enforce that, so the docs state it.
- It has no timeout of its own: farm has no run timeout, and an
  orchestrator's limits apply (a build agent's wall-clock timeout).
  TODO: a probe timeout.

**Two uses.**

1. **Before:** decide whether the effect needs to run (the table in 2).
   A satisfied probe overrides a missing or stale record. An unsatisfied
   probe overrides a matching record.
2. **After:** verify the effect worked. If `work:` exits `0` but the
   probe still says "not satisfied", the effect fails with "deploy ran,
   but the probe reports the system is not in the expected state". That
   catches deploys that report success but did not take.

With a probe, a successful run still writes a record, as history. While
a probe is declared, the probe alone decides; a probe that cannot run is
an error, never a reason to fall back to the record.

The probe is the only way an effect done elsewhere (another machine,
another CI job, by hand) counts as satisfied.

### 5. Policy: an effect that is not done runs

An effect dependency is **unsatisfied** when there is no record, the
record is for different inputs (the artifact changed), or the probe says
no. There are three ways to handle that:

| Policy | For | Against |
| --- | --- | --- |
| **Run it** (make-like) | one command does everything; a fresh machine or a first run does not fail | runs the effect again where it was already done elsewhere and no probe says so |
| **Refuse** | nothing changes the world unless named | every fresh context (a new checkout, another build agent, a parallel pipeline stage) fails; the pipeline has to know which stage did which effect |
| **Ask** | convenient at a terminal | impossible in CI, and behaves differently there |

**Decision: run it.** A run never fails just because an effect has not
run yet. Skipping it instead and running `postflight` anyway would test
whatever happens to be deployed and pass for the wrong version. Refusing
turns every fresh context red unless something outside farm passes in
which effects are done, which couples the pipeline to the Farmfile's
graph. The same rules hold at a terminal and in CI.

| Case | What farm does |
| --- | --- |
| Effect, requested or dependency, satisfied (record or probe) | skipped |
| Effect, requested or dependency, unsatisfied | runs, saying why (`▶️ Running effect 'deploy': its inputs or definition changed since it last ran`) |
| `--no-effects` / `FARM_NO_EFFECTS=1` | every effect refused, even a satisfied or requested one |

- **`--no-effects`** is for runs that must not change the world (a fork
  build, a dry check). It may be set by environment variable, since
  refusing is the safe direction.
- **`--no-cache`** ignores records but **not** probes (a probe reads real
  state, not a cache). An effect without a probe then runs again, like
  any other operation under `--no-cache`.

What farm adds over a plain operation is the skip: an effect that is
done is not done again, here (record) or anywhere (probe).

**Not a security boundary.** `--no-effects` protects against
**accidents**, not against a hostile Farmfile: `work:` runs arbitrary
code, and a Farmfile can always declare a deploy as an ordinary
`[.deploy]`. `--no-effects` keeps honest Farmfiles from changing the
world in runs that must not. Untrusted code needs isolation
and no credentials, which is outside farm.

### 6. `farm ctx env` prints the workspace

`farm ctx env` also prints `FARM_WORKSPACE`, in all output forms (sh,
fish, json), next to `FARM_CTX`, `FARM_CTX_DIR` and `FARM_MNT_DIR`.
Operations already get `FARM_WORKSPACE` and `FARM_DIR`
([src/engine.rs:572](../../src/engine.rs#L572)), so a shell set up with
`eval "$(farm ctx env)"` sees the same values an operation does. Like
`FARM_CTX`, an exported `FARM_WORKSPACE` pins farm to that workspace
until it is unset.

### 7. Analyzer and plan

- Effects are exempt from the "no input declared" warning. That warning's
  text changes from "uncacheable" to: "always runs. If it changes
  something outside the workspace (deploy, publish), declare it as
  `[effect.…]`."
- The analyzer no longer suggests adding upstream outputs as inputs of an
  effect: for an effect, inputs form the key, not a cache.
- An effect without `input:` gets its own warning, in `farm cache
  check`, `farm plan`, and in `farm run` when a record skips it: "effect
  'deploy' has no input:, so it runs again only when its definition
  changes. Declare what it deploys (the artifact) as input:."
- `farm plan` marks effects: flag `e` (`ep` with a probe) in the tree,
  `effect` / `effect, probe: …` in `--format list`, and `effect` /
  `probe` in `--format json`.
- TODO: show the decision for each effect in `farm plan` (satisfied by
  record or would run), from records only: `plan` never runs a probe.

### 8. Parallel runs: a hint, not a lock

When several goals pull in the same effect (`postflight` and `smoke`
both `after: deploy`), running those goals at the same time, for
example as parallel pipeline stages on different machines, can run the
effect twice at once. Records do not help: each run sees "not done"
before either finishes. Separate farm runs, possibly on different
machines, cannot synchronize, so farm does not try.

farm points the case out instead:

- `farm plan` (tree and list) prints `⚠️ effect 'deploy' is pulled in by
  several goals (postflight, smoke). …` for every such effect. Goals are
  the `[goal]` section, or the top-level operations without one.
- `farm run` prints the same hint when such an effect actually runs in a
  non-interactive run (pipelines, CI), where runs happen in parallel. It
  stays quiet at a terminal and when the effect is skipped.

The fix belongs to the effect: make it safe to run concurrently (a
lock on the target, idempotent steps), or run it once in a step before
the goals that need it.

### 9. Things that stay the same

- `after:` keeps its meaning: requires, and runs after.
- `env:` keeps its meaning: values that belong in the key.
- `--only` / `-1` still runs the goal alone.
- Ordinary operations and their caching are unchanged.
- `--goals-only` is unchanged. An effect can be exported in `[goal]` like
  any operation.

## Consequences

- `farm run deploy` followed by `farm run postflight` deploys once.
- After a manual rollback, a probe makes the next `farm run postflight`
  notice the difference; without a probe, it redeploys only when the
  inputs or the definition changed.
- A CI pipeline that splits deploy and verify across machines stays
  green: the verify job deploys first when its machine has no record.
  A probe avoids that second deploy.
- Parallel goals sharing an effect can run it concurrently; farm warns,
  the effect has to cope.
- `--no-cache` for effects means "trust no record".
- New concepts to document: effect, record, probe, and the shared-effect
  hint.
- The Farmfile grammar grows by one keyword and one field. Older farm
  versions skip an unknown section with a warning (`--strict` refuses),
  so a Farmfile using `[effect.…]` needs the farm version that has it.

## Alternatives considered

- **`cache: never` field.** Same run-time behaviour as declaring no input;
  it would only record intent. It keeps the chain problem.
- **Order-only relation** (systemd's `After=` without `Requires=`).
  `postflight` would run even when nothing was ever deployed: the chain
  breaks.
- **A separate verify-only operation** next to `postflight`. Works today,
  but duplicates the definition and splits one meaning in two.
- **A marker file written by the deploy script.** A workspace file cannot
  know the remote state, and it turns on the input-without-output skip
  in a hidden way.
- **Importing records from other machines.** Makes farm's private state
  part of every orchestrator's protocol and trust model, and a record
  from elsewhere is only a guess about the real state. The probe covers
  that case.
- **Refuse unsatisfied dependencies, ask at a terminal,
  `--with-effects` to run them.** The first implementation. Every fresh
  context failed, so pipelines went red on a new build agent or a
  parallel stage, and the fix (telling farm which effects an earlier
  stage did) moved knowledge of the Farmfile's graph into the pipeline.
  Different behaviour at a terminal and in CI was a surprise of its own.
- **A per-operation env file (`envfile:`).** Farm already reads the
  workspace `.env`, and sourcing a script needs a shell that `work:`
  lines do not have. A script that needs more sources it itself and
  declares the file as `input:`.

## Rollout

1. Grammar: `[effect.name]`, `probe:`; parse, `--strict` handling, `farm
   plan` marking. **Done.**
2. `FARM_WORKSPACE` in `farm ctx env`. **Done.**
3. Keys and records: remove before running, write on success, one
   locked store per workspace, list in
   `manifest.json` (operation field `effect`: `ran`,
   `satisfied_by_record`, `satisfied_by_probe`, `refused`; manifest
   schema 6). **Done.**
4. Policy: satisfaction as a dependency; run when not done;
   `--no-effects`; the new `--no-cache` meaning; the shared-effect hint
   (§8). **Done.**
5. Probes: before and after checks, exit-code contract. **Done.** Probes
   have no timeout of their own yet, like `work:` lines.
6. Analyzer wording; README section with the deploy / postflight example.
   **Done.**
7. Effect names per goal, and whether each has a probe, in `farm plan
   --format structure` (schema 3) for orchestrators. **Done.**
8. Open: plan decisions (TODO in 7), a probe timeout.

TODO: decide whether records expire (a maximum age as an option), and
whether `farm cache` lists and clears records or gets its own command.
