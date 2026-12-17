# ADR 0002 — Effect Operations, Records and Probes

- **Status:** Draft
- **Date:** 2026-12-15 (revised 2026-12-17)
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
inputs' contents, its definition (work lines, probe), variant, target
and declared `env:` values.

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

| How the effect ends up in the run | Without `probe:` | With `probe:` |
| --- | --- | --- |
| Requested directly (`farm run deploy`) | runs | probe; runs only if not satisfied (reconcile) |
| Pulled in as a dependency (`farm run postflight`) | satisfied by a **record** for the same key | satisfied when the probe says so |

**Requested directly without a probe, the effect always runs.** The user
asked for it, and farm has no way to know the remote state.

**As a dependency**, an effect is not run again just because something
downstream runs. It counts as done when this exact key was done before
(a record) or when the system says it is (a probe).

### 3. Records are local farm state

When an effect succeeds, farm writes a **record**: label, key, variant,
target, build ID, time and farm version. Records:

- **belong to the farm context** (`farm ctx`), so a staging context and a
  prod context never satisfy each other;
- **are kept in farm's runtime directory**, which is internal and not
  read from the repository, so a Farmfile cannot ship a record that
  skips its own deploy;
- **are listed in `manifest.json`** for inspection, like the operations
  that ran.

A record only ever lets farm **skip** an effect. It never fakes an
output.

Records answer "did *this* farm context do it?". They are what makes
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
- The probe runs with the effect's environment plus `FARM_EFFECT_KEY`
  (the key) and the input paths. It can compare, for example, the
  deployed version with the artifact's hash.
- It must be read-only. Farm cannot enforce that, so the docs state it.
- It runs under the run's timeout rules.

**Two uses.**

1. **Before:** decide whether the effect needs to run (the table in 2).
   A satisfied probe overrides a missing or stale record. An unsatisfied
   probe overrides a matching record.
2. **After:** verify the effect worked. If `work:` exits `0` but the
   probe still says "not satisfied", the effect fails with "deploy ran,
   but the probe reports the system is not in the expected state". That
   catches deploys that report success but did not take.

With a probe, a successful run still writes a record. It serves as
history and as the fallback when the probe cannot run.

The probe is the only way an effect done elsewhere (another machine,
another CI job, by hand) counts as satisfied.

### 5. Policy: what runs, what asks, what is refused

An effect dependency is **unsatisfied** when there is no record, the
record is for different inputs (the artifact changed), or the probe says
no. There are three ways to handle that:

| Policy | For | Against |
| --- | --- | --- |
| **Run it** (make-like, today's behaviour) | one command does everything | `farm run postflight` can deploy to production by surprise; a CI job for a verify step deploys from the wrong machine, or without deploy credentials |
| **Refuse** | nothing changes the world unless asked; a misordered pipeline fails loudly | an extra command locally |
| **Ask** | convenient at a terminal | impossible in CI |

**Decision: the default never changes the outside world unless the
effect was named.**

| Case | Default | Override |
| --- | --- | --- |
| Effect requested directly (`farm run deploy`) | runs (after the probe, if any) | `--no-effects` refuses it |
| Effect dependency, satisfied (record or probe) | skipped | — |
| Effect dependency, unsatisfied, at a terminal | asks, default **no** | `--with-effects` runs it, `--no-effects` refuses |
| Effect dependency, unsatisfied, non-interactive | **refused** | `--with-effects` runs it |

- **At a terminal**: `deploy is not done for these inputs (b.guard
  changed). Run it now? [y/N]`.
- **Non-interactive** (CI, build agents, `--non-interactive`): refuse with
  `effect 'deploy' is not satisfied for these inputs; run 'farm run
  deploy' first, or pass --with-effects`.
- **`--with-effects`**: run unsatisfied effect dependencies without
  asking, for scripts that want the whole chain in one go. It is a
  command-line flag only: no environment variable and no config default.
  One `export` in a CI profile must not turn every verify job into a
  deploy job.
- **`--no-effects`**: refuse every effect in the run, even a satisfied
  one and even one requested directly. It may also be set by
  environment variable (`FARM_NO_EFFECTS=1`), since refusing is the safe
  direction.
- `--with-effects` and `--no-effects` together are an error.
- **`--no-cache`** ignores records but **not** probes (a probe reads real
  state, not a cache). An effect that is then unsatisfied follows the
  table above: `--no-cache` alone never makes an effect run. A rebuild
  must not deploy by surprise.

Refusing is cheap: the message names the command to run. Deploying by
surprise is not.

**Not a security boundary.** Marking an operation as an effect protects
against **accidents**, not against a hostile Farmfile: `work:` runs
arbitrary code, and a Farmfile can always declare a deploy as an
ordinary `[.deploy]`. `--no-effects` keeps honest Farmfiles from
changing the world in runs that must not. Untrusted code needs isolation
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
- `farm plan` marks effects and shows the decision for each: run,
  satisfied (record or probe), ask or refuse, and what `--with-effects`
  would change. Orchestrators can read the same from the JSON output.

### 8. Things that stay the same

- `after:` keeps its meaning: requires, and runs after.
- `env:` keeps its meaning: values that belong in the key.
- `--only` / `-1` still runs the goal alone.
- Ordinary operations and their caching are unchanged.
- `--goals-only` is unchanged. An effect can be exported in `[goal]` like
  any operation.

## Consequences

- `farm run deploy` followed by `farm run postflight` deploys once.
- After a manual rollback, a probe makes the next `farm run postflight`
  notice the difference; without a probe, it refuses or asks only when
  the inputs changed.
- A CI pipeline that splits deploy and verify across machines gives the
  effect a probe. Without one, the verify job refuses, and says why.
- `--no-cache` no longer means "redo everything" for effects; it means
  "trust no record".
- New concepts to document: effect, record, probe, and the
  ask/refuse policy.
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
- **A per-operation env file (`envfile:`).** Farm already reads the
  workspace `.env`, and sourcing a script needs a shell that `work:`
  lines do not have. A script that needs more sources it itself and
  declares the file as `input:`.

## Rollout

1. Grammar: `[effect.name]`, `probe:`; parse, `--strict` handling, `farm
   plan` marking.
2. `FARM_WORKSPACE` in `farm ctx env`.
3. Keys and records: write on success, keep per context, list in
   `manifest.json`.
4. Policy: satisfaction as a dependency; ask / refuse /
   `--with-effects` / `--no-effects`; the new `--no-cache` meaning.
5. Probes: before and after checks, exit-code contract, timeouts.
6. Analyzer wording; README section with the deploy / postflight example.

TODO: decide whether records expire (a maximum age as an option), and
whether `farm cache` lists and clears records or gets its own command.
