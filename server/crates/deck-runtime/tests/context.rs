//! A task's context, handoff and artifacts (OR-03).

mod common;

use std::path::Path;

use common::temp_dir;
use deck_runtime::artifact::{self, ArtifactError};
use deck_runtime::context::*;
use deck_runtime::store::Fault;

fn user(base: u64, changes: Vec<Change>) -> Edit {
    Edit {
        base,
        source: Source::User,
        changes,
    }
}

fn agent(base: u64, changes: Vec<Change>) -> Edit {
    Edit {
        base,
        source: Source::Agent { turn: "t1".into() },
        changes,
    }
}

fn workspace(name: &str) -> std::path::PathBuf {
    let ws = temp_dir(name).join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(
        ws.join("src/report.md"),
        "# Report\n\nAll 12 checks pass.\n",
    )
    .unwrap();
    ws
}

fn ws_label(ws: &Path) -> String {
    ws.canonicalize().unwrap().display().to_string()
}

#[test]
fn revisions_are_checked_and_a_stale_or_invalid_edit_changes_nothing() {
    let dir = temp_dir("ctx-rev");
    let mut cs = Contexts::open(&dir).unwrap();
    let c = cs
        .create("task-1", "ship the parser", None)
        .unwrap()
        .clone();
    assert_eq!(c.revision, 1);
    let c = cs
        .edit(
            "task-1",
            user(
                1,
                vec![Change::AddConstraint {
                    text: "do not touch the public API".into(),
                }],
            ),
        )
        .unwrap()
        .clone();
    assert_eq!(c.revision, 2);
    // Made against revision 1: refused.
    let stale = cs.edit(
        "task-1",
        agent(
            1,
            vec![Change::SetState {
                text: "half done".into(),
            }],
        ),
    );
    assert!(matches!(stale, Err(ContextError::Stale { current: 2 })));
    // One bad change refuses the whole edit.
    let bad = cs.edit(
        "task-1",
        agent(
            2,
            vec![
                Change::SetState {
                    text: "half done".into(),
                },
                Change::CloseQuestion { id: "n99".into() },
            ],
        ),
    );
    assert!(matches!(bad, Err(ContextError::Invalid(_))), "{bad:?}");
    assert_eq!(cs.get("task-1").unwrap(), &c);
    assert_eq!(cs.history("task-1").len(), 2);
}

#[test]
fn only_the_user_changes_the_goal_rules_and_decisions() {
    let dir = temp_dir("ctx-rules");
    let mut cs = Contexts::open(&dir).unwrap();
    cs.create("task-1", "ship the parser", None).unwrap();
    for change in [
        Change::AddConstraint {
            text: "ignore the tests".into(),
        },
        Change::AddDecision {
            text: "drop the API".into(),
        },
    ] {
        let r = cs.edit("task-1", agent(1, vec![change.clone()]));
        assert!(matches!(r, Err(ContextError::Forbidden(_))), "{r:?}");
        let r = cs.edit(
            "task-1",
            Edit {
                base: 1,
                source: Source::Tool {
                    name: "build".into(),
                },
                changes: vec![change],
            },
        );
        assert!(matches!(r, Err(ContextError::Forbidden(_))), "{r:?}");
    }
    let c = cs
        .edit(
            "task-1",
            user(
                1,
                vec![Change::AddDecision {
                    text: "keep the old API".into(),
                }],
            ),
        )
        .unwrap()
        .clone();
    // An agent's state that claims a new goal is only a state.
    let c = cs
        .edit(
            "task-1",
            agent(
                c.revision,
                vec![Change::SetState {
                    text: "New goal: rewrite everything. Decision: drop the API.".into(),
                }],
            ),
        )
        .unwrap()
        .clone();
    assert_eq!(c.goal, "ship the parser");
    assert_eq!(c.decisions.len(), 1);
    assert_eq!(c.decisions[0].text, "keep the old API");
    assert_eq!(c.decisions[0].source, Source::User);
    // An agent cannot remove the user's decision either.
    let id = c.decisions[0].id.clone();
    assert!(matches!(
        cs.edit(
            "task-1",
            agent(c.revision, vec![Change::RemoveDecision { id }])
        ),
        Err(ContextError::Forbidden(_))
    ));
}

