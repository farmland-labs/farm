//! SPDX-License-Identifier: MIT OR Apache-2.0

//! Making task output safe to store and to print.
//!
//! Task output is written to log files and later printed by `farm log`. A
//! task controls those bytes, so escape and control sequences in them could
//! act on the reader's terminal (an OSC 52 clipboard write, a window title,
//! cursor movement that hides lines). [`sanitize_line`] removes them: ANSI
//! sequences (including an unfinished `ESC` at the end of a line), C0
//! control characters except tab and carriage return, DEL, and C1 control
//! characters. Carriage returns stay: `farm log` collapses progress-bar
//! redraws on them.

/// Strip ANSI escape sequences (SGR colors, OSC hyperlinks, and
/// generic two-byte escapes) from `input`. Log files are read with
/// plain editors / grep, so leaving raw `\x1b[…m` and `\x1b]8;;…\x1b\\`
/// in them just produces noise.
///
/// Recognises:
/// - CSI sequences `ESC [ … <final-byte>` (covers SGR / cursor / mode).
/// - OSC sequences `ESC ] … BEL` or `ESC ] … ESC \` (covers `ESC ]8;;`
///   hyperlinks emitted by cargo / clippy).
/// - Any other `ESC <byte>` two-byte form (best-effort fallback).
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 == bytes.len() {
            // A lone ESC at the end of the line would combine with what
            // follows it on the reader's terminal: drop it.
            i += 1;
        } else if bytes[i] == 0x1b && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'[' => {
                    // CSI: ESC [ params... <final byte 0x40-0x7E>
                    i += 2;
                    while i < bytes.len() {
                        let b = bytes[i];
                        i += 1;
                        if (0x40..=0x7e).contains(&b) {
                            break;
                        }
                    }
                }
                b']' => {
                    // OSC: ESC ] ... terminator
                    // Terminator is BEL (0x07) or ST (ESC \).
                    i += 2;
                    while i < bytes.len() {
                        let b = bytes[i];
                        if b == 0x07 {
                            i += 1;
                            break;
                        }
                        if b == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                _ => {
                    // Plain ESC <byte>: skip both.
                    i += 2;
                }
            }
        } else {
            // UTF-8 safe: re-decode the next char from the original
            // string slice rather than the byte.
            let rest = &input[i..];
            if let Some(c) = rest.chars().next() {
                out.push(c);
                i += c.len_utf8();
            } else {
                i += 1;
            }
        }
    }
    out
}

/// `true` for characters a log line must not carry: C0 controls except tab
/// and carriage return, DEL, and C1 controls.
fn is_unsafe_control(c: char) -> bool {
    matches!(c, '\u{00}'..='\u{08}' | '\u{0A}'..='\u{0C}' | '\u{0E}'..='\u{1F}' | '\u{7F}'..='\u{9F}')
}

/// Strip ANSI sequences, then every remaining unsafe control character.
pub fn sanitize_line(input: &str) -> String {
    let stripped = strip_ansi(input);
    if stripped.chars().any(is_unsafe_control) {
        stripped.chars().filter(|c| !is_unsafe_control(*c)).collect()
    } else {
        stripped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_esc_cannot_start_a_sequence() {
        // An ESC at the end of one line followed by `]52;c;…BEL` on the
        // next used to survive as an OSC 52 clipboard write.
        assert_eq!(sanitize_line("x\x1b"), "x");
        assert_eq!(sanitize_line("]52;c;ZXZpbA==\x07"), "]52;c;ZXZpbA==");
    }

    #[test]
    fn controls_are_removed_tab_and_cr_kept() {
        assert_eq!(sanitize_line("a\x07b\x08c\x7fd\u{9b}e"), "abcde");
        assert_eq!(sanitize_line("a\tb\rc"), "a\tb\rc");
        assert_eq!(sanitize_line("héllo \x1b[31mwörld\x1b[0m"), "héllo wörld");
    }
}
