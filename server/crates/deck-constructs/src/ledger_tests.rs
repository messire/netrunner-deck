use super::*;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    Dir(std::env::temp_dir().join(format!("deck-ledger-{}", crate::runs::random())))
}

fn fact(text: &str) -> Record {
    Record {
        kind: "fact".into(),
        bot: Some("bot-1".into()),
        text: text.into(),
        ..Default::default()
    }
}

fn find(l: &Ledger, query: &str) -> Vec<String> {
    let q = Query {
        words: query.split_whitespace().map(str::to_string).collect(),
        limit: 100,
        ..Default::default()
    };
    let (found, _) = l.search(&q).unwrap();
    found.into_iter().map(|r| r.text).collect()
}

#[test]
fn a_step_repeated_is_written_once_also_after_a_restart() {
    let d = dir();
    let step = || Record {
        op: Some("bot-1/end/recorded".into()),
        ..fact("it ended")
    };
    let l = Ledger::open(d.0.clone());
    assert_eq!(l.append(step(), &[]), Ok(Some(1)));
    assert_eq!(l.append(step(), &[]), Ok(None));
    drop(l);
    let l = Ledger::open(d.0.clone());
    assert_eq!(l.append(step(), &[]), Ok(None));
    assert!(l.has("bot-1/end/recorded"));
    assert_eq!(l.append(fact("more"), &[]), Ok(Some(2)));
    assert_eq!(find(&l, ""), ["more", "it ended"]);
}

#[test]
fn a_line_cut_by_a_crash_is_dropped_and_the_next_one_stands_alone() {
    let d = dir();
    let l = Ledger::open(d.0.clone());
    l.append(fact("one"), &[]).unwrap();
    l.append(fact("two"), &[]).unwrap();
    drop(l);
    let path = path_of(&d.0, 1);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 5]).unwrap();
    let l = Ledger::open(d.0.clone());
    assert_eq!(find(&l, ""), ["one"]);
    assert_eq!(l.append(fact("three"), &[]), Ok(Some(2)));
    drop(l);
    assert_eq!(find(&Ledger::open(d.0.clone()), ""), ["three", "one"]);
}

#[test]
fn it_goes_on_in_a_new_segment_and_finds_what_is_in_the_old_ones() {
    let d = dir();
    let l = Ledger::open(d.0.clone());
    let long = "x ".repeat(8000);
    for n in 0..600 {
        l.append(fact(&format!("number{n}. {long}")), &[]).unwrap();
    }
    assert!(segments(&d.0).unwrap().len() >= 2);
    for l in [l, Ledger::open(d.0.clone())] {
        assert_eq!(find(&l, "number3.").len(), 1);
        assert_eq!(find(&l, "number599.").len(), 1);
    }
}

#[test]
fn the_search_goes_page_by_page_and_by_what_a_record_is_of() {
    let d = dir();
    let l = Ledger::open(d.0.clone());
    for n in 0..5u64 {
        let r = Record {
            at_ms: n * 10,
            task: (n % 2 == 0).then(|| "T-1".into()),
            data: json!({ "room": format!("Blue {n}") }),
            ..fact("said")
        };
        l.append(r, &[]).unwrap();
    }
    let seqs = |q: Query| {
        let (found, more) = l.search(&q).unwrap();
        (found.iter().map(|r| r.seq).collect::<Vec<_>>(), more)
    };
    let q = |before, limit| Query {
        before,
        limit,
        ..Default::default()
    };
    assert_eq!(seqs(q(None, 2)), (vec![5, 4], true));
    assert_eq!(seqs(q(Some(4), 3)), (vec![3, 2, 1], false));
    let task = Query {
        task: Some("T-1".into()),
        from_ms: Some(10),
        ..q(None, 9)
    };
    assert_eq!(seqs(task), (vec![5, 3], false));
    let other = Query {
        bot: Some("bot-2".into()),
        ..q(None, 9)
    };
    assert_eq!(seqs(other), (vec![], false));
    assert_eq!(find(&l, "blue 3").len(), 1);
}

#[test]
fn no_token_gets_in_wherever_it_stands() {
    let d = dir();
    let l = Ledger::open(d.0.clone());
    let known = [("vault:ROOM".to_string(), "correct horse".to_string())];
    let r = Record {
        data: json!({ "in": ["glpat-abcdefghijklmnopqrst", { "url": "https://me:hunter22@acme.example/x" }] }),
        ..fact(&format!(
            "it said correct horse, ghp_{} and Authorization: Bearer {}",
            "a1".repeat(18),
            "b2".repeat(12)
        ))
    };
    l.append(r, &known).unwrap();
    let kept = std::fs::read_to_string(path_of(&d.0, 1)).unwrap();
    for gone in ["correct horse", "a1a1", "b2b2", "glpat-abc", "hunter22"] {
        assert!(!kept.contains(gone), "{gone} in {kept}");
    }
    assert!(kept.contains("[vault:ROOM]") && kept.contains("https://me:[secret]@acme.example/x"));
    // Ordinary words that only start like one.
    for text in [
        "ask-me-anything-you-like-now",
        "http://host:80/path",
        "bearer of news",
    ] {
        assert_eq!(clean(text, &[]), text);
    }
}

#[cfg(unix)]
#[test]
fn it_is_for_the_user_alone_and_a_folder_away_is_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    std::fs::write(&d.0, "in the way").unwrap();
    let l = Ledger::open(d.0.clone());
    assert!(l.append(fact("lost?"), &[]).is_err());
    std::fs::remove_file(&d.0).unwrap();
    assert_eq!(l.append(fact("no"), &[]), Ok(Some(1)));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&d.0), mode(&path_of(&d.0, 1))), (0o700, 0o600));
}
