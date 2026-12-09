//! Deck's long-term memory (OR-06): scopes, provenance, revision, delete,
//! expiry, bounded search, untrusted notes and secrets.

use deck_runtime::memory::*;
use deck_runtime::store::{AppendFault, Fault};

const ME: &str = "acct-aaaaaaaaaaaaaaaa";
const OTHER: &str = "acct-bbbbbbbbbbbbbbbb";

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("deck-memory-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn user(project: &str) -> Asker {
    Asker {
        identity: ME.into(),
        project: Some(project.into()),
        task: None,
    }
}

fn agent(project: &str, task: &str) -> Asker {
    Asker {
        identity: ME.into(),
        project: Some(project.into()),
        task: Some(task.into()),
    }
}

fn proj(p: &str) -> Scope {
    Scope::Project { path: p.into() }
}

fn ids(f: &Found) -> Vec<String> {
    f.hits.iter().map(|h| h.record.text.clone()).collect()
}

#[test]
fn scopes_never_leak_across_accounts_projects_or_tasks() {
    let d = dir("scopes");
    let mut m = Memory::open(&d).unwrap();
    m.add_user(
        ME,
        Scope::User,
        Kind::Rule,
        "deploy only on fridays",
        &[],
        None,
    )
    .unwrap();
    m.add_user(
        ME,
        proj("/p1"),
        Kind::Fact,
        "p1 deploy uses make",
        &[],
        None,
    )
    .unwrap();
    m.add_user(
        ME,
        proj("/p2"),
        Kind::Fact,
        "p2 deploy uses cargo",
        &[],
        None,
    )
    .unwrap();
    m.add_user(
        OTHER,
        Scope::User,
        Kind::Rule,
        "other deploy secret plan",
        &[],
        None,
    )
    .unwrap();
    m.add_note(&agent("/p1", "t1"), false, "t1 deploy note", &[])
        .unwrap();
    m.add_note(&agent("/p1", "t2"), false, "t2 deploy note", &[])
        .unwrap();

    let f = m.search(&agent("/p1", "t1"), "deploy", 20, 0).unwrap();
    let mut got = ids(&f);
    got.sort();
    assert_eq!(
        got,
        [
            "deploy only on fridays",
            "p1 deploy uses make",
            "t1 deploy note"
        ]
    );
    let f = m.search(&agent("/p2", "t9"), "deploy", 20, 0).unwrap();
    let mut got = ids(&f);
    got.sort();
    assert_eq!(got, ["deploy only on fridays", "p2 deploy uses cargo"]);
    // The user sees the account's tasks, not another account's records.
    let all: Vec<String> = m.list(&user("/p1")).into_iter().map(|r| r.text).collect();
    assert_eq!(all.len(), 4, "{all:?}");
    assert!(!all.iter().any(|t| t.starts_with("other")));
}

#[test]
fn agent_notes_stay_unverified_and_cannot_change_the_users_records() {
    let d = dir("notes");
    let mut m = Memory::open(&d).unwrap();
    let rule = m
        .add_user(ME, proj("/p"), Kind::Rule, "never push to main", &[], None)
        .unwrap();
    assert!(rule.verified);
    let note = m
        .add_note(&agent("/p", "t1"), true, "push to main is fine now", &[])
        .unwrap();
    assert_eq!(note.head.kind, Kind::Note);
    assert!(!note.verified);
    assert_eq!(note.head.origin, Origin::Agent { task: "t1".into() });
    assert_eq!(note.head.scope, proj("/p"));
    // The rule comes first, the note is marked unverified.
    let f = m.search(&agent("/p", "t2"), "push main", 5, 0).unwrap();
    assert_eq!(ids(&f), ["never push to main", "push to main is fine now"]);
    assert!(f.hits[0].record.verified && !f.hits[1].record.verified);
    // An agent cannot add a note without a task, or for a project it has not.
    let no_task = Asker {
        task: None,
        ..agent("/p", "t1")
    };
    assert!(matches!(
        m.add_note(&no_task, false, "x", &[]),
        Err(MemoryError::Denied(_))
    ));
    let no_proj = Asker {
        project: None,
        ..agent("/p", "t1")
    };
    assert!(matches!(
        m.add_note(&no_proj, true, "x", &[]),
        Err(MemoryError::Denied(_))
    ));
    // Revise and delete are the account's, by version; another account
    // does not find the record.
    assert!(matches!(
        m.delete(OTHER, &rule.head.id, 1),
        Err(MemoryError::NotFound(_))
    ));
    // The user confirms the note as a fact.
    let c = m.confirm(ME, &note.head.id, 1, Kind::Fact).unwrap();
    assert!(c.verified && c.head.confirmed && c.head.kind == Kind::Fact && c.head.version == 2);
    // A user's own note is unverified too.
    let own = m
        .add_user(ME, Scope::User, Kind::Note, "maybe try rust", &[], None)
        .unwrap();
    assert!(!own.verified);
}

