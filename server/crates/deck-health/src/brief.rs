//! The last sample in 96 bytes (ADR 0020, "On the way to Deck"): `[…]` in the
//! order of [`Brief`]'s fields, `null` for what is not known. A longer list is
//! of a newer version: what is not known here is left out.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::wire::{Brief, Cell, Row};

/// The rows losses and errors are added up of; as long as two briefs are apart.
pub const COVERS_MS: u64 = 15_000;

/// The most each figure can say. One that stands at it means "or more".
pub const MOST: [i64; 9] = [
    99_999_999,
    99_999_999,
    99_999_999_999,
    9999,
    9999,
    9999,
    99_999_999,
    99_999_999,
    99_999_999,
];

impl Brief {
    /// Of the rows of the last [`COVERS_MS`], the oldest first; `fixed` as in
    /// [`crate::wire::About`]. No rows: nothing is known. Losses and errors
    /// are those of the rows' `net_err` and `net_drop`: whoever knows the
    /// interface of one client's route puts its own in their place.
    pub fn of(rows: &[&Row], header: &[String], fixed: &BTreeMap<String, i64>, now: u64) -> Brief {
        let Some(last) = rows.last() else {
            return Brief::default();
        };
        let place = |col: &str| header.iter().position(|h| h == col);
        let of = |row: &Row, col: &str| -> Cell { *row.v.get(place(col)?)? };
        let since = last.at.saturating_sub(COVERS_MS);
        let mut brief = Brief {
            age_ms: i64::try_from(now.saturating_sub(last.at)).ok(),
            q_oldest_ms: of(last, "q_oldest_ms"),
            q_bytes: of(last, "q_bytes"),
            cpu_pm: of(last, "cpu_pm"),
            psi_mem_pm: of(last, "psi_mem_pm"),
            ..Brief::default()
        };
        let total = fixed.get("mem_total_mib").filter(|t| **t > 0);
        if let (Some(avail), Some(total)) = (of(last, "mem_avail_mib"), total) {
            brief.mem_avail_pm = Some(avail.saturating_mul(1000) / total);
        }
        // (A row at the very beginning covers time from before it.)
        for row in rows.iter().filter(|r| r.at > since || rows.len() == 1) {
            let (err, drop) = (of(row, "net_err"), of(row, "net_drop"));
            if err.is_none() && drop.is_none() {
                continue;
            }
            let add = |to: &mut Cell, more: Cell| {
                if let Some(more) = more {
                    *to = Some(to.unwrap_or(0).saturating_add(more));
                }
            };
            add(&mut brief.net_err, err);
            add(&mut brief.net_drop, drop);
            add(&mut brief.span_ms, i64::try_from(row.span).ok());
        }
        brief
    }

    fn cells(&self) -> [Cell; 9] {
        [
            self.age_ms,
            self.q_oldest_ms,
            self.q_bytes,
            self.cpu_pm,
            self.mem_avail_pm,
            self.psi_mem_pm,
            self.net_err,
            self.net_drop,
            self.span_ms,
        ]
    }

    /// The list on the wire. A figure above [`MOST`] is told as that, one below
    /// nothing cannot be and is not known.
    pub fn to_wire(&self) -> Value {
        let cells = self.cells();
        let told = cells
            .iter()
            .zip(MOST)
            .map(|(c, most)| c.filter(|v| *v >= 0).map(|v| v.min(most)));
        Value::from_iter(told)
    }

    /// `None`: that is no brief. A figure that is missing, or no whole number,
    /// is not known.
    pub fn from_wire(list: &Value) -> Option<Brief> {
        let list = list.as_array()?;
        let at = |i: usize| list.get(i)?.as_i64().filter(|v| *v >= 0);
        Some(Brief {
            age_ms: at(0),
            q_oldest_ms: at(1),
            q_bytes: at(2),
            cpu_pm: at(3),
            mem_avail_pm: at(4),
            psi_mem_pm: at(5),
            net_err: at(6),
            net_drop: at(7),
            span_ms: at(8),
        })
    }

