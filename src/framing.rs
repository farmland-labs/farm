//! SPDX-License-Identifier: MIT OR Apache-2.0

//! farm's own lines in a build log, told apart from task output.
//!
//! A task can print anything, including text that starts with `[farm]`. So
//! farm does not mark its lines with a fixed prefix but with a tag that is
//! new for every run: `[farm:1a2b3c4d] operation=build …`. The tag comes from a
//! random source the task does not see (it is not in the environment), and
//! farm writes it as the first line of every log file, before any task
//! runs. A reader takes the tag from that first line and treats only lines
//! carrying it as farm's; anything else is task output, even when it looks
//! like farm's. Task output is written unchanged.
//!
//! The tag stops output that only *prints* text (a test echoing its input,
//! a tool printing a crafted file name). A task that reads the log file
//! while it is written can learn the tag; such code can also edit the file
//! directly, so that is the same-user boundary, not something a tag fixes.

/// What farm prints on the terminal, and what `farm log` shows in place of
/// a verified tag.
pub const PLAIN: &str = "[farm]";

/// Hex digits in a tag.
const TAG_HEX: usize = 8;

/// A fresh tag, `[farm:<8 hex>]`.
pub fn new_tag() -> String {
    // The first 8 hex digits of a v4 UUID are all random bits.
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("[farm:{}]", &id[..TAG_HEX])
}

/// The tag a log file was written with: the tag its first line starts
/// with. `None` for a file not written by this farm.
pub fn tag_of(content: &str) -> Option<&str> {
    let first = content.lines().next()?;
    let end = first.find(']')?;
    let tag = &first[..=end];
    let hex = tag.strip_prefix("[farm:")?.strip_suffix(']')?;
    (hex.len() == TAG_HEX && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(tag)
}

/// If `line` is farm's (starts with `tag` and a space), the text after it.
pub fn strip_tag<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    line.strip_prefix(tag)?.strip_prefix(' ')
}

/// `true` for a line that looks like farm's without carrying the run's
/// tag: `[farm] …` or `[farm:…] …`.
pub fn imitates(line: &str) -> bool {
    line.starts_with("[farm]") || line.starts_with("[farm:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_fresh_and_readable() {
        let a = new_tag();
        assert_ne!(a, new_tag());
        let log = format!("{a} log goal=build variant=default\nhello\n");
        assert_eq!(tag_of(&log), Some(a.as_str()));
        assert_eq!(strip_tag(&format!("{a} stage=x"), &a), Some("stage=x"));
    }

    #[test]
    fn untagged_files_have_no_tag() {
        assert_eq!(tag_of("[farm] stage=x\n"), None);
        assert_eq!(tag_of("[farm:XYZ] stage=x\n"), None);
        assert_eq!(tag_of("hello\n"), None);
        assert_eq!(tag_of(""), None);
    }

    #[test]
    fn imitations_are_recognised() {
        assert!(imitates("[farm] exit_code=0"));
        assert!(imitates("[farm:deadbeef] exit_code=0"));
        assert!(!imitates("farm says hi"));
    }
}
