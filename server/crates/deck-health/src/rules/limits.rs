//! The limits of the rules, each with the reason for its default.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// More is worse: `over` begins it, under `back` it is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct High {
    pub over: i64,
    pub back: i64,
}

/// Less is worse: at `under` it begins, above `back` it is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Low {
    pub under: i64,
    pub back: i64,
}

/// For how long it has to be over the one and under the other, ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub on: u64,
    pub off: u64,
}

trait Valid {
    fn valid(&self) -> bool;
}

impl Valid for High {
    fn valid(&self) -> bool {
        self.over > 0 && self.back >= 0 && self.over >= self.back
    }
}

impl Valid for Low {
    fn valid(&self) -> bool {
        self.under >= 0 && self.under <= self.back
    }
}

impl Valid for Hold {
    /// More than an hour is a slip of the pen, not a wish.
    fn valid(&self) -> bool {
        self.on <= 3_600_000 && self.off <= 3_600_000
    }
}

impl Valid for u64 {
    fn valid(&self) -> bool {
        (1..=86_400_000).contains(self)
    }
}

const fn high(over: i64, back: i64) -> High {
    High { over, back }
}

const fn low(under: i64, back: i64) -> Low {
    Low { under, back }
}

const fn hold(on: u64, off: u64) -> Hold {
    Hold { on, off }
}

/// `value` with what `with` has in its place, and nothing `value` does not know.
fn laid_over(mut value: Value, with: &Value) -> Value {
    match (&mut value, with) {
        (Value::Object(have), Value::Object(new)) => {
            for (name, cell) in have {
                if let Some(new) = new.get(name) {
                    *cell = new.clone();
                }
            }
            value
        }
        _ => with.clone(),
    }
}

