//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Fuzzes the Farmfile parser, which reads untrusted input (any Farmfile
//! of a repository). It must never panic, hang or blow up on any input
//! up to the structure size limit.
//!
//!   cargo +nightly fuzz run parse_plan -- -max_len=262144 -timeout=2

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(content) = std::str::from_utf8(data) {
        let _ = farm::vendor::parse::parse_plan(content);
    }
});
