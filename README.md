<div align="center">
   <img src="assets/Farmland_Logo_only_parts_plain.svg" alt="farm" width="116" height="116" />
</div>
<div align="center">
   <div><h1>Farm - Build Execution Runner</h1></div>
   <div><h3>with Simple Dependency System and Caching</h3></div>
</div>

`Farm` is an intuitive command-line interface for executing build operations defined in TOML-like `Farmfile`.
A simple dependency system maps the stages into a dependency tree and the execution plan can be visualized as a graph.
A execution context is managed by `farm` and provides a unified logging system.
`Farm`'s effective and simple cache system gives the possibility to skip stages when nothing has changed.
It basically acts as a **streamlined wrapper between the User and the CI.**

## Architecture Overview

```
┌──────────────────────────────────────────────────────────────────────────────┐
│                              farm CLI                                        │
│                                                                              │
│   ┌─────────────────┐    ┌─────────────────┐    ┌─────────────────────────┐  │
│   │   CLI Parser    │    │  Plan Builder   │    │   Execution Engine      │  │
│   │   (clap)        │───▶│  (vendor/parse) │───▶│   (farm/engine.rs)      │  │
│   └─────────────────┘    └─────────────────┘    └───────────┬─────────────┘  │
│                                                             │                │
│   ┌─────────────────┐    ┌─────────────────┐                │                │
│   │   Farmfile      │    │   Dependency    │                ▼                │
│   │   Reader        │───▶│   Graph (DAG)   │    ┌─────────────────────────┐  │
│   └─────────────────┘    └─────────────────┘    │  Work Executor          │  │
│                                                 │   • Spawn processes     │  │
│   ┌─────────────────┐    ┌─────────────────┐    │   • Stream output       │  │
│   │   Variant       │    │   Environment   │    │   • Handle signals      │  │
│   │   Resolver      │───▶│   Manager       │───▶│   • Log results         │  │
│   └─────────────────┘    └─────────────────┘    └─────────────────────────┘  │
│                                                                              │
└──────────────────────────────────────────────────────────────────────────────┘
                                      │
                                      ▼
                          ┌─────────────────────┐
                          │   Build Artifacts   │
                          │   • Logs            │
                          │   • Outputs         │
                          └─────────────────────┘
```

## Data Flow

1. **Parse CLI** - Parse command-line arguments and resolve Farmfile path
2. **Load Farmfile** - Read and parse the Farmfile (TOML-like syntax)
3. **Build Plan** - Construct dependency graph and resolve variants
4. **Execute DAG** - Execute stages in topological order
5. **Stream Output** - Show real-time build output (unless `--silent`)
6. **Report Results** - Display final build status and timing

## Overview

Farm reads a `Farmfile` that describes build operations with their dependencies.
By calling Farm with a goal it executes all dependent operations in the correct order based on the dependency graph.
Simple cache declarations are used to determine if the step needs to be called or can be skipped entirely.
From the principle its like a Makefile with defined goals, which can be called from Farm Buddy in the Farmland Project.

## Installation

### Install the binary CLI from farmland.rocks

The installer drops farmland stack (farm, farm-buddy, and farm-keygen) into `~/.farmland/bin/` and prints a one-line `PATH` update for your shell.
No sudo, no admin — binaries live under your home directory.

UNIX/Linux

```bash
curl -fsSL https://dl.farmland.rocks/install | sh
```

Windows Powershell

```bash
irm https://dl.farmland.rocks/install.ps1 | iex
```

Windows Cmd

```bash
powershell -ExecutionPolicy Bypass -Command "irm https://dl.farmland.rocks/install.ps1 | iex"
```

Prefer reading the script first?

```bash
curl -qL https://dl.farmland.rocks/install.sh | less
```

### Install from source

If you want to instal it from source, just clone the project and do cargo install.

```bash
cargo install --path .
```

## Usage

### Start a project

`farm init` writes an example `Farmfile` and adds `.farm/` to
`.gitignore` next to it. The example has the goals `build`, `test`,
`deploy` and `clean`; `deploy` is an [effect](#effects) with a probe (a
stand-in that copies the build to `deployed.out`), and the comments explain
caching, effects, probes and profiles. It never overwrites an existing
Farmfile.

```bash
farm init              # annotated example
farm init --minimal    # just the starting template, no comments
farm init --stdout     # print the example, write nothing
farm init -f Farmfile.ci
```

The example always matches the format of the installed farm version, so it
doubles as a syntax reference: `farm init --stdout` in an existing project
shows the current form. farm does not scan projects; for an existing
Makefile or `package.json`, write operations that call it
(`work: make test`, `work: npm run build`).

### Farmfile Format