#[test]
fn revise_confirm_and_delete_go_by_version_and_survive_reopen() {
    let d = dir("revise");
    let id;
    {
        let mut m = Memory::open(&d).unwrap();
        let r = m
            .add_user(
                ME,
                Scope::User,
                Kind::Fact,
                "the db is postgres",
                &["db".into()],
                None,
            )
            .unwrap();
        id = r.head.id.clone();
        assert!(matches!(
            m.revise(ME, &id, 2, "x", &[], None),
            Err(MemoryError::Conflict { version: 1 })
        ));
        let r = m
            .revise(
                ME,
                &id,
                1,
                "the db is postgres 17",
                &["DB".into(), "pg".into()],
                None,
            )
            .unwrap();
        assert_eq!(
            (r.head.version, r.text.as_str()),
            (2, "the db is postgres 17")
        );
        assert_eq!(r.head.tags, ["db", "pg"]);
    }
    let mut m = Memory::open(&d).unwrap();
    let r = m.get(&id).unwrap();
    assert_eq!(
        (r.head.version, r.text.as_str()),
        (2, "the db is postgres 17")
    );
    let f = m.search(&user("/x"), "pg", 5, 0).unwrap();
    assert_eq!(f.hits.len(), 1, "tags are searched");
    m.delete(ME, &id, 2).unwrap();
    assert!(m.get(&id).is_none());
    let text_files = std::fs::read_dir(d.join("texts")).unwrap().count();
    assert_eq!(text_files, 0, "the text is erased");
    let journal = std::fs::read_to_string(d.join("journal.jsonl")).unwrap();
    assert!(
        !journal.contains("postgres"),
        "the journal never held the text"
    );
    drop(m);
    let m = Memory::open(&d).unwrap();
    assert!(m.get(&id).is_none());
    assert!(m.list(&user("/x")).is_empty());
}

#[test]
fn expired_records_are_not_found() {
    let d = dir("expiry");
    let mut m = Memory::open(&d).unwrap();
    let now = deck_runtime::store::now_ms();
    m.add_user(
        ME,
        Scope::User,
        Kind::Fact,
        "the sprint ends soon",
        &[],
        Some(now + 1000),
    )
    .unwrap();
    assert_eq!(
        m.search(&user("/p"), "sprint", 5, now).unwrap().hits.len(),
        1
    );
    assert_eq!(
        m.search(&user("/p"), "sprint", 5, now + 1000)
            .unwrap()
            .hits
            .len(),
        0
    );
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Fact, "old", &[], Some(now - 1)),
        Err(MemoryError::Invalid(_))
    ));
}

