//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Platform names: the target a build produces and the host it runs on.
//!
//! Grammar: `<os>-<arch>[-<abi>]`, lowercase, each part `[a-z0-9_]+`, for
//! example `linux-x86_64`, `linux-x86_64-musl`, `macos-aarch64`. The
//! spelling follows `std::env::consts`, but a name is not a compiler
//! triple, and the sets of os, arch and abi are open: a new platform needs
//! no new release.
//!
//! A few input aliases are normalized when a name is parsed (`amd64` and
//! `x64` → `x86_64`, `arm64` → `aarch64`, `darwin` and `osx` → `macos`,
//! `win` → `windows`); names are stored and shown in canonical form only.
//!
//! The host never has an abi, and "native" compares os and arch only:
//! `linux-x86_64-musl` is native on a `linux-x86_64` host.
//!
//! Host patterns (host lists, `requires_host:`) may use `*` for a part:
//! `linux-*`, `*-aarch64`, `*`.
//!
//! Like [`crate::vendor::protocol::ident`], errors never include the offending value, so they
//! are safe to log and to send back to the requester.

use std::fmt;
use std::str::FromStr;

/// Maximum length of a platform name or host pattern, in bytes.
pub const MAX_PLATFORM_LEN: usize = 64;

/// Operating systems host detection can report (canonical names).
const HOST_OS: &[&str] = &[
    "linux", "macos", "windows", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "solaris",
    "android",
];

/// Architectures host detection can report (canonical names).
const HOST_ARCH: &[&str] = &[
    "x86_64", "aarch64", "i686", "armv7", "riscv64", "powerpc64", "s390x", "loongarch64",
];

/// A rejected platform name or host pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformError {
    /// What was being parsed (`"platform"`, `"host pattern"`, `"host"`).
    pub kind: &'static str,
    /// Why it was rejected.
    pub reason: String,
}

impl PlatformError {
    fn new(kind: &'static str, reason: impl Into<String>) -> Self {
        Self { kind, reason: reason.into() }
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid {}: {}", self.kind, self.reason)
    }
}

impl std::error::Error for PlatformError {}

/// A platform: `<os>-<arch>[-<abi>]`, always in canonical form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Platform {
    os: String,
    arch: String,
    abi: Option<String>,
}

impl Platform {
    /// Parse and normalize a platform name.
    pub fn parse(value: &str) -> Result<Self, PlatformError> {
        const KIND: &str = "platform";
        let parts = split(KIND, value)?;
        let (os, arch, abi) = match parts.as_slice() {
            [os, arch] => (os, arch, None),
            [os, arch, abi] => (os, arch, Some(abi)),
            _ => return Err(PlatformError::new(KIND, "expected <os>-<arch> or <os>-<arch>-<abi>")),
        };
        for part in [Some(os), Some(arch), abi].into_iter().flatten() {
            check_part(KIND, part)?;
        }
        Ok(Self {
            os: normalize_os(os).to_string(),
            arch: normalize_arch(arch).to_string(),
            abi: abi.map(|a| a.to_string()),
        })
    }

    pub fn os(&self) -> &str {
        &self.os
    }

    pub fn arch(&self) -> &str {
        &self.arch
    }

    /// The abi part, if any (`musl`, `gnu`, `msvc`, ...).
    pub fn abi(&self) -> Option<&str> {
        self.abi.as_deref()
    }

    /// `true` if a build of this target on `host` is native: same os and
    /// arch (the abi is ignored).
    pub fn is_native_on(&self, host: &Platform) -> bool {
        self.os == host.os && self.arch == host.arch
    }

    /// `true` if no machine runs as this platform's os-arch, i.e. host
    /// detection can never report it (`wasi-wasm32`, `none-thumbv7em`). A
    /// hostless target can only be built on hosts listed for it.
    pub fn is_hostless(&self) -> bool {
        !HOST_OS.contains(&self.os.as_str()) || !HOST_ARCH.contains(&self.arch.as_str())
    }

    /// The host that builds this target natively (`<os>-<arch>`), or `None`
    /// for a hostless target.
    pub fn native_host(&self) -> Option<Platform> {
        (!self.is_hostless()).then(|| Platform { os: self.os.clone(), arch: self.arch.clone(), abi: None })
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.os, self.arch)?;
        if let Some(abi) = &self.abi {
            write!(f, "-{abi}")?;
        }
        Ok(())
    }
}

impl FromStr for Platform {
    type Err = PlatformError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// A host pattern: `<os>-<arch>` where either part may be `*`, or `*`
/// alone. Hosts have no abi, so neither do patterns.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostPattern {
    /// `None` is `*`.
    os: Option<String>,
    /// `None` is `*`.
    arch: Option<String>,
}

