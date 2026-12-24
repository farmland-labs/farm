//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Masking of secret values in farm's output (farm ADR 0003 §6).
//!
//! The values of declared secrets are replaced with `***` in what farm
//! writes to the terminal and its logs. Masking is best effort, as in any
//! CI: a script that encodes, splits or transforms a secret defeats it.
//!
//! Lines are masked whole. The interactive (PTY) relay passes byte chunks,
//! where a secret can be split across two reads: [`Stream`] holds back the
//! end of a chunk while it could still be the start of a secret.

use std::borrow::Cow;
use std::sync::OnceLock;

/// What a secret value becomes.
pub const MASK: &str = "***";

/// The secret values of this process, installed once per run.
static GLOBAL: OnceLock<Masker> = OnceLock::new();

/// Install the values to mask for this process. Later calls are ignored:
/// farm runs one plan per process.
pub fn install(values: Vec<String>) {
    if !values.is_empty() {
        let _ = GLOBAL.set(Masker::new(values));
    }
}

/// `line` with the installed secrets masked.
pub fn line(line: &str) -> Cow<'_, str> {
    match GLOBAL.get() {
        Some(m) => m.mask(line),
        None => Cow::Borrowed(line),
    }
}

/// A stream masker over the installed secrets.
pub fn stream() -> Stream<'static> {
    Stream { masker: GLOBAL.get(), pending: Vec::new() }
}

/// A set of secret values.
#[derive(Debug)]
pub struct Masker {
    /// Longest first, so a secret containing another is masked whole.
    secrets: Vec<Vec<u8>>,
}

impl Masker {
    pub fn new(values: Vec<String>) -> Self {
        let mut secrets: Vec<Vec<u8>> = values.into_iter().filter(|v| !v.is_empty()).map(String::into_bytes).collect();
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        secrets.dedup();
        Self { secrets }
    }

    /// `text` with every secret replaced by [`MASK`].
    pub fn mask<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !self.secrets.iter().any(|s| contains(text.as_bytes(), s)) {
            return Cow::Borrowed(text);
        }
        Cow::Owned(String::from_utf8_lossy(&self.mask_bytes(text.as_bytes())).into_owned())
    }

    fn mask_bytes(&self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        let mut i = 0;
        'outer: while i < data.len() {
            for s in &self.secrets {
                if data[i..].starts_with(s) {
                    out.extend_from_slice(MASK.as_bytes());
                    i += s.len();
                    continue 'outer;
                }
            }
            out.push(data[i]);
            i += 1;
        }
        out
    }

    /// Length of the longest end of `data` that is the start of a secret.
    fn partial_tail(&self, data: &[u8]) -> usize {
        let longest = self.secrets.first().map_or(0, Vec::len);
        (1..longest.min(data.len() + 1))
            .rev()
            .find(|&n| self.secrets.iter().any(|s| s.len() > n && s.starts_with(&data[data.len() - n..])))
            .unwrap_or(0)
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Masks a byte stream read in chunks.
pub struct Stream<'a> {
    masker: Option<&'a Masker>,
    pending: Vec<u8>,
}

impl<'a> Stream<'a> {
    /// A stream masker over `masker`'s secrets.
    pub fn new(masker: &'a Masker) -> Self {
        Self { masker: Some(masker), pending: Vec::new() }
    }

    /// The masked bytes of `chunk` that can be written now. The end of the
    /// chunk is held back while it could be the start of a secret; a prompt
    /// that is not shows at once.
    pub fn push<'b>(&mut self, chunk: &'b [u8]) -> Cow<'b, [u8]> {
        let Some(m) = self.masker else { return Cow::Borrowed(chunk) };
        self.pending.extend_from_slice(chunk);
        let hold = m.partial_tail(&self.pending);
        let ready: Vec<u8> = self.pending.drain(..self.pending.len() - hold).collect();
        // A secret straddling `ready` and the held tail cannot exist: the
        // tail is the longest secret start, and anything before it is
        // complete.
        Cow::Owned(m.mask_bytes(&ready))
    }

    /// What is still held back, masked; call at the end of the stream.
    pub fn finish(&mut self) -> Vec<u8> {
        let rest = std::mem::take(&mut self.pending);
        match self.masker {
            Some(m) => m.mask_bytes(&rest),
            None => rest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masker() -> Masker {
        Masker::new(vec!["s3cr3t-token".into(), "s3cr3t".into()])
    }

    #[test]
    fn lines_are_masked() {
        let m = masker();
        assert_eq!(m.mask("token=s3cr3t-token end"), "token=*** end");
        assert_eq!(m.mask("a s3cr3t b s3cr3t"), "a *** b ***");
        assert!(matches!(m.mask("nothing here"), Cow::Borrowed(_)));
    }

    #[test]
    fn a_secret_split_across_chunks_is_masked() {
        let m = masker();
        let mut s = Stream::new(&m);
        let mut out = Vec::new();
        for chunk in [&b"key: s3c"[..], b"r3t-to", b"ken\nnext"] {
            out.extend_from_slice(&s.push(chunk));
        }
        out.extend(s.finish());
        assert_eq!(String::from_utf8(out).unwrap(), "key: ***\nnext");
    }

    #[test]
    fn only_a_possible_secret_start_is_held_back() {
        let m = masker();
        let mut s = Stream::new(&m);
        assert_eq!(&*s.push(b"Password: "), b"Password: ", "a prompt shows at once");
        assert_eq!(&*s.push(b"ab s3"), b"ab ", "'s3' may start a secret");
        assert_eq!(&*s.push(b"x"), b"s3x");
        assert!(s.finish().is_empty());
    }

    #[test]
    fn without_secrets_nothing_changes() {
        assert_eq!(line("plain"), "plain");
        let mut s = stream();
        assert_eq!(&*s.push(b"s3cr3t"), b"s3cr3t");
    }
}
