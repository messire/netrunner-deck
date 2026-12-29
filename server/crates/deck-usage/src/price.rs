//! What tokens would cost at the provider's list prices. On a subscription
//! nobody pays that: it is `est`, never `paid`.

use crate::figures::Figures;

/// When the table was taken from
/// <https://platform.claude.com/docs/en/about-claude/pricing>.
pub const AS_OF: &str = "2026-12-29";

/// USD per million tokens: input, output, cache read, in thousandths. A
/// write costs 1.25 of the input for five minutes and twice it for an hour.
const TABLE: &[(&str, [u64; 3])] = &[
    ("claude-fable-5-2", [8000, 40000, 200]),
    ("claude-mythos-5-2", [8000, 40000, 200]),
    ("claude-fable-5-1", [10000, 50000, 250]),
    ("claude-mythos-5-1", [10000, 50000, 250]),
    ("claude-fable-5", [10000, 50000, 1000]),
    ("claude-mythos-5", [10000, 50000, 1000]),
    ("claude-opus-5-6", [4000, 20000, 200]),
    ("claude-opus-5-5", [4000, 20000, 200]),
    ("claude-opus-5", [5000, 25000, 500]),
    ("claude-opus-4-8", [5000, 25000, 500]),
    ("claude-opus-4-7", [5000, 25000, 500]),
    ("claude-opus-4-6", [5000, 25000, 500]),
    ("claude-opus-4-5", [5000, 25000, 500]),
    ("claude-opus-4-1", [15000, 75000, 1500]),
    ("claude-opus-4", [15000, 75000, 1500]),
    ("claude-sonnet-5-6", [2000, 10000, 100]),
    ("claude-sonnet-5-5", [2000, 10000, 100]),
    ("claude-sonnet-5", [2000, 10000, 200]),
    ("claude-sonnet-4-6", [3000, 15000, 300]),
    ("claude-sonnet-4-5", [3000, 15000, 300]),
    ("claude-sonnet-4", [3000, 15000, 300]),
    ("claude-haiku-5-5", [100, 500, 10]),
    ("claude-haiku-4-5", [1000, 5000, 100]),
];

/// A prompt longer than this costs five times as much on Haiku 5.5.
const LONG: u64 = 100_000;

/// The id without its date: `claude-haiku-4-5-20251001`.
fn undated(model: &str) -> &str {
    match model.rsplit_once('-') {
        Some((name, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => model,
    }
}

/// In billionths of a USD, so that sums of small calls stay right; `None`:
/// a model without a price here. `percent`: what fast mode and a region add.
/// `one`: these are the tokens of one call, so its length is known.
pub fn estimate(model: &str, f: &Figures, percent: u64, one: bool) -> Option<u64> {
    let model = undated(model);
    let (_, [input, out, read]) = TABLE.iter().find(|(name, _)| *name == model)?;
    let long = one && model == "claude-haiku-5-5" && f.input + f.cr + f.cw > LONG;
    let hour = f.cw1h.min(f.cw);
    let sum = f.input * input
        + f.out * out
        + f.cr * read
        + hour * input * 2
        + (f.cw - hour) * input * 5 / 4;
    Some(sum * if long { 5 } else { 1 } * percent / 100)
}
