# ADR 0004 — Goals That Run Several Operations

- **Status:** Accepted (see Rollout)
- **Date:** 2026-12-31
- **Deciders:** haai

## Context

A goal is the public name for something a Farmfile can do. Today it
maps to exactly one operation:

```ini
[goal]
deploy: deploy_all

[.deploy_all]
after: deploy_linux, deploy_windows
```

`deploy_all` does nothing. It exists because a goal cannot name two
operations. That has three costs:

- The Farmfile grows operations with no `work:` of their own.
- `after:` says what an operation **requires**. Here it is used to say
  what a goal **consists of**, and it does not promise that
  `deploy_linux` runs before `deploy_windows`.
- What the goal runs is no longer visible in `[goal]`.

The one-to-one mapping has also blurred goal and operation inside farm.
`farm run bundle` resolves the goal to its operation and carries on with
the operation's label under the name "goal":

| Place | "goal" holds |
| --- | --- |
| `manifest.json` `goal` | the operation; the goal is in `goal_name`, and only if the names differ |
| `work.json` `goal` | the operation |
| `FARM_GOAL` (set for operations) | the operation |
| Log file names, build id prefix | the operation |
| Retention ("last 5 runs per goal") | the operation: two goals for one operation share a budget |
| `farm log`, `farm replay` | either, with rules for telling them apart |

A goal with several operations has no single label to put there.

## Decision

### 1. A goal lists one or more operations

```ini
version: 3

[goal]
build:  build_workspace
deploy: deploy_linux, deploy_windows
lint
```

- Entries are operation labels, comma-separated, on one line.
- A bare name still exports the operation of the same name.
- Entries are operations, never other goals. When a goal and an
  operation share a name, the entry means the operation.
- Errors: an unknown operation, the same operation twice in one goal, an
  empty entry (`a,,b`, `a,`), and a goal declared twice. Today the second
  declaration silently replaces the first.

A list needs `version: 3`. An older farm skips a line it cannot parse
with a warning, so the goal would be missing; if an operation has the
goal's name, `farm run deploy` would run only that operation. Refusing
the version is the clear failure, as for profiles
([ADR 0003](0003-profiles.md)). Farmfiles without lists keep their
version.

### 2. Order

Entries run in the order they are written, each after the operations it
requires:

1. Take the first entry. Run what it requires (`after:`), then the entry.
2. Do the same for the next entry, leaving out what has already run.

```text
deploy: deploy_linux, deploy_windows

[.deploy_linux]   after: build
[.deploy_windows] after: build, sign

→ build, deploy_linux, sign, deploy_windows
```

- **`after:` wins.** If the first entry requires the second, the second
  runs first. `farm plan` shows the resulting order.
- **The order is not a dependency.** `farm run deploy_windows` does not
  run `deploy_linux`, and another goal with the same operations may list
  them the other way round.
- **It is a promise.** If farm learns to run operations in parallel, an
  entry still starts only after the entries before it have finished.
  Within one entry, operations that do not require each other have no
  promised order, as today.

### 3. Failure and repeat runs

The run stops at the first operation that fails, as today. Later entries
do not run. A repeat run follows the usual rules: cached operations are
restored, and an effect is skipped only if its record or probe says it is
done ([ADR 0002](0002-effect-operations.md)).

Before anything runs, farm checks the whole list: `requires_host:`, the
profile and its secrets. All effects of a run use the same profile.

### 4. `--only`

`farm run --only deploy` runs every listed operation, in order, without
what they require. `after:` between two listed operations still decides
their order.

### 5. One goal, one machine

A run happens on one host, so the host must match the `requires_host:`
patterns of every operation in it. A goal whose entries need different
hosts can never run:

```ini
[.deploy_linux]
requires_host: linux-*

[.deploy_windows]
requires_host: windows-*
```

farm warns about a goal whose patterns exclude each other, naming the
operations, when it reads the Farmfile (`farm plan`, `farm run`); an
error with `--strict`. It is a warning because the Farmfile's other goals
are fine. The same check covers operations pulled in by `after:`.

Such work belongs in separate goals. A pipeline can run them as parallel
stages on different machines, each with its own status and retries. A
list is for work that belongs on one machine.

### 6. Goal and operation are separate everywhere

"Goal" always means a name from `[goal]`. "Operation" always means a
label. Nothing holds one under the name of the other.

In code, what was asked for is one type, resolved once:

```rust
/// What a run was asked to do.
enum Request {
    /// A goal of the `[goal]` section and the operations it lists.
    Goal { name: String, operations: Vec<String> },
    /// An operation run directly, without a goal.
    Operation(String),
}
```

`manifest.json` and `work.json`:

