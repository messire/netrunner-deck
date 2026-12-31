//! When a bot runs next. Pure: the time comes in, the time goes out.
//!
//! Daylight saving: a cron time the clock skips runs at the moment the
//! clock lands after the gap; a time the clock shows twice runs once, the
//! first time, unless
//! the bot runs in every hour anyway. Missed times (the node was off) are not made up one by one:
//! the engine runs once and asks for the next from now.

use jiff::civil::{DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::spec::Trigger;

/// Five fields: minute, hour, day of month, month, day of week (0 or 7 =
/// Sunday). Each `*`, a number, `a-b`, a list, and `/step`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minute: u64,
    hour: u64,
    day: u64,
    month: u64,
    weekday: u64,
    /// Both day fields given: either is enough, as in every cron.
    any_day: bool,
}

fn field(text: &str, name: &str, low: u32, high: u32) -> Result<u64, String> {
    let bad = || format!("cron {name}: {text} is not {low} to {high}");
    let mut bits = 0u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().ok().filter(|s| *s > 0).ok_or_else(bad)?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" {
            (low, high)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?)
        } else {
            let a = range.parse().map_err(|_| bad())?;
            (a, if part.contains('/') { high } else { a })
        };
        if a < low || b > high || a > b {
            return Err(bad());
        }
        for n in (a..=b).step_by(step as usize) {
            bits |= 1 << n;
        }
    }
    Ok(bits)
}

impl Cron {
    pub fn parse(text: &str) -> Result<Cron, String> {
        let f: Vec<&str> = text.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = f[..] else {
            return Err(format!("cron needs five fields, not {}: {text}", f.len()));
        };
        let mut days = field(weekday, "day of week", 0, 7)?;
        if days & (1 << 7) != 0 {
            days |= 1;
        }
        let cron = Cron {
            minute: field(minute, "minute", 0, 59)?,
            hour: field(hour, "hour", 0, 23)?,
            day: field(day, "day of month", 1, 31)?,
            month: field(month, "month", 1, 12)?,
            weekday: days,
            any_day: !day.starts_with('*') && !weekday.starts_with('*'),
        };
        let utc = TimeZone::UTC;
        if cron.after(Timestamp::UNIX_EPOCH, &utc).is_none() {
            return Err(format!("cron {text} never comes"));
        }
        Ok(cron)
    }

    fn on_day(&self, at: DateTime) -> bool {
        let has = |bits: u64, n: i8| bits & (1 << n) != 0;
        let day = has(self.day, at.day());
        let week = has(self.weekday, at.weekday().to_sunday_zero_offset());
        has(self.month, at.month())
            && if self.any_day {
                day || week
            } else {
                day && week
            }
    }

    /// The first time strictly after `now`.
    pub fn after(&self, now: Timestamp, tz: &TimeZone) -> Option<Timestamp> {
        // Every hour: the clock's own hour that comes twice counts twice, or
        // a bot of every ten minutes would sleep through it.
        if self.hour == (1 << 24) - 1 {
            let minute = now.as_second().div_euclid(60) + 1;
            for m in minute..minute + 180 {
                let t = Timestamp::from_second(m * 60).ok()?;
                let at = t.to_zoned(tz.clone()).datetime();
                if self.minute & (1 << at.minute()) != 0 && self.on_day(at) {
                    return Some(t);
                }
            }
        }
        let start = now.to_zoned(tz.clone()).datetime();
        let mut date = start.date();
        // Nine years: 29 February over a century that has none.
        for _ in 0..(9 * 366) {
            if self.on_day(date.at(0, 0, 0, 0)) {
                for hour in (0..24).filter(|h| self.hour & (1 << h) != 0) {
                    for minute in (0..60).filter(|m| self.minute & (1 << m) != 0) {
                        let at = date.to_datetime(Time::constant(hour, minute, 0, 0));
                        // A gap: after it. Twice: the first. Never again for the second showing.
                        let Ok(t) = tz.to_ambiguous_timestamp(at).compatible() else {
                            continue;
                        };
                        if t > now {
                            return Some(t);
                        }
                    }
                }
            }
            date = date.checked_add(1.day()).ok()?;
        }
        None
    }
}

/// A named time zone, or the node's own.
pub fn zone(name: Option<&str>) -> Result<TimeZone, String> {
    match name {
        None => Ok(TimeZone::system()),
        Some(n) => TimeZone::get(n).map_err(|_| format!("time zone {n} is not known")),
    }
}

