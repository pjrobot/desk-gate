//! The `DURATION` argument of `desk-gate allow` and `desk-gate block`.
//!
//! The bash version handed it to `date -d "now + DURATION"`. This reads the
//! forms people use with that (`4hours`, `90min`, `2 hours 30 min`) without
//! needing GNU date, and nothing else: no calendar units, no dates.

/// Seconds in `text`, or `None` when it isn't a duration.
pub fn parse(text: &str) -> Option<u64> {
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    let mut total: u64 = 0;
    while !rest.is_empty() {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 {
            return None;
        }
        let count: u64 = rest[..digits].parse().ok()?;
        rest = rest[digits..].trim_start();
        let letters = rest.len()
            - rest
                .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                .len();
        let unit = unit_seconds(&rest[..letters])?;
        total = total.checked_add(count.checked_mul(unit)?)?;
        rest = rest[letters..].trim_start();
    }
    Some(total)
}

fn unit_seconds(unit: &str) -> Option<u64> {
    Some(match unit.to_ascii_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1,
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        "d" | "day" | "days" => 86_400,
        "w" | "week" | "weeks" => 604_800,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn reads_the_forms_date_reads() {
        assert_eq!(parse("4hours"), Some(4 * 3600));
        assert_eq!(parse("2hours"), Some(7200));
        assert_eq!(parse("90min"), Some(5400));
        assert_eq!(parse("2 hours 30 min"), Some(9000));
        assert_eq!(parse("1day"), Some(86_400));
        assert_eq!(parse("45 seconds"), Some(45));
        assert_eq!(parse("1h30m"), Some(5400));
    }

    // cli.bats: "a duration date can't read is refused".
    #[test]
    fn refuses_what_is_not_a_duration() {
        assert_eq!(parse("not a duration"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("hours"), None);
        assert_eq!(parse("10"), None);
        assert_eq!(parse("10 fortnights"), None);
        assert_eq!(parse("-5min"), None);
        assert_eq!(parse("99999999999999999999hours"), None);
        assert_eq!(parse("18446744073709551615weeks"), None);
    }
}
