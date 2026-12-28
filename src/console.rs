//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Console output that survives a closed pipe.
//!
//! Rust ignores SIGPIPE, so `println!` panics when the reader of farm's
//! stdout goes away (`farm run … | head`). With `panic = "abort"` that kills
//! farm in the middle of a build: the operation is not cleaned up and the
//! run's manifest stays `running`. Output of `farm run` goes through
//! [`outln!`](crate::outln) and [`errln!`](crate::errln), which drop the
//! line instead.
//!
//! Every other command restores the default SIGPIPE disposition
//! ([`default_sigpipe`]) and simply exits when its reader goes away, like
//! other Unix tools.

/// `println!` that ignores write errors (closed pipe).
#[macro_export]
macro_rules! outln {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = ::std::writeln!(::std::io::stdout().lock(), $($arg)*);
    }};
}

/// `eprintln!` that ignores write errors (closed pipe).
#[macro_export]
macro_rules! errln {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = ::std::writeln!(::std::io::stderr().lock(), $($arg)*);
    }};
}

/// Restore the default SIGPIPE disposition, so farm exits quietly when the
/// reader of its output goes away. For every command except `farm run`.
pub fn default_sigpipe() {
    #[cfg(unix)]
    // SAFETY: called once at startup, before other threads exist.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}
