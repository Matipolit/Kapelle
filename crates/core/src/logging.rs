//! The log on stderr, for Kapelle and the relay: `env_logger`, its lines as it
//! writes them itself. Only their times are made here, since for those it
//! would bring a library of time zones, and one of regular expressions for its
//! filter (`RUST_LOG=debug/text` finds the text as it is).

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use env_logger::fmt::style::AnsiColor;

/// Starts the log, of what `RUST_LOG` says, or else `filter`.
pub fn start(filter: &str) {
    let dim = AnsiColor::BrightBlack.on_default();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(filter))
        .format(move |out, record| {
            let (level, target) = (record.level(), record.target());
            let style = out.default_level_style(level);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
            writeln!(out, "{dim}[{dim:#}{} {style}{level:<5}{style:#} {target}{dim}]{dim:#} {}", utc(now), record.args())
        })
        .init();
}

/// `seconds` since 1970 as `2026-12-25T09:30:00Z`.
fn utc(seconds: u64) -> String {
    // SAFETY: `tm` is plain data, filled in by `gmtime_r`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let time = seconds as libc::time_t;
    if unsafe { libc::gmtime_r(&time, &mut tm) }.is_null() {
        return format!("{seconds}s");
    }
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_written_in_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_827_696), "2000-02-29T12:34:56Z");
        assert_eq!(utc(1_798_190_999), "2026-12-25T09:29:59Z");
    }
}
