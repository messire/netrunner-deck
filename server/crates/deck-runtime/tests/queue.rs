//! The queue of many tasks (OR-06): order, fairness, limits, dependencies,
//! the subscription hold, back-pressure and recovery from the journal.

mod common;

use std::collections::{BTreeMap, HashMap};

use common::temp_dir;
use deck_runtime::queue::*;

const A: &str = "acct-aaaaaaaaaaaaaaaa";
const B: &str = "acct-bbbbbbbbbbbbbbbb";

fn spec(
    id: &str,
    pane: &str,
    ws: &str,
    who: &str,
    priority: u8,
    after: &[&str],
    at: u64,
) -> JobSpec {
    JobSpec {
        id: id.into(),
        task: format!("task-{id}"),
        pane: pane.into(),
        workspace: Some(ws.into()),
        identity: who.into(),
        priority,
        after: after.iter().map(|s| s.to_string()).collect(),
        created_ms: at,
    }
}

fn job(s: JobSpec) -> Job {
    Job {
        spec: s,
        state: JobState::Waiting,
        version: 1,
        starts: 0,
        why: None,
        updated_ms: 0,
    }
}

fn jobs(list: Vec<JobSpec>) -> BTreeMap<String, Job> {
    list.into_iter().map(|s| (s.id.clone(), job(s))).collect()
}

fn wide() -> QueueLimits {
    QueueLimits {
        per_server: 8,
        per_workspace: 8,
        per_identity: 8,
        ..QueueLimits::default()
    }
}

fn busy(pane: &str, ws: &str, who: &str) -> Busy {
    Busy {
        pane: pane.into(),
        workspace: Some(ws.into()),
        identity: who.into(),
    }
}

#[test]
fn priority_first_then_age() {
    let js = jobs(vec![
        spec("old-low", "p1", "w1", A, 0, &[], 0),
        spec("new-high", "p2", "w2", A, 5, &[], 1000),
        spec("new-low", "p3", "w3", A, 0, &[], 2000),
    ]);
    let lim = QueueLimits {
        per_server: 1,
        ..wide()
    };
    let p = plan(&js, &[], &HashMap::new(), &lim, 3000);
    assert_eq!(p.start, vec!["new-high"]);
    assert!(p.why["old-low"].contains("server runs 1"));
}

#[test]
fn a_long_wait_beats_a_higher_priority() {
    // Aging: after waiting 3 steps, priority 0 outranks a fresh priority 2.
    let lim = QueueLimits {
        per_server: 1,
        aging_ms: 1000,
        ..wide()
    };
    let js = jobs(vec![
        spec("starving", "p1", "w1", A, 0, &[], 0),
        spec("fresh", "p2", "w2", A, 2, &[], 2_900),
    ]);
    assert_eq!(
        plan(&js, &[], &HashMap::new(), &lim, 3_000).start,
        vec!["starving"]
    );
    // Not yet: 2.5 steps of wait against 2 steps of priority plus 0.
    let js = jobs(vec![
        spec("starving", "p1", "w1", A, 0, &[], 0),
        spec("fresh", "p2", "w2", A, 3, &[], 2_400),
    ]);
    assert_eq!(
        plan(&js, &[], &HashMap::new(), &lim, 2_500).start,
        vec!["fresh"]
    );
}

#[test]
fn no_starvation_under_a_stream_of_high_priority_jobs() {
    // One slot; a new priority-9 job arrives every 100 ms and each runs
    // 100 ms. The priority-0 job still starts within 9 aging steps.
    let lim = QueueLimits {
        per_server: 1,
        aging_ms: 1000,
        ..wide()
    };
    let mut js = jobs(vec![spec("low", "p0", "w0", A, 0, &[], 0)]);
    let mut started_low = None;
    for tick in 0..200u64 {
        let now = tick * 100;
        js.insert(
            format!("hi{tick}"),
            job(spec(
                &format!("hi{tick}"),
                &format!("p{}", tick + 1),
                &format!("w{}", tick + 1),
                A,
                9,
                &[],
                now,
            )),
        );
        let p = plan(&js, &[], &HashMap::new(), &lim, now);
        assert_eq!(p.start.len(), 1);
        let first = p.start[0].clone();
        js.get_mut(&first).unwrap().state = JobState::Ended {
            how: JobEnd::Done,
            reason: String::new(),
        };
        if first == "low" {
            started_low = Some(now);
            break;
        }
    }
    let at = started_low.expect("the low priority job never started");
    assert!(at <= 9_100, "started at {at}");
}