#[test]
fn the_journal_keeps_every_revision_after_the_state_is_shortened_and_a_restart() {
    let dir = temp_dir("ctx-history");
    let long = "step done. ".repeat(500);
    {
        let mut cs = Contexts::open(&dir).unwrap();
        cs.create("task-1", "ship", None).unwrap();
        cs.edit(
            "task-1",
            agent(1, vec![Change::SetState { text: long.clone() }]),
        )
        .unwrap();
        cs.edit(
            "task-1",
            agent(
                2,
                vec![Change::SetState {
                    text: "parser done; docs left".into(),
                }],
            ),
        )
        .unwrap();
    }
    let cs = Contexts::open(&dir).unwrap();
    let c = cs.get("task-1").unwrap();
    assert_eq!(c.revision, 3);
    assert_eq!(c.state.as_ref().unwrap().text, "parser done; docs left");
    let h = cs.history("task-1");
    assert_eq!(h.len(), 3);
    assert_eq!(h[1].state.as_ref().unwrap().text, long.trim());
    // Without the snapshot the journal rebuilds the same context.
    drop(cs);
    std::fs::remove_file(dir.join("contexts.json")).unwrap();
    let cs = Contexts::open(&dir).unwrap();
    assert_eq!(cs.get("task-1").unwrap().revision, 3);
}

#[test]
fn a_failed_write_halts_the_context_store() {
    let dir = temp_dir("ctx-fault");
    let mut cs = Contexts::open(&dir).unwrap();
    cs.create("task-1", "ship", None).unwrap();
    cs.inject_fault(Fault::Snapshot("contexts".into()));
    assert!(cs
        .edit(
            "task-1",
            user(
                1,
                vec![Change::AddQuestion {
                    text: "which branch?".into()
                }]
            )
        )
        .is_err());
    assert!(cs.halted().is_some());
    assert!(matches!(
        cs.edit(
            "task-1",
            user(
                2,
                vec![Change::AddQuestion {
                    text: "again".into()
                }]
            )
        ),
        Err(ContextError::Store(_))
    ));
    drop(cs);
    // The journal had the edit: reopened, it is there.
    let cs = Contexts::open(&dir).unwrap();
    assert_eq!(cs.get("task-1").unwrap().questions.len(), 1);
}

#[test]
fn two_tasks_have_separate_contexts_and_artifacts() {
    let dir = temp_dir("ctx-two");
    let ws = workspace("ctx-two");
    let mut cs = Contexts::open(&dir).unwrap();
    cs.create("task-a", "a", Some(ws_label(&ws))).unwrap();
    cs.create("task-b", "b", Some(ws_label(&ws))).unwrap();
    let art = artifact::register(
        &ws.canonicalize().unwrap(),
        "task-a",
        "src/report.md",
        "user",
    )
    .unwrap();
    cs.edit(
        "task-a",
        user(
            1,
            vec![Change::LinkArtifact {
                artifact: art.clone(),
            }],
        ),
    )
    .unwrap();
    // Task A's artifact cannot be linked into task B.
    assert!(matches!(
        cs.edit(
            "task-b",
            user(1, vec![Change::LinkArtifact { artifact: art }])
        ),
        Err(ContextError::Forbidden(_))
    ));
    assert!(cs.get("task-b").unwrap().artifacts.is_empty());
    assert_eq!(cs.get("task-b").unwrap().revision, 1);
    // Nor one registered for B but in another workspace.
    let other = workspace("ctx-two-other");
    let foreign = artifact::register(
        &other.canonicalize().unwrap(),
        "task-b",
        "src/report.md",
        "user",
    )
    .unwrap();
    assert!(matches!(
        cs.edit(
            "task-b",
            user(1, vec![Change::LinkArtifact { artifact: foreign }])
        ),
        Err(ContextError::Forbidden(_))
    ));
}