macro_rules! limits {
    ($($(#[$doc:meta])* $name:ident: $kind:ty = $value:expr;)*) => {
        /// All limits. Any part may be left out of a JSON object: the default
        /// stands in its place, also for one that is refused.
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(from = "Value")]
        pub struct Limits {
            $($(#[$doc])* pub $name: $kind,)*
        }

        impl Default for Limits {
            fn default() -> Self {
                Self { $($name: $value,)* }
            }
        }

        impl Limits {
            /// The limits, and the names of those that were refused: an
            /// `over` below its `back`, a figure that is none.
            pub fn read(json: &Value) -> (Self, Vec<&'static str>) {
                let mut limits = Self::default();
                let mut refused = Vec::new();
                $(if let Some(new) = json.get(stringify!($name)) {
                    let whole = serde_json::to_value(limits.$name)
                        .map(|value| laid_over(value, new))
                        .and_then(serde_json::from_value::<$kind>);
                    match whole {
                        Ok(value) if value.valid() => limits.$name = value,
                        _ => refused.push(stringify!($name)),
                    }
                })*
                (limits, refused)
            }
        }
    };
}

limits! {
    /// Nine tenths of all cores: what comes next has to wait; at three quarters there is room again.
    cpu_pm: High = high(900, 750);
    /// Full cores hurt only when somebody waits for one, a tenth of the time at least.
    psi_cpu_pm: High = high(100, 50);
    /// A build of a few seconds is no event.
    cpu_for: Hold = hold(30_000, 15_000);

    /// Under a tenth of the memory the system starts to take pages away.
    mem_avail_pm: Low = low(100, 150);
    /// The same when the whole is not known: 1 GiB holds one more agent, hardly two.
    mem_avail_mib: Low = low(1024, 1536);
    /// 1 MiB/s in and out at the same time: pages are fetched back that were just put away.
    swap_bs: High = high(1 << 20, 1 << 18);
    /// Somebody stood still for memory a tenth of the time.
    psi_mem_pm: High = high(100, 30);
    /// Three rows: one push into swap passes by itself.
    memory_for: Hold = hold(15_000, 15_000);
    /// Where neither swapping nor waiting can be seen (Windows; Linux without
    /// swap and PSI), half of that: what is left has to tell it alone.
    mem_alone_pm: Low = low(50, 100);
    mem_alone_mib: Low = low(512, 1024);
    /// And longer than a build that is linked.
    memory_alone_for: Hold = hold(60_000, 30_000);

    /// 50 ms is several times what even a turning disk needs for one operation.
    disk_lat_us: High = high(50_000, 20_000);
    /// Two operations waiting (hundredths): slow and in demand, not one slow read.
    disk_queue_c: High = high(200, 100);
    /// Somebody stood still for the disk three tenths of the time; builds alone reach two.
    psi_io_pm: High = high(300, 150);
    /// A flush of some seconds is usual.
    disk_for: Hold = hold(20_000, 15_000);

    /// Under 1 GiB a checkout or a build can fail at any moment.
    disk_free_mib: Low = low(1024, 2048);
    /// It does not swing: one row is enough.
    full_for: Hold = hold(1_000, 5_000);

    /// 3 s without the newest is what a person takes for a hang.
    queue_oldest_ms: High = high(3_000, 1_000);
    /// 4 MiB are half a minute on a slow line.
    queue_bytes: High = high(4 << 20, 1 << 20);
    /// Writes to clients stood still half of the time (per mille of it).
    write_blocked_pm: High = high(500, 100);
    /// Longer than one large answer takes to go.
    queue_for: Hold = hold(10_000, 10_000);

    /// The slowest twentieth takes 1 s: a click is felt as slow.
    run_us: High = high(1_000_000, 500_000);
    /// Git, archives, files, usage and accounts read or fetch much by nature.
    run_long_us: High = high(30_000_000, 15_000_000);
    /// Waiting for a thread should take nothing; half a second is a jam.
    wait_us: High = high(500_000, 200_000);
    /// One open call for a minute: longer than any of the long ones should be.
    calls_oldest_ms: High = high(60_000, 30_000);
    /// Short, as the percentiles are of the last 30 to 60 s already.
    handler_for: Hold = hold(10_000, 10_000);
    /// Durations are told of so many calls at least.
    calls_enough: u64 = 5;

    /// Errors in 30 s; a healthy interface has none for days.
    net_err: High = high(10, 3);
    /// Drops in 30 s; one or two a second are usual (packets nobody asked for).
    net_drop: High = high(100, 60);
    /// The window of 30 s has made it steady already.
    net_for: Hold = hold(5_000, 10_000);

    /// The window's timer came half a second late: typing stutters.
    ui_lag_ms: High = high(500, 200);
    /// One frame of a quarter of a second is a visible jerk.
    ui_paint_ms: High = high(250, 100);
    /// Two rows: one jerk is no event.
    ui_for: Hold = hold(10_000, 10_000);
    /// A window that stood still for 2 s is one at once.
    ui_hang_ms: u64 = 2_000;

    /// A round trip under 150 ms is never called slow, whatever is usual.
    rtt_us: High = high(150_000, 100_000);
    /// And it has to be three times the quiet one of this link (hundredths).
    rtt_times_c: High = high(300, 200);
    /// One second is slow on any link, also when it was never better.
    rtt_worst_us: High = high(1_000_000, 700_000);
    /// Round trips that differ by 100 ms, and by more than the quiet one takes.
    jitter_us: High = high(100_000, 50_000);
    /// Bytes were there and no channel had credit, half of the time (per mille of it).
    out_blocked_pm: High = high(500, 200);
    /// The mean way of a call (`credit` and `rest`); 1 s is several round trips of a poor line.
    way_us: High = high(1_000_000, 500_000);
    /// Longer than two pulses: one late pulse shows in its own row and the next one.
    transport_for: Hold = hold(40_000, 20_000);

    /// Two pulses in a row without an answer.
    beats_missed: High = high(2, 1);
    /// A quick reconnect is no loss.
    lost_for: Hold = hold(10_000, 1_000);
    /// A link that was never up in this run is still dialled: slow names, a jump
    /// host and a server that starts take their time.
    dial_for: Hold = hold(60_000, 1_000);

    /// So many agents more within a minute are told as an event of their own.
    agents_more: u64 = 5;
    /// So long without figures, and nobody knows what was meanwhile.
    gap_ms: u64 = 30_000;
    /// The same for durations: there may just have been no calls.
    calls_gap_ms: u64 = 120_000;
    /// The same thing again within 2 minutes is the same event.
    join_ms: u64 = 120_000;
}

impl From<Value> for Limits {
    fn from(json: Value) -> Self {
        Self::read(&json).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_partial_file_sets_what_it_has() {
        let limits: Limits =
            serde_json::from_value(json!({"cpu_pm": {"over": 800}, "join_ms": 1000, "new": 1}))
                .unwrap();
        assert_eq!(limits.cpu_pm, high(800, 750));
        assert_eq!(limits.join_ms, 1000);
        let rest = Limits {
            cpu_pm: Limits::default().cpu_pm,
            join_ms: Limits::default().join_ms,
            ..limits
        };
        assert_eq!(rest, Limits::default());
    }

    #[test]
    fn a_limit_that_makes_no_sense_is_refused_and_named() {
        let (limits, refused) = Limits::read(&json!({
            "cpu_pm": {"over": 700},
            "disk_free_mib": {"under": 4096},
            "rtt_us": "fast",
            "gap_ms": -1,
            "queue_for": {"on": 20000},
        }));
        assert_eq!(refused, ["cpu_pm", "disk_free_mib", "rtt_us", "gap_ms"]);
        let queue_for = hold(20_000, 10_000);
        assert_eq!(
            limits,
            Limits {
                queue_for,
                ..Limits::default()
            }
        );
        assert_eq!(Limits::read(&json!(null)).0, Limits::default());
    }

    #[test]
    fn the_defaults_are_valid_and_come_back_from_json() {
        let json = serde_json::to_value(Limits::default()).unwrap();
        assert_eq!(Limits::read(&json), (Limits::default(), vec![]));
    }
}