#[test]
fn one_turn_per_session_and_limits_per_workspace_account_and_server() {
    let js = jobs(vec![
        spec("same-pane", "p1", "w9", A, 9, &[], 0),
        spec("same-ws", "p2", "w1", A, 8, &[], 0),
        spec("other-ws", "p3", "w2", A, 7, &[], 0),
        spec("acct-b", "p4", "w3", B, 6, &[], 0),
        spec("acct-b-2", "p5", "w4", B, 5, &[], 0),
    ]);
    let lim = QueueLimits {
        per_server: 3,
        per_workspace: 1,
        per_identity: 2,
        ..QueueLimits::default()
    };
    // p1/w1 is busy with a task the queue did not start.
    let p = plan(&js, &[busy("p1", "w1", A)], &HashMap::new(), &lim, 10);
    assert_eq!(p.start, vec!["other-ws", "acct-b"]);
    assert!(p.why["same-pane"].contains("session is busy"));
    assert!(p.why["same-ws"].contains("workspace"));
    assert!(p.why["acct-b-2"].contains("server runs 3"));
    // Account A at its limit holds A's jobs, not B's.
    let lim = QueueLimits {
        per_identity: 1,
        ..wide()
    };
    let p = plan(&js, &[busy("p1", "w1", A)], &HashMap::new(), &lim, 10);
    assert!(p.why["other-ws"].contains("account runs 1"));
    assert_eq!(p.start, vec!["acct-b"]);
    assert!(p.why["acct-b-2"].contains("account runs 1"));
}

#[test]
fn two_jobs_in_one_session_never_start_together() {
    let js = jobs(vec![
        spec("a", "p1", "w1", A, 1, &[], 0),
        spec("b", "p1", "w2", A, 1, &[], 1),
    ]);
    let p = plan(&js, &[], &HashMap::new(), &wide(), 10);
    assert_eq!(p.start, vec!["a"]);
    assert!(p.why["b"].contains("session is busy"));
}

#[test]
fn dependencies_wait_and_a_failed_one_skips_only_its_dependents() {
    let mut js = jobs(vec![
        spec("build", "p1", "w1", A, 1, &[], 0),
        spec("test", "p2", "w2", A, 1, &["build"], 0),
        spec("deploy", "p3", "w3", A, 1, &["test"], 0),
        spec("other", "p4", "w4", A, 1, &[], 0),
    ]);
    let p = plan(&js, &[], &HashMap::new(), &wide(), 10);
    assert_eq!(p.start, vec!["build", "other"]);
    assert_eq!(p.why["test"], "waits for build");
    js.get_mut("build").unwrap().state = JobState::Ended {
        how: JobEnd::Failed,
        reason: "x".into(),
    };
    let p = plan(&js, &[], &HashMap::new(), &wide(), 20);
    assert_eq!(
        p.skip,
        vec![("test".to_string(), "job build ended failed".to_string())]
    );
    assert!(p.start.contains(&"other".to_string()));
    // `deploy` waits on `test`, which is skipped only once the driver ends it.
    js.get_mut("test").unwrap().state = JobState::Ended {
        how: JobEnd::Skipped,
        reason: "x".into(),
    };
    let p = plan(&js, &[], &HashMap::new(), &wide(), 30);
    assert_eq!(
        p.skip,
        vec![("deploy".to_string(), "job test ended skipped".to_string())]
    );
}