impl HostPattern {
    /// Parse and normalize a host pattern.
    pub fn parse(value: &str) -> Result<Self, PlatformError> {
        const KIND: &str = "host pattern";
        if value == "*" {
            return Ok(Self { os: None, arch: None });
        }
        let parts = split(KIND, value)?;
        let [os, arch] = parts.as_slice() else {
            return Err(PlatformError::new(KIND, "expected <os>-<arch> (a part may be '*') or '*'; a host has no abi"));
        };
        let part = |p: &str, normalize: fn(&str) -> &str| -> Result<Option<String>, PlatformError> {
            if p == "*" {
                return Ok(None);
            }
            check_part(KIND, p)?;
            Ok(Some(normalize(p).to_string()))
        };
        Ok(Self { os: part(os, normalize_os)?, arch: part(arch, normalize_arch)? })
    }

    /// The os a host must have; `None` is any (`*`).
    pub fn os(&self) -> Option<&str> {
        self.os.as_deref()
    }

    /// The arch a host must have; `None` is any (`*`).
    pub fn arch(&self) -> Option<&str> {
        self.arch.as_deref()
    }

    /// `true` if `host` matches (its abi, if any, is ignored).
    pub fn matches(&self, host: &Platform) -> bool {
        self.os.as_deref().is_none_or(|os| os == host.os)
            && self.arch.as_deref().is_none_or(|arch| arch == host.arch)
    }
}

impl fmt::Display for HostPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.os, &self.arch) {
            (None, None) => f.write_str("*"),
            (os, arch) => write!(f, "{}-{}", os.as_deref().unwrap_or("*"), arch.as_deref().unwrap_or("*")),
        }
    }
}

impl FromStr for HostPattern {
    type Err = PlatformError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Detect the platform of this machine (`<os>-<arch>`, no abi).
///
/// The host is the machine's arch, not the binary's: an x86_64 binary
/// running under Rosetta on an arm64 Mac reports `macos-aarch64`.
pub fn detect_host() -> Result<Platform, PlatformError> {
    host_from_consts(std::env::consts::OS, std::env::consts::ARCH, rosetta_translated())
}

/// Map `std::env::consts::{OS, ARCH}` to a canonical host. Only the fixed
/// [`HOST_OS`] × [`HOST_ARCH`] table is reported; anything else is an
/// error, so a hostless name can never become a host.
fn host_from_consts(os: &str, arch: &str, translated: bool) -> Result<Platform, PlatformError> {
    const KIND: &str = "host";
    let arch = match arch {
        "x86" => "i686",
        "arm" => "armv7",
        "x86_64" if os == "macos" && translated => "aarch64",
        other => other,
    };
    if !HOST_OS.contains(&os) || !HOST_ARCH.contains(&arch) {
        return Err(PlatformError::new(KIND, "this machine's os or architecture is not a known host platform"));
    }
    Ok(Platform { os: os.to_string(), arch: arch.to_string(), abi: None })
}

/// `true` when this process is an x86_64 binary translated by Rosetta.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
fn rosetta_translated() -> bool {
    use std::os::raw::{c_char, c_int, c_void};
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            oldp: *mut c_void,
            oldlenp: *mut usize,
            newp: *mut c_void,
            newlen: usize,
        ) -> c_int;
    }
    let mut value: c_int = 0;
    let mut len = std::mem::size_of::<c_int>();
    // SAFETY: the name is a NUL-terminated literal, `value`/`len` describe a
    // valid c_int buffer, and nothing is written (newp is null).
    let rc = unsafe {
        sysctlbyname(
            c"sysctl.proc_translated".as_ptr(),
            (&mut value as *mut c_int).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    // The sysctl does not exist on Intel Macs (rc != 0): not translated.
    rc == 0 && value == 1
}

#[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
fn rosetta_translated() -> bool {
    false
}

/// Length check and split on `-`.
fn split<'a>(kind: &'static str, value: &'a str) -> Result<Vec<&'a str>, PlatformError> {
    if value.is_empty() {
        return Err(PlatformError::new(kind, "empty"));
    }
    if value.len() > MAX_PLATFORM_LEN {
        return Err(PlatformError::new(kind, format!("longer than {MAX_PLATFORM_LEN} bytes")));
    }
    Ok(value.split('-').collect())
}

/// One part: non-empty `[a-z0-9_]+`.
fn check_part(kind: &'static str, part: &str) -> Result<(), PlatformError> {
    if part.is_empty() {
        return Err(PlatformError::new(kind, "empty part"));
    }
    if !part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err(PlatformError::new(kind, "each part must be lowercase letters, digits or '_'"));
    }
    Ok(())
}

