//! T3's times: ISO 8601 text in UTC, as JavaScript writes them.

use crate::model::Ts;

/// `2026-10-06T13:45:55.769Z` as ms since the epoch; the fraction is
/// optional and may be longer (what's past ms is dropped), and an offset
/// (`+01:00`) may stand for the `Z`. `None` for anything else.
pub fn parse_time(text: &str) -> Option<Ts> {
    let (text, offset) = match text.strip_suffix('Z') {
        Some(text) => (text, 0),
        None => {
            let (text, offset) = text.split_at_checked(text.len().checked_sub(6)?)?;
            let bytes = offset.as_bytes();
            let sign = match bytes[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            if bytes[3] != b':' || !bytes[1..3].iter().chain(&bytes[4..]).all(u8::is_ascii_digit) {
                return None;
            }
            (text, sign * (offset[1..3].parse::<i64>().ok()? * 3600 + offset[4..].parse::<i64>().ok()? * 60))
        }
    };
    let (seconds, fraction) = match text.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => (text, None),
    };
    let bytes = seconds.as_bytes();
    if bytes.len() != 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<i64> {
        let digits = &seconds[from..to];
        if digits.bytes().all(|byte| byte.is_ascii_digit()) { digits.parse().ok() } else { None }
    };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let millis = match fraction {
        None => 0,
        Some(fraction) => {
            if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            format!("{:0<3}", &fraction[..fraction.len().min(3)]).parse::<i64>().ok()?
        }
    };
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some((seconds - offset) * 1000 + millis)
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar
/// (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_and_long_fractions_parse() {
        assert_eq!(parse_time("2026-12-03T05:59:00.123456+00:00"), parse_time("2026-12-03T05:59:00.123Z"));
        assert_eq!(parse_time("2026-12-03T06:59:00+01:00"), parse_time("2026-12-03T05:59:00Z"));
        assert_eq!(parse_time("2026-12-03T04:29:00-01:30"), parse_time("2026-12-03T05:59:00Z"));
        assert_eq!(parse_time("2026-12-03T05:59:00Z"), Some(1_796_277_540_000));
        assert_eq!(parse_time("2026-12-03T05:59:00+0100"), None);
    }
}