#[test]
fn an_account_without_a_subscription_turn_holds_all_its_jobs() {
    let js = jobs(vec![
        spec("a1", "p1", "w1", A, 9, &[], 0),
        spec("a2", "p2", "w2", A, 9, &[], 0),
        spec("b1", "p3", "w3", B, 0, &[], 0),
    ]);
    let blocked = HashMap::from([(A.to_string(), "limit reached · resets 12:00".to_string())]);
    let p = plan(&js, &[], &blocked, &wide(), 10);
    assert_eq!(p.start, vec!["b1"]);
    assert_eq!(p.why["a1"], "limit reached · resets 12:00");
    assert_eq!(p.why["a2"], "limit reached · resets 12:00");
    // A session-level hold (billing unknown for that pane) holds only it.
    let blocked = HashMap::from([("p1".to_string(), "billing unknown".to_string())]);
    let p = plan(&js, &[], &blocked, &wide(), 10);
    assert_eq!(p.start, vec!["a2", "b1"]);
}

#[test]
fn the_journal_rebuilds_the_queue_and_late_entries_change_nothing() {
    let dir = temp_dir("queue-journal");
    {
        let mut q = Queue::open(&dir).unwrap();
        q.enqueue(spec("j1", "p1", "w1", A, 1, &[], 0)).unwrap();
        q.enqueue(spec("j2", "p2", "w2", A, 1, &["j1"], 0)).unwrap();
        q.write(QueueEntry::StartIntent {
            job: "j1".into(),
            key: "k1".into(),
        })
        .unwrap();
        q.write(QueueEntry::Started {
            job: "j1".into(),
            key: "k1".into(),
        })
        .unwrap();
        q.write(QueueEntry::Ended {
            job: "j1".into(),
            how: JobEnd::Done,
            reason: "answered".into(),
        })
        .unwrap();
        // A repeated or late event after the end.
        q.write(QueueEntry::Requeued {
            job: "j1".into(),
            reason: "late".into(),
        })
        .unwrap();
        q.write(QueueEntry::StartIntent {
            job: "j2".into(),
            key: "k2".into(),
        })
        .unwrap();
    }
    let q = Queue::open(&dir).unwrap();
    assert!(matches!(
        q.get("j1").unwrap().state,
        JobState::Ended {
            how: JobEnd::Done,
            ..
        }
    ));
    assert_eq!(q.get("j1").unwrap().starts, 1);
    // The start of j2 was journaled as an intent with no outcome.
    assert_eq!(q.open_intents(), vec![("j2".to_string(), "k2".to_string())]);
    assert_eq!(q.get("j2").unwrap().state, JobState::Waiting);
}

#[test]
fn enqueue_checks_and_back_pressure() {
    let dir = temp_dir("queue-full");
    let mut q = Queue::open(&dir).unwrap();
    q.set_limits(QueueLimits {
        max_waiting: 2,
        ..QueueLimits::default()
    })
    .unwrap();
    q.enqueue(spec("a", "p1", "w1", A, 1, &[], 0)).unwrap();
    assert!(matches!(
        q.enqueue(spec("x", "p1", "w1", A, 10, &[], 0)),
        Err(QueueError::Invalid(_))
    ));
    assert!(matches!(
        q.enqueue(spec("x", "p1", "w1", A, 1, &["nope"], 0)),
        Err(QueueError::NotFound(_))
    ));
    let mut dup = spec("dup", "p1", "w1", A, 1, &[], 0);
    dup.task = "task-a".into();
    assert!(
        matches!(q.enqueue(dup), Err(QueueError::Invalid(_))),
        "one job per task"
    );
    q.enqueue(spec("b", "p2", "w2", A, 1, &[], 0)).unwrap();
    assert_eq!(
        q.enqueue(spec("c", "p3", "w3", A, 1, &[], 0)),
        Err(QueueError::Full(2))
    );
    // An ended job frees its place.
    let v = q.get("a").unwrap().version;
    q.cancel("a", v).unwrap();
    q.enqueue(spec("c", "p3", "w3", A, 1, &[], 0)).unwrap();
    // A stale version is refused.
    assert!(matches!(
        q.cancel("b", 99),
        Err(QueueError::Conflict { .. })
    ));
    assert!(QueueLimits {
        per_workspace: 0,
        ..QueueLimits::default()
    }
    .validate()
    .is_err());
    let v = q.get("b").unwrap().version;
    q.cancel("b", v).unwrap();
    // A store that fails to write halts: nothing is applied in memory.
    q.inject(deck_runtime::store::Fault::Append {
        kind: "enqueued".into(),
        mode: deck_runtime::store::AppendFault::BeforeWrite,
    });
    assert!(q.enqueue(spec("d", "p4", "w4", A, 1, &[], 0)).is_err());
    assert!(q.get("d").is_none());
    assert!(q.halted().is_some());
}