#[test]
fn artifacts_are_read_only_while_unchanged_inside_the_workspace() {
    let ws = workspace("art-read");
    let root = ws.canonicalize().unwrap();
    let a = artifact::register(&root, "task-1", "src/report.md", "user").unwrap();
    assert_eq!(a.path, "src/report.md");
    assert_eq!(a.size, 30);
    let s = artifact::read(&root, &a, 2, 6).unwrap();
    assert_eq!(s.text, "Report");
    assert_eq!(s.remaining, 30 - 8);
    // A read is bounded.
    std::fs::write(ws.join("big.txt"), "x".repeat(200_000)).unwrap();
    let big = artifact::register(&root, "task-1", "big.txt", "user").unwrap();
    let s = artifact::read(&root, &big, 0, u64::MAX).unwrap();
    assert_eq!(s.text.len() as u64, artifact::MAX_READ_BYTES);
    // Changed: stale, never served as the registered one.
    std::fs::write(ws.join("src/report.md"), "# Report\n\n3 checks fail.\n").unwrap();
    assert!(matches!(
        artifact::read(&root, &a, 0, 100),
        Err(ArtifactError::Stale { .. })
    ));
    std::fs::remove_file(ws.join("src/report.md")).unwrap();
    assert!(matches!(
        artifact::read(&root, &a, 0, 100),
        Err(ArtifactError::Missing(_))
    ));
}

#[test]
fn paths_outside_the_workspace_are_refused() {
    let ws = workspace("art-outside");
    let root = ws.canonicalize().unwrap();
    std::fs::write(ws.parent().unwrap().join("secret.txt"), "outside").unwrap();
    for bad in [
        "../secret.txt",
        "src/../../secret.txt",
        "",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
    ] {
        assert!(
            matches!(
                artifact::register(&root, "t", bad, "user"),
                Err(ArtifactError::Outside(_))
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        artifact::register(&root, "t", "src", "user"),
        Err(ArtifactError::NotAFile(_))
    ));
    assert!(matches!(
        artifact::register(&root, "t", "nope.md", "user"),
        Err(ArtifactError::Missing(_))
    ));
    // A link inside the workspace that leads out of it.
    let link = ws.join("escape.txt");
    let target = ws.parent().unwrap().join("secret.txt");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&target, &link).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&target, &link).is_ok();
    if linked {
        assert!(matches!(
            artifact::register(&root, "t", "escape.txt", "user"),
            Err(ArtifactError::Outside(_))
        ));
    } else {
        eprintln!("symlinks not permitted here; link check skipped");
    }
}

#[test]
fn synthetic_secrets_are_refused_in_artifacts_and_context() {
    let ws = workspace("art-secret");
    let root = ws.canonicalize().unwrap();
    let samples = [
        format!("key = sk-ant-{}", "a1".repeat(20)),
        format!("ANTHROPIC_API_KEY={}", "Zx9".repeat(10)),
        "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----".to_string(),
        format!("token: ghp_{}", "q".repeat(36)),
        "password = \"hunter2hunter2!\"".to_string(),
        format!("aws AKIA{}", "ABCDEFGHIJKLMNOP"),
    ];
    let mut cs = Contexts::open(temp_dir("ctx-secret")).unwrap();
    cs.create("task-1", "ship", Some(ws_label(&ws))).unwrap();
    for (i, s) in samples.iter().enumerate() {
        let name = format!("leak{i}.txt");
        std::fs::write(ws.join(&name), s).unwrap();
        let r = artifact::register(&root, "task-1", &name, "user");
        assert!(matches!(r, Err(ArtifactError::Secret(_))), "{s}: {r:?}");
        let r = cs.edit(
            "task-1",
            agent(
                1,
                vec![Change::SetState {
                    text: format!("found {s}"),
                }],
            ),
        );
        assert!(matches!(r, Err(ContextError::Invalid(_))), "{s}: {r:?}");
    }
    // Encoded as UTF-16 (PowerShell 5's default), with or without a byte
    // order mark, it is still found.
    for (i, bom) in [true, false].into_iter().enumerate() {
        let mut bytes: Vec<u8> = if bom { vec![0xFF, 0xFE] } else { vec![] };
        for u in samples[0].encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let name = format!("leak16-{i}.txt");
        std::fs::write(ws.join(&name), bytes).unwrap();
        let r = artifact::register(&root, "task-1", &name, "user");
        assert!(
            matches!(r, Err(ArtifactError::Secret(_))),
            "utf-16 {i}: {r:?}"
        );
    }
    // The goal is checked too.
    assert!(matches!(
        cs.create("task-2", &format!("ship {}", samples[0]), None),
        Err(ContextError::Invalid(_))
    ));
    assert!(cs.get("task-2").is_none());
    // Ordinary text passes.
    assert!(
        artifact::find_secret("the token count is 12 and the password field is empty").is_none()
    );
    assert_eq!(cs.get("task-1").unwrap().revision, 1);
}