fn normalize_os(os: &str) -> &str {
    match os {
        "darwin" | "osx" => "macos",
        "win" => "windows",
        other => other,
    }
}

fn normalize_arch(arch: &str) -> &str {
    match arch {
        "amd64" | "x64" => "x86_64",
        "arm64" => "aarch64",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Platform {
        Platform::parse(s).unwrap()
    }

    #[test]
    fn parses_and_normalizes() {
        assert_eq!(p("linux-x86_64").to_string(), "linux-x86_64");
        assert_eq!(p("linux-x86_64-musl").abi(), Some("musl"));
        assert_eq!(p("darwin-arm64").to_string(), "macos-aarch64");
        assert_eq!(p("osx-amd64").to_string(), "macos-x86_64");
        assert_eq!(p("win-x64-msvc").to_string(), "windows-x86_64-msvc");
        assert_eq!(p("wasi-wasm32").to_string(), "wasi-wasm32");
    }

    #[test]
    fn rejects_outside_grammar() {
        for bad in [
            "", "linux", "-linux-x86_64", "linux-", "linux--x86_64", "Linux-x86_64", "linux-x86_64-musl-extra",
            "linux-x86.64", "linux-x86_64 ", "linux/x86_64", "linux-*", "../x-y",
        ] {
            assert!(Platform::parse(bad).is_err(), "{bad:?} must be rejected");
        }
        assert!(Platform::parse(&format!("linux-{}", "a".repeat(MAX_PLATFORM_LEN))).is_err());
    }

    #[test]
    fn error_does_not_echo_the_value() {
        let err = Platform::parse("evil$(rm)-x").unwrap_err().to_string();
        assert!(!err.contains("evil"), "{err}");
    }

    #[test]
    fn native_ignores_abi() {
        let host = p("linux-x86_64");
        assert!(p("linux-x86_64-musl").is_native_on(&host));
        assert!(p("linux-x86_64").is_native_on(&host));
        assert!(!p("linux-aarch64").is_native_on(&host));
        assert!(!p("windows-x86_64").is_native_on(&host));
    }

    #[test]
    fn hostless_targets() {
        assert!(p("wasi-wasm32").is_hostless());
        assert!(p("none-thumbv7em").is_hostless());
        assert!(p("ios-aarch64-sim").is_hostless());
        assert!(p("virtual-aarch64").is_hostless());
        assert!(!p("linux-x86_64-musl").is_hostless(), "the abi never makes a target hostless");
        assert_eq!(p("linux-x86_64-musl").native_host(), Some(p("linux-x86_64")));
        assert_eq!(p("wasi-wasm32").native_host(), None);
    }

    #[test]
    fn host_patterns() {
        let pat = |s: &str| HostPattern::parse(s).unwrap();
        let mac = p("macos-aarch64");
        assert!(pat("*").matches(&mac));
        assert!(pat("macos-*").matches(&mac));
        assert!(pat("*-aarch64").matches(&mac));
        assert!(pat("darwin-arm64").matches(&mac), "aliases are normalized in patterns too");
        assert!(!pat("linux-*").matches(&mac));
        assert!(!pat("*-x86_64").matches(&mac));
        assert_eq!(pat("osx-*").to_string(), "macos-*");
        assert_eq!((pat("osx-*").os(), pat("osx-*").arch()), (Some("macos"), None));
        assert_eq!(pat("*-*").to_string(), "*");
        for bad in ["", "linux", "linux-x86_64-musl", "*-*-*", "li*nux-x86_64", "LINUX-*"] {
            assert!(HostPattern::parse(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn host_detection_table() {
        assert_eq!(host_from_consts("linux", "x86_64", false).unwrap(), p("linux-x86_64"));
        assert_eq!(host_from_consts("macos", "aarch64", false).unwrap(), p("macos-aarch64"));
        assert_eq!(host_from_consts("macos", "x86_64", true).unwrap(), p("macos-aarch64"), "Rosetta reports the machine");
        assert_eq!(host_from_consts("macos", "x86_64", false).unwrap(), p("macos-x86_64"));
        assert_eq!(host_from_consts("windows", "x86", false).unwrap(), p("windows-i686"));
        assert!(host_from_consts("wasi", "wasm32", false).is_err());
        assert!(detect_host().is_ok(), "the test machine is a known host");
        assert!(detect_host().unwrap().abi().is_none());
    }
}