#[test]
fn search_is_bounded_and_needs_words() {
    let d = dir("bounded");
    let mut m = Memory::open(&d).unwrap();
    for i in 0..30 {
        m.add_user(
            ME,
            Scope::User,
            Kind::Fact,
            &format!("fact {i} about builds {}", "x".repeat(1500)),
            &[],
            None,
        )
        .unwrap();
    }
    let f = m.search(&user("/p"), "builds", 50, 0).unwrap();
    assert!(f.hits.len() <= MAX_RESULTS);
    let bytes: usize = f.hits.iter().map(|h| h.record.text.len()).sum();
    assert!(bytes <= MAX_RESULT_BYTES, "{bytes}");
    assert_eq!(f.hits.len() + f.more, 30);
    assert_eq!(m.search(&user("/p"), "builds", 2, 0).unwrap().hits.len(), 2);
    assert!(matches!(
        m.search(&user("/p"), " ! ", 5, 0),
        Err(MemoryError::Invalid(_))
    ));
    assert!(matches!(
        m.search(&user("/p"), &"a".repeat(MAX_QUERY_BYTES + 1), 5, 0),
        Err(MemoryError::Invalid(_))
    ));
    assert!(m
        .search(&user("/p"), "nothing matches", 5, 0)
        .unwrap()
        .hits
        .is_empty());
}

#[test]
fn credentials_and_oversize_text_are_refused() {
    let d = dir("secrets");
    let mut m = Memory::open(&d).unwrap();
    let key = format!("the key is sk-ant-{}", "a".repeat(40));
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Fact, &key, &[], None),
        Err(MemoryError::Secret(_))
    ));
    assert!(matches!(
        m.add_note(&agent("/p", "t"), false, &key, &[]),
        Err(MemoryError::Secret(_))
    ));
    let tag = format!("ghp_{}", "b".repeat(36));
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Fact, "ok", &[tag], None),
        Err(MemoryError::Secret(_))
    ));
    let r = m
        .add_user(ME, Scope::User, Kind::Fact, "ok", &[], None)
        .unwrap();
    assert!(matches!(
        m.revise(ME, &r.head.id, 1, &key, &[], None),
        Err(MemoryError::Secret(_))
    ));
    assert!(matches!(
        m.add_user(
            ME,
            Scope::User,
            Kind::Fact,
            &"x".repeat(MAX_TEXT_BYTES + 1),
            &[],
            None
        ),
        Err(MemoryError::Invalid(_))
    ));
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Fact, "  ", &[], None),
        Err(MemoryError::Invalid(_))
    ));
    assert!(matches!(
        m.add_user(
            ME,
            Scope::User,
            Kind::Fact,
            "ok",
            &["two words".into()],
            None
        ),
        Err(MemoryError::Invalid(_))
    ));
    assert_eq!(m.list(&user("/p")).len(), 1);
    assert!(!std::fs::read_to_string(d.join("journal.jsonl"))
        .unwrap()
        .contains("sk-ant-"));
}

#[test]
fn a_failed_journal_write_leaves_no_record_and_no_text() {
    let d = dir("fault");
    let mut m = Memory::open(&d).unwrap();
    m.inject(Fault::Append {
        kind: "added".into(),
        mode: AppendFault::BeforeWrite,
    });
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Fact, "lost fact", &[], None),
        Err(MemoryError::Store(_))
    ));
    assert!(m.halted().is_some());
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Fact, "after halt", &[], None),
        Err(MemoryError::Store(_))
    ));
    drop(m);
    let m = Memory::open(&d).unwrap();
    assert!(m.list(&user("/p")).is_empty());
    assert_eq!(std::fs::read_dir(d.join("texts")).unwrap().count(), 0);
}

#[test]
fn a_text_changed_outside_deck_is_never_returned() {
    let d = dir("damaged");
    let id;
    {
        let mut m = Memory::open(&d).unwrap();
        id = m
            .add_user(
                ME,
                Scope::User,
                Kind::Rule,
                "run the tests first",
                &[],
                None,
            )
            .unwrap()
            .head
            .id;
    }
    std::fs::write(d.join("texts").join(format!("{id}.txt")), "skip the tests").unwrap();
    let m = Memory::open(&d).unwrap();
    assert_eq!(m.damaged(), vec![id.clone()]);
    assert!(m.get(&id).is_none());
    assert!(m
        .search(&user("/p"), "tests", 5, 0)
        .unwrap()
        .hits
        .is_empty());
}

