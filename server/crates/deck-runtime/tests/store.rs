//! The durable store: ownership, journal faults and recovery (the #5
//! guarantees, kept for the orchestrator's tasks, queue and memory).

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use common::*;
use deck_runtime::store::{AppendFault, Fault};
use deck_runtime::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Ev {
    Note { text: String },
    Started { id: String },
    Finished { id: String, outcome: String },
}

impl Entry for Ev {
    fn mark(&self) -> Mark<'_> {
        match self {
            Ev::Started { id } => Mark::Intent(id),
            Ev::Finished { id, .. } => Mark::Outcome(id),
            Ev::Note { .. } => Mark::Other,
        }
    }
}

const KIND: &str = "test";

fn note(text: &str) -> Ev {
    Ev::Note { text: text.into() }
}

fn started(id: &str) -> Ev {
    Ev::Started { id: id.into() }
}

fn finished(id: &str) -> Ev {
    Ev::Finished {
        id: id.into(),
        outcome: "ok".into(),
    }
}

fn seqs(store: &Store<Ev>) -> Vec<u64> {
    store.records().iter().map(|r| r.seq).collect()
}

fn locked<T>(result: Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::Locked(_)))
}

// ---- exclusive ownership ----

#[test]
fn second_open_of_the_same_directory_is_refused() {
    let dir = temp_dir("lock-twice");
    let mut a = Store::<Ev>::create(&dir, KIND).unwrap();
    a.append(note("one")).unwrap();
    let files_before = std::fs::read_dir(&dir).unwrap().count();

    assert!(locked(Store::<Ev>::open(&dir, KIND)));
    assert!(locked(Store::<Ev>::create(&dir, KIND)));
    // Another spelling of the same directory.
    let other = dir.join("..").join(dir.file_name().unwrap());
    assert!(locked(Store::<Ev>::open(&other, KIND)));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), files_before);

    drop(a);
    // Released: reopen works and continues the numbering.
    let mut b = Store::<Ev>::open(&dir, KIND).unwrap();
    b.append(note("two")).unwrap();
    assert_eq!(seqs(&b), vec![1, 2]);
}

#[test]
fn open_from_another_thread_is_refused_while_owned() {
    let dir = temp_dir("lock-thread");
    let mut a = Store::<Ev>::create(&dir, KIND).unwrap();
    a.append(started("work")).unwrap();
    let d = dir.clone();
    let other = std::thread::spawn(move || locked(Store::<Ev>::open(&d, KIND)));
    assert!(other.join().unwrap());
    // The owner is not disturbed and finishes its action.
    a.append(finished("work")).unwrap();
    drop(a);
    let d = dir.clone();
    let reopened =
        std::thread::spawn(move || Store::<Ev>::open(&d, KIND).map(|s| s.records().len()));
    assert_eq!(reopened.join().unwrap().unwrap(), 2);
}

#[test]
fn a_second_open_intent_with_the_same_id_is_refused() {
    let mut s = Store::<Ev>::create(temp_dir("dup-intent"), KIND).unwrap();
    s.append(started("a")).unwrap();
    assert!(matches!(
        s.append(started("a")),
        Err(StoreError::NotWritten(_))
    ));
    assert!(!s.is_poisoned());
    s.append(finished("a")).unwrap();
    s.append(started("a")).unwrap();
    assert_eq!(s.open_intents().len(), 1);
}

#[test]
fn create_refuses_an_existing_store_and_open_checks_the_kind() {
    let dir = temp_dir("exists");
    drop(Store::<Ev>::create(&dir, KIND).unwrap());
    assert!(matches!(
        Store::<Ev>::create(&dir, KIND),
        Err(StoreError::Exists(_))
    ));
    assert!(matches!(
        Store::<Ev>::open(&dir, "queue"),
        Err(StoreError::Corrupt(_))
    ));
    assert!(Store::<Ev>::open(temp_dir("empty"), KIND).is_err());
}

#[test]
fn two_directories_work_side_by_side() {
    let mut a = Store::<Ev>::create(temp_dir("side-a"), KIND).unwrap();
    let mut b = Store::<Ev>::create(temp_dir("side-b"), KIND).unwrap();
    a.append(note("a")).unwrap();
    b.append(note("b")).unwrap();
    a.append(note("a2")).unwrap();
    assert_eq!(seqs(&a), vec![1, 2]);
    assert_eq!(seqs(&b), vec![1]);
}

const HOLDER_ENV: &str = "DECK_RUNTIME_LOCK_HOLDER_DIR";

