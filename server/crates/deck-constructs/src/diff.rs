//! What one version of a bot has that another has not: its files, line by
//! line, and the fields of its `bot.json`.

use crate::store::Files;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Unchanged lines shown around a change.
const AROUND: usize = 3;
/// Beyond this many pairs of lines the changed part is shown as replaced whole.
const PAIRS_MAX: usize = 2_000_000;

/// Each file that differs: `change` and `lines`, a unified diff without its
/// two head lines.
pub fn files(old: &Files, new: &Files) -> Vec<Value> {
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| {
            let (a, b) = (old.get(name), new.get(name));
            let change = match (a, b) {
                (None, _) => "added",
                (_, None) => "removed",
                (Some(a), Some(b)) if a == b => return None,
                _ => "changed",
            };
            let text = |t: Option<&String>| t.map_or("", String::as_str).to_string();
            Some(json!({ "path": name, "change": change, "lines": lines(&text(a), &text(b)) }))
        })
        .collect()
}

/// Each field of the spec that differs, by its path. A list is one value.
pub fn fields(old: &Value, new: &Value) -> Vec<Value> {
    fn flat(at: &str, v: &Value, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Object(o) if !o.is_empty() => {
                for (k, v) in o {
                    let path = if at.is_empty() {
                        k.clone()
                    } else {
                        format!("{at}.{k}")
                    };
                    flat(&path, v, out);
                }
            }
            // Not there and `null` mean the same in a spec.
            Value::Null => {}
            _ => {
                out.insert(at.into(), v.clone());
            }
        }
    }
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flat("", old, &mut a);
    flat("", new, &mut b);
    let paths: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    paths
        .into_iter()
        .filter(|p| a.get(*p) != b.get(*p))
        .map(|p| json!({ "field": p, "from": a.get(p), "to": b.get(p) }))
        .collect()
}

/// The lines with ` `, `-` or `+` before each, in parts headed `@@ -a,n +b,m @@`.
fn lines(old: &str, new: &str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (
        old.split_inclusive('\n').collect(),
        new.split_inclusive('\n').collect(),
    );
    let steps = steps(&a, &b);
    let mut near = vec![false; steps.len()];
    for i in (0..steps.len()).filter(|i| steps[*i].0 != ' ') {
        let end = (i + AROUND + 1).min(steps.len());
        near[i.saturating_sub(AROUND)..end].fill(true);
    }
    let mut out = Vec::new();
    let (mut at_a, mut at_b, mut i) = (0, 0, 0);
    while i < steps.len() {
        if !near[i] {
            at_a += 1;
            at_b += 1;
            i += 1;
            continue;
        }
        let end = (i..steps.len()).find(|j| !near[*j]).unwrap_or(steps.len());
        let part = &steps[i..end];
        let n = part.iter().filter(|s| s.0 != '+').count();
        let m = part.iter().filter(|s| s.0 != '-').count();
        // A side without lines is named by the line before it, as `diff -u` does.
        let from = |at: usize, n: usize| if n == 0 { at } else { at + 1 };
        out.push(format!(
            "@@ -{},{n} +{},{m} @@",
            from(at_a, n),
            from(at_b, m)
        ));
        for (mark, line) in part {
            out.push(format!("{mark}{}", line.trim_end_matches(['\n', '\r'])));
            if !line.ends_with('\n') {
                out.push("\\ No newline at end of file".into());
            }
        }
        at_a += n;
        at_b += m;
        i = end;
    }
    out
}

/// The way from `a` to `b` with the most lines kept.
fn steps<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(char, &'a str)> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (ra, rb) = (&a[head..], &b[head..]);
    let tail = (ra.iter().rev().zip(rb.iter().rev()))
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&ra[..ra.len() - tail], &rb[..rb.len() - tail]);
    let mut out: Vec<(char, &str)> = a[..head].iter().map(|l| (' ', *l)).collect();
    let (n, m) = (ma.len(), mb.len());
    if n.saturating_mul(m) > PAIRS_MAX {
        out.extend(ma.iter().map(|l| ('-', *l)));
        out.extend(mb.iter().map(|l| ('+', *l)));
    } else {
        // kept[i][j]: how many lines ma[i..] and mb[j..] can keep.
        let w = m + 1;
        let mut kept = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                kept[i * w + j] = if ma[i] == mb[j] {
                    kept[(i + 1) * w + j + 1] + 1
                } else {
                    kept[(i + 1) * w + j].max(kept[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && ma[i] == mb[j] {
                out.push((' ', ma[i]));
                i += 1;
                j += 1;
            } else if j == m || (i < n && kept[(i + 1) * w + j] >= kept[i * w + j + 1]) {
                out.push(('-', ma[i]));
                i += 1;
            } else {
                out.push(('+', mb[j]));
                j += 1;
            }
        }
    }
    out.extend(a[a.len() - tail..].iter().map(|l| (' ', *l)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_show_the_change_and_what_is_around_it() {
        let old: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let new = old
            .replace("line 5\n", "line five\n")
            .replace("line 18\n", "");
        assert_eq!(
            lines(&old, &new),
            [
                "@@ -2,7 +2,7 @@",
                " line 2",
                " line 3",
                " line 4",
                "-line 5",
                "+line five",
                " line 6",
                " line 7",
                " line 8",
                "@@ -15,6 +15,5 @@",
                " line 15",
                " line 16",
                " line 17",
                "-line 18",
                " line 19",
                " line 20"
            ]
        );
        assert_eq!(lines("", "a\nb\n"), ["@@ -0,0 +1,2 @@", "+a", "+b"]);
        assert_eq!(
            lines("a\n", "a"),
            [
                "@@ -1,1 +1,1 @@",
                "-a",
                "+a",
                "\\ No newline at end of file"
            ]
        );
        // Too many to compare pair by pair: still both sides, whole.
        let (old, new): (String, String) = (
            (0..1500).map(|n| format!("a{n}\n")).collect(),
            (0..1500).map(|n| format!("b{n}\n")).collect(),
        );
        assert_eq!(lines(&old, &new).len(), 3001);
    }

    #[test]
    fn fields_are_named_by_their_path() {
        let old = json!({ "name": "x", "limits": { "timeout_s": 30, "processes": 2 }, "read": ["a"], "about": null });
        let new = json!({ "name": "x", "limits": { "timeout_s": 60, "processes": 2 }, "read": ["a", "b"], "goal": "y" });
        assert_eq!(
            json!(fields(&old, &new)),
            json!([
                { "field": "goal", "from": null, "to": "y" },
                { "field": "limits.timeout_s", "from": 30, "to": 60 },
                { "field": "read", "from": ["a"], "to": ["a", "b"] },
            ])
        );
    }
}
