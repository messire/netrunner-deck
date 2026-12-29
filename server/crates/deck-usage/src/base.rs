//! Where the totals of a `claude` begin that is about to go on with a
//! conversation: with those of the last one that ended by itself.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use crate::figures::{usages_of, Usages};

/// How much of the end is looked at first.
const TAIL: u64 = 1024 * 1024;

/// The base, and whether it is proven. A first start has none to go on from;
/// after a clean end it is the last `cost-state`. What a `claude` begins with
/// that goes on after a killed one is not known for sure; nor (`cut`) for one
/// that goes back to an earlier message, or is a copy.
pub fn of(transcript: Option<&Path>, cut: bool) -> (Option<Usages>, bool) {
    let Some(path) = transcript.filter(|p| p.is_file()) else {
        return (Some(Usages::new()), !cut);
    };
    let mut from = TAIL;
    loop {
        let Ok((text, whole)) = tail(path, from) else {
            return (None, false);
        };
        let mut calls = false;
        for line in text.lines().rev() {
            if line.starts_with("{\"type\":\"cost-state\"") {
                let v: Option<Value> = serde_json::from_str(line).ok();
                let base = v.and_then(|v| usages_of(&v["modelUsage"]));
                let proven = base.is_some() && !calls && !cut;
                return (base, proven);
            }
            calls |= line.contains("\"type\":\"assistant\"") && !line.contains("\"<synthetic>\"");
        }
        if whole {
            return if calls {
                (None, false)
            } else {
                (Some(Usages::new()), !cut)
            };
        }
        from *= 8;
    }
}

fn tail(path: &Path, n: u64) -> std::io::Result<(String, bool)> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(n)))?;
    let mut bytes = Vec::new();
    file.take(n).read_to_end(&mut bytes)?;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), n >= len))
}