A Farmfile starts with `version: 1` (`version: 2` when it declares
[profiles](#profiles), `version: 3` when a goal
[lists several operations](#goals)) and is composed of sections. Operations
(`[.<name>]`, long form `[operation.<name>]`) declare the work and its
dependencies; the other sections are optional.

```toml
version: 1

# Variants you can build for (selected with --variant).
[variant]
debug
release

# Target platforms this project can build (selected with --target).
# Optional: without it, the only target is this machine.
[target]
linux-x86_64
macos-aarch64
windows-x86_64: linux-x86_64

# Environment variables injected into EVERY operation's command.
[env]
NODE_ENV=production
RUST_LOG=warn

# The Farmfile's public interface: goal names mapped to operation labels.
# A bare name exports the operation of the same name (`prepare: prepare`).
[goal]
build: build_app
test: run_tests
prepare

[operation.prepare]
work: mkdir -p build

[.build_app]
help: Build the app in debug mode
variant: debug
after: prepare
input:
    src/**/*.rs
    Cargo.toml
    Cargo.lock
    !src/generated/**
output: target/debug/app
env: RUSTFLAGS
work: make build VARIANT=debug

[.run_tests]
help: Run the test suite
after: build_app
work:
    cd tests
    ./setup.sh
    make test
```

Section reference:

| Section | Purpose |
|---------|---------|
| `[variant]` | Build variants selectable via `--variant` |
| `[target]` | Target platforms and the hosts that can cross-build them (see [Targets and hosts](#targets)) |
| `[env]` | Env vars set for all operations (see [`[env]` Section](#env-section)) |
| `[goal]` | The public interface: goal names → one or more operation labels (see [Goals](#goals)); a bare name exports the operation of the same name. Build agents (`--goals-only`) can run goals only; other operations are internal |
| `[cache]` | Global cache config (see [`[cache]` Configuration Section](#cache-configuration-section)) |
| `[profile.<name>]` | Settings and secrets effects run with: `branches:`, `env:`, `secret:` (see [Profiles](#profiles); needs `version: 2`) |
| `[.<name>]` / `[operation.<name>]` | An operation: `work:`, `after:`, `help:`, `input:`, `output:`, `env:`, `variant:`, `requires_host:` (see [Operations](#operations)) |

### Commands

```bash
# Show the parsed default Farmfile (no subcommand defaults to `plan`)
farm

# Run a goal (and its dependencies)
farm run build

# Run an internal operation directly (warns: it is not exported as a goal)
farm run build_app

# Accept goals only, as build agents do (an operation name fails)
farm run --goals-only build

# Run with a specific variant
farm run build --variant debug

# Build for another target platform (listed in the Farmfile's [target] section)
farm run build --target linux-x86_64-musl

# Which targets does the Farmfile declare, and which can this machine build?
farm targets

# Use a specific Farmfile
farm run build -f Farmfile.dev

# Run only the goal, skipping dependencies
farm run build --only

# Run with verbose (debug) logging
farm run build --verbose

# View the build plan: each goal with what it runs first, and cache flags
# (`io` = cached, `i-` = runs when inputs change, otherwise always runs,
# `e`/`ep` = effect, without/with probe)
farm plan

# View plan in DOT format for visualization
farm plan --format dot | dot -Tpng > plan.png

# Get the latest log
farm log

# List the logs currently saved
farm log -l
```

### <a id="goals"></a>Goals

`[goal]` names what a Farmfile can do. A goal points to an operation, or with
`version: 3` to several:

```ini
version: 3

[goal]
build:  build_app
deploy: deploy_linux, deploy_windows
lint

[effect.deploy_linux]
after: build_app
work: ./deploy.sh linux

[effect.deploy_windows]
after: build_app, sign
work: ./deploy.sh windows
```

- **Order.** The operations run in the order listed, each after what it
  requires (`after:`). Here: `build_app`, `deploy_linux`, `sign`,
  `deploy_windows`. Anything needed twice runs once. If an operation requires
  a later one in the list, `after:` wins; `farm plan` shows the resulting order.
- **The list is not a dependency.** `farm run deploy_windows` does not run
  `deploy_linux`. Use `after:` when one operation needs another.
- **Failure.** The run stops at the first operation that fails.
- **`--only`** runs every listed operation, in order, without what they require.
- **Entries are operations**, never other goals, comma-separated on one line.
  Unknown operations, an operation listed twice and a goal declared twice are
  errors.
- **One machine.** A goal runs on one host. If its operations have
  `requires_host:` patterns that exclude each other, no machine can run it:
  `farm plan` and `farm run` warn, and `--strict` makes it an error. Put such
  work in separate goals.

### <a id="operations"></a>Operations

`[.build]` and `[operation.build]` are the same operation; the short form just
drops the keyword. Fields:

| Field | Meaning |
|-------|---------|
| `work: <cmd>` | One shell command. Repeatable; each `work:` runs in its own shell, in order. Indented lines below it are folded into the command (joined with a space). |
| `work:` + indented lines | Nothing after `work:` (same shape as multi-line `input:`/`output:`): every following indented (or blank) line, de-indented, runs as **one** script with `sh -e` — `cd` carries over, and the first failing line fails the operation. The block ends at the first unindented line. Use shell `#` comments inside it. |
| `after: a, b` | Operations that must run first (or one per indented line). |
| `help: <text>` | One-line description, shown in `farm plan` (`goal -> operation  # text`) and in shell completion. |
| `input:` / `output:` | Glob patterns (comma-separated or one per indented line). A `!` prefix excludes: a file is selected if it matches an include and no exclude, e.g. `!firmware/**`. `!dir/` is short for `!dir/**`. A list of only excludes is an error. Note `*` does not cross `/`; use `dir/**/*` for all files below `dir`, or the shorthand `dir/` (a trailing `/` means everything below the directory, at any depth; the root `/` alone is not expanded). |
| `env: KEY, KEY=value` | Env that is part of the cache key (see [Operation Cache](#operation-cache-system)). It does **not** set anything: `KEY=value` puts that value into the key, a bare `KEY` the caller's current value. Values follow the [value rules](#env-values). |
| `requires_host: <pattern>` | The host this operation needs, e.g. `macos-*`. A run that includes it fails before anything runs on another host (see [Targets and hosts](#targets)). |

In `input:` and `output:`, `${FARM_TARGET}` is replaced by the run's target
platform, so each target's files get their own path:
`output: dist/${FARM_TARGET}/app`. It is the only expansion; any other `$`
in a pattern is an error.

Farmfile comments (`//`, `#`) are whole-line only.

### <a id="effects"></a>Effects: deploy, publish

An operation that changes the world outside the workspace is declared as an
**effect** with `[effect.name]` (there is no short form). Effects are never
cached. Instead:

- An effect that is **done** is skipped, whether it is requested directly
  (`farm run deploy`) or pulled in as a dependency (`farm run postflight`
  with `postflight` `after: deploy`). It counts as done when this farm
  context ran it before for the same key (a **record**, like a cache hit),
  or when its **probe** says so. `--no-cache` ignores records and runs it
  anyway, e.g. after a rollback done outside farm.

```ini
[effect.deploy]
after: b
input: b.guard              # the effect's key: deploying other inputs is a new deploy
env: DEPLOY_ENV             # staging and prod are different keys
work: ./deploy.sh
probe: ./deployed-version.sh   # optional: exit 0 = deployed, 1 = not

[.postflight]
after: deploy               # the chain stays intact
work: ./smoke.sh
```

`farm run deploy` followed by `farm run postflight` deploys once. If
`b.guard` changed in between, or this machine never deployed (a fresh
checkout, another build agent) or a provided probe function says no, the deploy is not done, so `farm run postflight` deploys first and then runs the smoke test.
A run never fails just because an effect has not run yet.

| Effect | What farm does |
|---|---|
| done (record or probe) | skips it |
| not done | runs it |
| `--no-effects` / `FARM_NO_EFFECTS=1` | refuses every effect, even a requested one |

**Parallel runs.** When several goals pull in the same effect, running them
at the same time (for example as parallel pipeline stages) can run the
effect twice at once. Separate farm runs cannot synchronize that, so farm
only warns: `farm plan`, and `farm run` when not at a terminal, print a hint
naming the goals. Make
such an effect safe to run concurrently (a lock, idempotent steps), or run
it once before the goals that need it.

Records live in `.farm/effects/` (farm writes `.farm/.gitignore` so they are
never committed). A record is removed before its effect runs and written only
on success, so a failed or cancelled deploy runs again next time. Concurrent
runs in one workspace share the records under a file lock; runs in other
checkouts or on other machines are not seen. farm keeps dependencies and
effects in order, it is not a distributed state manager: effects that can run
from several places at once must be idempotent or guard themselves, and a
probe is how farm sees their result.

**Probes** reconcile against the real state, like a Terraform plan: with a
probe, even `farm run deploy` only deploys when the probe says the system is
not in the expected state, and after deploying farm runs the probe again and
fails the effect if it still says no. The probe gets `FARM_EFFECT` (the
label) and `FARM_EFFECT_KEY` (the key) and must be read-only. Exit `0` means
satisfied, `1` not satisfied, anything else fails the run. A probe is also
the only way an effect done on another machine, or by hand, counts as done:
records belong to one workspace (shared by its farm contexts) and are never
imported.

`--no-cache` ignores records but still runs probes, so an effect without a
probe runs again. Files a deploy script reads by itself (a sourced env file)
belong in `input:`, so a change to them changes the key. The key also
covers the effect's `work:`, `probe:`, `after:`, `env:` values and the
`[env]` globals, so changing any of them redeploys; `output:`, `help:`,
comments and other operations do not. An effect without `input:` runs
only when its definition changes, and farm warns about it. `--no-effects`
guards against **accidents** (a verify job that would deploy), not a
security boundary: `work:` runs arbitrary code either way. See
[ADR 0002](docs/adr/0002-effect-operations.md).

### <a id="profiles"></a>Profiles

A variant shapes how something is **built**; a profile is the set of
settings an effect **applies** it with: a local minikube, staging,
production. One `deploy` effect then serves every place it lands.

```toml
version: 2

[profile.production]
branches: master, release/*
env: DEPLOY_URL=https://k8s.prod.example.com
secret: KUBE_TOKEN

[profile.development]
branches:
    dev/*
    feature/*
env: DEPLOY_URL=https://k8s.staging.example.com

[profile.default]             # anything else, and checkouts without git
env: DEPLOY_URL=https://minikube.local
```

| Field | Meaning |
|---|---|
| `branches:` | branch globs: `*` within one path segment, `**` across `/` |
| `env:` | settings for effects: `NAME=value` **sets** `NAME` in every effect's environment; a bare `NAME` keeps the caller's value. Both go into the effect's key. Values follow the [value rules](#env-values) |
| `secret:` | names of variables the caller provides (tokens, passwords); never set in the Farmfile. See [Secrets and masking](#secrets) |

**Selection**: `--profile <name>` wins. Otherwise the current git branch
selects (`FARM_BRANCH` only when HEAD is detached, as on build agents),
then `FARM_PROFILE` for a branch no profile maps, then the declared
`default`. A branch two profiles match, a `FARM_PROFILE` or `FARM_BRANCH`
that contradicts the checkout, a name the Farmfile does not declare, or no
profile at all refuses effects; the run fails before anything executes.
A run without effects needs no profile, and a Farmfile without profiles
works as before. `farm plan` shows which profile `farm run` would use.

#### <a id="process-env"></a>What reaches an operation's and an effect's process

A command farm runs gets exactly the environment farm builds for it,
nothing inherited past it. Later rows override earlier ones:

| # | Source | Operations | Effects and probes |
|---|---|---|---|
| 1 | the caller's environment (shell, CI, build agent), plus an untracked `.env` for variables the caller did not set | yes | yes |
| 2 | `[env]` section | yes | yes |
| 3 | profile `env:` literals (`NAME=value`) | **no** | yes |
| 4 | reserved `FARM_*` variables (`FARM_GOAL`, `FARM_TARGET`, …) | yes | yes |
| 5 | `FARM_PROFILE` (the active profile's name) | **no** | yes |
| 6 | `FARM_EFFECT`, `FARM_EFFECT_KEY` | no | probes only |
| − | declared `secret:` names, of any profile | **removed** | removed, except the active profile's own |

So with `production` active, a deploy sees `DEPLOY_URL=https://k8s.prod.example.com`,
`FARM_PROFILE=production` and `KUBE_TOKEN` from the caller; the build step
before it sees none of the three, even if the caller exported
`KUBE_TOKEN`. Builds are therefore the same for every profile and cached
across them. This guards against accidents, not against a hostile build
step: operations run as the same user on the same machine.

An operation's or effect's own `env:` line never sets anything; it only
decides what goes into the cache or effect key.

#### <a id="env-values"></a>`env:` values

farm passes values on literally and never expands them (`$HOME` stays
`$HOME`). A value may contain letters, digits and `_ - . : / @ % + = ~`:
enough for URLs, paths, versions and flags
(`https://user@host:6443/api`, `-O2`, `1.75`). Characters a shell would
interpret are refused when the Farmfile is read: `$`, quotes, backticks,
`\`, `;`, `|`, `&`, `<`, `>`, parentheses, braces, `*`, `?`, `#` and
whitespace. `,` separates values on one line. A value that needs more (a
query string, spaces) belongs in the script that uses it, or in
`[env]`, whose values are literal to the end of the line.

#### <a id="secrets"></a>Secrets and masking

`secret:` names the variables a profile needs but the Farmfile must never
contain. Declaring them does four things:

1. **Required**: before a run that contains an effect starts, farm checks
   that every secret of the active profile is set and not empty
   (`profile production needs KUBE_TOKEN`). Nothing has run yet when this
   fails.
2. **Masked**: farm replaces the values of declared secrets with `***`
   in everything it prints and writes to its logs, including a secret a
   deploy script echoes by accident, and in interactive (terminal) mode,
   where output arrives in pieces. Values shorter than four characters
   are not masked (they would hide unrelated text); farm warns about
   them. Masking is best effort, as in any CI: a script that encodes,
   splits or transforms a secret defeats it.
3. **Kept to effects**: removed from every operation's environment (see
   the table above), and from effects of other profiles.
4. **Kept out of farm's files**: never part of a cache or effect key,
   records or `manifest.json`, not even as a hash. Rotating a token does
   not redeploy.

Secret values come from the caller: the environment of a build agent, a
CI variable, an `export` or `op run -- farm run deploy` on a terminal, or
a `.env` that git does not track. A secret taken from a `.env` that git
tracks fails the run: a committed token would reach every checkout. A
secret name may not appear in `[env]`, any `env:` or `[cache]`, which
would put it into the Farmfile or a key. farm does not fetch secrets from
a vault itself.

**Records** are kept per profile: deploying with `development` never marks
`production` as deployed. See [ADR 0003](docs/adr/0003-profiles.md).

### <a id="targets"></a>Targets and hosts

A build is identified by **goal × variant × target**. The *target* is the
platform a build produces; the *host* is the machine it runs on, detected
by farm. Both are platform names: `<os>-<arch>[-<abi>]`, lowercase, e.g.
`linux-x86_64`, `linux-x86_64-musl`, `macos-aarch64`, `wasi-wasm32`. The
spelling follows Rust's `std::env::consts`, but the names are not compiler
triples, and new ones need no farm release. `amd64`/`x64`, `arm64`,
`darwin`/`osx` and `win` are accepted and normalized.

```toml
[target]
linux-x86_64
linux-x86_64-musl
macos-aarch64
macos-x86_64:   macos-aarch64
windows-x86_64: linux-x86_64
wasi-wasm32:    linux-*, macos-*
```

Each line is a target, optionally followed by the extra hosts that can
cross-build it (`*` is allowed for a part: `linux-*`, `*-aarch64`, `*`).
The native host is always allowed and never listed. A build is *native*
when the host's os and arch are the target's; the abi is ignored, so
`linux-x86_64-musl` is native on `linux-x86_64`.

- **No `[target]` section:** the only target is the host. `--target` other
  than the host is an error.
- **`[target]` present:** `--target` must be one of the listed names.
  Without `--target`, farm builds the one listed target that is native to
  this host; if none or several are, it stops and lists the choices.
- **Hostless targets** (`wasi-wasm32`, `none-thumbv7em`, or a project's own
  name) have no native host, so they must list the hosts that build them.
- **`requires_host:`** on an operation is a check, not a filter: if a run
  includes the operation and the host does not match, the run fails before
  any operation runs.

Every check happens before anything runs:

```text
$ farm run build --target linux-x86_64        # on a Mac
❌ linux-x86_64 cannot be built on macos-aarch64 (allowed hosts: linux-x86_64)

$ farm targets
host: macos-aarch64
  linux-x86_64         not on this host (allowed: linux-x86_64)
  macos-aarch64        native
  macos-x86_64         cross (allowed: macos-aarch64)
```

farm does not know any compiler: it passes the names to the operations
(`FARM_TARGET`, `FARM_TARGET_OS` … see [Environment
Variables](#environment-variables)), and the project's scripts map them to
their tools (a Rust triple, a Docker platform, …):

```toml
[.build_app]
input: src/**, Cargo.toml, Cargo.lock
output: dist/${FARM_TARGET}/app
work:
    case "$FARM_TARGET" in
      linux-x86_64)  t=x86_64-unknown-linux-gnu ;;
      macos-aarch64) t=aarch64-apple-darwin ;;
    esac
    cargo build --release --target "$t"
    mkdir -p "dist/$FARM_TARGET" && cp "target/$t/release/app" "dist/$FARM_TARGET/"
```

The target and the host are part of every cache key, so one workspace keeps
all targets warm instead of overwriting one output path.

### <a id="farmfile-compatibility"></a>Compatibility: unknown content is ignored

So that a newer Farmfile still runs on an older `farm` (and the other way
round), content the parser does not know is **skipped with a warning** instead
of failing the parse:

- unknown sections (`[secrets]`) up to the next `[...]` header
- unknown fields in an operation or `[cache]` (`timeout: 5m`), including their indented lines
- unrecognised lines anywhere else

```text
warning: Farmfile has 1 unrecognised part(s), ignored (use --strict to fail):
  Farmfile:9: unknown field 'timeout' in operation 'build'
```

Typos are not guessed at: a misspelled `afetr:` is an unknown field, so the
dependency is dropped and reported. Use `--strict` (or `FARM_STRICT=1`) in CI
and tests to turn every warning into an error. `farm plan --format structure`
counts them in `unrecognised` (without their text).

Still hard errors: a missing or unsupported `version:`, a **known** field with
an invalid value (`after: @@bad`, an empty `work:` block), and semantic errors
(dependency cycles, unknown `after:` operations, duplicate operations, goals
pointing to unknown operations or declared twice).

### Structure output for tools

`farm plan --format structure` prints one line of JSON with the names a
Farmfile declares, for tools that schedule goals:

```json
{"schema":5,"farmfile_hash":"sha256:…","variants":["debug","release"],"targets":[{"name":"linux-x86_64","hosts":[]},{"name":"windows-x86_64","hosts":["linux-x86_64"]}],"goals":[{"name":"build","requires_host":[],"effects":[]},{"name":"deploy","requires_host":["macos-*"],"effects":["deploy"]}],"effects":[{"name":"deploy","probe":true}],"profiles":["default","production"],"unrecognised":0}
```

- Names only: other operations, dependencies, `help:` texts, commands,
  probe commands, environment and skipped content stay out, so no free
  text from the Farmfile leaves the machine that parsed it.
- A goal's `effects` lists the effects it runs, itself or as
  dependencies. The top-level `effects` lists each of them once, with
  whether it has a `probe:`. A scheduler uses them to place goals that
  change the outside world and to spot goals that share an effect.
- `profiles` lists the profile names, so a scheduler can offer them and
  pass `--profile`. Branch patterns, settings and secret names stay out.
- `targets` is empty without a `[target]` section. A goal's
  `requires_host` lists the patterns of every operation it runs, with its
  dependencies; a host must match all of them. Host lists and
  `requires_host` are reported, never evaluated, so the output does not
  depend on the machine that produced it.
- `schema` changes whenever the output for the same Farmfile can change;
  `farmfile_hash` identifies the Farmfile bytes.
- Untrusted input is bounded: Farmfiles over 256 KiB are refused before
  they are read; goal and variant names must match `[A-Za-z0-9_-]{1,128}`,
  targets and host patterns the platform grammar, at most 1024 of each.
- `farm plan` only parses: it never runs `work:` or anything else from the
  Farmfile, in any format.

### Parser robustness

The Farmfile parser is fuzzed with
[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer), feeding it
arbitrary input and treating any panic, or any input taking longer than
2 seconds, as a failure. Latest results (December 2026):

| Measure | Result |
| --- | --- |
| Inputs parsed | 12.2 million in 10 minutes (~20,000/s) |
| Code edges covered | 3,066 |
| Corpus kept | 4,725 distinct inputs |
| Panics / slow inputs | none |
| Peak memory | 58 MB |

What fuzzing found and what was fixed:

- **Panic on non-ASCII text near a parse error** (found in the first run,
  after ~190 inputs): the error message cut its context window through a
  multi-byte character. Fixed by moving the window to character
  boundaries, with a regression test.
- **Quadratic time on many skipped sections or fields**: a 256 KiB
  Farmfile took up to 16 s to parse. Fixed by computing line numbers in
  a single pass; every worst case now parses in milliseconds.

Large inputs are covered by a separate test: seven worst-case shapes at
the 256 KiB limit (one long line, many operations, many unknown sections or
fields, many variants, a deep `after:` chain, an unterminated continuation)
must each parse in under 2 seconds. Fuzzing mostly explores smaller inputs.

Fuzzing is evidence, not proof: it shows that a large, coverage-guided
search found no crash, not that none exists. To run it yourself (nightly
toolchain):

```bash
cargo +nightly fuzz run parse_plan fuzz/corpus/parse_plan -- \
  -max_len=262144 -timeout=2 -max_total_time=600
```

On macOS, add `-s none` after `run` if the fuzzer hangs at start-up
(AddressSanitizer incompatibility). The parser has no `unsafe` code, so
the panic and time checks still apply.

### <a id="env-section"></a>`[env]` Section

The `[env]` section declares environment variables that are injected into the
command environment of **every** operation. Values are literal — everything
after the first `=`, so they may contain `:`, `=`, spaces, or `#`:

```toml
[env]
NODE_ENV=production
API_URL=https://api.example.com/v1
GREETING=hello world
```

Precedence: `[env]` values **override** the caller's shell environment, but the
reserved `FARM_*` variables farm injects per run (e.g. `FARM_GOAL`,
`FARM_VARIANT`) always win. `[env]` values are part of every operation's
cache key: changing one re-runs cached operations. Other variables count only
when declared via an operation's `env:` line or `[cache] env_key`.

## Local Development Flow

### Simple Build (Most Common)
```bash
cd myproject
farm run build                    # Execute build, creates logs and manifest
```
No parcels created, no context needed. Fast iteration.

### Build Artifacts Location

Every run writes its own directory under `.farm/run/<build-id>/`, so running a
goal twice no longer destroys the first run's log. The build-id is generated per
run, or set explicitly with `--build-id` / `FARM_BUILD_ID`:

```
.farm/run/<build-id>/
├── log/
│   └── <name>_<variant>_<target>.log   # streamed build log (combined, default)
├── manifest.json                # build metadata (git commit, timing, stages)
└── work.json                    # used by `farm replay`
```

`<name>` is what you asked for: the goal, or the operation when you ran one
directly. The two are recorded separately, also when they share a name.

Output is **streamed into the log file line-by-line** as it arrives, so a build
in progress can be followed live. The on-disk log is plain text (ANSI colors
stripped); colors still show live on the console.

farm's own lines in the file carry a tag that is new for every run,
`[farm:1a2b3c4d] operation=build …`, and the file's first line names it. Step
output is written unchanged; a step cannot know the tag, so its output never
passes for farm's. `farm log` shows farm's lines as `[farm] …`, and puts a
note before any step line that only looks like one. The tag is a reading
aid, not a security boundary. It is only written to the log file;
farm's console output is unchanged.

Run history is bounded automatically: the last 5 runs per goal, variant and
target are kept, anything older than 7 days is discarded, and the most recent *failure*
always survives — the run you most likely want to read is the one plain
keep-the-last-5 would throw away.

These paths are internal and change between versions. Read them through
`farm log` rather than constructing them.

### Reading Run Logs

```bash
farm log                          # log of the most recent run, whatever the goal
farm log -l                       # list the saved logs
farm log build                    # log of the most recent `build` run (a goal or an operation)
farm log build --list             # recent `build` runs, newest first, numbered @0, @1, ...
farm log build@2                  # the `build` run 2 back (@2 alone: across all goals)
farm log 7d8e1a                   # a run by ID, or a unique prefix/suffix of it
farm log build --diff             # compare the last two runs
farm log build --diff @3          # compare the latest against @3 (or --against 3)
farm log 7d8e1a --diff 5d2f21     # compare two specific runs (5d2f21 = older side)
farm log build --follow           # follow a run as it executes
```

`--list` highlights each run's short ID (the tail of its build ID); with shell
completion enabled, `farm log <TAB>` offers recent runs by short ID with their
goal, status and time. `farm replay` accepts the same run forms.

Diffs are normalized first: timestamps, durations, run directory names and
progress-bar redraws are stripped, so what remains is what actually changed
between two runs. `--raw` shows the log exactly as stored, and `--only-output`
drops farm's own lines (those with the run's tag).

### Replay a Build

```bash
farm replay <goal>                # Re-run the most recent run of a goal
farm replay <build-id>            # Re-run a specific run
farm replay --dry-run <build-id>  # Show what would run
```

The argument may be a goal name, a build id, or a path to a run directory. A
replay is a new attempt: it gets its own run directory rather than overwriting
the run it replays, with `FARM_REPLAY_OF` recording where it came from.

### Contexts

Contexts isolate build state (e.g. one per git branch) so parallel builds on
the same machine don't collide.

```bash
farm ctx                       # print the current context name (like `git branch`)
farm ctx init                  # set up a context for the current branch (one-shot)
farm ctx branch list           # list branch contexts
farm ctx branch use <name>     # switch the active branch context
farm ctx run list              # list runs in the workspace
eval "$(farm ctx env)"         # export this context's FARM_* vars into your shell
```

`farm ctx env [name]` prints `FARM_CTX`, `FARM_CTX_DIR`, `FARM_MNT_DIR` and
`FARM_WORKSPACE` (the same workspace path operations get), and supports
`--format export|json|fish`. An exported `FARM_WORKSPACE` pins farm to that
workspace until it is unset. Run
`farm ctx --help` (and `farm ctx branch --help`, `farm ctx run --help`) for the
full surface.

## Environment Variables

farm reads these from the environment:

| Variable | Description |
|----------|-------------|
| `FARM_FARMFILE` | Default Farmfile path (overridden by `-f`) |
| `FARM_BUILD_ID` | Build ID for run isolation (default: goal name) |
| `FARM_CTX` | Active context name |
| `FARM_VARIANT` / `FARM_GOAL` | Default variant / goal |
| `FARM_STRICT` | `1`/`true`/`yes`: same as `--strict` (fail on unrecognised Farmfile content) |
| `FARM_NO_EFFECTS` | `1`/`true`/`yes`: same as `--no-effects` (refuse every [effect](#effects)) |
| `FARM_PROFILE` | [Profile](#profiles) for a branch no profile maps; never overrides the mapping (not from `.env`) |
| `FARM_BRANCH` | Branch for profile selection when HEAD is detached (not from `.env`) |
| `NO_COLOR` | Disable colored output (e.g. the `farm version` banner) |
| `RUST_LOG` | Logging level (e.g. `farm=info`, `farm::cache=debug`). Default: warnings and errors when stderr is not a terminal, off on a terminal |

During a run, farm also **sets** these for each operation's command
(plus anything from the `[env]` section, which cannot override them):

| Variable | Example |
|----------|---------|
| `FARM_GOAL` | `build` (the goal; not set when an operation is run directly) |
| `FARM_VARIANT` | `release` |
| `FARM_TARGET` | `linux-x86_64-musl` |
| `FARM_TARGET_OS` / `FARM_TARGET_ARCH` / `FARM_TARGET_ABI` | `linux` / `x86_64` / `musl` (empty if none) |
| `FARM_HOST` | `linux-x86_64` |
| `FARM_HOST_OS` / `FARM_HOST_ARCH` | `linux` / `x86_64` |
| `FARM_CROSS` | `1` for a cross build, `0` for native |
| `FARM_WORKSPACE`, `FARM_DIR`, `FARM_LOG_DIR` | paths of the workspace, `.farm/` and the run's log directory |
| `FARM_PROFILE` | effects only: the active [profile](#profiles) |

`FARM_TARGET` is the target platform, not the goal (that is `FARM_GOAL`).
A Farmfile without a `[target]` section that still reads `FARM_TARGET` gets
a warning, since it may have meant the goal. Operations run
**non-interactively** — their stdin is `/dev/null`, so a process that prompts
for input gets EOF and fails fast rather than hanging.

## CLI Options

(Global options; also accepted by `farm run`.)

| Option | Description |
|--------|-------------|
| `-f, --farmfile` | Path to Farmfile (default: `Farmfile`) |
| `--variant` | Variant to use for execution (default: `default`) |
| `--goal` | Goal to reach (a goal; an operation label runs with a warning) |
| `--goals-only` | Accept only goals from `[goal]`, never an operation directly (how build agents run farm) |
| `--target` | Target platform to build (default: the host, or the `[target]` entry native to it) |
| `--farm-dir` | Directory for runtime files (logs, cache) |
| `--build-id` | Build ID for run isolation (default: goal name) |
| `--silent` | Suppress real-time task output |
| `--log-output` | `file` (default), `file-split`, `stdout`, or `none` |
| `--split-streams` | Keep stdout/stderr separate (may reorder output) |
| `-1, --only` | Run only the goal's operations, skip their dependencies |
| `-n, --no-cache` | Bypass cache, always re-execute |
| `--clear-cache` | Delete the current context's (branch's) cache before the run; the run fills it again. Effect records stay |
| `--verbose` | Enable debug-level logging |
| `--strict` | Fail instead of warning on unrecognised Farmfile content (see [Compatibility](#farmfile-compatibility)) and on goals no machine can run (see [Goals](#goals)) |
| `--no-effects` | Refuse every [effect](#effects) in the run (env: `FARM_NO_EFFECTS`) |
| `--profile` | [Profile](#profiles) for effects; overrides the Farmfile's branch mapping |
| `-V, --version` | Print version (rustc-style) |
| `--only, -1` | Run only the goal's operations, skip their dependencies |
| `--no-cache, -n` | Bypass cache, always re-execute |
| `--clear-cache` | Delete this branch's cache before the run (effect records stay) |

## Subcommands

| Command | Description |
|---------|-------------|
| `farm run <goal>` | Run a goal and its dependencies |
| `farm plan` | Display the execution plan |
| `farm plan --format dot` | Output plan in DOT graph format |
| `farm plan --format structure` | Names only, as JSON, for tools (see below) |
| `farm init` | Write an example Farmfile and ignore `.farm/` in git (`--minimal`, `--stdout`) |
| `farm targets` | List the Farmfile's targets and which of them this host can build |
| `farm ctx` | Manage contexts (build-state isolation) — see [Contexts](#contexts) |
| `farm log [goal]` | Show, list or diff the logs of previous runs |
| `farm replay <goal\|build-id>` | Re-run a build from a preserved run directory |
| `farm cache [list]` | List cached operations (`farm cache` alone lists too) |
| `farm cache show <key>` | Show a cache entry by key prefix |
| `farm cache stats` | Show cache statistics |
| `farm cache clear` | Clear all cache entries |
| `farm cache remove <id>` | Remove entries by operation name or key prefix |
| `farm cache check <ops…>` | Check input/output declarations between dependent ops |
| `farm version` | Show the version banner |
| `farm completions <shell>` | Print the shell completion script (bash, zsh, fish, elvish, powershell) |

### Shell Completion

Goals and operations complete from the Farmfile in the current directory, with
their `help:` text as description (zsh, fish, powershell). The script calls back
into `farm` on every <kbd>Tab</kbd>, so it stays current with the Farmfile and
the installed version. Option values complete too, e.g. `--profile`, `--variant`
and `--target` from the Farmfile, and the choices of `--log-output` and
`--format`:

```bash
echo 'source <(farm completions bash)' >> ~/.bashrc
echo 'source <(farm completions zsh)'  >> ~/.zshrc
echo 'farm completions fish | source'  >> ~/.config/fish/config.fish
```

PowerShell: add `farm completions powershell | Out-String | Invoke-Expression`
to `$PROFILE`.

## Operation Cache System

Farm includes an cache system that **skips re-execution of stages when inputs haven't changed**. This  speeds up builds by avoiding redundant work.

### Purpose

The cache answers one question: **"Have the inputs to this stage changed since the last successful execution?"**

If not, execution is skipped entirely. The cache is local (per-workspace) and purely based on content hashing—it doesn't track timestamps, only actual file contents.

### Why Content Hashes, Not Timestamps?

Many build tools (like `make`) use file modification timestamps to detect changes. Farm uses **content hashing** instead. Here's why:

| Aspect | Timestamps | Content Hashes |
|--------|-----------|----------------|
| **Accuracy** | Can miss changes (same timestamp, different content) or false positive (touched but unchanged) | Always accurate—only actual content changes trigger rebuilds |
| **Git operations** | `git checkout`, `git rebase` change timestamps without changing content → unnecessary rebuilds | Content unchanged = no rebuild, regardless of timestamp |
| **Clock issues** | Network filesystems, VMs, containers can have skewed clocks | Clock-independent |
| **Build machines** | Different machines have different clocks → inconsistent behavior | Identical content = identical hash, anywhere |
| **Copying files** | Copy preserves content but may change timestamp | Hash stays the same |

**Trade-off:** Hashing requires reading file contents (I/O), while timestamps are just metadata. Farm mitigates this with:
- Parallel file hashing (using rayon for 10+ files)
- Only hashing files that match declared patterns

**Bottom line:** Content hashing is slower but **correct**. Timestamp-based caching is faster but prone to false positives and negatives that waste developer time debugging "why didn't it rebuild?" or "why did it rebuild everything?"

### What Makes a Stage Cacheable

A stage is skipped only if it declares `input:`. `input:` tells Farm which
files affect the result; `output:`, when declared, is what Farm re-hashes to
confirm a cache hit is still valid.

| Declared | `farm plan` | Behaviour |
|---|---|---|
| `input:` + `output:` | `io` | Cached: skipped while the inputs are unchanged and the outputs are still there, unchanged. |
| `input:` only | `i-` | Runs when the inputs change: skipped while the inputs are unchanged since its last successful run. For checks, tests, setup steps. |
| `output:` only | `-o` | Always runs. |
| neither | | Always runs. |

```toml
[operation.build]
input: src/**/*.rs, Cargo.toml, Cargo.lock
output: target/release/myapp
work: cargo build --release
```

**Without `input:`, the stage is uncacheable and always executes** — Farm can't
know what your command depends on unless you declare it. **Without `output:`,
only the inputs are checked**: Farm records each successful run and skips the
stage until its inputs (or its command, `env:` or variant) change. A failed run
records nothing, so the next run tries again. Use `--no-cache` to run it anyway,
or leave out `input:` for a stage that must run every time.

### The `output` Declaration

The `output:` field declares the files a stage produces. It is used to:
- **Gate output caching** — without `output:`, a stage is skipped only on
  unchanged inputs; nothing on disk is restored or checked.
- **Validate hits** — on a key match, Farm re-hashes the `output:` files and
  compares them to the hash stored at write time (see [Output Validation](#output-validation)).
- **Document** the data flow between stages.

```toml
[operation.build]
input: src/**/*.rs, Cargo.toml, Cargo.lock
output: target/release/myapp
work: cargo build --release
```

**Note:** the key is `SHA256(input contents + operation + env + variant)`,
where *operation* is the exact argument list of every step plus the
operation's declarations (`input:`, `output:`, `after:`) and the `[env]`
values. The output files' **hash** is not part of the key; it is stored with
the entry and checked on every lookup, so a deleted/changed artifact correctly
forces a rebuild.

### <a id="cache-false-hits"></a>⚠️ WARNING: Incomplete Input Declarations Cause False Cache Hits

**The cache is only as correct as your `input` declaration.** If you fail to declare a file that affects your build output, Farm will not detect changes to that file, leading to **false cache hits** (skipping execution when it should have run).

```toml
# ❌ DANGEROUS - Missing Cargo.lock means dependency updates are ignored!
[operation.build]
input: src/**/*.rs, Cargo.toml
work: cargo build --release

# ✅ CORRECT - All files that affect the build are declared
[operation.build]
input: src/**/*.rs, Cargo.toml, Cargo.lock, build.rs
work: cargo build --release
```

**Common mistakes that cause false cache hits:**
- Missing lock files (`Cargo.lock`, `package-lock.json`, `yarn.lock`)
- Missing build scripts (`build.rs`, `Makefile`, `webpack.config.js`)
- Missing generated files from previous stages
- Missing header files for C/C++ builds
- Environment variables that affect output but aren't declared with `env:`

**If builds behave incorrectly after cache hits, your `input` declaration is likely incomplete.** Use `farm run --no-cache` to verify the build works without caching, then fix your `input` patterns.

### Comparison to Other Build Systems

| Build System | Change Detection | Strengths | Weaknesses |
|--------------|------------------|-----------|------------|
| **make** | Timestamps | Fast, widely understood | False rebuilds on `touch`, `git checkout`; misses changes with same timestamp |
| **ninja** | Timestamps | Extremely fast, designed for generated build files | Same timestamp issues as `make` |
| **cmake** | Timestamps (via ninja/make) | High-level, cross-platform | Inherits timestamp issues from backend |
| **Bazel** | Content hashes | Correct, hermetic, remote caching | Complex, steep learning curve |
| **Buck2** | Content hashes | Fast, correct, distributed | Meta-specific, complex setup |
| **Farm** | Content hashes | Correct, simple Farmfile syntax, explicit inputs | Requires manual input declaration |

#### The "touch" Problem (Ninja, Make)

```bash
# Ninja/Make: Touch triggers rebuild even though content unchanged
touch src/main.rs
ninja build        # Rebuilds everything that depends on main.rs (unnecessary!)

# Farm: Touch does NOT trigger rebuild
touch src/main.rs
farm run build     # Cache hit! Content hash unchanged, no rebuild.
```

**This is a feature, not a bug.** Farm only rebuilds when actual content changes, saving time on:
- `git checkout` / `git rebase` (which update timestamps)
- CI systems that clone fresh repos
- Developers who `touch` files accidentally

#### Ninja/Make as Downstream Build Tools

Farm and ninja/make serve different purposes and work well **together**:

```toml
[operation.build]
input: src/**/*.rs, Cargo.toml, Cargo.lock
work: cargo build --release   # Cargo internally uses incremental compilation
```

Here, Farm determines "should we run `cargo build` at all?" based on content hashes. If the answer is yes, Cargo/rustc then uses its own incremental compilation (timestamp-based or hash-based) for fine-grained artifact reuse.

**Farm's job:** Skip entire stages when nothing changed.  
**Ninja/Make's job:** Within a stage, do minimal incremental work.

### Operation Key Computation

A **operation key** uniquely identifies a build configuration. It is computed as:

```
operation_key = SHA256(inputs_hash + command_hash + env_hash + variant_hash + platform_hash)
```

The `variant_hash` ensures different `--variant` builds never share a key.
The `platform_hash` covers the target platform and the host: another target
is another output, and since tools are host binaries, an output built on one
host is never reused for a build on another.

#### 1. `inputs_hash` — Hash of Input File Contents

Farm expands all glob patterns and hashes each matching **file** (not directories):

1. Expand each glob pattern relative to the workspace root
2. Collect all matching **files** (directories are ignored)
3. Sort files alphabetically by path (for determinism)
4. For each file: hash `relative_path + \0 + file_content + \0`
5. Combine all individual hashes into final `inputs_hash`

**Critical:** Both the file path AND content contribute to the hash. Renaming a file changes the hash even if content is identical.

#### 2. `command_hash` — Hash of the Command String

```
command_hash = SHA256(work_command)
```

Changing the command (even whitespace) invalidates the cache.

#### 3. `env_hash` — Hash of Declared Environment Variables

Only environment variables **declared in the Farmfile** are included:

```toml
[operation.build]
env: RUSTFLAGS=-Ctarget-cpu=native, CC
input: src/**/*.rs
work: cargo build
```

- `RUSTFLAGS=-Ctarget-cpu=native` — literal value is hashed (not set: the
  key only; see [`env:` values](#env-values) for what a value may contain)
- `CC` — **current value** of `$CC` at execution time is hashed (bare key = capture)

Environment variables are sorted by name before hashing for determinism.

### Cache Lookup Flow

```
┌──────────────────────────────────────────────────────────────────────────┐
│  Stage has `input` declared?                                             │
│    NO  ──────────────────────────────────────────► EXECUTE (uncacheable) │
│    YES                                                                   │
│     │                                                                    │
│     ▼                                                                    │
│  Expand glob patterns, find matching FILES                               │
│     │                                                                    │
│     ▼                                                                    │
│  Any files matched?                                                      │
│    NO  ───────────────────────────────────────────► EXECUTE (uncacheable)│
│                                                    ⚠️  Warning logged    │
│    YES                                                                   │
│     │                                                                    │
│     ▼                                                                    │
│  Compute operation_key = SHA256(inputs + operation + env + variant)         │
│     │                                                                    │
│     ▼                                                                    │
│  Lookup key in .farm/cache/<ctx>/index.json                              │
│     │                                                                    │
│     ├── HIT, `output` declared and unchanged ────► SKIP (⚡ cached)       │
│     ├── HIT, no `output` declared ───────────────► SKIP (⏭️ unchanged)    │
│     │                                                                    │
│     └── MISS ────────────────────────────────────► EXECUTE               │
│                                                         │                │
│                                     On success: store cache entry        │
└──────────────────────────────────────────────────────────────────────────┘
```

### Glob Pattern Syntax (Important!)

Farm uses standard glob patterns. **Common mistake:** using `**` alone.

| Pattern | Matches |
|---------|---------|
| `src/**/*.rs` | All `.rs` files recursively under `src/` |
| `src/**/*` | All files recursively under `src/` |
| `src/**` | ⚠️ **Directories only!** Not files. |
| `*.rs` | `.rs` files in workspace root only |
| `Cargo.toml` | Single file |

**The `**` pattern matches directories, not files.** To match all files recursively, use `**/*`.

```toml
# ❌ WRONG - matches 0 files (only directories)
input: ./scripts/**

# ✅ CORRECT - matches all files in scripts/
input: ./scripts/**/*

# ✅ CORRECT - matches only .sh files
input: ./scripts/**/*.sh
```

If your input patterns match 0 files, Farm logs a warning and **disables caching for that stage** (it will always execute).

### Cache Invalidation

The cache is invalidated (stage re-executes) when **any** of these change:

1. **File content** — Any input file is modified
2. **File added/removed** — New file matches pattern, or existing file deleted
3. **File renamed** — Path is part of the hash
4. **Command changed** — Any change to the work command
5. **Environment changed** — Declared env vars have different values
6. **Input patterns changed** — You changed the `input` field itself

**The cache is NOT invalidated by:**

- `touch file` — Timestamp changes don't matter, only content
- `git checkout` / `git rebase` — If content is the same, hash is the same
- File permission changes — Only content is hashed
- File copied from another location — Same content = same hash
- Different machine / CI runner — Content hashes are location-independent

### Dependencies (`after:`) and Cache

**Important:** The `after:` keyword controls **execution order only**, not cache invalidation.

```toml
[operation.config]
input: myfile.txt
output: setup.in
work: cat myfile.txt > setup.in

[operation.build]
after: config
input: my_other_file.txt    # ❌ WRONG - missing setup.in!
output: out.bin
work: process setup.in my_other_file.txt > out.bin
```

**Problem:** If `myfile.txt` changes:
1. `config` re-runs → produces new `setup.in` ✓
2. `build` checks its inputs (`my_other_file.txt`) — unchanged
3. `build` gets **false cache hit** — uses stale `setup.in` ❌

**Solution:** Include upstream outputs that you read in your `input` declaration:

```toml
[operation.build]
after: config
input: my_other_file.txt, setup.in   # ✅ Include the file you actually read
output: out.bin
work: process setup.in my_other_file.txt > out.bin
```

Now changes propagate correctly:
```
myfile.txt → [config] → setup.in → [build] → out.bin
     ↑                       ↑
 config input           build input (includes intermediate)
```

#### The Chain Rule for Multi-Stage Pipelines

**Each stage declares files it DIRECTLY reads, not what upstream stages read.**

```toml
[operation.fetch]
input: urls.txt
output: data/raw/**/*
work: ./fetch_data.sh

[operation.transform]
after: fetch
input: data/raw/**/*           # ✓ What this stage reads
output: data/processed/**/*
work: ./transform.sh

[operation.analyze]
after: transform
input: data/processed/**/*     # ✓ What this stage reads (NOT data/raw/**)
output: reports/**/*
work: ./analyze.sh
```

**You don't need to declare `urls.txt` in `transform`** because:
- `transform` doesn't read `urls.txt` directly
- Changes to `urls.txt` propagate through the artifact chain:
  `urls.txt` changes → `fetch` reruns → `data/raw` changes → `transform` reruns

#### Why Not Auto-Include Upstream Outputs?

Farm could theoretically auto-include upstream `output:` declarations in downstream cache keys. We chose explicit declaration because:

| Aspect | Explicit (Farm's Design) | Implicit/Automatic |
|--------|--------------------------|-------------------|
| **Predictability** | You know exactly what's hashed | Hidden behavior, harder to debug |
| **Control** | Skip outputs you don't use | Forced to include everything |
| **`after:` semantics** | Clear: ordering only | Ambiguous: ordering + data flow? |
| **Debugging** | `RUST_LOG=debug` shows exact files | Magic inclusions confuse users |

The `after:` relationship is ambiguous by design—it might mean:
- "Build reads config's output" (data dependency)
- "Don't run simultaneously" (resource contention)
- "Order for side effects" (deploy after build, but deploy doesn't read build output)

Making `after:` automatically imply "include all outputs" would be incorrect in some cases.

### <a id="cache-saved"></a>Is Caching Worth It? The `SAVED` Column

Checking the cache is not free: Farm hashes every `input:` file and, to confirm
a hit, every `output:` file. For a quick command or a very large set of files,
that can take longer than just running the command. Every run ends with a table
that shows it:

```
✅ Run: completed: duration=12.275s saved=2m 59s
   Farmfile: Farmfile  Goal: test (operation test_workspace)  Variant: default  Target: linux-aarch64
      OPERATION        FLAGS  STATUS        TIME    SAVED  KEY
   ⏭  setup_env        i-     unchanged   0.155s  -0.149s  f967cb88313f
   ⚡ build_workspace  io     cached     12.100s   2m 59s  997eb37d9f82
   ✓  test_workspace   --     ran         0.020s        -  -
```

`SAVED` is the time the operation's work took when it last ran, minus the time
of this check:

| `SAVED` | Meaning |
|---|---|
| `2m 59s` | The cache hit saved this much time. |
| `-0.149s` | **The cache costs you time:** running the operation would have been faster than checking it. |
| `?` | A cache hit, but how long the work took was not recorded. |
| `-` | Not a cache hit, so nothing to compare. |

`saved=` in the `Run:` line is the total, with losses subtracted.

**A negative value means the caching strategy hurts here.** Either:

- **Refine it.** List only the final artifacts in `output:` (`target/release/myapp`
  instead of `target/release/*`), and exclude files from `input:` that cannot
  affect the result (`!docs/**`). Never drop an input that does affect it: that
  causes [false cache hits](#cache-false-hits). A slow `env_command` in
  `[cache]` also counts, for every operation with `input:`.
- **Stop caching it.** Remove `input:` and the operation always runs, without
  any hashing. This suits quick commands that are safe to repeat.

A small loss that comes and goes is just timing noise; look for operations that
lose time on every hit.

`FLAGS` shows what the operation declares, as in `farm plan`, and so why it has
a cache `KEY` or not:

| `FLAGS` | Declared | `KEY` |
|---|---|---|
| `io` | `input:` and `output:` | Yes. If it is `-`, the `input:` patterns matched no files: check them for typos. |
| `i-` | `input:` only | Same as `io`. |
| `-o` | `output:` only | Never: without `input:` the operation always runs. Often a forgotten `input:`. |
| `--` | neither | Never: the operation always runs. |
| `e` / `ep` | an [effect](#effects), without / with a probe | Never: effects are not cached. |

`KEY` is also `-` when the operation was not run, or failed before the key was
known; `STATUS` says so.

### Cache Storage

| Item | Details |
|------|---------|
| Location | `.farm/cache/<ctx>/index.json`, one index per context (branch) |
| Format | `{ version: 2, entries }`, a JSON map of `operation_key → CacheEntry`. An index of another version is ignored (the cache starts empty) |
| CacheEntry | `{ operation_key, content_hash, stage_name, stage_variant, parcel_ref, vcs, created_at }` |
| Scope | Per workspace and context: a branch never uses entries another branch wrote (not shared between machines) |

### Cache Commands

```bash
farm cache list              # List all cached operations
farm cache stats             # Show cache statistics  
farm cache clear             # Clear all entries
farm cache clear -y          # Clear without confirmation
farm cache remove <id>       # Remove by stage name or key prefix
farm cache remove build      # Remove cache entry for 'build' stage
farm cache remove 34f8       # Remove by partial operation key match
```

### Debugging Cache Issues

Enable debug logging to see cache computations:

```bash
RUST_LOG=farm::cache=debug farm run build
```

Example output:
```
[build] Computing operation key for 2 input patterns
[build] Hashed 19 files, 33549 total bytes in 2.2ms (parallel)
[build] Computed operation key: 34f874672a303c72
⚡️ Cache: hit, outputs verified: operation=build key=34f874672a30
```

**If you see "0 files matched"**, your glob patterns are wrong (see [Glob Pattern Syntax](#glob-pattern-syntax-important)).

### Bypassing Cache

```bash
farm run build --no-cache    # Force re-execution, ignore cache
farm run build -n            # Short form of --no-cache
```

### `[cache]` Configuration Section

Configure cache behavior at the Farmfile level with a `[cache]` section:

```toml
[cache]
# Maximum local cache size (triggers LRU eviction when exceeded)
max_size: 10GB

# Environment variables that always influence cache key
# (the target platform and the host are always in the key already)
env_key:
    RUST_TARGET        # e.g., "x86_64-unknown-linux-musl"
    CC                 # Compiler matters for native builds

# Command outputs that influence cache key
# (for detecting toolchain versions dynamically)
env_command:
    RUSTC_VERSION: rustc --version
    NODE_VERSION: node --version
    GCC_VERSION: gcc --version 2>&1 | head -1

# TTL for local cache entries (optional, default: no expiry)
ttl: 30d
```

#### Platform-Specific Cache Keys

When building for multiple platforms, cache keys must differ to avoid serving the wrong artifacts.
The target platform and the host are always part of the key (see [Targets and hosts](#targets));
these add anything else that matters, such as the toolchain:

- **`env_key`**: Named env vars that must match for cache hit
- **`env_command`**: Commands whose output is hashed into cache key
  - Enables automatic platform detection: `uname -m`, `rustc --version`
  - Output is trimmed and hashed, not stored verbatim

**Example cross-platform scenario:**
```
# Machine A (x86_64):
$ RUSTC_VERSION=$(rustc --version) → "rustc 1.92.0 (ded5c06cf 2025-12-08)"
$ cache_key = hash(inputs + command + env + "rustc 1.92.0...")

# Machine B (arm64):  
$ FARM_PLATFORM=darwin-arm64
$ cache_key = hash(inputs + command + env + "rustc 1.92.0..." + "darwin-arm64")
# → Different key, won't use x86_64 parcel on arm64
```

#### Output Validation

**Problem:** the cache key matches, but the outputs were deleted or modified
since (e.g. `cargo clean`, a stray edit).

**Solution:** a key match alone is not a hit. On a key match, farm **re-hashes
the declared `output:` files** and compares them to the content hash recorded
when the entry was written:

```
On cache lookup (when both `input:` and `output:` are declared):
1. Compute operation_key = SHA256(inputs + command + env + variant)
2. Find the cache entry for that key
3. Re-hash the current `output:` files:
     • hash == stored content_hash       → cache HIT  (skip execution)
     • outputs changed / missing / errored → cache MISS
4. On a MISS the operation re-executes; on success the entry is re-stored
```

So a deleted or altered output simply turns into a rebuild — there is no
"stuck" state where the cache claims a hit but the artifact is gone.

#### Hash Collision Safety

**Question:** Can hash collisions cause wrong cached outputs to be served?

**Answer:** Astronomically unlikely. Farm uses SHA-256 for operation key computation.

**Operation key composition:**
```
operation_key = SHA256(inputs_hash || command_hash || env_hash || variant_hash)
```

**Collision probability:**

| Metric | Value |
|--------|-------|
| SHA-256 output space | 2^256 possible keys |
| Birthday attack threshold | ~2^128 operations for 50% collision chance |
| Time at 1 trillion hashes/sec | ~10^22 years |
| Universe age | ~10^10 years |

For a collision to cause cache poisoning, **all of these** must collide simultaneously:
- Different `inputs` content → same hash
- Different `command` → same hash  
- Different `env` → same hash
- Different `variant` → same hash
- Combined hash also collides

**Real risks to focus on instead:**

| Risk | Probability | Mitigation |
|------|------------|------------|
| Input pattern too broad | High | Be specific with `inputs:` globs |
| Missing env var | Medium | Use `env_key:` in `[cache]` for platform-dependent builds |
| Forgot dependency file | Common | Include `Cargo.toml`, `package.json` in inputs |

**Bottom line:** Don't worry about SHA-256 collisions. Focus on complete `inputs:` and `env:` declarations.

### Guide: Finding the Right Input Declaration

Properly declaring inputs is **critical** for correct caching. Here's how to determine what files affect your build.

#### Step 1: Start with the Obvious Source Files

```toml
# For a Rust project
input: src/**/*.rs

# For a TypeScript project  
input: src/**/*.ts, src/**/*.tsx

# For a C/C++ project
input: src/**/*.c, src/**/*.cpp, src/**/*.h, include/**/*.h
```

#### Step 2: Add Configuration and Build Files

Ask: **"What files would require a rebuild if changed?"**

| Language/Tool | Files to Include |
|---------------|------------------|
| **Rust/Cargo** | `Cargo.toml`, `Cargo.lock`, `build.rs`, `.cargo/config.toml` |
| **Node/npm** | `package.json`, `package-lock.json`, `tsconfig.json`, `webpack.config.js`, `.babelrc` |
| **Python** | `requirements.txt`, `pyproject.toml`, `setup.py`, `setup.cfg` |
| **Go** | `go.mod`, `go.sum` |
| **C/C++ (Make)** | `Makefile`, `CMakeLists.txt`, `*.cmake` |
| **Docker** | `Dockerfile`, `.dockerignore` |
| **General** | `.env`, `config/**/*` |

#### Step 3: Include Lock Files (Critical!)

Lock files pin exact dependency versions. **Missing lock files = silent dependency upgrades = false cache hits.**

```toml
# ❌ WRONG - Dependency updates won't trigger rebuild!
input: src/**/*.rs, Cargo.toml

# ✅ CORRECT - Lock file included
input: src/**/*.rs, Cargo.toml, Cargo.lock
```

#### Step 4: Check for Generated/Output Dependencies

**Critical:** The `after:` keyword controls execution order, NOT cache invalidation. If Stage B depends on Stage A's output, Stage B **must explicitly include those files** in its `input`:

```toml
[operation.codegen]
input: schema/**/*.graphql
output: generated/**/*.rs
work: ./generate-code.sh

[operation.build]
after: codegen
input: src/**/*.rs, generated/**/*.rs, Cargo.toml, Cargo.lock
#                   ^^^^^^^^^^^^^^^^^ Must include! after: doesn't auto-include.
work: cargo build
```

Without `generated/**/*.rs` in build's input, changes to GraphQL schema would:
1. Trigger `codegen` to regenerate files ✓
2. But `build` would get a **false cache hit** ❌ (it doesn't know `generated/*` changed)

See [Dependencies (`after:`) and Cache](#dependencies-after-and-cache) for detailed explanation.

#### Step 5: Identify Environment Variables

Some builds are affected by environment variables:

```toml
[operation.build]
input: src/**/*.c, Makefile
env: CC, CFLAGS, TARGET_ARCH
work: make build
```

**Common env vars that affect builds:**
- `CC`, `CXX`, `CFLAGS`, `CXXFLAGS`, `LDFLAGS` — C/C++ compiler settings
- `RUSTFLAGS`, `CARGO_TARGET_DIR` — Rust settings
- `NODE_ENV`, `NODE_OPTIONS` — Node.js settings
- `GOOS`, `GOARCH` — Go cross-compilation
- `PATH` — If you use tools from specific locations

#### Step 6: Test Your Declaration

1. **Run with caching disabled to establish baseline:**
   ```bash
   farm run build --no-cache   # Should succeed
   ```

2. **Run again to verify cache hit:**
   ```bash
   farm run build              # Should say "Cache: hit"
   ```

3. **Modify a file you declared and verify cache miss:**
   ```bash
   echo "// comment" >> src/main.rs
   farm run build              # Should rebuild (cache miss)
   ```

4. **Modify a file you DIDN'T declare and check:**
   ```bash
   echo "# comment" >> some_config.txt
   farm run build              # Cache hit? If build should have changed, you're missing an input!
   ```

#### Step 7: Use Debug Logging to Verify

```bash
RUST_LOG=farm::cache=debug farm run build
```

Check the output:
- **"Hashing N input files"** — Are all expected files included?
- **"Computed operation key: XXX"** — Does it change when you expect it to?

#### Quick Reference: Common Project Types

**Rust Project:**
```toml
[operation.build]
input: src/**/*.rs, Cargo.toml, Cargo.lock, build.rs, .cargo/**/*
env: RUSTFLAGS
work: cargo build --release
```

**Node.js/TypeScript Project:**
```toml
[operation.build]
input: src/**/*.ts, src/**/*.tsx, package.json, package-lock.json, tsconfig.json, webpack.config.js
env: NODE_ENV
work: npm run build
```

**Python Project:**
```toml
[operation.build]
input: src/**/*.py, requirements.txt, pyproject.toml, setup.py
work: pip install -e . && python -m build
```

**C/C++ with Make:**
```toml
[operation.build]
input: src/**/*.c, src/**/*.cpp, src/**/*.h, include/**/*.h, Makefile
env: CC, CFLAGS
work: make build
```

**Docker Build:**
```toml
[operation.docker]
input: Dockerfile, src/**/*.*, package.json, package-lock.json
work: docker build -t myapp .
```

#### Red Flags: Signs Your Input Declaration is Incomplete

| Symptom | Likely Cause |
|---------|--------------|
| Build succeeds after cache hit but output is wrong | Missing input file |
| Upstream stage changed but downstream didn't rebuild | Missing upstream `output` in downstream `input` |
| `cargo update` doesn't trigger rebuild | Missing `Cargo.lock` |
| New dependency doesn't trigger rebuild | Missing lock file |
| Environment change doesn't trigger rebuild | Missing `env:` declaration |
| Header file change doesn't trigger rebuild | Missing `**/*.h` pattern |
| Config change doesn't trigger rebuild | Missing config file in input |
| Build works locally but fails in CI after cache hit | Env var differs, not captured |

### Best Practices

1. **Declare all inputs** — Include every file that affects the output
   ```toml
   input: src/**/*.rs, Cargo.toml, Cargo.lock, build.rs
   ```

2. **Be specific** — Over-broad patterns slow down hashing and may cause false cache misses
   ```toml
   # ❌ Too broad - includes test files, docs, etc.
   input: ./**/*
   
   # ✅ Specific - only source files
   input: src/**/*.rs, Cargo.toml
   ```

3. **Include lock files** — Dependency changes should invalidate cache
   ```toml
   input: package.json, package-lock.json, src/**/*
   ```

4. **Capture env vars that matter** — If `$CC` affects your build, declare it
   ```toml
   env: CC, CFLAGS
   ```

5. **Don't forget generated files** — If a stage depends on output from another stage, include it
   ```toml
   [operation.codegen]
   input: schema/**/*.graphql
   work: ./codegen.sh
   
   [operation.build]
   after: codegen
   input: src/**/*.rs, generated/**/*.rs
   work: cargo build
   ```

## API / Hosted Service Disclaimer

This repository contains the **runner** only. The runner is open-source under **MIT OR Apache-2.0**.  

**Important:**  

- The runner executes commands locally and does **not include any backend services**.
- You may **not** use the runner to bypass the intended workflow of the client or any proprietary services.
- You may **not** fork the runner to provide a competing SaaS using our backend.
- Contributions to this repository are subject to the same MIT/Apache license.

## License

This project is open-source and dual-licensed under **MIT OR Apache-2.0**.  

- See [`LICENSE-MIT`](LICENSE-MIT) for the MIT License text.  
- See [`LICENSE-APACHE`](LICENSE-APACHE) for the Apache 2.0 License text.  

Copyright (c) 2026 Christian Staffa

SPDX Identifier for source files: `MIT OR Apache-2.0`

## Contributing

By submitting a pull request or contribution, you agree that your work will be licensed under **MIT OR Apache-2.0**.  

## Trademark Notice

Farmland and the Farmland logo are registered trademarks of Christian Staffa.

The license does **not** grant any rights to use the trademarks,
service marks, or logos.

If you fork this project, you must remove all references to our brand.
