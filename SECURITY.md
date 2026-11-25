# Security

`farm` runs the goals in your `Farmfile` and caches their results. This
page tells you what farm does to protect your credentials and your
workspace, what it does **not** protect against, and how to report a
vulnerability.

## Reporting a vulnerability

Email [security@farmland.rocks](mailto:security@farmland.rocks). Please do not open a public issue
for a security problem.

Include:

- the `farm` version (`farm --version`) and your OS
- what an attacker can do, and what they need to do it
- steps or a proof of concept, if you have one

What happens next:

- We acknowledge your report within 3 business days.
- We keep you updated while we work on a fix, and agree on a
  disclosure date with you.
- With your permission, we credit you in the release notes.

We will not take legal action against good-faith research on your own
machines that gives us reasonable time to fix the issue before
disclosure.

Only the latest release receives security fixes.

## Trust model

A `Farmfile` is code. It is your code. `farm` runs each step with `/bin/sh -c` as your user,
with your environment, in your workspace. Run `farm` only on `Farmfile`s
and branches you would also run by hand.

## What you can expect

### `farm` itself stays offline

`farm` makes no network connections. It contains no HTTP client, no
telemetry and no update check. The only network traffic during a build
comes from the commands your `Farmfile` runs.

### Your credentials stay out of `farm`s records

- **The run manifest never stores values.** `.farm/run/<build>/manifest.json`
  records which build-relevant variables were set (`PATH`, `HOME`,
  `CARGO_*`, `RUST_*`, `FARM_*`, compiler variables) and a SHA-256
  digest of each value. `farm replay` can tell you that a variable
  changed, but the manifest never contains the value.
- **Credentials are not recorded at all.** A variable whose name
  contains `TOKEN`, `KEY`, `SECRET`, `PASS`, `CRED` or `AUTH` is left
  out of the manifest entirely.
- **The `farm-buddy`s key never reaches your steps.** farm removes every
  `FARM_BUDDY_*` variable from its environment at startup, before any
  step runs.
- **Computed variables are not logged.** The value an `env_command`
  produces is passed to your steps but not written to `farm`s logs.

### `.env` files are loaded with care

- Only the `.env` in the directory you run `farm` from is read. `farm`
  never searches parent directories, so a `.env` in a shared directory
  or your home directory has no effect.
- A variable that is already set wins over the file.
- A `.env` cannot set variables that change how programs load code
  (`LD_*`, `DYLD_*`, `BASH_ENV`, `ENV`) or how `farm` finds its own
  inputs (`FARM_FARMFILE`, `FARM_BUILD_ID`, `FARM_CTX`, `FARM_BUDDY_*`).
  `farm` skips them and prints a warning.

### Your build records are private

On Unix, `.farm/` is readable only by you (mode `0700`), and the run
manifests, work files and build logs `farm` writes are `0600`. Files
from older versions are tightened when `farm` writes them again.

On Windows, these files keep the default permissions of the workspace
directory.

### Names cannot escape `.farm/`

- **Build ids, context names, goals and variants are checked.** They
  become directory and file names under `.farm/`, so `farm` accepts only
  letters, digits and a few separators (`.`, `_`, `-`), never `..` or a
  leading `-`. A `/` in a branch name becomes `_` in its context name;
  any other invalid value is refused. This holds whether the value comes
  from the command line, the environment (`FARM_BUILD_ID`, `FARM_CTX`)
  or a file in `.farm/`.
- **`farm ctx env` is safe to `eval`.** Every value it prints is quoted,
  so a branch name can never run as a shell command.

### `.farm/` cannot be redirected

- **Symlinks in `.farm/` are refused.** If `.farm`, `.farm/run`,
  `.farm/ctx` or `.farm/cache` is a symlink, `farm` stops with an error
  instead of reading, writing or deleting through it.
- **Cleanup stays inside `.farm/`.** Removing old runs and contexts never
  touches anything outside `.farm/`; a symlink inside it is removed as a
  link, and its target is left alone.
- **Writes replace, never follow.** State files are written to a
  temporary file and renamed into place, so a crash never leaves a
  half-written file, and a symlink planted at a file's name is replaced
  rather than written through.

### Steps cannot wait on input unexpectedly

- On a terminal, `farm` runs steps interactively, so tools can prompt
  you. Pressing `Ctrl-C` twice stops the step and everything it started.