| Field | Meaning |
| --- | --- |
| `goal` | The goal's name; absent when an operation was run directly. |
| `requested_operations` | The goal's operations as listed, or the one operation run directly. |
| `work_hash` (manifest) | Identifies the requested work: the operation's `work_hash` for one operation, a hash over all of them in order for a list. |
| `operations` (manifest) | Results of every operation that ran, unchanged. |

`goal_name` is removed.

Everything named after a run uses the **requested name**, the goal or the
operation run directly:

| Place | Now |
| --- | --- |
| Log files | `<requested>_<variant>_<target>.log` |
| Build id prefix | `<requested>-<time>-<suffix>` |
| Retention, `@N`, "previous run" | Per goal. Runs of an operation started directly are a group of their own, even when a goal has the same name. |
| `FARM_GOAL` for operations | The goal's name; not set when an operation is run directly. |
| Start and summary lines | `Goal: deploy (operations deploy_linux, deploy_windows)`, or `Operation: deploy_linux` |

`farm log <name>` and `farm replay <name>` look for the goal's runs
first. If there are none, they look for runs that requested the operation
of that name, directly or through a goal.

A list is not part of any cache key or effect record. Those belong to
operations, so moving an operation between goals rebuilds nothing.

### 7. `farm plan`

The tree shows a goal with its entries in order. JSON output lists a
goal's operations as an array, also when there is only one.

`--format structure` keeps its fields. A goal's `requires_host` and
`effects` already cover everything the goal runs, and now do so for all
entries. Operation labels stay out: a scheduler places goals. The schema
number goes to 5, because Farmfiles that used to be refused now have a
structure.

The hint for effects shared by several goals (ADR 0002 §8) counts goals.
An effect listed twice through one goal runs once and is not shared.

### 8. Not in scope

- **Goals inside goals.** They would need cycle checks and a second
  dependency graph beside `after:`.
- **Continuing after a failure**, or marking an entry optional.
- **`farm run a b`**, several goals in one run.
- **`help:` on a goal.** A goal only points to its operations; their
  `help:` texts explain the steps.
- **Parallel entries** (a separator such as `a | b` or `a & b`). A follow-up:
  output, failure handling and shared files need decisions first.
- **Lists over several lines.** Can be added like `input:` if lists get
  long.

## Consequences

### Positive

- `[goal]` shows what a goal does, and empty fan-in operations can go.
- Order can be stated without inventing a dependency.
- A run is found under the name it was started with.

### Negative

- Manifests and `work.json` change shape. Runs recorded earlier cannot be
  replayed or found by goal. There is no migration: they are local
  history and age out.
- Scripts that use `$FARM_GOAL` as an operation label see the goal
  instead.
- A list makes it easy to put work for different machines into one goal
  (§5).

### For farmland

The buddy and the control plane need changes, released together with farm:

- **farm-buddy** reads `manifest.goal` for the attribution summary and
  looks up the operation with that label to get the work hash. With this
  ADR that lookup finds nothing whenever goal and operation names differ,
  and attribution would lose its baseline without an error. It must read
  the manifest's `work_hash` instead. For goals with one operation the
  value is the same as before, so existing baselines stay valid.
- **Attribution** then records the goal's name, where it used to record
  the operation's label.
- **Structure schema 5** must be accepted wherever schema 4 is checked.
- **Pipelines do not change.** A stage still names one goal and runs as
  one job.

## Alternatives considered

**Keep fan-in operations.** Works today without any change. It misuses
`after:`, promises no order, and leaves goal and operation mixed.

**Make `after:` ordered.** Would give fan-in operations an order, but
every existing `after:` list would get a meaning its author did not
intend, and it would rule out running independent operations in parallel.

**A list without a promised order.** Simpler to run in parallel later.
But people read a list as a sequence, and for deploys the order matters.

**Keep `goal` as the operation and add a list field.** Smaller change.
It leaves the mix-up in place and has no good value for a goal with
several operations.

**No version bump.** Older farms would drop the goal with a warning, or
run a same-named operation instead (§1).

## Rollout

1. Separate goal and operation (§6) with one operation per goal: the
   request type, manifest, `work.json`, names, retention, `farm log`,
   `farm replay`, `FARM_GOAL`. In farmland, farm-buddy reads `work_hash`. **Done.**
   Manifest schema 7; older manifests are not read.
2. Parser: `version: 3`, lists, and the new errors (§1). **Done.**
3. Execution: order, `--only`, checks over the whole list (§2–§4).
   **Done.** The analyze mode (`--track-workspace`) covers every listed
   operation too.
4. `farm plan`, the host warning, structure schema 5 (§5, §7). **Done.**
   `--format structure` does not check hosts: it reports the patterns and
   leaves the decision to its reader.
5. README. Replace the fan-in operations in farm's own Farmfile where a
   list says it better. **Done.**

Step 1 comes first because it is useful on its own and lists depend on
it.