/// The next start of `trigger` after `now_ms`; none for one that is not
/// started by the clock. An interval counts from `now_ms`.
pub fn next_ms(trigger: &Trigger, now_ms: u64) -> Option<u64> {
    match trigger {
        Trigger::Interval { every_s } => Some(now_ms + every_s * 1000),
        Trigger::Cron { cron, tz } => {
            let now = Timestamp::from_millisecond(i64::try_from(now_ms).ok()?).ok()?;
            let at = Cron::parse(cron)
                .ok()?
                .after(now, &zone(tz.as_deref()).ok()?)?;
            u64::try_from(at.as_millisecond()).ok()
        }
        Trigger::Live | Trigger::Event => None,
    }
}

/// So often a day `trigger` starts it at most; a cron line: on a day it runs.
pub fn rounds_a_day(trigger: &Trigger) -> u32 {
    match trigger {
        Trigger::Interval { every_s } => 86400u64.div_ceil((*every_s).max(1)) as u32,
        Trigger::Cron { cron, .. } => {
            Cron::parse(cron).map_or(0, |c| c.minute.count_ones() * c.hour.count_ones())
        }
        Trigger::Live | Trigger::Event => 0,
    }
}

/// The node's own zone by name, when it has one.
pub fn local_zone() -> Option<String> {
    TimeZone::system().iana_name().map(str::to_string)
}

/// The day the AI budget counts in (the node's own midnight).
pub fn day_of(now_ms: u64) -> String {
    i64::try_from(now_ms)
        .ok()
        .and_then(|ms| Timestamp::from_millisecond(ms).ok())
        .map(|t| t.to_zoned(TimeZone::system()).date().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interval_that_does_not_divide_the_day_counts_its_last_round() {
        let of = |every_s| rounds_a_day(&Trigger::Interval { every_s });
        assert_eq!([60, 50_000, 86_400, 604_800].map(of), [1440, 2, 1, 1]);
    }

    fn next(cron: &str, tz: &str, from: &str) -> String {
        let tz = zone(Some(tz)).unwrap();
        let from: Timestamp = from.parse().unwrap();
        Cron::parse(cron)
            .unwrap()
            .after(from, &tz)
            .unwrap()
            .to_string()
    }

    #[test]
    fn the_plain_cases() {
        assert_eq!(
            next("*/15 * * * *", "UTC", "2026-12-23T01:07:00Z"),
            "2026-12-23T01:15:00Z"
        );
        assert_eq!(
            next("0 9 * * 1-5", "Europe/Belgrade", "2026-12-25T10:00:00Z"),
            "2026-12-28T08:00:00Z"
        );
        assert_eq!(
            next("0 0 29 2 *", "UTC", "2026-01-01T00:00:00Z"),
            "2028-02-29T00:00:00Z"
        );
        // Strictly after: the minute it ran in does not come again.
        assert_eq!(
            next("0 * * * *", "UTC", "2026-12-23T01:00:00Z"),
            "2026-12-23T02:00:00Z"
        );
        // Either day field is enough; 7 is Sunday.
        assert_eq!(
            next("0 0 1 * 7", "UTC", "2026-12-23T00:00:00Z"),
            "2026-12-27T00:00:00Z"
        );
    }

    #[test]
    fn daylight_saving_skips_nothing_and_repeats_nothing() {
        // 28 March 2027, 02:00 → 03:00 in Belgrade.
        assert_eq!(
            next("30 2 * * *", "Europe/Belgrade", "2027-03-27T12:00:00Z"),
            "2027-03-28T01:30:00Z"
        );
        // 25 October 2026, 03:00 → 02:00: 02:30 comes twice, the bot once.
        let first = next("30 2 * * *", "Europe/Belgrade", "2026-10-24T12:00:00Z");
        assert_eq!(first, "2026-10-25T00:30:00Z");
        assert_eq!(
            next("30 2 * * *", "Europe/Belgrade", &first),
            "2026-10-26T01:30:00Z"
        );
        // Every ten minutes goes on through the hour that comes twice.
        assert_eq!(
            next("*/10 * * * *", "Europe/Belgrade", "2026-10-25T00:50:00Z"),
            "2026-10-25T01:00:00Z"
        );
    }

    #[test]
    fn nonsense_is_refused() {
        for bad in [
            "",
            "* * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "5-1 * * * *",
            "*/0 * * * *",
            "a * * * *",
            "0 0 31 2 *",
        ] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
    }
}
