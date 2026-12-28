//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Process lifecycle of operations.
//!
//! Every operation runs in its own process group, so farm can stop it
//! together with everything it started. While a run is active, farm's
//! SIGINT, SIGTERM and SIGHUP handler forwards the signal to the running
//! operation's group, waits [`GRACE`], then kills the group. The engine sees
//! [`cancelled`], stops, writes a `cancelled` manifest and exits with
//! 128 + signal. Outside a run the handler restores the terminal and exits
//! right away, like the default disposition.
//!
//! When an operation exits, whatever it left running in its group is
//! killed, so nothing outlives the operation and no leftover process keeps
//! its output pipe open.
//!
//! farm-buddy stops farm by signalling farm's process group and sends
//! SIGKILL 5 s later. Operations are not in that group, so farm must finish
//! within that time: [`GRACE`] is shorter.
//!
//! TODO(windows): no process groups yet. Use a job object
//! (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) per operation and a console
//! Ctrl-C handler; until then the functions below fall back to plain
//! `wait` and cancellation is never reported.

use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Time an operation gets between the forwarded signal and SIGKILL. Shorter
/// than farm-buddy's 5 s, so farm can still write its manifest.
pub const GRACE: Duration = Duration::from_secs(3);

/// How long farm keeps reading an operation's output after it was
/// stopped. Only a process that left the group (a daemon) can keep the
/// pipe open that long.
pub const DRAIN_GRACE: Duration = Duration::from_secs(5);

/// Signal that cancelled the run; 0 = not cancelled.
static CANCELLED: AtomicI32 = AtomicI32::new(0);
/// A run is executing (between [`RunScope::enter`] and its drop).
static RUN_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Process groups of running operations.
static ACTIVE_GROUPS: Mutex<Vec<i32>> = Mutex::new(Vec::new());

/// The signal that cancelled the current run, if any.
pub fn cancelled() -> Option<i32> {
    match CANCELLED.load(Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

/// Conventional exit code for a process stopped by `signal`.
pub fn exit_code(signal: i32) -> i32 {
    128 + signal
}

/// Human-readable name of the signals farm handles.
pub fn signal_name(signal: i32) -> &'static str {
    #[cfg(unix)]
    {
        match signal {
            libc::SIGINT => "SIGINT",
            libc::SIGTERM => "SIGTERM",
            libc::SIGHUP => "SIGHUP",
            _ => "a signal",
        }
    }
    #[cfg(not(unix))]
    {
        let _ = signal;
        "a signal"
    }
}

/// Marks a run as active for its lifetime: signals then cancel the run
/// instead of exiting farm immediately. Installs the handlers on first use.
pub struct RunScope(());

impl RunScope {
    pub fn enter() -> Self {
        install();
        RUN_ACTIVE.store(true, Ordering::SeqCst);
        RunScope(())
    }
}

impl Drop for RunScope {
    fn drop(&mut self) {
        RUN_ACTIVE.store(false, Ordering::SeqCst);
    }
}

/// A running operation's process group, registered for signal forwarding
/// until dropped.
pub struct OpGroup {
    #[cfg_attr(not(unix), allow(dead_code))]
    pgid: i32,
}

impl OpGroup {
    /// Register the group led by `pid` (the operation was started with
    /// [`configure`], so its pid is its process group id).
    pub fn register(pid: u32) -> Self {
        let pgid = pid as i32;
        if let Ok(mut groups) = ACTIVE_GROUPS.lock() {
            groups.push(pgid);
        }
        // A signal that arrived while the operation was starting.
        if let Some(sig) = cancelled() {
            signal_group(pgid, sig);
        }
        OpGroup { pgid }
    }
}

impl Drop for OpGroup {
    fn drop(&mut self) {
        if let Ok(mut groups) = ACTIVE_GROUPS.lock() {
            groups.retain(|g| *g != self.pgid);
        }
    }
}

/// Start the command in its own process group. On Linux the operation's
/// shell is also killed if farm dies without cleaning up (SIGKILL,
/// out-of-memory killer).
pub fn configure(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        #[cfg(target_os = "linux")]
        {
            // The death signal fires when the *thread* that forked exits.
            // Operations are spawned from the engine's main thread, which
            // lives as long as farm.
            let parent = std::process::id() as libc::pid_t;
            // SAFETY: prctl, getppid and _exit are async-signal-safe.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // farm died before prctl took effect.
                    if libc::getppid() != parent {
                        libc::_exit(1);
                    }
                    Ok(())
                });
            }
        }
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Wait for an operation started with [`configure`], kill whatever it
/// left running in its group, then reap it. The leader is reaped last so
/// its process group id cannot be reused by an unrelated process while
/// the group is killed.
pub fn wait_op(child: &mut Child) -> std::io::Result<ExitStatus> {
    #[cfg(unix)]
    {
        wait_exited_no_reap(child.id())?;
        signal_group(child.id() as i32, libc::SIGKILL);
    }
    child.wait()
}

