//! Neutral telemetry figures: unknown is never counted as zero.

use deck_runtime::*;

#[test]
fn unknown_figures_make_the_tally_a_lower_bound() {
    let mut t = Tally::default();
    t.add(Some(10));
    assert_eq!(t.exact(), Some(10));
    t.add(None);
    t.add(Some(5));
    assert_eq!(t.known, 15);
    assert!(!t.complete);
    assert_eq!(t.exact(), None);
    let mut total = Tally::default();
    total.add(Some(1));
    total.merge(&t);
    assert_eq!((total.known, total.complete), (16, false));
}

#[test]
fn measures() {
    assert_eq!(Measure::Unknown.known(), None);
    assert_eq!(Measure::Exact(3).known(), Some(3));
    let json = serde_json::to_string(&Measure::Unknown).unwrap();
    assert_eq!(json, r#"{"kind":"unknown"}"#);
}