#[test]
fn many_jobs_respect_every_limit_at_every_step() {
    // 40 jobs over 6 sessions, 4 workspaces, 2 accounts; tasks end at
    // random; no step ever exceeds a limit or starts a busy session.
    let lim = QueueLimits {
        per_server: 4,
        per_workspace: 1,
        per_identity: 3,
        ..QueueLimits::default()
    };
    let mut js = BTreeMap::new();
    let mut seed = 7u64;
    let mut rnd = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for i in 0..40u64 {
        let p = rnd(6);
        let s = spec(
            &format!("j{i:02}"),
            &format!("p{p}"),
            &format!("w{}", p % 4),
            if p % 2 == 0 { A } else { B },
            rnd(10) as u8,
            &[],
            i,
        );
        js.insert(s.id.clone(), job(s));
    }
    let mut running: Vec<String> = Vec::new();
    for step in 0..400u64 {
        let busy: Vec<Busy> = running
            .iter()
            .map(|id| {
                let s = &js[id].spec;
                Busy {
                    pane: s.pane.clone(),
                    workspace: s.workspace.clone(),
                    identity: s.identity.clone(),
                }
            })
            .collect();
        let p = plan(&js, &busy, &HashMap::new(), &lim, 100 + step);
        for id in &p.start {
            js.get_mut(id).unwrap().state = JobState::Started { at_ms: step };
            running.push(id.clone());
        }
        let count = |f: &dyn Fn(&JobSpec) -> String| {
            let mut m: HashMap<String, u32> = HashMap::new();
            for id in &running {
                *m.entry(f(&js[id].spec)).or_default() += 1;
            }
            m
        };
        assert!(running.len() as u32 <= lim.per_server);
        assert!(count(&|s| s.pane.clone()).values().all(|&n| n == 1));
        assert!(count(&|s| s.workspace.clone().unwrap())
            .values()
            .all(|&n| n <= lim.per_workspace));
        assert!(count(&|s| s.identity.clone())
            .values()
            .all(|&n| n <= lim.per_identity));
        if !running.is_empty() && rnd(2) == 0 {
            let id = running.remove(rnd(running.len() as u64) as usize);
            js.get_mut(&id).unwrap().state = JobState::Ended {
                how: JobEnd::Done,
                reason: String::new(),
            };
        }
        if js.values().all(|j| j.is_ended()) {
            break;
        }
    }
    assert!(js.values().all(|j| j.is_ended()), "every job ran");
}