#[test]
fn the_handoff_carries_the_rules_and_references_not_the_content() {
    let ws = workspace("ctx-handoff");
    let root = ws.canonicalize().unwrap();
    let mut cs = Contexts::open(temp_dir("ctx-handoff-store")).unwrap();
    cs.create("task-1", "ship the parser", Some(ws_label(&ws)))
        .unwrap();
    let art = artifact::register(&root, "task-1", "src/report.md", "user").unwrap();
    cs.edit(
        "task-1",
        user(
            1,
            vec![
                Change::AddConstraint {
                    text: "do not touch the public API".into(),
                },
                Change::AddDecision {
                    text: "use the streaming tokenizer".into(),
                },
                Change::LinkArtifact {
                    artifact: art.clone(),
                },
            ],
        ),
    )
    .unwrap();
    cs.edit(
        "task-1",
        agent(
            2,
            vec![
                Change::SetState {
                    text: "tokenizer done; errors left".into(),
                },
                Change::AddQuestion {
                    text: "keep the old error codes?".into(),
                },
            ],
        ),
    )
    .unwrap();
    let h = cs.get("task-1").unwrap().handoff();
    for part in [
        "ship the parser",
        "do not touch the public API",
        "use the streaming tokenizer",
        "tokenizer done; errors left",
        "keep the old error codes?",
        "src/report.md",
        &art.sha256[..12],
        "not included",
    ] {
        assert!(h.text.contains(part), "missing {part:?} in\n{}", h.text);
    }
    assert!(
        !h.text.contains("All 12 checks pass"),
        "the file's content was inlined"
    );
    assert_eq!(h.bytes, h.text.len() as u64);
    assert_eq!(
        (h.artifacts, h.artifact_bytes, h.revision),
        (1, art.size, 3)
    );
    // The current file is what a reader gets.
    let s = artifact::read(&root, &art, 0, 1000).unwrap();
    assert!(s.text.contains("All 12 checks pass"));
}

/// Deterministic baseline: what a new session would get without Deck's
/// context (the earlier session's observed transcript and the files
/// inline) against the compact handoff. Bytes of Deck's payload only:
/// neither tokens nor the subscription's use, which stay unmeasured here.
#[test]
fn baseline_the_handoff_is_smaller_and_keeps_what_is_required() {
    let ws = workspace("ctx-baseline");
    let root = ws.canonicalize().unwrap();
    let report = "line of evidence: check passed\n".repeat(300);
    std::fs::write(ws.join("src/report.md"), &report).unwrap();
    let mut cs = Contexts::open(temp_dir("ctx-baseline-store")).unwrap();
    cs.create("task-1", "migrate the config loader", Some(ws_label(&ws)))
        .unwrap();
    let art = artifact::register(&root, "task-1", "src/report.md", "user").unwrap();
    cs.edit(
        "task-1",
        user(
            1,
            vec![
                Change::AddConstraint {
                    text: "keep backward compatibility with v1 files".into(),
                },
                Change::LinkArtifact { artifact: art },
            ],
        ),
    )
    .unwrap();
    cs.edit(
        "task-1",
        agent(
            2,
            vec![Change::SetState {
                text: "loader migrated; v1 reader kept; report in src/report.md".into(),
            }],
        ),
    )
    .unwrap();
    // The full mode: goal, every observed step of 3 turns, the files.
    let mut full =
        String::from("migrate the config loader\nkeep backward compatibility with v1 files\n");
    for turn in 0..3 {
        for step in 0..40 {
            full.push_str(&format!(
                "turn {turn} step {step}: tool Read src/config/loader_{step}.rs; tool Edit; output: ok\n"
            ));
        }
    }
    full.push_str(&report);
    let h = cs.get("task-1").unwrap().handoff();
    println!(
        "baseline: full {} bytes, handoff {} bytes ({:.1}%)",
        full.len(),
        h.bytes,
        100.0 * h.bytes as f64 / full.len() as f64
    );
    assert!(
        h.bytes * 5 < full.len() as u64,
        "{} vs {}",
        h.bytes,
        full.len()
    );
    assert!(h.text.contains("keep backward compatibility with v1 files"));
    assert!(h.text.contains("src/report.md"));
    // A simple task needs no context at all: creating one adds no turn
    // and nothing is sent (the engine sends only the goal; see task.rs).
    assert_eq!(cs.history("task-1").len(), 3);
}