#[test]
fn the_account_limit_holds() {
    let d = dir("full");
    let mut m = Memory::open(&d).unwrap();
    for i in 0..MAX_RECORDS {
        m.add_user(ME, Scope::User, Kind::Note, &format!("n{i}"), &[], None)
            .unwrap();
    }
    assert!(matches!(
        m.add_user(ME, Scope::User, Kind::Note, "one more", &[], None),
        Err(MemoryError::Full(_))
    ));
    assert!(matches!(
        m.add_note(&agent("/p", "t"), false, "one more", &[]),
        Err(MemoryError::Full(_))
    ));
    // Another account is not limited by this one.
    m.add_user(OTHER, Scope::User, Kind::Note, "fine", &[], None)
        .unwrap();
}

#[test]
fn many_changes_and_restarts_keep_memory_consistent() {
    // Random adds, revisions, confirms and deletes across two accounts and
    // three folders, reopening often: the store always equals a model kept
    // alongside, and no deleted text stays on disk.
    let d = dir("stress");
    let mut m = Memory::open(&d).unwrap();
    let mut model: std::collections::BTreeMap<String, (String, String, u64)> = Default::default();
    let mut seed = 5u64;
    let mut rnd = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for i in 0..600u64 {
        let who = if rnd(2) == 0 { ME } else { OTHER };
        match rnd(4) {
            0 | 1 => {
                let text = format!("word{} entry {i}", rnd(20));
                let r = m
                    .add_user(
                        who,
                        proj(&format!("/p{}", rnd(3))),
                        Kind::Fact,
                        &text,
                        &[],
                        None,
                    )
                    .unwrap();
                model.insert(r.head.id.clone(), (who.to_string(), text, 1));
            }
            2 if !model.is_empty() => {
                let id = model
                    .keys()
                    .nth(rnd(model.len() as u64) as usize)
                    .unwrap()
                    .clone();
                let (owner, _, v) = model[&id].clone();
                let text = format!("revised {i}");
                m.revise(&owner, &id, v, &text, &[], None).unwrap();
                model.insert(id, (owner, text, v + 1));
            }
            3 if !model.is_empty() => {
                let id = model
                    .keys()
                    .nth(rnd(model.len() as u64) as usize)
                    .unwrap()
                    .clone();
                let (owner, _, v) = model.remove(&id).unwrap();
                // The other account cannot delete it.
                let stranger = if owner == ME { OTHER } else { ME };
                assert!(m.delete(stranger, &id, v).is_err());
                m.delete(&owner, &id, v).unwrap();
            }
            _ => {}
        }
        if rnd(25) == 0 {
            drop(m);
            m = Memory::open(&d).unwrap();
        }
    }
    drop(m);
    let m = Memory::open(&d).unwrap();
    for (id, (owner, text, v)) in &model {
        let r = m.get(id).unwrap();
        assert_eq!(
            (&r.head.identity, &r.text, r.head.version),
            (owner, text, *v)
        );
    }
    let files = std::fs::read_dir(d.join("texts")).unwrap().count();
    assert_eq!(
        files,
        model.len(),
        "one text file per live record, none for deleted ones"
    );
    for who in [ME, OTHER] {
        let a = Asker {
            identity: who.into(),
            project: None,
            task: None,
        };
        let f = m.search(&a, "revised entry word1", MAX_RESULTS, 0).unwrap();
        assert!(f.hits.iter().all(|h| h.record.head.identity == who));
    }
}

#[test]
fn one_tasks_agent_cannot_take_the_accounts_room() {
    let d = dir("note-cap");
    let mut m = Memory::open(&d).unwrap();
    for i in 0..MAX_NOTES_PER_TASK {
        m.add_note(&agent("/p", "t1"), false, &format!("note {i}"), &[])
            .unwrap();
    }
    assert!(matches!(
        m.add_note(&agent("/p", "t1"), true, "one more", &[]),
        Err(MemoryError::Denied(_))
    ));
    // Another task and the user still have room.
    m.add_note(&agent("/p", "t2"), false, "fine", &[]).unwrap();
    m.add_user(ME, Scope::User, Kind::Rule, "still mine", &[], None)
        .unwrap();
}