#[test]
fn a_journaled_queue_survives_many_restarts_without_double_starts() {
    // 60 jobs; the "driver" plans, writes intent then start, ends jobs at
    // random, and the process "restarts" (reopens the journal) every few
    // steps, sometimes between an intent and its outcome. An open intent
    // is settled once (as started), never started again; every job ends.
    let dir = temp_dir("queue-restarts");
    let lim = QueueLimits {
        per_server: 3,
        per_workspace: 1,
        per_identity: 2,
        ..QueueLimits::default()
    };
    let mut seed = 11u64;
    let mut rnd = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut q = Queue::open(&dir).unwrap();
    q.set_limits(lim).unwrap();
    for i in 0..60u64 {
        let p = rnd(5);
        let after: Vec<String> = if i > 5 && rnd(4) == 0 {
            vec![format!("j{:02}", rnd(i))]
        } else {
            vec![]
        };
        let after: Vec<&str> = after.iter().map(String::as_str).collect();
        q.enqueue(spec(
            &format!("j{i:02}"),
            &format!("p{p}"),
            &format!("w{}", p % 3),
            if p % 2 == 0 { A } else { B },
            rnd(10) as u8,
            &after,
            i,
        ))
        .unwrap();
    }
    let mut started = std::collections::HashSet::new();
    for step in 0..2000u64 {
        // Settle what a restart left open: the task did start.
        for (job, key) in q.open_intents() {
            q.write(QueueEntry::Started {
                job: job.clone(),
                key,
            })
            .unwrap();
            assert!(started.insert(job.clone()), "{job} started twice");
        }
        let running: Vec<Busy> = q
            .jobs()
            .values()
            .filter(|j| matches!(j.state, JobState::Started { .. }))
            .map(|j| Busy {
                pane: j.spec.pane.clone(),
                workspace: j.spec.workspace.clone(),
                identity: j.spec.identity.clone(),
            })
            .collect();
        let p = plan(
            q.jobs(),
            &running,
            &HashMap::new(),
            &q.limits(),
            1000 + step,
        );
        for (id, why) in &p.skip {
            q.write(QueueEntry::Ended {
                job: id.clone(),
                how: JobEnd::Skipped,
                reason: why.clone(),
            })
            .unwrap();
        }
        let mut crashed = false;
        for id in &p.start {
            let key = format!("k-{id}");
            q.write(QueueEntry::StartIntent {
                job: id.clone(),
                key: key.clone(),
            })
            .unwrap();
            if rnd(8) == 0 {
                // A crash right after the intent.
                crashed = true;
                break;
            }
            q.write(QueueEntry::Started {
                job: id.clone(),
                key,
            })
            .unwrap();
            assert!(started.insert(id.clone()), "{id} started twice");
        }
        let live: Vec<String> = q
            .jobs()
            .values()
            .filter(|j| matches!(j.state, JobState::Started { .. }))
            .map(|j| j.spec.id.clone())
            .collect();
        if !live.is_empty() && rnd(2) == 0 {
            let id = &live[rnd(live.len() as u64) as usize];
            let how = if rnd(6) == 0 {
                JobEnd::Failed
            } else {
                JobEnd::Done
            };
            q.write(QueueEntry::Ended {
                job: id.clone(),
                how,
                reason: "ended".into(),
            })
            .unwrap();
        }
        if crashed || rnd(10) == 0 {
            drop(q);
            q = Queue::open(&dir).unwrap();
        }
        if q.jobs().values().all(Job::is_ended) {
            break;
        }
    }
    assert!(q.jobs().values().all(Job::is_ended), "every job ended");
    assert!(
        q.jobs().values().all(|j| j.starts <= 1),
        "no job started twice"
    );
    // A skipped job never started; a started one ended done or failed.
    for j in q.jobs().values() {
        if let JobState::Ended {
            how: JobEnd::Skipped,
            ..
        } = j.state
        {
            assert_eq!(j.starts, 0, "{}", j.spec.id);
        }
    }
}

#[test]
fn a_tried_start_does_not_change_the_jobs_version() {
    let dir = temp_dir("queue-version");
    let mut q = Queue::open(&dir).unwrap();
    q.enqueue(spec("j1", "p1", "w1", A, 1, &[], 0)).unwrap();
    let v = q.get("j1").unwrap().version;
    q.write(QueueEntry::StartIntent {
        job: "j1".into(),
        key: "k".into(),
    })
    .unwrap();
    q.write(QueueEntry::NotStarted {
        job: "j1".into(),
        key: "k".into(),
        reason: "busy".into(),
    })
    .unwrap();
    let j = q.get("j1").unwrap();
    assert_eq!((j.version, &j.state), (v, &JobState::Waiting));
    assert_eq!(j.why.as_deref(), Some("busy"));
    // The user's cancel with the version they saw still applies.
    q.cancel("j1", v).unwrap();
}