/// Kill the group led by `pid` once `pid` has exited. For children whose
/// `wait` farm does not control (the PTY path): a thread waits without
/// reaping and then kills leftovers, which closes the PTY and ends the
/// output relay.
pub fn kill_leftovers_on_exit(pid: u32) {
    #[cfg(unix)]
    std::thread::spawn(move || {
        if wait_exited_no_reap(pid).is_ok() {
            signal_group(pid as i32, libc::SIGKILL);
        }
    });
    #[cfg(not(unix))]
    let _ = pid;
}

/// Block until `pid` has exited, leaving it a zombie (`WNOWAIT`).
#[cfg(unix)]
fn wait_exited_no_reap(pid: u32) -> std::io::Result<()> {
    loop {
        // SAFETY: `info` is a plain C struct written by waitid.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if r == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

/// Send `sig` to the process group `pgid`. Errors (the group is gone) are
/// ignored.
#[cfg_attr(not(unix), allow(unused_variables))]
fn signal_group(pgid: i32, sig: i32) {
    #[cfg(unix)]
    if pgid > 1 {
        // SAFETY: killpg has no memory-safety preconditions.
        unsafe {
            libc::killpg(pgid, sig);
        }
    }
}

#[cfg(unix)]
fn signal_all(sig: i32) {
    let groups = ACTIVE_GROUPS.lock().map(|g| g.clone()).unwrap_or_default();
    for pgid in groups {
        signal_group(pgid, sig);
    }
}

/// Install the signal handler thread and the panic hook, once per process.
/// [`RunScope::enter`] calls it; the PTY path calls it too, so a signal
/// always restores the terminal.
pub fn install() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        install_panic_hook();
        #[cfg(unix)]
        install_signal_handler();
    });
}

/// `panic = "abort"` skips destructors, so the raw-mode guard never runs.
/// Restore the terminal and kill running operations before aborting.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::terminal::disable_raw_mode();
        #[cfg(unix)]
        signal_all(libc::SIGKILL);
        previous(info);
    }));
}

/// signal-hook delivers on a dedicated thread in normal context, so
/// touching crossterm, locks and stderr here is safe.
#[cfg(unix)]
fn install_signal_handler() {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGINT, SIGTERM, SIGHUP]) else {
        return;
    };
    std::thread::spawn(move || {
        for sig in signals.forever() {
            // Never leave the developer's terminal in raw mode. A no-op
            // when raw mode is not active.
            let _ = crossterm::terminal::disable_raw_mode();
            if !RUN_ACTIVE.load(Ordering::SeqCst) {
                std::process::exit(exit_code(sig));
            }
            if CANCELLED.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                crate::errln!(
                    "\r\n[farm] received {}; stopping the running operation (forced in {}s, or signal again)",
                    signal_name(sig),
                    GRACE.as_secs()
                );
                signal_all(sig);
                std::thread::spawn(|| {
                    std::thread::sleep(GRACE);
                    signal_all(libc::SIGKILL);
                });
            } else {
                // Second signal: stop now.
                signal_all(libc::SIGKILL);
            }
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn wait_op_kills_background_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("survivor");
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(format!("(sleep 2; touch '{}') & exit 0", marker.display()));
        configure(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let start = Instant::now();
        let status = wait_op(&mut child).unwrap();
        assert!(status.success());
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!marker.exists(), "background process outlived the operation");
    }

    #[test]
    fn operation_has_its_own_process_group() {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg("exit 0");
        configure(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pgid = unsafe { libc::getpgid(child.id() as libc::pid_t) };
        let _ = wait_op(&mut child);
        assert_eq!(pgid, child.id() as i32);
        assert_ne!(pgid, unsafe { libc::getpgrp() });
    }
}
