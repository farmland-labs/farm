//! SPDX-License-Identifier: MIT OR Apache-2.0

//! How farm prints durations of runs and operations.

/// Seconds with millisecond precision up to a minute (`45.935s`), then
/// minutes and hours (`2m 05s`, `1h 02m 05s`), where milliseconds only
/// distract.
pub fn human(ms: u64) -> String {
    let secs = ms / 1000;
    match secs {
        0..=59 => format!("{secs}.{:03}s", ms % 1000),
        60..=3599 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m {:02}s", secs / 3600, secs / 60 % 60, secs % 60),
    }
}

/// [`human`] with a minus sign for a negative duration (`-0.149s`).
pub fn signed(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    format!("{sign}{}", human(ms.unsigned_abs()))
}

#[cfg(test)]
mod tests {
    use super::{human, signed};

    #[test]
    fn negative_durations_keep_their_sign() {
        assert_eq!(signed(155), "0.155s");
        assert_eq!(signed(0), "0.000s");
        assert_eq!(signed(-149), "-0.149s");
        assert_eq!(signed(-125_000), "-2m 05s");
    }

    #[test]
    fn scales_with_magnitude() {
        assert_eq!(human(0), "0.000s");
        assert_eq!(human(155), "0.155s");
        assert_eq!(human(45_935), "45.935s");
        assert_eq!(human(59_999), "59.999s");
        assert_eq!(human(60_000), "1m 00s");
        assert_eq!(human(125_400), "2m 05s");
        assert_eq!(human(3_725_000), "1h 02m 05s");
    }
}