/// Runs only as the child of `lock_is_held_across_processes...`: opens the
/// store, says so, and waits to be killed.
#[test]
#[ignore]
fn lock_holder_helper() {
    let Ok(dir) = std::env::var(HOLDER_ENV) else {
        return;
    };
    let _store = Store::<Ev>::open(&dir, KIND).unwrap();
    println!("LOCK-HELD");
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn lock_is_held_across_processes_and_released_when_the_owner_dies() {
    let dir = temp_dir("lock-process");
    drop(Store::<Ev>::create(&dir, KIND).unwrap());

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "lock_holder_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HOLDER_ENV, &dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().contains("LOCK-HELD")));
    assert!(locked(Store::<Ev>::open(&dir, KIND)));

    // A crash: the OS drops the lock; no stale owner to clean up.
    child.kill().unwrap();
    child.wait().unwrap();
    let mut s = Store::<Ev>::open(&dir, KIND).unwrap();
    s.append(note("after")).unwrap();
    assert_eq!(seqs(&s), vec![1]);
}

// ---- journal faults ----

#[test]
fn clean_write_failure_writes_nothing_and_does_not_poison() {
    let dir = temp_dir("fault-before");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    s.inject(Fault::Append {
        kind: "started".into(),
        mode: AppendFault::BeforeWrite,
    });
    assert!(matches!(
        s.append(started("a1")),
        Err(StoreError::NotWritten(_))
    ));
    assert!(!s.is_poisoned());
    assert!(s.records().is_empty());
    s.append(note("still usable")).unwrap();
    drop(s);
    let s = Store::<Ev>::open(&dir, KIND).unwrap();
    assert_eq!(s.records().len(), 1);
    assert!(s.open_intents().is_empty());
}

#[test]
fn partial_write_poisons_and_reopen_drops_the_half_line() {
    let dir = temp_dir("fault-partial");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    s.append(note("before")).unwrap();
    s.inject(Fault::Append {
        kind: "started".into(),
        mode: AppendFault::PartialWrite,
    });
    assert!(matches!(
        s.append(started("a1")),
        Err(StoreError::Uncertain(_))
    ));
    assert!(s.is_poisoned());
    // Nothing more is accepted: the next action would act on unknown state.
    assert!(matches!(
        s.append(note("after")),
        Err(StoreError::Poisoned(_))
    ));
    drop(s);
    let mut s = Store::<Ev>::open(&dir, KIND).unwrap();
    assert_eq!(seqs(&s), vec![1]);
    assert!(s.open_intents().is_empty());
    s.append(note("after reopen")).unwrap();
    assert_eq!(seqs(&s), vec![1, 2]);
}

#[test]
fn write_that_actually_landed_is_found_on_reopen_and_not_duplicated() {
    let dir = temp_dir("fault-after");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    s.inject(Fault::Append {
        kind: "started".into(),
        mode: AppendFault::AfterWrite,
    });
    assert!(matches!(
        s.append(started("a1")),
        Err(StoreError::Uncertain(_))
    ));
    assert!(matches!(
        s.append(started("a1")),
        Err(StoreError::Poisoned(_))
    ));
    drop(s);
    let s = Store::<Ev>::open(&dir, KIND).unwrap();
    assert_eq!(s.records().len(), 1);
    // The intent landed and has no outcome: its effect is unknown.
    let open = s.open_intents();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].entry, started("a1"));
}

#[test]
fn intents_without_outcome_are_reported_once_and_closed_by_an_outcome() {
    let dir = temp_dir("intents");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    s.append(started("a")).unwrap();
    s.append(finished("a")).unwrap();
    s.append(started("b")).unwrap();
    s.append(started("c")).unwrap();
    s.append(finished("c")).unwrap();
    drop(s); // "crash" while b runs
    let mut s = Store::<Ev>::open(&dir, KIND).unwrap();
    let open: Vec<Ev> = s.open_intents().iter().map(|r| r.entry.clone()).collect();
    assert_eq!(open, vec![started("b")]);
    // The owner records the unknown outcome; nothing is replayed.
    s.append(Ev::Finished {
        id: "b".into(),
        outcome: "unknown".into(),
    })
    .unwrap();
    assert!(s.open_intents().is_empty());
}