    /// Whether a figure of this brief, as it came, may be more than it says.
    pub fn is_cut(&self) -> bool {
        self.cells().iter().zip(MOST).any(|(c, m)| *c >= Some(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{node_header, BRIEF_MAX};
    use serde_json::json;

    fn header() -> Vec<String> {
        node_header().iter().map(|c| c.to_string()).collect()
    }

    fn row(at: u64, cells: &[(&str, i64)]) -> Row {
        let mut v = vec![None; header().len()];
        for (col, value) in cells {
            let i = header().iter().position(|h| h == col).unwrap();
            v[i] = Some(*value);
        }
        Row {
            seq: at / 5000,
            at,
            up: at,
            span: 5000,
            v,
        }
    }

    #[test]
    fn the_largest_brief_fits_and_says_that_it_is_cut() {
        let max = Some(i64::MAX);
        let brief = Brief {
            age_ms: max,
            q_oldest_ms: max,
            q_bytes: max,
            cpu_pm: max,
            mem_avail_pm: max,
            psi_mem_pm: max,
            net_err: max,
            net_drop: max,
            span_ms: max,
        };
        let text = json!({ "b": brief.to_wire() }).to_string();
        assert!(text.len() <= BRIEF_MAX, "{}: {text}", text.len());
        let back = Brief::from_wire(&brief.to_wire()).unwrap();
        assert!(back.is_cut());
        assert_eq!(back.cells(), MOST.map(Some));
        // All unknown is no longer either.
        let none = json!({ "b": Brief::default().to_wire() }).to_string();
        assert!(none.len() <= BRIEF_MAX, "{none}");
    }

    #[test]
    fn unknown_stays_unknown_and_other_versions_are_read() {
        let brief = Brief {
            q_bytes: Some(0),
            cpu_pm: Some(410),
            net_err: Some(-1),
            ..Brief::default()
        };
        let wire = brief.to_wire();
        assert_eq!(
            wire,
            json!([null, null, 0, 410, null, null, null, null, null])
        );
        let back = Brief::from_wire(&wire).unwrap();
        assert_eq!((back.age_ms, back.q_bytes), (None, Some(0)));
        assert!(!back.is_cut());
        // Older: shorter. Newer: longer, and a figure of another kind.
        let old = Brief::from_wire(&json!([700, 1])).unwrap();
        assert_eq!((old.age_ms, old.q_oldest_ms), (Some(700), Some(1)));
        assert_eq!(old.span_ms, None);
        let new = json!([1, 2, 3, 4, "x", 6, 7, 8, 9, 10, {}]);
        let new = Brief::from_wire(&new).unwrap();
        assert_eq!((new.mem_avail_pm, new.span_ms), (None, Some(9)));
        assert_eq!(Brief::from_wire(&json!({"a": 1})), None);
    }

    #[test]
    fn losses_are_those_of_fifteen_seconds_and_the_rest_is_of_the_last_row() {
        let fixed = BTreeMap::from([("mem_total_mib".to_string(), 8000)]);
        let rows = [
            row(100_000, &[("net_err", 50), ("cpu_pm", 1)]),
            row(105_000, &[("net_err", 1), ("net_drop", 0)]),
            // The interface changed: no base.
            row(110_000, &[]),
            row(
                115_000,
                &[("net_err", 2), ("cpu_pm", 900), ("mem_avail_mib", 2000)],
            ),
        ];
        let rows: Vec<&Row> = rows.iter().collect();
        let b = Brief::of(&rows, &header(), &fixed, 117_000);
        assert_eq!((b.age_ms, b.cpu_pm), (Some(2000), Some(900)));
        assert_eq!(b.mem_avail_pm, Some(250));
        assert_eq!((b.net_err, b.net_drop), (Some(3), Some(0)));
        assert_eq!(b.span_ms, Some(10_000));
        assert_eq!(b.q_bytes, None);
        // Without the whole there is no share of it, and without rows nothing.
        let b = Brief::of(&rows, &header(), &BTreeMap::new(), 117_000);
        assert_eq!(b.mem_avail_pm, None);
        assert_eq!(Brief::of(&[], &header(), &fixed, 5), Brief::default());
    }
}