- Without a terminal, or with `--non-interactive`, steps get an empty
  standard input. A step that asks for a password fails instead of
  hanging.

### Build logs are safe to read

- **Control characters are removed.** Before a line is written to the
  log, terminal escape sequences and control characters (except tab)
  are removed, so a log cannot change your terminal's title, write to
  your clipboard or hide lines when you read it. `farm log` removes them
  again when it prints, in case a log file was edited; `farm log --raw`
  prints the file as it is.
- **Step output that looks like `farm`'s own lines is pointed out.**
  `farm` marks its lines in the log file with a random tag that is new
  for every run (`[farm:1a2b3c4d]`) and is not given to the steps. Step
  output is written unchanged; a line that starts with `[farm]` but lacks
  the tag is shown by `farm log` as step output, with a note before it.
  The markers help you read and navigate a log (stages, commands,
  results). They are not a security boundary: the log is yours, a step
  that reads the log file while it is written can learn the tag, and
  such a step could also edit the file.
- **Very long lines are split.** A line longer than 64 KiB is written in
  pieces, so output without line breaks cannot exhaust memory.

### Stopping a build stops everything it started

- **Each step runs in its own process group.** When `farm` receives
  `Ctrl-C`, `SIGTERM` or `SIGHUP` during a build, it passes the signal
  on to the running step and everything that step started, waits
  **3 seconds**, then kills them. A second signal kills them at once.
- **A stopped build is recorded as stopped.** The run is marked
  `cancelled` (see `farm log`), no further steps start, and `farm` exits
  with 128 + the signal number (130 for `Ctrl-C`, 143 for `SIGTERM`).
- **Nothing a step leaves behind keeps running.** When a step ends, any
  process it started in the background (`server &`) is stopped too, so
  it cannot keep running unnoticed or hold up the build.
- **A closed output pipe does not break the build.** If the program
  reading `farm`'s output goes away (`farm run … | head`), the build
  still finishes and is recorded.
- **Your terminal is restored.** If `farm` crashes during an interactive
  step, it switches your terminal back to normal mode and stops the
  step first.

On Windows, steps are not yet grouped: stopping `farm` stops the step's
shell, but processes it started may keep running.

### The cache never restores files

`farm`s cache decides whether a goal can be skipped; it never downloads,
unpacks or restores build outputs. A goal is skipped only when its
inputs hash to a known key and, if it declares outputs, those outputs
still exist on disk and match their recorded hashes. A goal that
declares inputs but no outputs is skipped only when it already
succeeded with exactly these inputs; a failed run is never recorded.
Hashes are full SHA-256.

The key covers the content of the declared inputs, the exact command
of every step, the operation's definition (inputs, outputs,
dependencies), the `[env]` values and the declared environment
variables. Changing any of them runs the goal again.

**Each branch has its own cache.** The cache index is kept per `farm`
context (`.farm/cache/<context>/`), and the context follows your branch.
When several branches are built in the same workspace one after
another, a build never uses an entry another branch wrote, so outputs
another branch left on disk are rebuilt rather than reused.

A damaged cache file never blocks a build: `farm` moves it aside with a
warning and continues with an empty cache.

## What `farm` does not protect against

- **Steps run with your permissions.** A step can read and change
  anything your user can.
- **Steps inherit your environment.** Apart from `FARM_BUDDY_*`, every
  variable you have set reaches every step. The manifest protects what
  `farm` records, not what a step does with a variable.
- **The cache trusts your workspace.** A skipped goal keeps the outputs
  that are on disk. A step running as your user can edit the files in
  `.farm/`, including another branch's cache index. If you build code
  you do not trust in a workspace, use `--no-cache` for it, or a
  separate workspace.
- **Processes that detach themselves are not stopped.** A program that
  starts a new session or daemonizes on purpose (`setsid`, most system
  services) leaves the step's process group, and `farm` does not track
  it. If `farm` itself is killed with `SIGKILL`, it cannot stop the
  running step either.
- **Your `Farmfile` decides what a build prints.** If a step prints a
  secret, it ends up in the build log. Its your log not `farm`s.

## Recommendations

- Treat a `Farmfile` like a script: review changes to it as you would
  review code.
- Keep secrets out of `.env` files in shared or checked-in
  directories, and add `.env` to `.gitignore`.
- Do not print secrets in build steps.
- Update to the latest release.