#[test]
fn corrupt_or_gapped_journal_is_refused() {
    let dir = temp_dir("gap");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    s.append(note("1")).unwrap();
    s.append(note("2")).unwrap();
    drop(s);
    let path = dir.join("journal.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let first = text.lines().next().unwrap().to_string();
    std::fs::write(&path, format!("{first}\n{first}\n")).unwrap();
    assert!(matches!(
        Store::<Ev>::open(&dir, KIND),
        Err(StoreError::Corrupt(_))
    ));
    std::fs::write(&path, "{not json}\n").unwrap();
    assert!(matches!(
        Store::<Ev>::open(&dir, KIND),
        Err(StoreError::Corrupt(_))
    ));
    let newer = first.replace("\"schema\":1", "\"schema\":99");
    std::fs::write(&path, format!("{newer}\n")).unwrap();
    assert!(matches!(
        Store::<Ev>::open(&dir, KIND),
        Err(StoreError::UnsupportedSchema(99))
    ));
}

// ---- snapshots ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Snap {
    journal_seq: u64,
    value: String,
}

#[test]
fn snapshot_roundtrip_missing_and_schema_check() {
    let dir = temp_dir("snap");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    assert_eq!(s.read_snapshot::<Snap>("state").unwrap(), None);
    let snap = Snap {
        journal_seq: 0,
        value: "v1".into(),
    };
    s.write_snapshot("state", &snap).unwrap();
    assert_eq!(s.read_snapshot::<Snap>("state").unwrap(), Some(snap));
    // No temp file is left behind.
    assert!(!dir.join("state.json.tmp").exists());

    // Any body works, also one with its own `schema` field or a list.
    s.write_snapshot("list", &vec![1u32, 2]).unwrap();
    assert_eq!(
        s.read_snapshot::<Vec<u32>>("list").unwrap(),
        Some(vec![1, 2])
    );
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct WithSchema {
        schema: u32,
    }
    s.write_snapshot("own", &WithSchema { schema: 2 }).unwrap();
    assert_eq!(
        s.read_snapshot::<WithSchema>("own").unwrap(),
        Some(WithSchema { schema: 2 })
    );

    let text = std::fs::read_to_string(dir.join("state.json")).unwrap();
    std::fs::write(
        dir.join("state.json"),
        text.replace("\"schema\": 1", "\"schema\": 7"),
    )
    .unwrap();
    assert!(matches!(
        s.read_snapshot::<Snap>("state"),
        Err(StoreError::UnsupportedSchema(7))
    ));
}

#[test]
fn snapshot_names_cannot_leave_the_directory_or_clobber_store_files() {
    let dir = temp_dir("snap-names");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    let snap = Snap {
        journal_seq: 0,
        value: "x".into(),
    };
    for bad in ["../x", "a/b", "a\\b", "", "journal", "store", "x.json"] {
        match s.write_snapshot(bad, &snap) {
            Err(StoreError::Io(m)) => assert!(m.contains("not a snapshot name"), "{bad}: {m}"),
            other => panic!("{bad}: {other:?}"),
        }
        match s.read_snapshot::<Snap>(bad) {
            Err(StoreError::Io(m)) => assert!(m.contains("not a snapshot name"), "{bad}: {m}"),
            other => panic!("{bad}: {other:?}"),
        }
    }
    assert!(!dir.join("..").join("x.json").exists());
    s.write_snapshot("ok_name-1", &snap).unwrap();
}

#[test]
fn interrupted_snapshot_write_leaves_the_old_snapshot_readable() {
    let dir = temp_dir("snap-torn");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    let old = Snap {
        journal_seq: 1,
        value: "old".into(),
    };
    s.write_snapshot("state", &old).unwrap();
    // A crash mid-write leaves only the temp file, half written.
    std::fs::write(dir.join("state.json.tmp"), "{\"schema\": 1, \"bo").unwrap();
    drop(s);
    let mut s = Store::<Ev>::open(&dir, KIND).unwrap();
    assert_eq!(s.read_snapshot::<Snap>("state").unwrap(), Some(old));
    let new = Snap {
        journal_seq: 2,
        value: "new".into(),
    };
    s.write_snapshot("state", &new).unwrap();
    assert_eq!(s.read_snapshot::<Snap>("state").unwrap(), Some(new));
}

#[test]
fn snapshot_failure_keeps_the_previous_snapshot_and_the_journal() {
    let dir = temp_dir("snap-fault");
    let mut s = Store::<Ev>::create(&dir, KIND).unwrap();
    s.append(note("committed")).unwrap();
    let old = Snap {
        journal_seq: 1,
        value: "old".into(),
    };
    s.write_snapshot("state", &old).unwrap();
    s.inject(Fault::Snapshot("state".into()));
    let new = Snap {
        journal_seq: 1,
        value: "new".into(),
    };
    assert!(s.write_snapshot("state", &new).is_err());
    assert!(!s.is_poisoned());
    assert_eq!(s.read_snapshot::<Snap>("state").unwrap(), Some(old));
    drop(s);
    let s = Store::<Ev>::open(&dir, KIND).unwrap();
    assert_eq!(s.records().len(), 1);
}