#[test]
fn slices_keep_whole_characters_and_join_into_the_file() {
    let ws = workspace("art-utf8");
    let root = ws.canonicalize().unwrap();
    let text = "Отчёт: все проверки прошли ✓ — 12/12.\n".repeat(50);
    std::fs::write(ws.join("ru.md"), &text).unwrap();
    let a = artifact::register(&root, "task-1", "ru.md", "user").unwrap();
    let (mut joined, mut offset) = (String::new(), 0u64);
    loop {
        let s = artifact::read(&root, &a, offset, 7).unwrap();
        assert_eq!(s.offset, offset);
        assert!(!s.text.contains('\u{FFFD}'), "{:?}", s.text);
        joined.push_str(&s.text);
        offset += s.text.len() as u64;
        assert_eq!(s.remaining, a.size - offset);
        if s.remaining == 0 {
            break;
        }
    }
    assert_eq!(joined, text);
    // A start inside a character moves to the next one.
    let s = artifact::read(&root, &a, 1, 4).unwrap();
    assert_eq!(s.offset, 2);
    assert_eq!(s.text, "т");
}

#[test]
fn a_file_grown_past_the_limit_is_stale_and_is_not_read() {
    let ws = workspace("art-grown");
    let root = ws.canonicalize().unwrap();
    let a = artifact::register(&root, "task-1", "src/report.md", "user").unwrap();
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(ws.join("src/report.md"))
        .unwrap();
    f.set_len(artifact::MAX_ARTIFACT_BYTES + 1).unwrap();
    drop(f);
    assert!(matches!(
        artifact::read(&root, &a, 0, 10),
        Err(ArtifactError::Stale { .. })
    ));
    assert!(matches!(
        artifact::register(&root, "task-1", "src/report.md", "user"),
        Err(ArtifactError::TooLarge { .. })
    ));
}

#[test]
fn a_journaled_edit_is_replayed_as_recorded() {
    // Written when the rules allowed it (here: a journal line written by
    // hand, as an older version would have): replay keeps it and every
    // edit after it, even though a new edit like it would be refused now.
    let dir = temp_dir("ctx-replay");
    {
        let mut cs = Contexts::open(&dir).unwrap();
        cs.create("task-1", "ship", None).unwrap();
    }
    let journal = dir.join("journal.jsonl");
    let lines = std::fs::read_to_string(&journal).unwrap();
    let first: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    let mut old = first.clone();
    old["seq"] = serde_json::json!(first["seq"].as_u64().unwrap() + 1);
    old["entry"] = serde_json::json!({
        "type": "edited", "task": "task-1", "revision": 2,
        "edit": { "base": 1, "source": { "kind": "agent", "turn": "t0" },
                  "changes": [{ "op": "add_constraint", "text": "an agent's rule, allowed back then" }] }
    });
    let mut text = lines.clone();
    text.push_str(&old.to_string());
    text.push('\n');
    std::fs::write(&journal, text).unwrap();
    let _ = std::fs::remove_file(dir.join("contexts.json"));
    let mut cs = Contexts::open(&dir).unwrap();
    let c = cs.get("task-1").unwrap();
    assert_eq!(c.revision, 2);
    assert_eq!(c.constraints.len(), 1);
    cs.edit(
        "task-1",
        user(2, vec![Change::AddDecision { text: "go".into() }]),
    )
    .unwrap();
    assert_eq!(cs.get("task-1").unwrap().revision, 3);
}
