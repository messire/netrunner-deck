//! `deck.health.*` of a real server: over its start, its end and the next one.

use deck_health::history::gaps_in_rows;
use deck_health::wire::{Page, Row, BRIEF_MAX};

use super::*;

/// What a reader has: the runs it saw, each with its rows.
#[derive(Default)]
struct Reader {
    runs: Vec<(String, Vec<Row>)>,
    have: Option<String>,
    header: Vec<String>,
}

impl Reader {
    /// The next page after what it has. `false`: it has to wait.
    fn page(&mut self, s: &Server) -> bool {
        const MAX: usize = 6000;
        let mut ask = json!({ "step": 0, "max": MAX, "have": self.have });
        if let Some((run, rows)) = self.runs.last() {
            ask["run"] = json!(run);
            ask["after"] = json!(rows.last().map_or(0, |r| r.seq));
        } else {
            (ask["run"], ask["after"]) = (json!("none"), json!(0));
        }
        let page = s.told("deck.health.read", ask);
        if page["wait_ms"].is_u64() {
            return false;
        }
        assert!(page.to_string().len() <= MAX);
        let page: Page = serde_json::from_value(page).unwrap();
        if let Some(about) = page.about {
            (self.have, self.header) = (Some(about.hash), about.header);
        }
        let of = page.of.expect("a page by cursor is of one run");
        if self.runs.last().is_none_or(|(run, _)| *run != of) {
            self.runs.push((of, Vec::new()));
        }
        let rows = &mut self.runs.last_mut().unwrap().1;
        rows.extend(page.rows);
        true
    }

    fn cell(&self, row: &Row, col: &str) -> Option<i64> {
        row.v[self.header.iter().position(|h| h == col).unwrap()]
    }
}

impl Server {
    fn stopped(&mut self) {
        let _ = self.ask("server.stop", json!({}));
        until("its end", || self.child.try_wait().unwrap());
    }

    fn started(&mut self) {
        self.child = Server::spawn(&self.dir);
        until("the next server", || self.ask("ping", json!({})).ok());
    }
}

#[test]
fn a_node_tells_how_it_is_and_was_before_its_server_ended() {
    let mut s = Server::start("health");
    let detail = |s: &Server, on: bool| s.told("deck.health.detail", json!({ "on": on }));
    let until_ = detail(&s, true)["until"].as_u64().unwrap();
    let ends = std::time::UNIX_EPOCH + Duration::from_millis(until_);
    let left = ends.duration_since(std::time::SystemTime::now()).unwrap();
    assert!(left <= Duration::from_secs(300) && left > Duration::from_secs(240));

    // Page after page until there are some rows, none of them twice.
    let mut reader = Reader::default();
    until("some rows", || {
        reader.page(&s);
        (reader.runs.last()?.1.len() >= 4).then_some(())
    });
    assert_eq!(reader.runs.len(), 1, "nothing was measured before");
    let rows = reader.runs[0].1.clone();
    let seqs: Vec<u64> = rows.iter().map(|r| r.seq).collect();
    assert_eq!(seqs, (1..=rows.len() as u64).collect::<Vec<_>>());
    // The first one has nothing to compare with: not known, and not 0.
    assert_eq!((rows[0].span, reader.cell(&rows[0], "cpu_pm")), (0, None));
    assert_eq!(reader.cell(&rows[0], "q_in"), None);
    let last = rows.last().unwrap();
    assert!(last.span > 0);
    for known in ["cpu_pm", "own_rss_kib", "q_in", "calls_open", "conns"] {
        assert!(reader.cell(last, known).is_some(), "{known}: {last:?}");
    }

    // The brief: of the interface the client came to, or not at all.
    let pulse = |iface: &str| s.told("deck.health.pulse", json!({ "iface": iface }));
    let brief = until("the losses of an interface", || {
        let brief = pulse("127.0.0.1");
        (!brief["b"][6].is_null()).then_some(brief)
    });
    assert!(brief.to_string().len() <= BRIEF_MAX, "{brief}");
    assert!(brief["b"][0].as_u64().unwrap() < 60_000 && brief["b"][3].is_u64());
    let other = pulse("203.0.113.9");
    assert!(other["b"][6].is_null() && other["b"][3].is_u64(), "{other}");
    assert!(s.ask("deck.health.pulse", json!({ "iface": "x" })).is_err());
    assert!(detail(&s, false)["until"].is_null());

    // What was measured outlives the server. The next one is another run, and
    // nobody measured in between.
    s.stopped();
    std::thread::sleep(Duration::from_secs(2));
    s.started();
    until("a row of the next server", || {
        reader.page(&s);
        (reader.runs.len() == 2 && !reader.runs[1].1.is_empty()).then_some(())
    });
    let (old, new) = (&reader.runs[0].1, &reader.runs[1].1);
    assert!(old.len() >= rows.len() && old.windows(2).all(|r| r[0].seq + 1 == r[1].seq));
    assert_eq!((new[0].seq, new[0].span), (1, 0));
    let all: Vec<&Row> = old.iter().chain(new).collect();
    let gaps = gaps_in_rows(&all, old[1].at, new[0].at);
    assert_eq!(gaps, [[old.last().unwrap().at, new[0].at]]);
    // A new reader finds the same.
    let mut fresh = Reader::default();
    until("the first run again", || fresh.page(&s).then_some(()));
    assert_eq!(fresh.runs[0], (reader.runs[0].0.clone(), old.clone()));

    // Switched off: nothing is known, and that is what it says.
    s.stopped();
    let off = json!({ "collect": false }).to_string();
    std::fs::write(s.data().join("health.json"), off).unwrap();
    s.started();
    let brief = s.told("deck.health.pulse", json!({}));
    assert_eq!(brief, json!({ "b": vec![Value::Null; 9] }));
    assert!(detail(&s, true)["until"].is_null());
    let page = s.told("deck.health.read", json!({}));
    assert_eq!((&page["seq"], &page["every_ms"]), (&json!(0), &json!(0)));
    assert!(page.get("rows").is_none() && page["kept_from"].is_null());
}
