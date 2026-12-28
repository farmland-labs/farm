# ADR 0003 — Profiles: Settings and Secrets for Effects

- **Status:** Draft — implemented 2026-12-24 (see Rollout)
- **Date:** 2026-12-23 (revised 2026-12-23: review — secrets vs `.env`, keys and manifest; stale selection; Farmfile version 2)
- **Deciders:** haai

## Context

Effects ([ADR 0002](0002-effect-operations.md)) change the world outside
the workspace: a deploy, a publish. The same effect usually has to land
in different places depending on what is being worked on:

- a developer deploys to a local minikube while iterating;
- `dev/*` branches deploy to a shared staging cluster;
- `master` and `release/*` deploy to production.

The Farmfile has no way to say this today. The workarounds all have a
cost:

| Workaround | Problem |
| --- | --- |
| `--variant prod` | The variant is part of every operation's key: staging and production rebuild the same artifact. A variant describes how something is **built**, not where it is applied. |
| A script that inspects the branch | Behaves differently on a terminal and on a build agent, and hides the mapping in shell code. |
| Separate goals (`deploy_staging`, `deploy_prod`) | Every goal that depends on the deploy doubles (`postflight_staging`, …). |
| `env: DEPLOY_ENV` set by hand | Works (ADR 0002 keys records by declared environment), but nothing checks the value, nothing links it to branches, and tokens end up in the same environment that build operations see. |

The distinction this ADR draws: **variant is to operations what profile
is to effects.** A variant is an incarnation of the build (debug symbols
on or off, an MPU configuration). A profile is the set of settings an
artifact is **applied** with (test, staging, production).

Secrets are part of that: a production deploy needs a token a build
never should. farm must not store them, and should help keep them out of
logs, keys and the operations that do not need them.

## Decision

### 1. `[profile.<name>]` sections

A Farmfile declares its profiles. Each section has three fields, all
optional:

```ini
version: 2

[profile.production]
branches: master, release/*
env:
    DEPLOY_URL=https://k8s.prod.example.com
    KUBE_CONTEXT=prod
    REGION
secret: KUBE_TOKEN, REGISTRY_TOKEN

[profile.development]
branches:
    dev/*
    feature/*
env: DEPLOY_URL=https://minikube.local, KUBE_CONTEXT=minikube
```

| Field | Meaning |
| --- | --- |
| `branches:` | Glob patterns for branch names, comma-separated or one per line, like `input:`. |
| `env:` | Same syntax as an operation's `env:`. Unlike there (where `env:` only feeds the key), `NAME=value` **sets** the literal in every effect's environment; a bare `NAME` keeps the caller's value. Both go into the effect key. |
| `secret:` | Names of variables the caller must provide (§4). Never set in the Farmfile, never part of a key, masked in farm's output. |

Profile names follow the goal and variant rule `[A-Za-z0-9_-]{1,128}`.
A profile with no `branches:` can only be selected explicitly.

In `branches:` patterns `*` matches within one path segment and `**`
across `/`: `dev/*` matches `dev/x` but not `dev/x/y`, `**` matches
every branch. A profile meant for every branch says so:

```ini
[profile.production]
branches: **
secret: KUBE_TOKEN
```

That stays correct when a second profile is added: a more specific
pattern that overlaps is reported as ambiguous (§2) instead of quietly
changing where deploys land. In practice `**` suits a Farmfile with one
profile; next to other profiles every branch they match is ambiguous.
The usual fallback is the `default` profile instead.

**The `default` profile.** A profile named `default` is the fallback
when nothing else selects one (§2), as `default` is for variants. A
Farmfile without profiles needs none of this. Once a Farmfile declares
profiles, `default` exists only when declared; the section may be
empty:

```ini
[profile.default]
env: DEPLOY_URL=https://minikube.local
```

It covers a checkout without git, other version control, and branches
no profile maps. Make it the harmless profile (local, development):
naming the production profile `default` sends every unmapped run there.
The name says what the profile is for in selection, not where it
deploys: scripts read the profile's settings (`DEPLOY_URL`), not
`FARM_PROFILE`. `default` may have `branches:` like any profile; they
are matched as usual.

**Names are checked at parse time.** These are errors:

- a declared secret (of any profile) that appears in `[env]`, in any
  operation's or effect's `env:`, in a profile's `env:`, or in `[cache]
  env_key`. Each of these would put the secret into the Farmfile or
  hash it into a key;
- a reserved `FARM_*` name in a profile's `env:` or `secret:`.

On Windows, where environment variable names are case-insensitive, all
name comparisons in this ADR are case-insensitive.

**Farmfile version 2.** A Farmfile with `[profile.…]` sections must
declare `version: 2`. Farm versions without profiles reject an unknown
version instead of skipping the sections, which would run effects
without the profile's settings and without removing secrets from
operations. A version 2 Farmfile without profiles is valid.

### 2. Selection

The active profile comes from:

1. `--profile <name>`: always wins;
2. the branch: the profile whose `branches:` matches the current branch;
3. `FARM_PROFILE`: only when the branch selects nothing;
4. the `default` profile, when declared.

`FARM_PROFILE` fills gaps (an unmapped branch, a checkout without a
branch); it does not override the mapping. If it names another profile
than the one the branch maps to, effects are refused: "branch dev/x
maps to development, FARM_PROFILE says production; use --profile to
override". An exported `FARM_PROFILE` left over from an earlier deploy
must not redirect later ones. Only an explicit `--profile` on the
command line overrides the Farmfile.

**The current branch** is git's current branch. `FARM_BRANCH` is used
only when there is none: a detached HEAD (a build agent checking out a
commit) or no git repository. When HEAD is on a branch and `FARM_BRANCH`
is set to another one, effects are refused, for the same reason as
above. No branch at all means no branch match.

For a pull request the branch is the **source** branch: the code that
is built. Selecting by the target branch would let any pull request
into `master` deploy with the production profile.

Branches come from git only. Other version control (Mercurial,
Subversion) sets `FARM_BRANCH` or relies on the `default` profile.
TODO: read the branch from Mercurial, as the manifest already detects
it.

**Orchestrators** pass `--profile` only when a profile was chosen for
the run, and otherwise set `FARM_BRANCH` and let farm select. Always
passing `--profile` would bypass the Farmfile's branch mapping, and the
same branch would deploy differently on a build agent than on a
terminal.

A `.env` file may not set `FARM_PROFILE` or `FARM_BRANCH`: they join the
`.env` deny list. A committed `.env` would otherwise pin a selection on
every branch.

| Situation | Result |
| --- | --- |
| `--profile` names a declared profile | that profile |
| The branch matches exactly one profile | that profile (unless `FARM_PROFILE` contradicts it: refused) |
| The branch matches two or more | **error**: the mapping is ambiguous; `--profile` resolves it |
| No branch match, `FARM_PROFILE` set | that profile |
| Nothing matches, nothing given, `default` declared | `default` |
| Nothing matches, nothing given, no `default` | no profile |
| A name the Farmfile does not declare | no usable profile (§3) |

"Error" and "refused" apply to effects: a plan without effects runs.
`farm plan` and `farm run` print the active profile and where it came
from (`--profile`, `FARM_PROFILE`, or branch `dev/x`).

### 3. Effects need a profile; operations ignore it

When the Farmfile declares at least one profile, every effect in a run
needs an active, declared profile. Without one, effects are **refused**,
like under `--no-effects`, with a message saying why. Operations run
either way: a build never depends on the profile.

A profile that was asked for but is not declared also refuses effects,
including when the Farmfile declares no profiles at all. This covers
switching branches with an exported `FARM_PROFILE` or a `--profile` an
orchestrator always passes:

- `--profile staging` on an older commit that has no `staging` profile
  (or no profiles): building works, effects are refused. farm does not
  guess what "staging" meant to a Farmfile that never defined it.
- The other way round, a newer commit that adds `staging` simply uses it.

When the profile is selected by branch, switching branches switches the
profile, and records follow it (§5).

The one exception is `default`: asked for against a Farmfile without
any `[profile.…]` sections, it means "no profile", and effects run as
before. An orchestrator that always passes `--profile default` when no
profile was chosen keeps working with Farmfiles that never adopted
profiles. Against a Farmfile that declares profiles but no `default`,
it is refused like any undeclared name.

A Farmfile without `[profile.…]` sections and with no profile asked for
(or `default`) behaves as before this ADR: farm used purely as a runner
needs no profiles. Refusal only affects Farmfiles that declare profiles,
map some branches and leave the rest without a `default`; declaring
`default` is how a project lets every run deploy.

### 4. What effects see, and what operations do not

For effects, and their probes, farm adds the profile's `env:` values and
`FARM_PROFILE=<name>` to the environment. Profile `env:` values override
`[env]` and the caller's environment, as `[env]` does; reserved `FARM_*`
variables still win. A value the caller should be able to choose is
declared bare (`REGION`).

**Where secret values come from.** From the caller's environment, or
from a `.env` file that git does not track. The workspace `.env` is an
established place for a developer's local tokens and stays one; the risk
is a committed one. So a declared secret whose value comes from a `.env`
that git tracks is an error ("KUBE_TOKEN comes from a committed .env").
On a build agent the `.env` is part of the checkout, so this is exactly
the case that keeps a committed token from reaching it. Without git,
farm cannot tell and accepts the file. Variables already set by the
caller still win over `.env`, as today.

**Checked before the run.** farm checks that every `secret:` name of the
active profile is set and non-empty, if the plan contains an effect that
is not refused. A missing secret fails the run before anything executes
("profile production needs KUBE_TOKEN"). A dependency that already ran
must not be the reason a deploy fails halfway. The check also applies
when a record would let the effect be skipped: whether it is skipped is
only known during the run (a probe, a record replaced in between), and
probes usually need the same credentials.

**Operations get none of it**: no profile `env:`, no `FARM_PROFILE`, and
the declared `secret:` names are removed from their environment even
when the caller set them. This keeps builds profile-independent and
keeps deploy tokens out of build steps by accident. It is not a security
boundary: operations run as the same user on the same machine, and can
read whatever that user can (like `--no-effects`, ADR 0002 §5).

### 5. Keys, records and the manifest

- The profile name is part of an effect's **slot**: records for
  `development` and `production` never replace or satisfy each other.
- The profile's `env:` values (literal and captured) are part of the
  effect's declared environment, which is part of both the key and the
  slot (ADR 0002 §3): a changed `DEPLOY_URL` is another place, so it
  deploys there, and the record for the old URL stays in its own slot.
- Secret values are in neither. Rotating a token does not redeploy.
- Declared secrets are never captured into `manifest.json`, whatever
  their name. The manifest already leaves out names that look like
  credentials; a secret named `FARM_DB_PW` would otherwise be recorded
  as a digest. No hash of a secret is written to `.farm/`.
- Operation keys do not change: the profile is not part of them.

### 6. Masking

farm replaces the values of the active profile's secrets with `***` in
everything it writes to its logs and the terminal. Values shorter than
four characters are not masked (they would mask unrelated text); farm
warns about them.

The interactive (PTY) relay passes byte chunks, not lines, and a secret
can be split across two chunks. Masking there keeps a carry-over of the
longest secret's length minus one byte before writing. Masking is best
effort, as in any CI: a script that encodes, splits or transforms a
secret defeats it. A process that drives farm gets farm's output
already masked.

### 7. `farm plan --format structure`

Schema 4 adds the profile names, sorted:

```json
"profiles": ["development", "production"]
```

Branch patterns, `env:` values and secret names stay out: an
orchestrator needs to offer and check names, not to know where a
project deploys or which secrets it uses. It can always pass
`--profile` itself.

### 8. Not in scope

- **Fetching secrets.** farm does not talk to a vault or a password
  manager. The caller provides the values: a service's environment on a
  build agent, an injected CI variable, or a deliberate step on a
  terminal (`export`, `op run -- farm run deploy`, an untracked `.env`).
  A `secret_cmd:` field (a credential helper per secret) can be added
  later if needed.
- **Who may deploy where.** Keeping production credentials away from
  machines and people that run development builds is the user's
  responsibility. farm only refuses unclear selections, committed and
  missing secrets.

## Consequences

- One `deploy` effect serves every place it lands; dependent goals stay
  single.
- A terminal and a build agent choose the same profile for the same
  branch, from the same Farmfile.
- Builds stay cacheable across profiles: build once, apply with any
  profile. A step that needs a profile setting to produce its result
  (rendering manifests with `DEPLOY_URL`) belongs into the effect, or
  the setting is a variant.
- Farmfiles that declare profiles refuse effects on unmapped branches
  until a profile is chosen. That is intended: no default, and certainly
  not production.
- Adding profiles to an existing Farmfile changes every effect's slot:
  each effect runs once more under its profile.
- A leftover `FARM_PROFILE` or `FARM_BRANCH` no longer redirects a
  deploy; overriding the mapping takes `--profile`.
- New concepts to document: profile, `secret:`, `FARM_PROFILE`,
  `FARM_BRANCH`, Farmfile version 2.
- Farmfiles with profiles need a farm version that has them; older ones
  refuse `version: 2` instead of deploying without the profile.

## Alternatives considered

- **Variants for deploy targets.** Rebuilds per target; mixes build and
  apply (see Context).
- **`.env.<profile>` file layering** (`.env`, `.env.production`,
  `.env.production.local`). Familiar from web frameworks, but it puts
  settings in files farm cannot check, invites committing a `.local`
  file with tokens, and keeps the branch mapping elsewhere. Tools that
  read such files themselves still can: effects get `FARM_PROFILE`.
- **Forbidding secrets from `.env` entirely.** Safer on paper, but `.env`
  is where developers already keep local tokens; forbidding it pushes
  them to `export` lines in shell profiles, which are less visible. A
  committed `.env` is the actual risk and is refused.
- **`FARM_PROFILE` overriding the branch mapping.** One forgotten
  `export` would send later deploys on any branch to that profile.
- **Selecting by the pull request's target branch.** Every pull request
  into `master` would deploy with production settings.
- **A committed "active profile" file per branch.** The first merge from
  `dev` into `master` carries the wrong selection over.
- **A secrets operation** (`[.secrets]` that others depend on). Secrets
  are not a step in the build graph, and its output would have to pass
  through farm's environment to every later step.
- **First match wins for overlapping branch patterns.** Order in a file
  then decides where a deploy lands; an error is clearer.
- **The only profile is the default.** Convenient, but a project's only
  profile is often `production`: every laptop and every development
  branch would deploy there without anyone choosing it. It would also
  override the profile's own `branches:`, and adding a second profile
  would turn unmapped branches from deploying into refusing. A declared
  `default` profile says the same thing explicitly.
- **An implicit `default` profile** (valid without a section, as for
  variants). A Farmfile with profiles but no `default` would then deploy
  on every unmapped branch with no settings and whatever the caller's
  environment holds. A wrong variant builds differently; a wrong profile
  deploys somewhere else. It would also flip which case needs syntax:
  "every other branch deploys" would be free, and "only mapped branches
  deploy" would need a new opt-out. Omission should give the safe
  behaviour. The refusal message names the fix (`[profile.default]`).
- **Calling the fallback `local`.** It also applies on build agents for
  unmapped branches, where "local" is misleading; `default` matches the
  variant rule.
- **Skipping `[profile.…]` in older farm versions** (as unknown sections
  are today). They would deploy without the profile; `version: 2` makes
  them refuse.

## Rollout

1. Parser: `version: 2`; `[profile.<name>]` with `branches:`, `env:`,
   `secret:`; name checks (secrets outside `secret:`, reserved names,
   case-insensitive on Windows); `--strict` handling. **Done.** `env:`
   values may now hold letters, digits and `_ - . : / @ % + = ~` (URLs,
   paths, flags), for operations too. Characters a shell interprets
   (`$`, quotes, backticks, `;|&<>`, parentheses, braces, globs, `#`,
   whitespace) are refused: farm never expands a value, and a script
   that uses one unquoted cannot be tricked into running a command.
   Profiles and operations share one header grammar
   (`[<keyword>.<name>]`) and one section-body loop (blank lines,
   comments, unknown fields, invalid values); a bad name after
   `[profile.` is a syntax error, not an unknown section.
2. Selection: `--profile`, branch (git, `FARM_BRANCH` when detached),
   `FARM_PROFILE` as fallback, then `default`; `--profile default`
   against a Farmfile without profiles; ambiguity and contradiction
   refusals; `.env` deny list; shown by `farm plan` / `farm run`.
   **Done.**
3. Effects: refusal without a declared profile, environment for effects
   and probes, secret check before the run (including the tracked-`.env`
   check), secrets removed from operations. **Done.** A run that contains
   an effect fails before anything executes when the selection is
   refused. Operations get exactly farm's environment map (inherited
   variables are cleared first), so a removed secret cannot come back.
4. Keys, records, manifest: profile in the slot, profile `env:` in the
   declared environment, secrets excluded from manifest capture.
   **Done.**
5. Masking in farm's log and terminal output, with carry-over in the PTY
   relay. **Done.** The relay holds back only an end of a chunk that can
   start a secret, so prompts still show at once.
6. Structure schema 4 with `profiles`. **Done.**
7. README: profiles section, the deploy example with two profiles.
   **Done.**

TODO: decide whether `branches:` should also match tags (`tags:`), for
release builds started from a tag.
